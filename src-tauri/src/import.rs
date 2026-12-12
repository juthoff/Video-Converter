//! Turns what the user dropped or picked (files and folders) into the list of files to read.
//!
//! A folder is searched for files with a video extension (`vc_core::media::VIDEO_EXTENSIONS`);
//! a file the user named is kept whatever it is, so that probing it can say why it is no video.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use vc_core::error::ErrorKind;
use vc_core::media::has_video_extension;
use vc_ffmpeg::job::CancelToken;

use crate::error::CommandError;

/// How many folder levels below a given folder are searched. Film collections are a few levels
/// deep; a limit keeps a dropped home folder or disk from being walked to its last corner.
pub const MAX_DEPTH: usize = 16;

/// The most files one call returns. Each becomes a row in the library and one run of ffprobe.
pub const MAX_FILES: usize = 10_000;

/// The most directory entries one call looks at, so that a folder with millions of other files
/// ends the search in seconds, not minutes.
pub const MAX_ENTRIES: usize = 200_000;

/// How long a search may take. Past it, the search returns what it found and says so.
pub const TIME_LIMIT: Duration = Duration::from_secs(60);

/// How long a search that was stopped, or ran out of time, may take to notice. A walk that hangs
/// in the system (a network share that went away) is not waited for longer.
pub const GRACE: Duration = Duration::from_secs(2);

/// The limits of one search. [`expand_paths`] uses the constants; tests use small ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_depth: usize,
    pub max_files: usize,
    pub max_entries: usize,
}

/// The files to read. Mirrored as `ExpandedPaths` in `ui/src/backend.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Expanded {
    pub files: Vec<String>,
    /// Why files are missing from `files`, if any are.
    pub left_out: Option<LeftOut>,
    /// A folder below the depth limit was not searched.
    pub skipped_deep: bool,
    /// The limits in force, so that the UI can name them and holds no copy of the numbers.
    pub max_files: usize,
    pub max_depth: usize,
    /// How many folders could not be read to their end: listing them failed, at once or part-way.
    pub unreadable: usize,
}

/// Which limit cut the result short.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftOut {
    /// More files were found than one call returns. The ones returned are the first, in the
    /// order of the list.
    Files,
    /// The search looked at as many directory entries as it may and stopped: what else the
    /// folders hold is not known.
    Entries,
    /// The user stopped the search.
    Stopped,
    /// The search took longer than it may ([`TIME_LIMIT`]).
    TimedOut,
}

/// What ends a search early: the user, or the clock.
#[derive(Debug, Clone, Default)]
pub struct Stop {
    pub cancel: CancelToken,
    /// No deadline: the search takes as long as it takes.
    pub deadline: Option<Instant>,
}

impl Stop {
    /// Why the search must end now, if it must.
    fn reason(&self) -> Option<LeftOut> {
        if self.cancel.is_cancelled() {
            Some(LeftOut::Stopped)
        } else if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            Some(LeftOut::TimedOut)
        } else {
            None
        }
    }
}

/// The state of one search: what was found, and how much of the limits is used.
struct Search<'a> {
    limits: Limits,
    stop: &'a Stop,
    unreadable: usize,
    files: Vec<String>,
    /// What the paths in `files` are (see [`identity`]), to keep each file only once.
    seen: HashSet<PathBuf>,
    entries: usize,
    left_out: Option<LeftOut>,
    skipped_deep: bool,
}

/// What `path` is on disk, whatever way it was spelled: with links followed, `.` and `..`
/// taken out and, where the file system ignores case, the case the name is stored in. A path
/// that leads nowhere is only its own text.
///
/// Only for comparing: on Windows it starts with `\\?\`, which is not for the UI or FFmpeg.
fn identity(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

/// The size of an MPEG transport stream packet. Each starts with [`TS_SYNC`].
const TS_PACKET: usize = 188;
const TS_SYNC: u8 = 0x47;

/// Whether the file at `path` starts as an MPEG transport stream does: with the sync byte, and
/// with it again where the second packet starts, if the file is that long.
///
/// `.ts` is also what TypeScript files are called. Without this look a dropped source folder
/// would list every one of them as a video that cannot be read.
fn looks_like_transport_stream(path: &Path) -> bool {
    let mut start = Vec::with_capacity(TS_PACKET + 1);
    let read = fs::File::open(path)
        .and_then(|file| file.take(TS_PACKET as u64 + 1).read_to_end(&mut start));
    read.is_ok()
        && start.first() == Some(&TS_SYNC)
        && start.get(TS_PACKET).is_none_or(|byte| *byte == TS_SYNC)
}

/// The order files of a folder are listed in: by path without regard to case. The path itself
/// is the second key, so that names that differ only in case keep a fixed order.
fn sort_key(path: &str) -> (String, String) {
    (path.to_lowercase(), path.to_owned())
}

impl Search<'_> {
    /// Whether the search was stopped or is out of time. Notes why: that outranks every limit.
    fn halted(&mut self) -> bool {
        let reason = self.stop.reason();
        if reason.is_some() {
            self.left_out = reason;
        }
        reason.is_some()
    }

    /// Adds `file`, which on disk is `identity`, unless it is there already, or notes that the
    /// file limit is reached.
    fn keep(&mut self, identity: PathBuf, file: String) {
        // INVARIANT: asked before the limit: a file that is listed already is not left out.
        if self.seen.contains(&identity) {
            return;
        }
        if self.files.len() >= self.limits.max_files {
            // An incomplete search says more than a full list: it stays the reason.
            self.left_out.get_or_insert(LeftOut::Files);
            return;
        }
        self.seen.insert(identity);
        self.files.push(file);
    }

    /// Collects the video files in `folder` and below, sorted by path without regard to case.
    fn folder(&mut self, folder: &Path) {
        // The files found, by what they are: a file reached under two names in this search (a
        // link beside it) is listed once, under the name that sorts first.
        let mut found: HashMap<PathBuf, String> = HashMap::new();
        // Folders still to read, with their level below `folder`.
        let mut pending: Vec<(PathBuf, usize)> = vec![(folder.to_owned(), 0)];
        'search: while let Some((dir, depth)) = pending.pop() {
            if self.halted() {
                break;
            }
            // A folder that cannot be read (no permission, gone meanwhile) is counted; the rest
            // of the search goes on.
            let Ok(entries) = fs::read_dir(&dir) else {
                self.unreadable += 1;
                continue;
            };
            let real_dir = identity(&dir);
            for entry in entries {
                // INVARIANT: the first error ends the folder. When a network share goes away,
                // Windows reports the error again for every entry asked for: passing over errors
                // would never end, since they do not count against the entry limit.
                let Ok(entry) = entry else {
                    self.unreadable += 1;
                    break;
                };
                self.entries += 1;
                if self.entries > self.limits.max_entries {
                    self.left_out = Some(LeftOut::Entries);
                    break 'search;
                }
                if self.halted() {
                    break 'search;
                }
                // Hidden by name. This also passes over the `._film.mp4` companions macOS writes
                // on foreign disks: they have a video extension and are no video.
                if entry.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                let path = entry.path();
                // The entry's own type: a link is a link here, whatever it points to.
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    if depth < self.limits.max_depth {
                        pending.push((path, depth + 1));
                    } else {
                        self.skipped_deep = true;
                    }
                    continue;
                }
                // INVARIANT: a link to a folder is never entered. It could lead back up the
                // tree, and the search would go round until a limit stops it. A link to a file
                // is that file. The name is asked first, so that only links named like videos
                // are followed.
                if !has_video_extension(&path)
                    || !(kind.is_file() || (kind.is_symlink() && path.is_file()))
                {
                    continue;
                }
                let is_ts = path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("ts"));
                if is_ts && !looks_like_transport_stream(&path) {
                    continue;
                }
                // The UI gets paths as text. A name that is no text cannot be sent, shown or
                // handed to FFmpeg, so it is left out.
                let Some(text) = path.to_str() else {
                    continue;
                };
                // Only a link is resolved by itself. Any other file is its name in the folder,
                // which saves resolving every path, slow on a network share.
                let identity = if kind.is_symlink() {
                    identity(&path)
                } else {
                    real_dir.join(entry.file_name())
                };
                // Listed already, for example given by itself next to its folder.
                if self.seen.contains(&identity) {
                    continue;
                }
                if let Some(listed) = found.get_mut(&identity) {
                    if sort_key(text) < sort_key(listed) {
                        *listed = text.to_owned();
                    }
                    continue;
                }
                // INVARIANT: the walk does not stop at the file limit. The files kept are the
                // first in sorted order, and which those are is known only once all are found;
                // the entry limit is what bounds the walk.
                found.insert(identity, text.to_owned());
            }
        }
        let mut found: Vec<(PathBuf, String)> = found.into_iter().collect();
        found.sort_by_cached_key(|(_, path)| sort_key(path));
        for (identity, file) in found {
            self.keep(identity, file);
        }
    }
}

/// Refuses a path that is not absolute, naming it.
pub fn require_absolute(paths: &[PathBuf]) -> Result<(), CommandError> {
    match paths.iter().find(|path| !path.is_absolute()) {
        Some(relative) => Err(CommandError::new(
            ErrorKind::InvalidArgument,
            format!(
                "\"{}\" cannot be added: a full path is needed.",
                relative.display()
            ),
        )),
        None => Ok(()),
    }
}

/// [`expand_paths`] with limits of the caller's choosing.
pub fn expand_with(
    paths: &[PathBuf],
    limits: &Limits,
    stop: &Stop,
) -> Result<Expanded, CommandError> {
    require_absolute(paths)?;
    Ok(search(paths, limits, stop))
}

/// [`expand_with`] for paths that are known to be absolute.
pub fn search(paths: &[PathBuf], limits: &Limits, stop: &Stop) -> Expanded {
    let mut search = Search {
        limits: *limits,
        stop,
        unreadable: 0,
        files: Vec::new(),
        seen: HashSet::new(),
        entries: 0,
        left_out: None,
        skipped_deep: false,
    };
    for path in paths {
        if search.halted() {
            break;
        }
        // The work ends early only when the list is full and something is known to be left out.
        // After the entry limit alone, a file the user named is still kept (it costs no entry);
        // a folder then stops at its first entry.
        if search.left_out.is_some() && search.files.len() >= limits.max_files {
            break;
        }
        // `is_dir` follows links: a link to a folder that the user named is searched. Only the
        // links found inside a folder are passed over.
        if path.is_dir() {
            search.folder(path);
        } else if let Some(text) = path.to_str() {
            // A file, or nothing at all: reading it later says what is wrong with it.
            search.keep(identity(path), text.to_owned());
        }
    }
    Expanded {
        files: search.files,
        left_out: search.left_out,
        skipped_deep: search.skipped_deep,
        max_files: limits.max_files,
        max_depth: limits.max_depth,
        unreadable: search.unreadable,
    }
}

/// The limits [`expand_paths`] searches under.
pub const LIMITS: Limits = Limits {
    max_depth: MAX_DEPTH,
    max_files: MAX_FILES,
    max_entries: MAX_ENTRIES,
};

/// Turns the files and folders the user gave into the files to read, in the order given.
///
/// A file is kept as it is. A folder is replaced by the video files in it and below it, sorted
/// by path; hidden entries and links to folders are passed over. Every path must be absolute.
pub fn expand_paths(paths: &[PathBuf], stop: &Stop) -> Result<Expanded, CommandError> {
    expand_with(paths, &LIMITS, stop)
}

/// The answer of a search that found nothing because it ended for `reason`.
pub fn nothing_found(limits: &Limits, reason: LeftOut) -> Expanded {
    Expanded {
        files: Vec::new(),
        left_out: Some(reason),
        skipped_deep: false,
        max_files: limits.max_files,
        max_depth: limits.max_depth,
        unreadable: 0,
    }
}

/// Runs `walk` on a thread of its own and waits for it, but not for ever: a walk can hang in a
/// system call (listing a folder on a share that went away) where no token is looked at.
///
/// Returns what `walk` returns, unless `cancel` is cancelled and no answer comes within `grace`
/// (empty, [`LeftOut::Stopped`]), or no answer comes within `limit` and `grace` (`cancel` is
/// then cancelled; empty, [`LeftOut::TimedOut`]). A walk left behind ends on its own when the
/// system answers it, and finds its token cancelled.
pub fn wait_for(
    walk: impl FnOnce() -> Expanded + Send + 'static,
    cancel: &CancelToken,
    limit: Duration,
    grace: Duration,
    limits: &Limits,
) -> Expanded {
    // How often the wait looks whether the search was stopped.
    const LOOK: Duration = Duration::from_millis(20);
    let (answer, answered) = mpsc::sync_channel(1);
    thread::spawn(move || {
        // The waiter may have given up: then nobody wants the answer.
        let _ = answer.send(walk());
    });
    let given_up = |reason| nothing_found(limits, reason);
    let end = Instant::now() + limit + grace;
    let mut stopped_at: Option<Instant> = None;
    loop {
        match answered.recv_timeout(LOOK) {
            Ok(expanded) => return expanded,
            // The walk panicked: it found nothing that can be shown.
            Err(mpsc::RecvTimeoutError::Disconnected) => return given_up(LeftOut::Stopped),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let now = Instant::now();
        if cancel.is_cancelled() {
            let since = *stopped_at.get_or_insert(now);
            // A stop that comes late does not extend the bound of `limit` and `grace`.
            if now >= since + grace || now >= end {
                return given_up(LeftOut::Stopped);
            }
        } else if now >= end {
            cancel.cancel();
            return given_up(LeftOut::TimedOut);
        }
    }
}

/// How many ids [`Searches`] holds before it drops a stop for a search it does not know.
const MAX_SEARCHES: usize = 1024;

/// How many walks may be under way at once, counting those left behind hanging in the system.
/// Each holds a thread until the system answers it, which on a share that went away may be
/// never: without a bound, adding such a folder again and again would pile threads up.
pub const MAX_WALKS: usize = 8;

/// The searches that run, by the id the UI gave each, so that the UI can stop one.
#[derive(Debug, Default)]
pub struct Searches {
    running: Mutex<HashMap<u64, CancelToken>>,
    walks: Arc<AtomicUsize>,
}

/// One of the [`MAX_WALKS`] places for a walk. Goes with the walk's thread and frees the place
/// when that thread ends, not when its search was given up.
pub struct WalkSlot(Arc<AtomicUsize>);

impl Drop for WalkSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Forgets its search when dropped.
pub struct SearchGuard<'a> {
    searches: &'a Searches,
    id: u64,
}

impl Drop for SearchGuard<'_> {
    fn drop(&mut self) {
        self.searches.lock().remove(&self.id);
    }
}

impl Searches {
    fn lock(&self) -> MutexGuard<'_, HashMap<u64, CancelToken>> {
        // A panic while the map was held leaves it whole: each step is one insert or remove.
        self.running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A place for one more walk, or nothing while [`MAX_WALKS`] are under way.
    pub fn walk_slot(&self) -> Option<WalkSlot> {
        // Taken first and given back when there was none: the place is counted from here on.
        let slot = WalkSlot(Arc::clone(&self.walks));
        (self.walks.fetch_add(1, Ordering::SeqCst) < MAX_WALKS).then_some(slot)
    }

    /// Notes the search `id` and gives the token that stops it, cancelled already if a stop for
    /// it came first.
    pub fn start(&self, id: u64) -> (CancelToken, SearchGuard<'_>) {
        let token = self.lock().entry(id).or_default().clone();
        (token, SearchGuard { searches: self, id })
    }

    /// Stops the search `id`. Commands run in no fixed order, so a stop may come before its
    /// search starts: the token waits for it. One that comes after its search ended is kept
    /// too; the UI gives each search a new id, so at worst a few are kept for nothing. A webview
    /// that was taken over could send any id, so no more than [`MAX_SEARCHES`] are kept: past
    /// that, a stop for a search that is not running is dropped.
    pub fn stop(&self, id: u64) {
        let mut searches = self.lock();
        if let Some(token) = searches.get(&id) {
            token.cancel();
        } else if searches.len() < MAX_SEARCHES {
            searches.entry(id).or_default().cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (real files in temporary folders). "The whole
    //! result" is `files`, `left_out`, `skipped_deep`, `max_files`, `max_depth` and `unreadable`
    //! together. Searches that are not stopped pass `Stop::default()`.
    //! 1. The limits are 16 folder levels, 10 000 files and 200 000 entries: `MAX_DEPTH`,
    //!    `MAX_FILES`, `MAX_ENTRIES`.
    //! 2. `Expanded` reaches the UI as `files`, `leftOut`, `skippedDeep`, `maxFiles`, `maxDepth`
    //!    and `unreadable`: JSON value (see also 43).
    //! 3. Nothing given is nothing found, under the limits of `expand_paths`: the whole result.
    //! 4. A relative or empty path is an invalid argument naming it, also next to valid paths:
    //!    `kind`, `message`.
    //! 5. A given file is kept whatever its extension, and a given path that does not exist is
    //!    kept too: the whole result.
    //! 6. A given folder is searched recursively for video files only, sorted by full path
    //!    ignoring case: the whole result.
    //! 7. Hidden files and hidden folders (name starting with `.`) inside a folder are skipped:
    //!    `files`.
    //! 8. Given paths keep the order they were given in; each folder's files are sorted on their
    //!    own: `files`.
    //! 9. A path found twice is kept once, at its first place: `files`.
    //! 10. Folders deeper than `max_depth` below a given folder are not entered, and that is
    //!     said by `skipped_deep` alone: the whole result.
    //! 11. `expand_paths` searches 16 levels deep and no deeper, and says it skipped a folder:
    //!     `files`, `skipped_deep`, `max_depth`.
    //! 12. A symbolic link to a folder is not followed, which is no folder skipped for depth;
    //!     one to a video file is kept (Unix only): `files`, `skipped_deep`.
    //! 13. An unreadable sub-folder is skipped, the files elsewhere are still found, and it is
    //!     counted in `unreadable` (Unix only; issue #115): the whole result.
    //! 14. A name found in a folder that is not UTF-8 is skipped (Unix only, where the file
    //!     system allows such names): `files`.
    //! 15. Reaching `max_files` keeps the first files in sorted order and says files were left
    //!     out: the whole result.
    //! 16. `max_files` also counts given files; a named file past the limit is left out: the
    //!     whole result.
    //! 17. Reaching `max_entries` stops with what was found so far and says the search was cut
    //!     short: `files` (a subset of the videos), `left_out`.
    //! 18. A folder and a file inside it given together list the file once, at its first place,
    //!     and leave nothing out under the limits, in either order: the whole result.
    //! 19. Exactly `max_files` files, in a folder or given, leave nothing out; one more is left
    //!     out: the whole result.
    //! 20. A file given before its folder does not count twice against `max_files`: with
    //!     `max_files` equal to the number of distinct files, all are kept and nothing is left
    //!     out: the whole result.
    //! 21. A given folder whose own name starts with `.` is searched (the user named it), still
    //!     skipping hidden entries inside it: `files`.
    //! 22. A given hidden file is kept: the whole result.
    //!
    //! `.ts` files (issue #82): `.ts` is also TypeScript, so a folder search keeps a `.ts` file
    //! only if it looks like an MPEG transport stream (byte 0 is 0x47, and byte 188 is 0x47 or
    //! the file is shorter than 189 bytes).
    //! 23. A folder with TypeScript text, an empty `.ts`, a transport stream, a short stream
    //!     start and an `.mp4` lists the stream, the short start and the `.mp4` only: `files`.
    //! 24. At the edges of the check, a 188-byte `.ts` starting with 0x47 is kept and a 189-byte
    //!     one whose byte 188 is not 0x47 is not: `files`.
    //! 25. A `.ts` file the user names is kept whatever it holds (text, empty): the whole
    //!     result.
    //! 26. `.m2ts` and `.mts` files in a folder are kept whatever they hold: `files`.
    //!
    //! Duplicates by canonical path (issue #82), shown as first spelled:
    //! 27. `dir/film.mp4` and `dir/./film.mp4` given are one entry, spelled as given first, in
    //!     either order: `files`.
    //! 28. A given link to a file and the file itself are one entry, spelled as given first
    //!     (Unix only): `files`.
    //! 29. A folder holding a file and a link to it lists one entry, the spelling that sorts
    //!     first (`alias.mp4`) (Unix only): `files`.
    //! 30. A folder given directly and again through a link to it lists its files once, spelled
    //!     through the first (Unix only): the whole result.
    //! 31. `film.mp4` and `FILM.MP4` given are one entry on a file system that ignores case
    //!     (nothing is asserted where it does not): `files`.
    //! 32. Paths that cannot be canonicalised (missing files) are compared by their text: two
    //!     different ones stay two, the same one given twice is one: `files`.
    //! 33. A file given in another spelling before its folder does not count twice against
    //!     `max_files`: the whole result.
    //! 34. A link to a folder that the user names is searched, its files spelled through the
    //!     link (Unix only): `files`.
    //!
    //! What was left out (issue #81):
    //! 35. A folder with more videos than fit keeps the first in sorted order (path without
    //!     regard to case), not the first the system lists, whatever order they were created in:
    //!     the whole result.
    //! 36. A second folder fills the room the first left with its own first files in sorted
    //!     order: the whole result.
    //! (17 pins that more than `max_entries` entries say `Entries` although fewer than
    //! `max_files` files were found.)
    //! 37. Exactly `max_entries` entries leave nothing out; one more says `Entries`: the whole
    //!     result, then `left_out`, `skipped_deep`, `files` (videos only).
    //! 38. Where both limits are hit, `Entries` wins (the search was incomplete): `left_out`,
    //!     length and members of `files`.
    //! 39. A tree exactly `max_depth` deep skips nothing: the whole result.
    //! 40. An empty folder below `max_depth` is also a folder not entered: `skipped_deep`,
    //!     `left_out`, `files`.
    //! 41. `expand_with` reports the `max_files` and `max_depth` it was given: `max_files`,
    //!     `max_depth`, the whole result.
    //! 42. `expand_paths` reports 10 000 files and 16 levels: `max_files`, `max_depth`.
    //! 43. In JSON `leftOut` is null, `"files"`, `"entries"`, `"stopped"` or `"timed_out"`, and
    //!     there are no other keys than the six: JSON value for each.
    //! 44. After a folder hit the entry limit, a file the user names later in the list is still
    //!     kept, and a second folder, before or after it, adds nothing: the whole result.
    //! 45. After a folder hit the entry limit, a named file that finds the list full is left out
    //!     and `Entries` stays the reason: the whole result.
    //!
    //! One file met by name and by folder (a plain file in a folder is known by the folder's real
    //! path and its name, a link by what it leads to)
    //! 46. A file given by name and a folder that holds it, reached through a link, list it once,
    //!     also in a sub-folder, at its first place and in either order (Unix only): the whole
    //!     result.
    //! 47. A link in one folder to a file in another that is searched too lists the file once:
    //!     for two given folders under the one given first, below one given folder under the path
    //!     that sorts first (Unix only): the whole result.
    //! 48. A file given in another case before its folder is listed once, as given, on a file
    //!     system that ignores case (nothing is asserted where it does not): the whole result.
    //! 49. In a folder, a link named like a video that leads to a folder or nowhere, and a link
    //!     to a video that is not named like one, are not listed (Unix only): the whole result.
    //!
    //! Stopping a search (issue #115)
    //! 50. `Stop::default()` has a token that is not cancelled and no deadline: `cancel`,
    //!     `deadline`.
    //! 51. A token cancelled before the call: a folder with videos yields none of them and the
    //!     search says it was stopped: the whole result.
    //! 52. With a cancelled token the files of two folders are a subset of what an unstopped
    //!     search finds: `left_out`, members of `files`.
    //! 53. A deadline already past says the search timed out: `left_out`, `files`.
    //! 54. `Stopped` and `TimedOut` outrank `Files`: with room for one file, two videos and a
    //!     cancelled token or a past deadline: `left_out`.
    //!
    //! `wait_for` (the walk runs on a thread of its own)
    //! 55. A walk that returns at once is returned unchanged: the whole result.
    //! 56. A walk that never returns, with `limit` and `grace` of 50 ms, ends timed out after
    //!     at least 100 ms and within a second, empty under the given limits, and the token is
    //!     cancelled afterwards: the whole result, time taken, `is_cancelled`.
    //! 57. A walk that never returns, whose token is cancelled from another thread after 50 ms,
    //!     ends stopped within a second, empty under the given limits: the whole result, time
    //!     taken.
    //! 58. A walk that sees the cancel and returns what it found within `grace` is returned as
    //!     it returned it: the whole result.
    //!
    //! `Searches` (the running searches, by the UI's id)
    //! 62. No more than `MAX_WALKS` walks get a place at once, and a place that is dropped is free
    //!     again: `walk_slot` being `Some`.
    //! 59. `stop(id)` cancels the token `start(id)` gave; stopping another id does not:
    //!     `is_cancelled` of each token.
    //! 60. After the guard is dropped, `stop(id)` does not panic.
    //! 61. A stop that comes before its start makes the token the start gives cancelled
    //!     already: `is_cancelled`.

    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};
    use tempfile::TempDir;
    use vc_core::error::ErrorKind;
    use vc_ffmpeg::job::CancelToken;

    /// A new empty folder. Named without a leading dot (tempfile's default is `.tmp…`), so that
    /// skipping hidden entries inside folders cannot be confused with the given folder itself.
    fn folder() -> TempDir {
        tempfile::Builder::new()
            .prefix("vc-import-")
            .tempdir()
            .unwrap()
    }

    /// Creates the file `relative` (written with `/`) below `root` and returns its path.
    fn touch(root: &Path, relative: &str) -> PathBuf {
        write(root, relative, b"x")
    }

    /// Creates the file `relative` (written with `/`) below `root` holding `bytes`, and returns
    /// its path.
    fn write(root: &Path, relative: &str, bytes: &[u8]) -> PathBuf {
        // Part by part: joined as one text, the path would keep its `/` on Windows and differ
        // from the `\` the search returns.
        let path = relative
            .split('/')
            .fold(root.to_owned(), |path, part| path.join(part));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    /// The MPEG transport stream sync byte, at the start of every 188-byte packet.
    const SYNC: u8 = 0x47;

    /// `len` bytes of zeros with the sync byte at each offset in `syncs`.
    fn bytes_with_sync_at(len: usize, syncs: &[usize]) -> Vec<u8> {
        let mut bytes = vec![0u8; len];
        for &at in syncs {
            bytes[at] = SYNC;
        }
        bytes
    }

    fn text(path: &Path) -> String {
        path.to_str().expect("test paths are UTF-8").to_owned()
    }

    fn texts(paths: &[PathBuf]) -> Vec<String> {
        paths.iter().map(|path| text(path)).collect()
    }

    fn expanded(paths: &[PathBuf]) -> Expanded {
        expand_paths(paths, &Stop::default()).unwrap_or_else(|error| panic!("{error:?}"))
    }

    fn limits(max_depth: usize, max_files: usize, max_entries: usize) -> Limits {
        Limits {
            max_depth,
            max_files,
            max_entries,
        }
    }

    /// What a search under `limits` returns: `files`, what was left out, and the limits in force.
    fn outcome(
        limits: &Limits,
        files: Vec<String>,
        left_out: Option<LeftOut>,
        skipped_deep: bool,
    ) -> Expanded {
        Expanded {
            files,
            left_out,
            skipped_deep,
            max_files: limits.max_files,
            max_depth: limits.max_depth,
            unreadable: 0,
        }
    }

    /// What `expand_paths` returns when it found `files` and no limit was hit. The limits are
    /// written out, not taken from the constants: they are what the UI is told.
    fn complete(files: Vec<String>) -> Expanded {
        Expanded {
            files,
            left_out: None,
            skipped_deep: false,
            max_files: 10_000,
            max_depth: 16,
            unreadable: 0,
        }
    }

    /// A stop whose token is cancelled already.
    fn cancelled() -> Stop {
        let stop = Stop::default();
        stop.cancel.cancel();
        stop
    }

    /// A stop whose deadline has passed already.
    fn past_deadline() -> Stop {
        let now = Instant::now();
        Stop {
            cancel: CancelToken::default(),
            deadline: Some(now.checked_sub(Duration::from_secs(1)).unwrap_or(now)),
        }
    }

    #[test]
    fn the_limits_are_16_levels_10_000_files_and_200_000_entries() {
        // The UI shows the numbers it is sent in `maxFiles` and `maxDepth` (see 42).
        assert_eq!(MAX_DEPTH, 16);
        assert_eq!(MAX_FILES, 10_000);
        assert_eq!(MAX_ENTRIES, 200_000);
    }

    #[test]
    fn expanded_reaches_the_ui_as_files_left_out_skipped_deep_and_the_limits() {
        let value = Expanded {
            files: vec!["/videos/a.mp4".to_owned(), "/videos/b.mkv".to_owned()],
            left_out: Some(LeftOut::Files),
            skipped_deep: true,
            max_files: 10_000,
            max_depth: 16,
            unreadable: 2,
        };

        assert_eq!(
            serde_json::to_value(&value).unwrap(),
            serde_json::json!({
                "files": ["/videos/a.mp4", "/videos/b.mkv"],
                "leftOut": "files",
                "skippedDeep": true,
                "maxFiles": 10_000,
                "maxDepth": 16,
                "unreadable": 2,
            })
        );
    }

    #[test]
    fn nothing_given_is_nothing_found() {
        assert_eq!(expanded(&[]), complete(Vec::new()));
    }

    #[test]
    fn a_relative_or_empty_path_is_an_invalid_argument_naming_it() {
        let root = folder();
        let video = touch(root.path(), "a.mp4");
        for relative in ["Movies/film.mp4", "film.mp4", ""] {
            let given = [video.clone(), PathBuf::from(relative)];

            let error = expand_paths(&given, &Stop::default()).expect_err("a relative path");

            assert_eq!(error.kind, ErrorKind::InvalidArgument, "{relative:?}");
            assert!(
                error.message.contains(relative),
                "{relative:?} not named in {:?}",
                error.message
            );
        }
    }

    #[test]
    fn a_given_file_is_kept_whatever_its_extension_and_a_missing_path_too() {
        let root = folder();
        let notes = touch(root.path(), "notes.txt");
        let no_extension = touch(root.path(), "Makefile");
        let missing = root.path().join("gone.mp4");
        let given = [notes, no_extension, missing];

        let result = expanded(&given);

        assert_eq!(result, complete(texts(&given)));
    }

    #[test]
    fn a_given_folder_is_searched_recursively_for_video_files_sorted_by_path_ignoring_case() {
        let root = folder();
        let r = root.path();
        let b = touch(r, "b.mp4");
        let a = touch(r, "A.MOV");
        let c_mkv = touch(r, "C.mkv");
        let nested = touch(r, "c/a.webm");
        let deep = touch(r, "Season 1/Episode 01/Ünïcødé.m2ts");
        touch(r, "notes.txt");
        touch(r, "cover.jpg");
        touch(r, "c/subtitles.srt");
        touch(r, "Makefile");

        let result = expanded(&[r.to_owned()]);

        // Lower-cased: "a.mov" < "b.mp4" < "c.mkv" < "c/a.webm" ('.' sorts before '/') <
        // "season 1/…".
        assert_eq!(result, complete(texts(&[a, b, c_mkv, nested, deep])));
    }

    #[test]
    fn hidden_files_and_hidden_folders_inside_a_folder_are_skipped() {
        let root = folder();
        let r = root.path();
        let visible = touch(r, "film.mp4");
        touch(r, ".hidden.mp4");
        touch(r, "._film.mp4");
        touch(r, ".cache/clip.mp4");
        touch(r, "shows/.Trash/old.mkv");
        let visible_nested = touch(r, "shows/pilot.mkv");

        let result = expanded(&[r.to_owned()]);

        assert_eq!(result.files, texts(&[visible, visible_nested]));
    }

    #[test]
    fn given_paths_keep_their_order_and_each_folders_files_are_sorted_on_their_own() {
        let first = folder();
        let second = folder();
        let z = touch(second.path(), "z.mp4");
        let y = touch(second.path(), "y.mp4");
        let lone = touch(first.path(), "lone file.avi");
        let b = touch(first.path(), "inner/b.mkv");
        let a = touch(first.path(), "inner/a.mkv");
        let inner = first.path().join("inner");
        // The second folder first, then a single file, then the first folder's sub-folder.
        let given = [second.path().to_owned(), lone.clone(), inner];

        let result = expanded(&given);

        assert_eq!(result.files, texts(&[y, z, lone, a, b]));
    }

    #[test]
    fn a_path_found_twice_is_kept_once_at_its_first_place() {
        let root = folder();
        let a = touch(root.path(), "a.mp4");
        let b = touch(root.path(), "b.mp4");
        let given = [b.clone(), root.path().to_owned(), a.clone(), b.clone()];

        let result = expanded(&given);

        assert_eq!(result.files, texts(&[b, a]));
    }

    #[test]
    fn folders_deeper_than_max_depth_are_not_entered_and_that_is_said() {
        let root = folder();
        let r = root.path();
        let level0 = touch(r, "0.mp4");
        let level1 = touch(r, "d1/1.mp4");
        let level2 = touch(r, "d1/d2/2.mp4");
        touch(r, "d1/d2/d3/3.mp4");
        touch(r, "d1/d2/d3/d4/4.mp4");
        let shallow = limits(2, 100, 1000);

        let result = expand_with(&[r.to_owned()], &shallow, &Stop::default()).unwrap();

        // Files were not left out by a limit on files or entries: only a folder was skipped.
        assert_eq!(
            result,
            outcome(&shallow, texts(&[level0, level1, level2]), None, true)
        );
    }

    #[test]
    fn expand_paths_searches_16_levels_deep_and_no_deeper() {
        let root = folder();
        let sixteen: Vec<String> = (1..=16).map(|level| format!("d{level:02}")).collect();
        let deepest_searched = touch(root.path(), &format!("{}/in.mp4", sixteen.join("/")));
        touch(root.path(), &format!("{}/d17/out.mp4", sixteen.join("/")));

        let result = expanded(&[root.path().to_owned()]);

        assert_eq!(result.files, texts(&[deepest_searched]));
        assert!(result.skipped_deep, "{result:?}");
        assert_eq!(result.max_depth, 16);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_is_not_followed_and_a_link_to_a_video_is_kept() {
        use std::os::unix::fs::symlink;
        let elsewhere = folder();
        let outside_video = touch(elsewhere.path(), "outside.mp4");
        let root = folder();
        let own = touch(root.path(), "own.mp4");
        symlink(elsewhere.path(), root.path().join("linked folder")).unwrap();
        let linked_video = root.path().join("linked.mp4");
        symlink(outside_video, &linked_video).unwrap();

        let result = expanded(&[root.path().to_owned()]);

        assert_eq!(result.files, texts(&[linked_video, own]));
        // Not following a link is no folder left out for its depth.
        assert!(!result.skipped_deep, "{result:?}");
    }

    /// Gives a folder its permissions back, so that the temporary folder can be removed even
    /// when the test fails.
    #[cfg(unix)]
    struct Unlock(PathBuf);

    #[cfg(unix)]
    impl Drop for Unlock {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_sub_folder_is_skipped_and_counted() {
        use std::os::unix::fs::PermissionsExt;
        let root = folder();
        let readable = touch(root.path(), "a.mp4");
        let after = touch(root.path(), "z.mp4");
        touch(root.path(), "locked/secret.mp4");
        let locked = root.path().join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let _unlock = Unlock(locked.clone());
        if fs::read_dir(&locked).is_ok() {
            // Running as root: permissions do not lock anything, so there is nothing to test.
            return;
        }

        let result = expanded(&[root.path().to_owned()]);

        assert_eq!(
            result,
            Expanded {
                unreadable: 1,
                ..complete(texts(&[readable, after]))
            }
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_utf8_is_skipped() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let root = folder();
        let good = touch(root.path(), "good.mp4");
        // Linux allows such a name; macOS refuses to create it, and then only `good` is there.
        let _ = fs::write(root.path().join(OsStr::from_bytes(b"\xFFbad.mp4")), b"x");

        let result = expanded(&[root.path().to_owned()]);

        assert_eq!(result.files, texts(&[good]));
    }

    #[test]
    fn reaching_max_files_keeps_the_first_files_in_sorted_order_and_says_files_were_left_out() {
        let root = folder();
        let videos: Vec<PathBuf> = (1..=5)
            .map(|n| touch(root.path(), &format!("{n}.mp4")))
            .collect();
        let three = limits(16, 3, 1000);

        let result = expand_with(&[root.path().to_owned()], &three, &Stop::default()).unwrap();

        assert_eq!(
            result,
            outcome(&three, texts(&videos[..3]), Some(LeftOut::Files), false)
        );
    }

    #[test]
    fn max_files_also_counts_given_files_and_a_named_file_past_it_is_left_out() {
        let root = folder();
        let given: Vec<PathBuf> = (1..=4)
            .map(|n| touch(root.path(), &format!("{n}.mp4")))
            .collect();
        let three = limits(16, 3, 1000);

        let result = expand_with(&given, &three, &Stop::default()).unwrap();

        assert_eq!(
            result,
            outcome(&three, texts(&given[..3]), Some(LeftOut::Files), false)
        );
    }

    #[test]
    fn reaching_max_entries_stops_with_what_was_found_and_says_the_search_was_cut_short() {
        let root = folder();
        let videos: Vec<String> = ["a.mp4", "b.mp4"]
            .iter()
            .map(|name| text(&touch(root.path(), name)))
            .collect();
        for n in 1..=8 {
            touch(root.path(), &format!("note {n}.txt"));
        }

        let result = expand_with(
            &[root.path().to_owned()],
            &limits(16, 100, 3),
            &Stop::default(),
        )
        .unwrap();

        assert_eq!(result.left_out, Some(LeftOut::Entries), "{result:?}");
        for file in &result.files {
            assert!(
                videos.contains(file),
                "{file:?} is not a video of the folder"
            );
        }
    }

    #[test]
    fn a_folder_and_a_file_inside_it_list_the_file_once_at_its_first_place() {
        let root = folder();
        let a = touch(root.path(), "a.mp4");
        let b = touch(root.path(), "b.mp4");
        let c = touch(root.path(), "c.mp4");
        let r = root.path().to_owned();

        let folder_first = expanded(&[r.clone(), b.clone()]);
        let file_first = expanded(&[b.clone(), r]);

        assert_eq!(
            folder_first,
            complete(texts(&[a.clone(), b.clone(), c.clone()]))
        );
        assert_eq!(file_first, complete(texts(&[b, a, c])));
    }

    #[test]
    fn exactly_max_files_in_a_folder_leaves_nothing_out_and_one_more_is_left_out() {
        let root = folder();
        let three: Vec<PathBuf> = (1..=3)
            .map(|n| touch(root.path(), &format!("{n}.mp4")))
            .collect();
        let room = limits(16, 3, 1000);

        let exactly = expand_with(&[root.path().to_owned()], &room, &Stop::default()).unwrap();
        touch(root.path(), "4.mp4");
        let one_more = expand_with(&[root.path().to_owned()], &room, &Stop::default()).unwrap();

        assert_eq!(exactly, outcome(&room, texts(&three), None, false));
        assert_eq!(
            one_more,
            outcome(&room, texts(&three), Some(LeftOut::Files), false)
        );
    }

    #[test]
    fn exactly_max_files_given_leaves_nothing_out_and_one_more_is_left_out() {
        let root = folder();
        let four: Vec<PathBuf> = (1..=4)
            .map(|n| touch(root.path(), &format!("{n}.mp4")))
            .collect();
        let room = limits(16, 3, 1000);

        let exactly = expand_with(&four[..3], &room, &Stop::default()).unwrap();
        let one_more = expand_with(&four, &room, &Stop::default()).unwrap();

        assert_eq!(exactly, outcome(&room, texts(&four[..3]), None, false));
        assert_eq!(
            one_more,
            outcome(&room, texts(&four[..3]), Some(LeftOut::Files), false)
        );
    }

    #[test]
    fn a_file_given_before_its_folder_does_not_count_twice_against_max_files() {
        let root = folder();
        let a = touch(root.path(), "a.mp4");
        let b = touch(root.path(), "b.mp4");
        // Two distinct files and room for two.
        let room = limits(16, 2, 1000);

        let result = expand_with(
            &[a.clone(), root.path().to_owned()],
            &room,
            &Stop::default(),
        )
        .unwrap();

        assert_eq!(result, outcome(&room, texts(&[a, b]), None, false));
    }

    #[test]
    fn a_given_folder_whose_name_starts_with_a_dot_is_searched() {
        let root = folder();
        let hidden_folder = root.path().join(".shows");
        let pilot = touch(&hidden_folder, "pilot.mkv");
        let nested = touch(&hidden_folder, "season 1/episode 1.mp4");
        touch(&hidden_folder, ".partial.mp4");

        let result = expanded(&[hidden_folder]);

        assert_eq!(result.files, texts(&[pilot, nested]));
    }

    #[test]
    fn a_given_hidden_file_is_kept() {
        let root = folder();
        let hidden = touch(root.path(), ".film.mp4");

        let result = expanded(std::slice::from_ref(&hidden));

        assert_eq!(result, complete(texts(&[hidden])));
    }

    // ----- .ts files (issue #82) -----

    #[test]
    fn a_ts_file_found_in_a_folder_is_kept_only_if_it_looks_like_a_transport_stream() {
        let root = folder();
        let r = root.path();
        write(r, "app.ts", b"export const a = 1;");
        write(r, "empty.ts", b"");
        let clip = write(r, "clip.ts", &bytes_with_sync_at(376, &[0, 188]));
        let short = write(r, "short.ts", &[SYNC, 0x00, 0x11, 0x10]);
        let film = touch(r, "film.mp4");

        let result = expanded(&[r.to_owned()]);

        assert_eq!(result.files, texts(&[clip, film, short]));
    }

    #[test]
    fn the_transport_stream_check_holds_at_188_and_189_bytes() {
        let root = folder();
        let r = root.path();
        // Shorter than 189 bytes: there is no second packet start to look at.
        let one_packet = write(r, "a188.ts", &bytes_with_sync_at(188, &[0]));
        // Byte 188 exists and is not the sync byte.
        write(r, "b189-no-sync.ts", &bytes_with_sync_at(189, &[0]));
        let second_packet = write(r, "c189-sync.ts", &bytes_with_sync_at(189, &[0, 188]));

        let result = expanded(&[r.to_owned()]);

        assert_eq!(result.files, texts(&[one_packet, second_packet]));
    }

    #[test]
    fn a_ts_file_the_user_names_is_kept_whatever_it_holds() {
        let root = folder();
        let typescript = write(root.path(), "app.ts", b"export const a = 1;");
        let empty = write(root.path(), "empty.ts", b"");
        let given = [typescript, empty];

        let result = expanded(&given);

        assert_eq!(result, complete(texts(&given)));
    }

    #[test]
    fn m2ts_and_mts_files_in_a_folder_are_kept_whatever_they_hold() {
        let root = folder();
        let disc = write(root.path(), "disc.m2ts", b"export const a = 1;");
        let camera = write(root.path(), "camera.mts", b"");

        let result = expanded(&[root.path().to_owned()]);

        assert_eq!(result.files, texts(&[camera, disc]));
    }

    // ----- duplicates by canonical path (issue #82) -----

    #[test]
    fn a_file_given_in_two_spellings_is_one_entry_spelled_as_given_first() {
        let root = folder();
        let plain = touch(root.path(), "film.mp4");
        let dotted = root.path().join(".").join("film.mp4");

        let plain_first = expanded(&[plain.clone(), dotted.clone()]);
        let dotted_first = expanded(&[dotted.clone(), plain.clone()]);

        assert_eq!(plain_first.files, texts(&[plain]));
        assert_eq!(dotted_first.files, texts(&[dotted]));
    }

    #[cfg(unix)]
    #[test]
    fn a_given_link_to_a_file_and_the_file_are_one_entry_spelled_as_given_first() {
        use std::os::unix::fs::symlink;
        let root = folder();
        let film = touch(root.path(), "film.mp4");
        let link = root.path().join("link.mp4");
        symlink(&film, &link).unwrap();

        let result = expanded(&[link.clone(), film]);

        assert_eq!(result.files, texts(&[link]));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_holding_a_file_and_a_link_to_it_lists_the_spelling_that_sorts_first() {
        use std::os::unix::fs::symlink;
        let root = folder();
        let film = touch(root.path(), "film.mp4");
        let alias = root.path().join("alias.mp4");
        symlink(&film, &alias).unwrap();

        let result = expanded(&[root.path().to_owned()]);

        assert_eq!(result.files, texts(&[alias]));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_given_again_through_a_link_to_it_lists_its_files_once() {
        use std::os::unix::fs::symlink;
        let root = folder();
        let a = touch(root.path(), "a.mp4");
        let b = touch(root.path(), "season/b.mkv");
        let elsewhere = folder();
        let link = elsewhere.path().join("films");
        symlink(root.path(), &link).unwrap();

        let result = expanded(&[root.path().to_owned(), link]);

        assert_eq!(result, complete(texts(&[a, b])));
    }

    #[test]
    fn names_that_differ_only_in_case_are_one_entry_where_the_file_system_ignores_case() {
        let root = folder();
        let lower = touch(root.path(), "film.mp4");
        let upper = root.path().join("FILM.MP4");
        if !upper.exists() {
            // The file system tells case apart: these are two different names, nothing to test.
            return;
        }

        let result = expanded(&[lower.clone(), upper]);

        assert_eq!(result.files, texts(&[lower]));
    }

    #[test]
    fn missing_files_are_compared_by_their_text() {
        let root = folder();
        let gone = root.path().join("gone.mp4");
        let other = root.path().join("other.mp4");

        let result = expanded(&[gone.clone(), other.clone(), gone.clone()]);

        assert_eq!(result.files, texts(&[gone, other]));
    }

    #[test]
    fn a_file_given_in_another_spelling_before_its_folder_counts_once_against_max_files() {
        let root = folder();
        touch(root.path(), "a.mp4");
        let b = touch(root.path(), "b.mp4");
        let dotted_a = root.path().join(".").join("a.mp4");

        // Two distinct files and room for two.
        let room = limits(16, 2, 1000);

        let result = expand_with(
            &[dotted_a.clone(), root.path().to_owned()],
            &room,
            &Stop::default(),
        )
        .unwrap();

        assert_eq!(result, outcome(&room, texts(&[dotted_a, b]), None, false));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_that_the_user_names_is_searched() {
        use std::os::unix::fs::symlink;
        let root = folder();
        touch(root.path(), "film.mp4");
        touch(root.path(), "season/clip.mkv");
        let elsewhere = folder();
        let link = elsewhere.path().join("films");
        symlink(root.path(), &link).unwrap();

        let result = expanded(std::slice::from_ref(&link));

        assert_eq!(
            result.files,
            texts(&[link.join("film.mp4"), link.join("season").join("clip.mkv")])
        );
    }

    // ----- what was left out (issue #81) -----

    #[test]
    fn a_folder_with_more_videos_than_fit_keeps_the_first_in_sorted_order() {
        let root = folder();
        // Created out of order and in mixed case, so that neither the order of creation nor the
        // order the system lists them in can pass for the sorted one.
        for name in [
            "z.mp4", "M.mp4", "y.mkv", "k.mov", "b.mp4", "Q.mp4", "x.mp4", "a.mp4", "e.mp4",
            "C.mp4", "w.mp4", "f.mp4",
        ] {
            touch(root.path(), name);
        }
        let three = limits(16, 3, 1000);

        let result = expand_with(&[root.path().to_owned()], &three, &Stop::default()).unwrap();

        let first = ["a.mp4", "b.mp4", "C.mp4"].map(|name| root.path().join(name));
        assert_eq!(
            result,
            outcome(&three, texts(&first), Some(LeftOut::Files), false)
        );
    }

    #[test]
    fn a_second_folder_fills_the_room_left_with_its_first_files_in_sorted_order() {
        let first = folder();
        let only = touch(first.path(), "only.mp4");
        let second = folder();
        for name in ["z.mp4", "m.mp4", "a.mp4", "b.mp4", "y.mp4"] {
            touch(second.path(), name);
        }
        let three = limits(16, 3, 1000);

        let result = expand_with(
            &[first.path().to_owned(), second.path().to_owned()],
            &three,
            &Stop::default(),
        )
        .unwrap();

        let kept = [
            only,
            second.path().join("a.mp4"),
            second.path().join("b.mp4"),
        ];
        assert_eq!(
            result,
            outcome(&three, texts(&kept), Some(LeftOut::Files), false)
        );
    }

    #[test]
    fn exactly_max_entries_leaves_nothing_out_and_one_more_stops_the_search() {
        let root = folder();
        let videos: Vec<String> = ["a.mp4", "b.mp4", "c.mp4"]
            .iter()
            .map(|name| text(&touch(root.path(), name)))
            .collect();
        let three_entries = limits(16, 100, 3);

        let exactly =
            expand_with(&[root.path().to_owned()], &three_entries, &Stop::default()).unwrap();
        touch(root.path(), "notes.txt");
        let one_more =
            expand_with(&[root.path().to_owned()], &three_entries, &Stop::default()).unwrap();

        assert_eq!(
            exactly,
            outcome(&three_entries, videos.clone(), None, false)
        );
        assert_eq!(one_more.left_out, Some(LeftOut::Entries), "{one_more:?}");
        assert!(!one_more.skipped_deep, "{one_more:?}");
        for file in &one_more.files {
            assert!(
                videos.contains(file),
                "{file:?} is not a video of the folder"
            );
        }
    }

    #[test]
    fn where_both_limits_are_hit_entries_wins_because_the_search_was_incomplete() {
        let root = folder();
        let videos: Vec<String> = (1..=10)
            .map(|n| text(&touch(root.path(), &format!("{n:02}.mp4"))))
            .collect();

        // Five entries looked at, all of them videos: more than the two that fit.
        let result = expand_with(
            &[root.path().to_owned()],
            &limits(16, 2, 5),
            &Stop::default(),
        )
        .unwrap();

        assert_eq!(result.left_out, Some(LeftOut::Entries), "{result:?}");
        assert_eq!(result.files.len(), 2, "{:?}", result.files);
        for file in &result.files {
            assert!(
                videos.contains(file),
                "{file:?} is not a video of the folder"
            );
        }
    }

    #[test]
    fn a_tree_exactly_max_depth_deep_skips_nothing() {
        let root = folder();
        let r = root.path();
        let level0 = touch(r, "0.mp4");
        let level1 = touch(r, "d1/1.mp4");
        let level2 = touch(r, "d1/d2/2.mp4");
        let two_levels = limits(2, 100, 1000);

        let result = expand_with(&[r.to_owned()], &two_levels, &Stop::default()).unwrap();

        assert_eq!(
            result,
            outcome(&two_levels, texts(&[level0, level1, level2]), None, false)
        );
    }

    #[test]
    fn an_empty_folder_below_max_depth_is_also_a_folder_not_entered() {
        let root = folder();
        let r = root.path();
        let level2 = touch(r, "d1/d2/2.mp4");
        fs::create_dir_all(r.join("d1").join("d2").join("d3")).unwrap();

        let result = expand_with(&[r.to_owned()], &limits(2, 100, 1000), &Stop::default()).unwrap();

        assert_eq!(result.files, texts(&[level2]));
        assert!(result.skipped_deep, "{result:?}");
        assert_eq!(result.left_out, None);
    }

    #[test]
    fn expand_with_reports_the_limits_it_was_given() {
        let root = folder();
        let film = touch(root.path(), "film.mp4");
        let given = limits(5, 7, 100);

        let result = expand_with(&[root.path().to_owned()], &given, &Stop::default()).unwrap();

        assert_eq!(result.max_files, 7);
        assert_eq!(result.max_depth, 5);
        assert_eq!(result, outcome(&given, texts(&[film]), None, false));
    }

    #[test]
    fn expand_paths_reports_10_000_files_and_16_levels() {
        let root = folder();
        touch(root.path(), "film.mp4");

        let result = expanded(&[root.path().to_owned()]);

        assert_eq!(result.max_files, 10_000);
        assert_eq!(result.max_depth, 16);
    }

    #[test]
    fn in_json_left_out_is_null_files_entries_stopped_or_timed_out_and_there_are_only_six_keys() {
        for (label, left_out, json) in [
            ("None", None, serde_json::Value::Null),
            ("Files", Some(LeftOut::Files), serde_json::json!("files")),
            (
                "Entries",
                Some(LeftOut::Entries),
                serde_json::json!("entries"),
            ),
            (
                "Stopped",
                Some(LeftOut::Stopped),
                serde_json::json!("stopped"),
            ),
            (
                "TimedOut",
                Some(LeftOut::TimedOut),
                serde_json::json!("timed_out"),
            ),
        ] {
            let value = Expanded {
                files: Vec::new(),
                left_out,
                skipped_deep: false,
                max_files: 2_500,
                max_depth: 5,
                unreadable: 0,
            };

            assert_eq!(
                serde_json::to_value(&value).unwrap(),
                serde_json::json!({
                    "files": [],
                    "leftOut": json,
                    "skippedDeep": false,
                    "maxFiles": 2_500,
                    "maxDepth": 5,
                    "unreadable": 0,
                }),
                "{label}"
            );
        }
    }

    /// A folder with four entries, none of them a video: one more than a limit of three.
    fn folder_of_four_notes() -> TempDir {
        let root = folder();
        for n in 1..=4 {
            touch(root.path(), &format!("note {n}.txt"));
        }
        root
    }

    #[test]
    fn after_the_entry_limit_a_named_file_is_still_kept_and_another_folder_adds_nothing() {
        let first = folder_of_four_notes();
        let second = folder();
        touch(second.path(), "in second folder.mp4");
        let elsewhere = folder();
        let named = touch(elsewhere.path(), "named.mp4");
        let three_entries = limits(16, 100, 3);
        let (first, second) = (first.path().to_owned(), second.path().to_owned());

        let file_then_folder = expand_with(
            &[first.clone(), named.clone(), second.clone()],
            &three_entries,
            &Stop::default(),
        )
        .unwrap();
        let folder_then_file = expand_with(
            &[first, second, named.clone()],
            &three_entries,
            &Stop::default(),
        )
        .unwrap();

        let only_named = outcome(
            &three_entries,
            texts(&[named]),
            Some(LeftOut::Entries),
            false,
        );
        assert_eq!(file_then_folder, only_named);
        assert_eq!(folder_then_file, only_named);
    }

    #[test]
    fn after_the_entry_limit_a_named_file_that_finds_the_list_full_does_not_change_the_reason() {
        let notes = folder_of_four_notes();
        let elsewhere = folder();
        let kept = touch(elsewhere.path(), "a.mp4");
        let too_many = touch(elsewhere.path(), "b.mp4");
        let one_file = limits(16, 1, 3);

        let result = expand_with(
            &[notes.path().to_owned(), kept.clone(), too_many],
            &one_file,
            &Stop::default(),
        )
        .unwrap();

        assert_eq!(
            result,
            outcome(&one_file, texts(&[kept]), Some(LeftOut::Entries), false)
        );
    }

    // ----- one file met by name and by folder -----

    #[cfg(unix)]
    #[test]
    fn a_named_file_and_a_link_to_its_folder_list_the_file_once_at_its_first_place() {
        use std::os::unix::fs::symlink;
        let root = folder();
        let film = touch(root.path(), "film.mp4");
        let episode = touch(root.path(), "season/episode.mkv");
        let elsewhere = folder();
        let link = elsewhere.path().join("films");
        symlink(root.path(), &link).unwrap();

        let files_first = expanded(&[episode.clone(), film.clone(), link.clone()]);
        let link_first = expanded(&[link.clone(), episode.clone(), film.clone()]);

        assert_eq!(files_first, complete(texts(&[episode, film])));
        assert_eq!(
            link_first,
            complete(texts(&[
                link.join("film.mp4"),
                link.join("season").join("episode.mkv")
            ]))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_file_in_another_folder_searched_too_lists_the_file_once() {
        use std::os::unix::fs::symlink;
        let root = folder();
        let film = touch(root.path(), "b/film.mp4");
        let own = touch(root.path(), "a/own.mp4");
        let alias = root.path().join("a").join("alias.mp4");
        symlink(&film, &alias).unwrap();
        let a = root.path().join("a");
        let b = root.path().join("b");

        let link_first = expanded(&[a.clone(), b.clone()]);
        let file_first = expanded(&[b, a]);
        let one_tree = expanded(&[root.path().to_owned()]);

        assert_eq!(
            link_first,
            complete(texts(&[alias.clone(), own.clone()])),
            "the folder with the link given first"
        );
        assert_eq!(
            file_first,
            complete(texts(&[film, own.clone()])),
            "the folder with the file given first"
        );
        assert_eq!(one_tree, complete(texts(&[alias, own])), "one given folder");
    }

    #[test]
    fn a_file_given_in_another_case_before_its_folder_is_listed_once() {
        let root = folder();
        touch(root.path(), "film.mp4");
        let upper = root.path().join("FILM.MP4");
        if !upper.exists() {
            // The file system tells case apart: these are two different names, nothing to test.
            return;
        }

        let result = expanded(&[upper.clone(), root.path().to_owned()]);

        assert_eq!(result, complete(texts(&[upper])));
    }

    #[cfg(unix)]
    #[test]
    fn links_that_lead_to_no_file_or_are_not_named_like_a_video_are_not_listed() {
        use std::os::unix::fs::symlink;
        let elsewhere = folder();
        let outside_video = touch(elsewhere.path(), "outside.mp4");
        let root = folder();
        let own = touch(root.path(), "own.mp4");
        symlink(elsewhere.path(), root.path().join("folder.mp4")).unwrap();
        symlink(
            elsewhere.path().join("gone.mp4"),
            root.path().join("broken.mp4"),
        )
        .unwrap();
        symlink(outside_video, root.path().join("video.txt")).unwrap();

        let result = expanded(&[root.path().to_owned()]);

        assert_eq!(result, complete(texts(&[own])));
    }

    // ----- stopping a search (issue #115) -----

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    #[test]
    fn a_default_stop_is_not_cancelled_and_has_no_deadline() {
        let stop = Stop::default();

        assert!(!stop.cancel.is_cancelled());
        assert_eq!(stop.deadline, None);
    }

    #[test]
    fn a_token_cancelled_before_the_call_finds_nothing_in_a_folder_and_says_stopped() {
        let root = folder();
        touch(root.path(), "a.mp4");
        touch(root.path(), "season/b.mkv");
        let room = limits(16, 100, 1000);

        let result = expand_with(&[root.path().to_owned()], &room, &cancelled()).unwrap();

        assert_eq!(
            result,
            outcome(&room, Vec::new(), Some(LeftOut::Stopped), false)
        );
    }

    #[test]
    fn a_cancelled_search_of_two_folders_finds_a_subset_of_an_unstopped_one() {
        let first = folder();
        touch(first.path(), "a.mp4");
        touch(first.path(), "b.mp4");
        let second = folder();
        touch(second.path(), "c.mp4");
        let given = [first.path().to_owned(), second.path().to_owned()];
        let all = expanded(&given).files;

        let stopped = expand_with(&given, &limits(16, 100, 1000), &cancelled()).unwrap();

        assert_eq!(stopped.left_out, Some(LeftOut::Stopped), "{stopped:?}");
        for file in &stopped.files {
            assert!(all.contains(file), "{file:?} is not found unstopped");
        }
    }

    #[test]
    fn a_deadline_already_past_says_the_search_timed_out() {
        let root = folder();
        let video = text(&touch(root.path(), "a.mp4"));

        let result = expand_with(
            &[root.path().to_owned()],
            &limits(16, 100, 1000),
            &past_deadline(),
        )
        .unwrap();

        assert_eq!(result.left_out, Some(LeftOut::TimedOut), "{result:?}");
        for file in &result.files {
            assert_eq!(file, &video);
        }
    }

    #[test]
    fn stopped_and_timed_out_outrank_files() {
        let root = folder();
        let a = touch(root.path(), "a.mp4");
        let b = touch(root.path(), "b.mp4");
        // Room for one file, two named and the folder that holds them.
        let given = [a, b, root.path().to_owned()];
        let one_file = limits(16, 1, 1000);

        let stopped = expand_with(&given, &one_file, &cancelled()).unwrap();
        let timed_out = expand_with(&given, &one_file, &past_deadline()).unwrap();

        assert_eq!(stopped.left_out, Some(LeftOut::Stopped), "{stopped:?}");
        assert_eq!(timed_out.left_out, Some(LeftOut::TimedOut), "{timed_out:?}");
    }

    // ----- wait_for -----

    /// A walk that hangs, as one in a system call on a share that went away.
    fn never() -> Expanded {
        loop {
            std::thread::park();
        }
    }

    #[test]
    fn wait_for_returns_a_walk_that_returns_at_once_unchanged() {
        let room = limits(5, 7, 100);
        let walked = Expanded {
            files: vec!["/videos/a.mp4".to_owned()],
            left_out: Some(LeftOut::Files),
            skipped_deep: true,
            max_files: 7,
            max_depth: 5,
            unreadable: 3,
        };
        let returned = walked.clone();

        let result = wait_for(
            move || returned,
            &CancelToken::default(),
            Duration::from_secs(60),
            Duration::from_secs(5),
            &room,
        );

        assert_eq!(result, walked);
    }

    #[test]
    fn wait_for_a_walk_that_never_returns_times_out_and_cancels_the_token() {
        let room = limits(5, 7, 100);
        let cancel = CancelToken::default();
        let started = Instant::now();

        let result = wait_for(never, &cancel, ms(50), ms(50), &room);

        let took = started.elapsed();
        assert_eq!(
            result,
            outcome(&room, Vec::new(), Some(LeftOut::TimedOut), false)
        );
        assert!(took >= ms(100), "returned after {took:?}");
        assert!(took < Duration::from_secs(1), "returned after {took:?}");
        assert!(cancel.is_cancelled());
    }

    #[test]
    fn wait_for_a_walk_that_never_returns_ends_stopped_when_its_token_is_cancelled() {
        let room = limits(5, 7, 100);
        let cancel = CancelToken::default();
        let canceller = cancel.clone();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(ms(50));
            canceller.cancel();
        });
        let started = Instant::now();

        let result = wait_for(never, &cancel, Duration::from_secs(60), ms(50), &room);

        let took = started.elapsed();
        stopper.join().unwrap();
        assert_eq!(
            result,
            outcome(&room, Vec::new(), Some(LeftOut::Stopped), false)
        );
        assert!(took < Duration::from_secs(1), "returned after {took:?}");
    }

    #[test]
    fn wait_for_returns_what_a_walk_found_when_it_sees_the_cancel_in_time() {
        let room = limits(5, 7, 100);
        let partial = Expanded {
            files: vec!["/videos/a.mp4".to_owned()],
            left_out: Some(LeftOut::Stopped),
            skipped_deep: false,
            max_files: 7,
            max_depth: 5,
            unreadable: 1,
        };
        let returned = partial.clone();
        let cancel = CancelToken::default();
        let seen = cancel.clone();
        let walk = move || {
            while !seen.is_cancelled() {
                std::thread::sleep(ms(5));
            }
            returned
        };
        let canceller = cancel.clone();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(ms(20));
            canceller.cancel();
        });

        let result = wait_for(
            walk,
            &cancel,
            Duration::from_secs(60),
            Duration::from_secs(5),
            &room,
        );

        stopper.join().unwrap();
        assert_eq!(result, partial);
    }

    // ----- Searches -----

    #[test]
    fn no_more_than_max_walks_get_a_slot_and_a_dropped_one_frees_its_place() {
        let searches = Searches::default();
        let mut slots: Vec<WalkSlot> = (0..MAX_WALKS)
            .map(|_| searches.walk_slot().expect("a free place"))
            .collect();

        assert!(searches.walk_slot().is_none());
        slots.pop();
        assert!(searches.walk_slot().is_some());
    }

    #[test]
    fn stop_cancels_the_token_start_gave_and_no_other() {
        let searches = Searches::default();
        let (one, _one) = searches.start(1);
        let (two, _two) = searches.start(2);

        searches.stop(1);

        assert!(one.is_cancelled());
        assert!(!two.is_cancelled());
    }

    #[test]
    fn stop_after_the_guard_is_dropped_does_not_panic() {
        let searches = Searches::default();
        let (_token, guard) = searches.start(1);
        drop(guard);

        searches.stop(1);
    }

    #[test]
    fn a_stop_before_its_start_makes_the_token_cancelled_already() {
        let searches = Searches::default();

        searches.stop(3);
        let (early, _early) = searches.start(3);
        let (other, _other) = searches.start(4);

        assert!(early.is_cancelled());
        assert!(!other.is_cancelled());
    }
}
