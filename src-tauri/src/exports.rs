//! The export jobs: [`vc_core::queue::Queue`] run on threads of their own, with progress for the
//! UI.
//!
//! A job runs on a thread of its own as soon as its lane has room. Every change of the list is
//! told as a whole, and the progress of every running job at least once a second, also while
//! FFmpeg says nothing because it moves the index to the front.
//!
//! The queue also runs the background work, thumbnails and proxies, in lanes of its own
//! ([`Background`]): one piece at a time in each, each piece on a thread of its own, keyed so
//! that it can be cancelled. They are no jobs: the list and its events do not show them. A
//! shutdown stops them with the jobs, so that no FFmpeg outlives the app.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use serde::Serialize;
use vc_core::error::ErrorKind;
use vc_core::export::ExportPlan;
use vc_core::media::MediaInfo;
use vc_core::project::Project;
use vc_core::queue::{free_name, Cancelled, Job, JobId, JobState, Queue};
use vc_ffmpeg::job::CancelToken;
use vc_ffmpeg::progress;

use crate::error::CommandError;

/// The whole list, after every change.
pub const CHANGED_EVENT: &str = "export://changed";
/// How far a running job is.
pub const PROGRESS_EVENT: &str = "export://progress";

/// How often the progress of a running job is told when nothing else tells it.
const HEARTBEAT: Duration = Duration::from_secs(1);

/// How far a running job is. Mirrored in `ui/src/backend.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProgress {
    pub id: JobId,
    /// From 0 to 1; `None` while it is not known.
    pub fraction: Option<f64>,
    /// How many times as fast as the film plays.
    pub speed: Option<f64>,
    pub seconds_left: Option<f64>,
}

/// What the UI is told.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Changed(Vec<Job>),
    Progress(ExportProgress),
}

/// What a job needs to run: what the file holds and what to do with it.
#[derive(Debug, Clone)]
pub struct Work {
    pub media: MediaInfo,
    pub plan: ExportPlan,
    /// The project whose kept parts are exported; `None` for the whole file. Where the cuts
    /// land is worked out when the job runs, once the keyframes are known.
    pub project: Option<Project>,
}

impl Work {
    /// How long the export is meant to be, in seconds, if known.
    pub fn duration(&self) -> Option<f64> {
        match &self.project {
            Some(project) => Some(project.edits.output_duration()),
            None => self.media.duration,
        }
    }
}

/// A job that has done its work.
pub struct Finished {
    pub path: PathBuf,
    /// See [`JobState::Done`].
    pub note: Option<String>,
    /// What the check of the file still warns about. See [`JobState::Done`].
    pub warnings: Vec<String>,
}

/// Runs one job: `on_line` hears what FFmpeg prints with `-progress`. Gives what it made, or
/// `None` when `cancel` was set.
pub type Run = dyn Fn(&Job, &Work, &CancelToken, &mut dyn FnMut(&str)) -> Result<Option<Finished>, CommandError>
    + Send
    + Sync;

/// Tells the UI.
// INVARIANT: called with the queue's lock held, so that the events keep the order of the changes.
// It must not call back into `Exports`. Tauri's `emit` only queues the event, so it does not wait.
pub type Notify = dyn Fn(Event) + Send + Sync;

/// The most exports that may wait or run at once. More are refused: a taken-over page could
/// otherwise fill the disk with copies.
pub const MAX_UNFINISHED: usize = 100;

/// A lane of background work. Each runs one piece at a time, apart from the other and from the
/// exports: a proxy that takes minutes must not keep the Library's pictures waiting. The work
/// runs FFmpeg at low priority, so it does not slow the exports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Background {
    Thumbnails,
    Proxies,
    /// Lists of keyframes for the editor: short, but they must not wait behind a Library's
    /// thumbnails.
    Keyframes,
}

impl Background {
    /// The name of the threads its pieces run on, for debuggers and crash reports.
    fn thread_name(self) -> &'static str {
        match self {
            Self::Thumbnails => "thumbnails",
            Self::Proxies => "proxies",
            Self::Keyframes => "keyframes",
        }
    }
}

/// A piece of background work. It stops early when its token is cancelled.
pub type Piece = Box<dyn FnOnce(&CancelToken) + Send>;

/// How many pieces may wait in one lane. An import of as many files as one may hold
/// ([`crate::import::MAX_FILES`]) fits, and it keeps the memory in bounds.
pub const MAX_WAITING: usize = crate::import::MAX_FILES;

/// The export queue of the app, with its lanes of background work. A handle: its clones are
/// the one queue.
#[derive(Clone)]
pub struct Exports {
    shared: Arc<Shared>,
}

struct Shared {
    state: Mutex<State>,
    /// Told when a job ends, when the queue closes, and when a piece of background work ends
    /// after that. The heartbeat waits on it too, so the end of a job also tells the progress of
    /// the others early.
    changed: Condvar,
    run: Box<Run>,
    notify: Box<Notify>,
}

#[derive(Default)]
struct State {
    queue: Queue,
    /// Of every job that may still run: waiting, running, or to be tried again.
    work: HashMap<JobId, Arc<Work>>,
    running: HashMap<JobId, Running>,
    /// The background work, apart from the jobs: it is not in the list and not in its events.
    lanes: HashMap<Background, Lane>,
    closed: bool,
}

impl State {
    /// Whether a job or a piece of background work runs.
    fn is_running(&self) -> bool {
        !self.running.is_empty() || self.lanes.values().any(|lane| lane.running.is_some())
    }
}

/// One lane of background work: the pieces that wait, first in first out, and the one that runs.
#[derive(Default)]
struct Lane {
    /// The pieces that wait, by when they came: the first is the next.
    waiting: BTreeMap<u64, (String, Piece)>,
    /// Where in `waiting` each key is, so that nothing has to search through it.
    places: HashMap<String, u64>,
    /// The place of the next piece that comes.
    next_place: u64,
    /// The key of the piece that runs, with the token that stops it.
    running: Option<(String, CancelToken)>,
}

struct Running {
    cancel: CancelToken,
    progress: ExportProgress,
    /// The time of the output of the block that FFmpeg prints now.
    out_time: Option<f64>,
}

impl Exports {
    /// Starts the queue, which is empty, and the heartbeat of its progress.
    pub fn new(run: Box<Run>, notify: Box<Notify>) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            changed: Condvar::new(),
            run,
            notify,
        });
        let heartbeat = Arc::clone(&shared);
        let started = thread::Builder::new()
            .name("export heartbeat".to_owned())
            .spawn(move || heartbeat.beat());
        if started.is_err() {
            // Progress then comes as FFmpeg prints it, which is twice a second while it works.
            tracing::warn!("The heartbeat of the exports could not be started");
        }
        Self { shared }
    }

    /// Adds the export of `source` to `target` and returns the job.
    ///
    /// Unless `replace` is set, a target that is taken, by a file or by a job that has not ended,
    /// gets a number behind its name.
    pub fn enqueue(
        &self,
        source: &Path,
        target: &Path,
        replace: bool,
        work: Work,
    ) -> Result<Job, CommandError> {
        let mut state = self.shared.lock();
        if state.closed {
            return Err(CommandError::internal("The app is closing."));
        }
        if state.queue.unfinished() >= MAX_UNFINISHED {
            return Err(CommandError::new(
                ErrorKind::InvalidArgument,
                format!("{MAX_UNFINISHED} exports wait already. Add more when some are done."),
            ));
        }
        if is_unfinished_source(&state.queue, source) {
            return Err(CommandError::new(
                ErrorKind::InvalidArgument,
                "This file is being exported already.",
            ));
        }
        // A replacing job renames over its target: never over a file another job reads (ADR 0006).
        if is_replaced(&state.queue, source) {
            return Err(CommandError::new(
                ErrorKind::InvalidArgument,
                "Another export replaces this file now.",
            ));
        }
        let target = if replace {
            if is_target(&state.queue, target) {
                return Err(CommandError::new(
                    ErrorKind::InvalidArgument,
                    "Another export goes to that file already.",
                ));
            }
            if is_unfinished_source(&state.queue, target) {
                return Err(CommandError::new(
                    ErrorKind::InvalidArgument,
                    "Another export reads that file now.",
                ));
            }
            target.to_owned()
        } else {
            free_target(&state.queue, target)?
        };
        let id = state.queue.add(source, &target, replace, work.plan.class);
        state.work.insert(id, Arc::new(work));
        let job = state.queue.job(id).cloned();
        self.shared.start_ready(&mut state);
        job.ok_or_else(|| CommandError::internal("The export was lost."))
    }

    pub fn list(&self) -> Vec<Job> {
        self.shared.lock().queue.jobs().to_vec()
    }

    pub fn is_busy(&self) -> bool {
        self.shared.lock().queue.is_busy()
    }

    /// Stops job `id`. A running one ends as cancelled when FFmpeg has stopped.
    pub fn cancel(&self, id: JobId) {
        let mut state = self.shared.lock();
        match state.queue.cancel(id) {
            Cancelled::Waiting => self.shared.tell_changed(&state),
            Cancelled::Running => {
                if let Some(running) = state.running.get(&id) {
                    running.cancel.cancel();
                }
            }
            Cancelled::Nothing => {}
        }
    }

    /// Lets a job that failed or was cancelled wait again, at the end. Its name is chosen again,
    /// since another job may have taken it since.
    pub fn retry(&self, id: JobId) {
        let mut state = self.shared.lock();
        let Some(job) = state.queue.job(id) else {
            return;
        };
        let wanted = PathBuf::from(&job.target);
        // As in `enqueue`: no job replaces a file that another reads.
        if is_replaced(&state.queue, Path::new(&job.source)) {
            return;
        }
        if job.replace {
            if is_target(&state.queue, &wanted) || is_unfinished_source(&state.queue, &wanted) {
                return;
            }
        } else {
            let Ok(target) = free_target(&state.queue, &wanted) else {
                return;
            };
            state.queue.retarget(id, &target);
        }
        if state.queue.retry(id) {
            self.shared.start_ready(&mut state);
        }
    }

    /// Moves job `id` to place `to`.
    pub fn move_to(&self, id: JobId, to: usize) {
        let mut state = self.shared.lock();
        // Every lane with room is in use already, so no job can start because of the move.
        if state.queue.move_to(id, to) {
            self.shared.tell_changed(&state);
        }
    }

    /// Takes job `id` off the list, unless it runs.
    pub fn remove(&self, id: JobId) {
        let mut state = self.shared.lock();
        if state.queue.remove(id) {
            state.work.remove(&id);
            self.shared.tell_changed(&state);
        }
    }

    /// Queues `piece` in `lane`, under `key`. `false`, and nothing is queued (the piece is
    /// dropped), when `key` already waits or runs in that lane, when [`MAX_WAITING`] pieces wait
    /// there, or after a shutdown. A piece that was cancelled and has not stopped yet does not
    /// count: its key can be queued again, and runs after it.
    pub fn submit(&self, lane: Background, key: &str, piece: Piece) -> bool {
        let mut state = self.shared.lock();
        if state.closed {
            return false;
        }
        let queued = state.lanes.entry(lane).or_default();
        // Cancelled work gives no result and may take a moment to stop. Were its key still known,
        // a file removed from the Library and added again in that moment would get no previews.
        let known = queued
            .running
            .as_ref()
            .is_some_and(|(running, token)| running == key && !token.is_cancelled())
            || queued.places.contains_key(key);
        if known || queued.waiting.len() >= MAX_WAITING {
            return false;
        }
        let place = queued.next_place;
        queued.next_place += 1;
        queued.places.insert(key.to_owned(), place);
        queued.waiting.insert(place, (key.to_owned(), piece));
        self.shared.start_background(&mut state, lane);
        true
    }

    /// Drops the piece of `lane` with `key` if it still waits; tells it to stop if it runs. How
    /// fast it stops is up to the piece.
    pub fn cancel_key(&self, lane: Background, key: &str) {
        let mut state = self.shared.lock();
        let Some(queued) = state.lanes.get_mut(&lane) else {
            return;
        };
        let dropped = queued
            .places
            .remove(key)
            .and_then(|place| queued.waiting.remove(&place));
        if let Some((running, token)) = &queued.running {
            if running == key {
                token.cancel();
            }
        }
        // Dropped once the lock is free: what a piece holds is not ours to know.
        drop(state);
        drop(dropped);
    }

    /// Stops every job and every piece of background work, starts none, drops the pieces that
    /// wait, and waits up to `limit` for what runs to end. Says whether it did.
    pub fn shutdown(&self, limit: Duration) -> bool {
        let mut state = self.shared.lock();
        state.closed = true;
        for running in state.running.values() {
            running.cancel.cancel();
        }
        let mut dropped = Vec::new();
        for queued in state.lanes.values_mut() {
            queued.places.clear();
            dropped.push(std::mem::take(&mut queued.waiting));
            if let Some((_, token)) = &queued.running {
                token.cancel();
            }
        }
        self.shared.changed.notify_all();
        drop(state);
        drop(dropped);
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(self.shared.lock(), limit, |state| state.is_running())
            .unwrap_or_else(|error| error.into_inner());
        !state.is_running()
    }
}

/// The first of `target`, `target (2)` and so on that neither a file nor a job that has not
/// ended takes.
// INVARIANT: called under the queue's lock, so that two jobs added at once get two names.
fn free_target(queue: &Queue, target: &Path) -> Result<PathBuf, CommandError> {
    let taken: HashSet<PathBuf> = queue
        .unfinished_jobs()
        .map(|job| place(Path::new(&job.target)))
        .collect();
    // Every numbered name lies in the folder of `target` (`numbered_name` in vc-core changes
    // only the file name), so that folder is resolved once, not for each.
    let folder = target.parent().map(resolved);
    free_name(target, |path| {
        // INVARIANT: built as `place` builds it, or `taken` misses the jobs that go here.
        let wanted = match (&folder, path.file_name()) {
            (Some(folder), Some(name)) => fold_case(folder.join(name)),
            _ => place(path),
        };
        taken.contains(&wanted) || path.symlink_metadata().is_ok()
    })
    .ok_or_else(|| CommandError::new(ErrorKind::Io, "Every name for the file is taken."))
}

/// Whether a job that has not ended goes to the file `path` names.
fn is_target(queue: &Queue, path: &Path) -> bool {
    let wanted = place(path);
    queue
        .unfinished_jobs()
        .any(|job| place(Path::new(&job.target)) == wanted)
}

/// Whether a job that has not ended exports the file `path` names.
fn is_unfinished_source(queue: &Queue, path: &Path) -> bool {
    let wanted = place(path);
    queue
        .unfinished_jobs()
        .any(|job| place(Path::new(&job.source)) == wanted)
}

/// Whether a replacing job that has not ended goes to the file `path` names.
fn is_replaced(queue: &Queue, path: &Path) -> bool {
    let wanted = place(path);
    queue
        .unfinished_jobs()
        .any(|job| job.replace && place(Path::new(&job.target)) == wanted)
}

/// What two paths of the same file have in common, whether the file exists yet or not: its
/// folder as the file system resolves it, with links and `..` gone, and its name.
///
/// On macOS and Windows letter case is ignored, as their usual file systems do (#143), and on
/// macOS so is Unicode normalization (#146). On a volume there that tells case apart, two names
/// that differ only in case are then taken for one file: a job gets a number it did not need,
/// which is safe; two jobs writing one file is not.
fn place(path: &Path) -> PathBuf {
    fold_case(match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => resolved(folder).join(name),
        _ => path.to_owned(),
    })
}

/// `folder` as the file system resolves it, or as it is when it cannot (it does not exist yet).
fn resolved(folder: &Path) -> PathBuf {
    fs::canonicalize(folder).unwrap_or_else(|_| folder.to_owned())
}

/// `place` in one letter case where the system's usual file systems ignore case, and on macOS in
/// one Unicode normalization too; see [`place`].
fn fold_case(path: PathBuf) -> PathBuf {
    if !cfg!(any(target_os = "macos", windows)) {
        return path;
    }
    // Unicode lower case only approximates how APFS and NTFS fold case.
    let folded = path.to_string_lossy().to_lowercase();
    // APFS also takes the NFC and NFD spellings of a name for one file (#146); NTFS does not.
    #[cfg(target_os = "macos")]
    let folded: String = {
        use unicode_normalization::UnicodeNormalization;
        folded.nfc().collect()
    };
    PathBuf::from(folded)
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic of a job is caught where it runs; a poisoned lock still holds a whole queue.
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn tell_changed(&self, state: &State) {
        (self.notify)(Event::Changed(state.queue.jobs().to_vec()));
    }

    /// Starts every job whose lane has room, and tells the UI of the list.
    fn start_ready(self: &Arc<Self>, state: &mut State) {
        while !state.closed {
            let Some(id) = state.queue.start_next() else {
                break;
            };
            let could_not_start = |detail: Option<String>| JobState::Failed {
                kind: ErrorKind::Internal,
                message: "The export could not be started.".to_owned(),
                detail,
            };
            // INVARIANT: every job that may run has its work; `remove` drops both together.
            let (Some(job), Some(work)) = (state.queue.job(id).cloned(), state.work.get(&id))
            else {
                state.queue.end(id, could_not_start(None));
                continue;
            };
            let work = Arc::clone(work);
            let cancel = CancelToken::default();
            state.running.insert(
                id,
                Running {
                    cancel: cancel.clone(),
                    progress: ExportProgress {
                        id,
                        fraction: None,
                        speed: None,
                        seconds_left: None,
                    },
                    out_time: None,
                },
            );
            let shared = Arc::clone(self);
            let started = thread::Builder::new()
                .name(format!("export {id}"))
                .spawn(move || shared.run_job(&job, &work, &cancel));
            if let Err(error) = started {
                state.running.remove(&id);
                state
                    .queue
                    .end(id, could_not_start(Some(error.to_string())));
            }
        }
        self.tell_changed(state);
    }

    fn run_job(self: &Arc<Self>, job: &Job, work: &Work, cancel: &CancelToken) {
        let mut on_line = |line: &str| self.heard(job.id, work, line);
        // A bug in one export must not leave its job running for ever.
        let ran = panic::catch_unwind(AssertUnwindSafe(|| {
            (self.run)(job, work, cancel, &mut on_line)
        }));
        let state = match ran {
            Ok(Ok(Some(finished))) => JobState::Done {
                path: finished.path.to_string_lossy().into_owned(),
                note: finished.note,
                warnings: finished.warnings,
            },
            Ok(Ok(None)) => JobState::Cancelled,
            Ok(Err(error)) => JobState::Failed {
                kind: error.kind,
                message: error.message,
                detail: error.detail,
            },
            Err(_) => JobState::Failed {
                kind: ErrorKind::Internal,
                message: "The export stopped unexpectedly.".to_owned(),
                detail: None,
            },
        };
        let mut locked = self.lock();
        locked.running.remove(&job.id);
        if matches!(state, JobState::Done { .. }) {
            locked.work.remove(&job.id);
        }
        locked.queue.end(job.id, state);
        self.start_ready(&mut locked);
        self.changed.notify_all();
    }

    /// Starts the next piece of `lane` on a thread of its own, unless one runs there already.
    fn start_background(self: &Arc<Self>, state: &mut State, lane: Background) {
        if state.closed {
            return;
        }
        let queued = state.lanes.entry(lane).or_default();
        while queued.running.is_none() {
            let Some((_, (key, piece))) = queued.waiting.pop_first() else {
                return;
            };
            queued.places.remove(&key);
            let cancel = CancelToken::default();
            queued.running = Some((key, cancel.clone()));
            let shared = Arc::clone(self);
            let started = thread::Builder::new()
                .name(lane.thread_name().to_owned())
                .spawn(move || shared.run_piece(lane, piece, &cancel));
            if let Err(error) = started {
                // The piece is dropped with the closure that did not start.
                tracing::error!("A piece of background work could not be started: {error}");
                queued.running = None;
            }
        }
    }

    fn run_piece(self: &Arc<Self>, lane: Background, piece: Piece, cancel: &CancelToken) {
        // A piece that panics must not take the lane down with it: the pieces behind it belong
        // to other files.
        if panic::catch_unwind(AssertUnwindSafe(|| piece(cancel))).is_err() {
            tracing::error!("A piece of background work stopped unexpectedly");
        }
        let mut state = self.lock();
        state.lanes.entry(lane).or_default().running = None;
        self.start_background(&mut state, lane);
        // Only a shutdown waits for background work. The heartbeat waits on `changed` too, and
        // must not tell the progress of the exports at the end of every thumbnail.
        // INVARIANT: checked under the lock that `shutdown` sets `closed` under, so its wait
        // cannot miss this.
        if state.closed {
            self.changed.notify_all();
        }
    }

    /// Takes in a line that FFmpeg printed about job `id`, and tells the UI at the end of each
    /// block.
    fn heard(&self, id: JobId, work: &Work, line: &str) {
        let mut state = self.lock();
        let Some(running) = state.running.get_mut(&id) else {
            return;
        };
        if let Some(time) = progress::out_time(line) {
            running.out_time = Some(time);
        } else if let Some(speed) = progress::speed(line) {
            running.progress.speed = Some(speed);
        } else if line.trim().starts_with("progress=") {
            // EXTERNAL: every block ends with `progress=continue` or `progress=end`, and the
            // speed comes after the time in it; so both are known only here.
            let duration = work.duration();
            if let Some(time) = running.out_time {
                running.progress.fraction = progress::fraction(time, duration);
                running.progress.seconds_left =
                    progress::seconds_left(time, duration, running.progress.speed);
            }
            (self.notify)(Event::Progress(running.progress.clone()));
        }
    }

    /// Tells the progress of every running job once a second, until the queue closes.
    fn beat(&self) {
        let mut state = self.lock();
        while !state.closed {
            state = self
                .changed
                .wait_timeout(state, HEARTBEAT)
                .unwrap_or_else(|error| error.into_inner())
                .0;
            for running in state.running.values() {
                (self.notify)(Event::Progress(running.progress.clone()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (no FFmpeg: the runs are closures that wait for
    //! the test, print lines or fail):
    //! 1. An added job runs, ends as done with its path, the note and the check's warnings of its
    //!    run, and the UI hears the list after each change: returned job, `Changed` events,
    //!    states.
    //! 2. A job that fails, and one that panics, end as failed with the kind and message: states.
    //! 3. Only one encode runs at a time, and the next starts when it ends: runs that started.
    //! 4. A cancelled running job is stopped through its token and ends as cancelled within a
    //!    second; a cancelled waiting job never runs: states, time, runs that started.
    //! 5. A taken target, by a file or by another job, gets a number; with `replace` it is kept,
    //!    but not when another job goes there: targets, error kind.
    //! 6. Progress is told at the end of each block with fraction, speed and time left (from
    //!    the speed of the same block), and once a second while nothing comes: `Progress` events.
    //! 7. A failed job is tried again, at the end; a removed one is gone: order, states, runs.
    //!    7a. A job tried again gets a new name when another job took its own: targets.
    //!    7b. Moving, removing and cancelling a waiting job each tell the list once: events.
    //! 8. Shutting down stops the running jobs, starts no others, waits for them, and refuses new
    //!    ones: return value, runs, error.
    //!    8a. It says so when a job did not stop in time: return value.
    //! 9. More than `MAX_UNFINISHED` exports, and a second export of a file that has one, are
    //!    refused: error kind and message.
    //! 10. Where the file system ignores case (skipped where it tells case apart, with a
    //!     `SKIPPED` note on stderr), names that differ only in case are one file (issue #143):
    //!     10a. A replacing export to such a target of an unfinished job is refused: error
    //!     kind and message.
    //!     10b. An export that does not replace gets a number instead: target.
    //!     10c. A second export of a source spelled in another case is refused: error message.
    //!     10d. A failed replacing job is not tried again while another goes to its file in
    //!     another case: runs that started, states.
    //! 11. A target reached through another spelling of its folder, with `..` or (Unix) through
    //!     a link to the folder, is the same target (issue #143): error kind and message.
    //!     11a. An export that does not replace gets a number instead: target file name.
    //! 12. Where the file system takes the NFC and NFD spellings of a name for one file (APFS;
    //!     skipped elsewhere, with a `SKIPPED` note), they are one target (issue #146):
    //!     12a. A replacing export to the other spelling of an unfinished job's target is
    //!     refused: error kind and message.
    //!     12b. An export that does not replace gets a number instead: target file name.
    //! 13. No job replaces a file that a job which has not ended reads (issue #147, ADR 0006):
    //!     13a. A replacing export to such a job's source is refused: error kind and message.
    //!     13b. An export of a file that such a job replaces is refused: error kind and message.
    //!     13c. A failed job is not tried again while it would replace another's source, or
    //!     while another replaces its own source: runs that started, states.
    //!     13d. A job that ended counts for neither: the exports are added.

    use super::*;
    use std::sync::mpsc;
    use std::time::Instant;
    use vc_core::export::{plan, Capabilities, Choices, Class};
    use vc_core::media::{AudioProps, Stream, StreamKind, VideoProps};

    /// How long a test waits for something that should come at once.
    const SOON: Duration = Duration::from_secs(5);

    fn stream(index: u32, kind: StreamKind, codec: &str) -> Stream {
        Stream {
            index,
            kind,
            codec: Some(codec.to_owned()),
            profile: None,
            codec_tag: None,
            language: None,
            title: None,
            start_time: None,
            duration: None,
            bit_rate: None,
            dispositions: Vec::new(),
            tags: Vec::new(),
            encrypted: false,
            video: (kind == StreamKind::Video).then(|| VideoProps {
                width: 640,
                height: 360,
                pixel_format: Some("yuv420p".to_owned()),
                frame_rate: None,
                bit_depth: Some(8),
                color_transfer: None,
                color_primaries: None,
                color_space: None,
                cover_art: false,
                level: None,
                field_order: None,
                variable_frame_rate: false,
            }),
            audio: (kind == StreamKind::Audio).then_some(AudioProps {
                channels: Some(2),
                channel_layout: None,
                sample_rate: None,
            }),
        }
    }

    #[test]
    fn work_lasts_as_long_as_the_film_or_the_kept_parts_of_its_project() {
        use vc_core::project::{Edit, SourceRef};

        let whole = work(Class::Remux);
        let source = SourceRef {
            path: PathBuf::from("/videos/film.mkv"),
            size: 1,
            modified_ms: 1,
        };
        let project = Project::new(source, 100.0, Vec::new())
            .and_then(|project| {
                project.apply(&Edit::Remove {
                    start: 10.0,
                    end: 40.0,
                })
            })
            .unwrap();
        let cut = Work {
            project: Some(project),
            ..work(Class::Remux)
        };

        assert_eq!(whole.duration(), whole.media.duration);
        assert_eq!(cut.duration(), Some(70.0));
    }

    /// Work of the class: an MPEG-4 film is encoded, an H.264 one in Matroska copied.
    fn work(class: Class) -> Work {
        let video = match class {
            Class::FullTranscode => "mpeg4",
            _ => "h264",
        };
        let media = MediaInfo {
            container: "matroska,webm".to_owned(),
            container_name: None,
            start_time: None,
            duration: Some(100.0),
            size: None,
            bit_rate: None,
            streams: vec![
                stream(0, StreamKind::Video, video),
                stream(1, StreamKind::Audio, "aac"),
            ],
            tags: Vec::new(),
            chapters: Vec::new(),
            mp4_layout: None,
            left_out: None,
        };
        let plan = plan(
            Path::new("/v/film.mkv"),
            &media,
            &Choices::default(),
            Capabilities::default(),
        )
        .unwrap();
        assert_eq!(plan.class, class);
        Work {
            media,
            plan,
            project: None,
        }
    }

    /// What a run of the test does.
    #[derive(Clone)]
    enum Act {
        /// Finishes when the test says so, through the channel of its job.
        Wait,
        /// Prints these lines, then finishes.
        Print(Vec<&'static str>),
        /// Like `Wait`, but does not hear the cancel.
        Stubborn,
        Fail,
        Panic,
    }

    struct Harness {
        exports: Exports,
        events: Arc<Mutex<Vec<Event>>>,
        /// The jobs that started, in order.
        started: mpsc::Receiver<JobId>,
        /// Ends a waiting run: `true` finishes it.
        go: Arc<Mutex<HashMap<JobId, mpsc::Sender<()>>>>,
    }

    fn harness(acts: HashMap<JobId, Act>) -> Harness {
        let events = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&events);
        let (started_tx, started) = mpsc::channel();
        let started_tx = Mutex::new(started_tx);
        let go: Arc<Mutex<HashMap<JobId, mpsc::Sender<()>>>> = Arc::default();
        let gates = Arc::clone(&go);
        let run: Box<Run> = Box::new(move |job, _work, cancel, on_line| {
            let act = acts.get(&job.id).cloned().unwrap_or(Act::Print(Vec::new()));
            let (tx, rx) = mpsc::channel();
            gates.lock().unwrap().insert(job.id, tx);
            started_tx.lock().unwrap().send(job.id).unwrap();
            match act {
                Act::Wait => loop {
                    if cancel.is_cancelled() {
                        return Ok(None);
                    }
                    if rx.recv_timeout(Duration::from_millis(10)).is_ok() {
                        break;
                    }
                },
                Act::Stubborn => rx.recv().unwrap(),
                Act::Print(lines) => lines.into_iter().for_each(on_line),
                Act::Fail => {
                    return Err(CommandError::new(ErrorKind::FfmpegFailed, "It failed.")
                        .with_detail("Conversion failed!"))
                }
                Act::Panic => panic!("a bug"),
            }
            Ok(Some(Finished {
                path: PathBuf::from(&job.target),
                note: Some("A note.".to_owned()),
                warnings: vec!["A warning.".to_owned()],
            }))
        });
        let notify: Box<Notify> = Box::new(move |event| heard.lock().unwrap().push(event));
        Harness {
            exports: Exports::new(run, notify),
            events,
            started,
            go,
        }
    }

    impl Harness {
        fn add(&self, name: &str, class: Class) -> Job {
            let source = PathBuf::from(format!("/nowhere/{name}.mkv"));
            let target = PathBuf::from(format!("/nowhere/{name}.mp4"));
            self.exports
                .enqueue(&source, &target, false, work(class))
                .unwrap()
        }

        fn next_start(&self) -> JobId {
            self.started.recv_timeout(SOON).expect("a job starts")
        }

        fn no_start(&self) {
            assert_eq!(
                self.started.recv_timeout(Duration::from_millis(200)).ok(),
                None
            );
        }

        fn finish(&self, id: JobId) {
            self.go.lock().unwrap()[&id].send(()).unwrap();
        }

        /// Waits until job `id` has ended, and gives its state.
        fn ended(&self, id: JobId) -> JobState {
            let until = Instant::now() + SOON;
            while Instant::now() < until {
                let job = self.exports.list().into_iter().find(|job| job.id == id);
                if let Some(job) =
                    job.filter(|job| !matches!(job.state, JobState::Waiting | JobState::Running))
                {
                    return job.state;
                }
                thread::sleep(Duration::from_millis(5));
            }
            panic!("job {id} did not end");
        }

        fn states(&self) -> Vec<String> {
            self.exports
                .list()
                .iter()
                .map(|job| format!("{}: {}", job.id, state_name(&job.state)))
                .collect()
        }

        fn progress(&self) -> Vec<ExportProgress> {
            self.events
                .lock()
                .unwrap()
                .iter()
                .filter_map(|event| match event {
                    Event::Progress(progress) => Some(progress.clone()),
                    Event::Changed(_) => None,
                })
                .collect()
        }

        fn changes(&self) -> Vec<Vec<String>> {
            self.events
                .lock()
                .unwrap()
                .iter()
                .filter_map(|event| match event {
                    Event::Changed(jobs) => Some(
                        jobs.iter()
                            .map(|job| format!("{}: {}", job.id, state_name(&job.state)))
                            .collect(),
                    ),
                    Event::Progress(_) => None,
                })
                .collect()
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            self.exports.shutdown(SOON);
        }
    }

    fn state_name(state: &JobState) -> &'static str {
        match state {
            JobState::Waiting => "waiting",
            JobState::Running => "running",
            JobState::Done { .. } => "done",
            JobState::Failed { .. } => "failed",
            JobState::Cancelled => "cancelled",
        }
    }

    fn acts(list: &[(JobId, Act)]) -> HashMap<JobId, Act> {
        list.iter().cloned().collect()
    }

    #[test]
    fn an_added_job_runs_and_ends_as_done() {
        let harness = harness(acts(&[(1, Act::Wait)]));

        let job = harness.add("film", Class::Remux);

        assert_eq!((job.id, job.target.as_str()), (1, "/nowhere/film.mp4"));
        assert_eq!(harness.next_start(), 1);
        harness.finish(1);
        assert_eq!(
            harness.ended(1),
            JobState::Done {
                path: "/nowhere/film.mp4".to_owned(),
                note: Some("A note.".to_owned()),
                warnings: vec!["A warning.".to_owned()],
            }
        );
        assert_eq!(harness.changes(), [vec!["1: running"], vec!["1: done"]]);
    }

    #[test]
    fn a_job_that_fails_or_panics_ends_as_failed() {
        let harness = harness(acts(&[(1, Act::Fail), (2, Act::Panic)]));

        harness.add("one", Class::Remux);
        harness.add("two", Class::Remux);

        assert_eq!(
            harness.ended(1),
            JobState::Failed {
                kind: ErrorKind::FfmpegFailed,
                message: "It failed.".to_owned(),
                detail: Some("Conversion failed!".to_owned()),
            }
        );
        match harness.ended(2) {
            JobState::Failed { kind, .. } => assert_eq!(kind, ErrorKind::Internal),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn one_encode_runs_at_a_time() {
        let harness = harness(acts(&[(1, Act::Wait), (2, Act::Wait), (3, Act::Wait)]));

        harness.add("one", Class::FullTranscode);
        harness.add("two", Class::FullTranscode);
        harness.add("three", Class::Remux);

        let mut first = [harness.next_start(), harness.next_start()];
        first.sort_unstable();
        assert_eq!(first, [1, 3]);
        harness.no_start();
        harness.finish(1);
        assert_eq!(harness.next_start(), 2);
    }

    #[test]
    fn a_cancel_stops_the_job() {
        let harness = harness(acts(&[(1, Act::Wait), (2, Act::Wait)]));
        harness.add("one", Class::FullTranscode);
        harness.add("two", Class::FullTranscode);
        assert_eq!(harness.next_start(), 1);

        harness.exports.cancel(2);
        let asked = Instant::now();
        harness.exports.cancel(1);

        assert_eq!(harness.ended(1), JobState::Cancelled);
        assert!(asked.elapsed() < Duration::from_secs(1));
        assert_eq!(harness.ended(2), JobState::Cancelled);
        harness.no_start();
        assert_eq!(harness.states(), ["1: cancelled", "2: cancelled"]);
    }

    #[test]
    fn a_taken_target_gets_a_number() {
        let harness = harness(acts(&[(1, Act::Wait)]));
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("film.mkv");
        let target = dir.path().join("film.mp4");
        std::fs::write(&target, "there").unwrap();

        let first = harness
            .exports
            .enqueue(&source, &target, false, work(Class::Remux))
            .unwrap();
        let second = harness
            .exports
            .enqueue(
                &source.with_extension("avi"),
                &target,
                false,
                work(Class::Remux),
            )
            .unwrap();
        let replacing = harness
            .exports
            .enqueue(
                &source.with_extension("mov"),
                &target,
                true,
                work(Class::Remux),
            )
            .unwrap();
        let error = harness
            .exports
            .enqueue(
                &source.with_extension("wmv"),
                &dir.path().join("film (2).mp4"),
                true,
                work(Class::Remux),
            )
            .unwrap_err();

        let name = |job: &Job| Path::new(&job.target).file_name().unwrap().to_owned();
        assert_eq!(name(&first), "film (2).mp4");
        assert_eq!(name(&second), "film (3).mp4");
        assert_eq!(name(&replacing), "film.mp4");
        assert_eq!(error.kind, ErrorKind::InvalidArgument);
    }

    #[test]
    fn progress_is_told_with_fraction_speed_and_time_left() {
        let lines = vec![
            "out_time_us=50000000",
            "speed=2.0x",
            "progress=continue",
            "out_time_us=60000000",
            "progress=continue",
        ];
        let harness = harness(acts(&[(1, Act::Print(lines)), (2, Act::Wait)]));

        harness.add("one", Class::Remux);
        harness.ended(1);

        let told = harness.progress();
        assert_eq!(
            told[..2],
            [
                ExportProgress {
                    id: 1,
                    fraction: Some(0.5),
                    speed: Some(2.0),
                    // The speed came after the time, in the same block.
                    seconds_left: Some(25.0),
                },
                ExportProgress {
                    id: 1,
                    fraction: Some(0.6),
                    speed: Some(2.0),
                    seconds_left: Some(20.0),
                },
            ]
        );

        harness.add("two", Class::Remux);
        harness.next_start();
        thread::sleep(Duration::from_millis(2500));
        let quiet = harness
            .progress()
            .into_iter()
            .filter(|progress| progress.id == 2)
            .count();
        assert!(quiet >= 2, "{quiet} beats in 2.5 s");
    }

    #[test]
    fn a_failed_job_is_tried_again_and_a_removed_one_is_gone() {
        let harness = harness(acts(&[(1, Act::Fail), (2, Act::Wait), (3, Act::Wait)]));
        harness.add("one", Class::Remux);
        harness.ended(1);
        harness.add("two", Class::FullTranscode);
        harness.add("three", Class::FullTranscode);
        harness.next_start();
        assert_eq!(harness.next_start(), 2);

        harness.exports.remove(3);
        harness.exports.retry(1);

        assert_eq!(harness.next_start(), 1);
        harness.ended(1);
        assert_eq!(harness.states(), ["2: running", "1: failed"]);
    }

    #[test]
    fn a_job_tried_again_gets_a_new_name_when_its_own_was_taken() {
        let harness = harness(acts(&[(1, Act::Fail), (2, Act::Wait)]));
        let target = Path::new("/nowhere/film.mp4");
        harness
            .exports
            .enqueue(
                Path::new("/nowhere/a.mkv"),
                target,
                false,
                work(Class::Remux),
            )
            .unwrap();
        harness.ended(1);
        harness
            .exports
            .enqueue(
                Path::new("/nowhere/b.mkv"),
                target,
                false,
                work(Class::Remux),
            )
            .unwrap();

        harness.exports.retry(1);

        let targets: Vec<String> = harness
            .exports
            .list()
            .into_iter()
            .map(|job| job.target)
            .collect();
        // Built as the code builds it: Windows joins with `\`.
        let second = target.with_file_name("film (2).mp4");
        assert_eq!(
            targets,
            [target.display().to_string(), second.display().to_string()]
        );
    }

    #[test]
    fn moving_removing_and_cancelling_a_waiting_job_tell_the_list() {
        let harness = harness(acts(&[(1, Act::Wait)]));
        harness.add("one", Class::FullTranscode);
        harness.add("two", Class::FullTranscode);
        harness.add("three", Class::FullTranscode);
        harness.next_start();
        let before = harness.changes().len();

        harness.exports.move_to(3, 1);
        harness.exports.cancel(2);
        harness.exports.remove(2);

        assert_eq!(
            harness.changes()[before..],
            [
                vec!["1: running", "3: waiting", "2: waiting"],
                vec!["1: running", "3: waiting", "2: cancelled"],
                vec!["1: running", "3: waiting"],
            ]
        );
    }

    #[test]
    fn too_many_exports_and_a_second_of_the_same_file_are_refused() {
        let harness = harness(acts(&[(1, Act::Wait)]));
        harness.add("0", Class::FullTranscode);
        let same = harness
            .exports
            .enqueue(
                Path::new("/nowhere/0.mkv"),
                Path::new("/nowhere/other.mp4"),
                false,
                work(Class::Remux),
            )
            .unwrap_err();
        for number in 1..MAX_UNFINISHED {
            harness.add(&number.to_string(), Class::FullTranscode);
        }

        let too_many = harness
            .exports
            .enqueue(
                Path::new("/nowhere/more.mkv"),
                Path::new("/nowhere/more.mp4"),
                false,
                work(Class::Remux),
            )
            .unwrap_err();

        assert_eq!(too_many.kind, ErrorKind::InvalidArgument);
        assert!(
            too_many.message.starts_with("100 exports wait"),
            "{}",
            too_many.message
        );
        assert_eq!(same.message, "This file is being exported already.");
    }

    #[test]
    fn shutting_down_says_when_a_job_did_not_stop_in_time() {
        let harness = harness(acts(&[(1, Act::Stubborn)]));
        harness.add("one", Class::Remux);
        harness.next_start();

        assert!(!harness.exports.shutdown(Duration::from_millis(50)));

        harness.finish(1);
        harness.ended(1);
    }

    #[test]
    fn shutting_down_stops_everything() {
        let harness = harness(acts(&[(1, Act::Wait), (2, Act::Wait)]));
        harness.add("one", Class::FullTranscode);
        harness.add("two", Class::FullTranscode);
        harness.next_start();

        assert!(harness.exports.shutdown(SOON));

        harness.no_start();
        assert_eq!(harness.states(), ["1: cancelled", "2: waiting"]);
        let error = harness
            .exports
            .enqueue(
                Path::new("/nowhere/three.mkv"),
                Path::new("/nowhere/three.mp4"),
                false,
                work(Class::Remux),
            )
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Internal);
    }

    /// A folder for the files of one test, where its file system ignores case. Where it tells
    /// case apart, names that differ in case are two files and there is nothing to test: `None`,
    /// and a note in the test's output says the test `name` was skipped (`--nocapture` shows it).
    fn case_blind_folder(name: &str) -> Option<tempfile::TempDir> {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("probe"), "").unwrap();
        if dir.path().join("PROBE").exists() {
            Some(dir)
        } else {
            eprintln!("SKIPPED {name}: the file system of the temp folder tells case apart");
            None
        }
    }

    #[test]
    fn a_replacing_export_to_a_name_that_differs_only_in_case_is_refused_where_case_is_ignored() {
        let Some(dir) =
            case_blind_folder("a_replacing_export_to_a_name_that_differs_only_in_case_is_refused")
        else {
            return;
        };
        let harness = harness(acts(&[(1, Act::Wait)]));
        harness
            .exports
            .enqueue(
                &dir.path().join("one.mkv"),
                &dir.path().join("Film.mp4"),
                true,
                work(Class::Remux),
            )
            .unwrap();
        harness.next_start();

        let error = harness
            .exports
            .enqueue(
                &dir.path().join("two.mkv"),
                &dir.path().join("film.mp4"),
                true,
                work(Class::Remux),
            )
            .unwrap_err();

        assert_eq!(error.kind, ErrorKind::InvalidArgument);
        assert_eq!(error.message, "Another export goes to that file already.");
    }

    #[test]
    fn an_export_to_a_name_that_differs_only_in_case_gets_a_number_where_case_is_ignored() {
        let Some(dir) =
            case_blind_folder("an_export_to_a_name_that_differs_only_in_case_gets_a_number")
        else {
            return;
        };
        let harness = harness(acts(&[(1, Act::Wait)]));
        harness
            .exports
            .enqueue(
                &dir.path().join("one.mkv"),
                &dir.path().join("Film.mp4"),
                true,
                work(Class::Remux),
            )
            .unwrap();
        harness.next_start();

        let second = harness
            .exports
            .enqueue(
                &dir.path().join("two.mkv"),
                &dir.path().join("film.mp4"),
                false,
                work(Class::Remux),
            )
            .unwrap();

        assert_eq!(
            Path::new(&second.target).file_name().unwrap(),
            "film (2).mp4"
        );
    }

    /// `Café.mp4` with the `é` as one character (NFC, as a Save dialog gives it) and as `e` with a
    /// combining accent (NFD, as a name from an older HFS+ volume may come).
    const CAFE_NFC: &str = "Caf\u{e9}.mp4";
    const CAFE_NFD: &str = "Cafe\u{301}.mp4";

    /// A folder for the files of one test, where its file system takes the NFC and NFD
    /// spellings of a name for one file (APFS); `None` and a `SKIPPED` note elsewhere.
    fn normalization_blind_folder(name: &str) -> Option<tempfile::TempDir> {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(CAFE_NFC), "").unwrap();
        let blind = dir.path().join(CAFE_NFD).exists();
        std::fs::remove_file(dir.path().join(CAFE_NFC)).unwrap();
        if blind {
            Some(dir)
        } else {
            eprintln!("SKIPPED {name}: the file system of the temp folder tells NFC and NFD apart");
            None
        }
    }

    #[test]
    fn a_replacing_export_to_another_unicode_spelling_is_refused_where_it_is_one_file() {
        let Some(dir) =
            normalization_blind_folder("a_replacing_export_to_another_unicode_spelling")
        else {
            return;
        };
        let harness = harness(acts(&[(1, Act::Wait)]));
        harness
            .exports
            .enqueue(
                &dir.path().join("one.mkv"),
                &dir.path().join(CAFE_NFC),
                true,
                work(Class::Remux),
            )
            .unwrap();
        harness.next_start();

        let error = harness
            .exports
            .enqueue(
                &dir.path().join("two.mkv"),
                &dir.path().join(CAFE_NFD),
                true,
                work(Class::Remux),
            )
            .unwrap_err();

        assert_eq!(error.kind, ErrorKind::InvalidArgument);
        assert_eq!(error.message, "Another export goes to that file already.");
    }

    #[test]
    fn an_export_to_another_unicode_spelling_gets_a_number_where_it_is_one_file() {
        let Some(dir) =
            normalization_blind_folder("an_export_to_another_unicode_spelling_gets_a_number")
        else {
            return;
        };
        let harness = harness(acts(&[(1, Act::Wait)]));
        harness
            .exports
            .enqueue(
                &dir.path().join("one.mkv"),
                &dir.path().join(CAFE_NFD),
                true,
                work(Class::Remux),
            )
            .unwrap();
        harness.next_start();

        let second = harness
            .exports
            .enqueue(
                &dir.path().join("two.mkv"),
                &dir.path().join(CAFE_NFC),
                false,
                work(Class::Remux),
            )
            .unwrap();

        assert_eq!(
            Path::new(&second.target).file_name().unwrap(),
            "Caf\u{e9} (2).mp4"
        );
    }

    #[test]
    fn a_second_export_of_a_source_spelled_in_another_case_is_refused_where_case_is_ignored() {
        let Some(dir) =
            case_blind_folder("a_second_export_of_a_source_spelled_in_another_case_is_refused")
        else {
            return;
        };
        let source = dir.path().join("a.mkv");
        std::fs::write(&source, "film").unwrap();
        let harness = harness(acts(&[(1, Act::Wait)]));
        harness
            .exports
            .enqueue(
                &source,
                &dir.path().join("one.mp4"),
                false,
                work(Class::Remux),
            )
            .unwrap();
        harness.next_start();

        let error = harness
            .exports
            .enqueue(
                &dir.path().join("A.mkv"),
                &dir.path().join("two.mp4"),
                false,
                work(Class::Remux),
            )
            .unwrap_err();

        assert_eq!(error.kind, ErrorKind::InvalidArgument);
        assert_eq!(error.message, "This file is being exported already.");
    }

    #[test]
    fn a_target_reached_through_another_spelling_of_its_folder_is_the_same_target() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let harness = harness(acts(&[(1, Act::Wait)]));
        harness
            .exports
            .enqueue(
                &dir.path().join("one.mkv"),
                &dir.path().join("film.mp4"),
                true,
                work(Class::Remux),
            )
            .unwrap();
        harness.next_start();

        let error = harness
            .exports
            .enqueue(
                &dir.path().join("two.mkv"),
                &dir.path().join("sub").join("..").join("film.mp4"),
                true,
                work(Class::Remux),
            )
            .unwrap_err();

        assert_eq!(error.kind, ErrorKind::InvalidArgument);
        assert_eq!(error.message, "Another export goes to that file already.");
    }

    #[cfg(unix)]
    #[test]
    fn a_target_reached_through_a_link_to_its_folder_is_the_same_target() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let link = elsewhere.path().join("films");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        let harness = harness(acts(&[(1, Act::Wait)]));
        harness
            .exports
            .enqueue(
                &dir.path().join("one.mkv"),
                &dir.path().join("film.mp4"),
                true,
                work(Class::Remux),
            )
            .unwrap();
        harness.next_start();

        let error = harness
            .exports
            .enqueue(
                &dir.path().join("two.mkv"),
                &link.join("film.mp4"),
                true,
                work(Class::Remux),
            )
            .unwrap_err();

        assert_eq!(error.kind, ErrorKind::InvalidArgument);
        assert_eq!(error.message, "Another export goes to that file already.");
    }

    /// The file name of the target of an export to `target` that does not replace, added while
    /// a job that goes to `dir/film.mp4` runs.
    fn numbered_beside_a_running_job(dir: &Path, target: &Path) -> std::ffi::OsString {
        let harness = harness(acts(&[(1, Act::Wait)]));
        harness
            .exports
            .enqueue(
                &dir.join("one.mkv"),
                &dir.join("film.mp4"),
                false,
                work(Class::Remux),
            )
            .unwrap();
        harness.next_start();
        let second = harness
            .exports
            .enqueue(&dir.join("two.mkv"), target, false, work(Class::Remux))
            .unwrap();
        Path::new(&second.target).file_name().unwrap().to_owned()
    }

    #[test]
    fn an_export_to_a_taken_target_spelled_with_dot_dot_gets_a_number() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();

        let name = numbered_beside_a_running_job(
            dir.path(),
            &dir.path().join("sub").join("..").join("film.mp4"),
        );

        assert_eq!(name, "film (2).mp4");
    }

    #[cfg(unix)]
    #[test]
    fn an_export_to_a_taken_target_reached_through_a_link_gets_a_number() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let link = elsewhere.path().join("films");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();

        let name = numbered_beside_a_running_job(dir.path(), &link.join("film.mp4"));

        assert_eq!(name, "film (2).mp4");
    }

    #[test]
    fn a_replacing_job_is_not_tried_again_while_another_goes_to_its_file_in_another_case() {
        let Some(dir) = case_blind_folder(
            "a_replacing_job_is_not_tried_again_while_another_goes_to_its_file_in_another_case",
        ) else {
            return;
        };
        let harness = harness(acts(&[(1, Act::Fail), (2, Act::Wait)]));
        let enqueue = |source: &str, target: &str| {
            harness
                .exports
                .enqueue(
                    &dir.path().join(source),
                    &dir.path().join(target),
                    true,
                    work(Class::Remux),
                )
                .unwrap()
        };
        enqueue("one.mkv", "Film.mp4");
        assert_eq!(harness.next_start(), 1);
        harness.ended(1);
        enqueue("two.mkv", "film.mp4");
        assert_eq!(harness.next_start(), 2);

        harness.exports.retry(1);

        harness.no_start();
        assert_eq!(harness.states(), ["1: failed", "2: running"]);
    }

    /// Adds the export of `source` to `target` in `/nowhere`.
    fn enqueue_to(
        harness: &Harness,
        source: &str,
        target: &str,
        replace: bool,
    ) -> Result<Job, CommandError> {
        harness.exports.enqueue(
            &Path::new("/nowhere").join(source),
            &Path::new("/nowhere").join(target),
            replace,
            work(Class::Remux),
        )
    }

    #[test]
    fn a_replacing_export_to_the_source_of_an_unfinished_job_is_refused() {
        let harness = harness(acts(&[(1, Act::Wait)]));
        enqueue_to(&harness, "film.mkv", "one.mp4", false).unwrap();
        harness.next_start();

        let error = enqueue_to(&harness, "other.mkv", "film.mkv", true).unwrap_err();

        assert_eq!(error.kind, ErrorKind::InvalidArgument);
        assert_eq!(error.message, "Another export reads that file now.");
    }

    #[test]
    fn an_export_of_a_file_an_unfinished_job_replaces_is_refused() {
        let harness = harness(acts(&[(1, Act::Wait)]));
        enqueue_to(&harness, "other.mkv", "film.mkv", true).unwrap();
        harness.next_start();

        let error = enqueue_to(&harness, "film.mkv", "one.mp4", false).unwrap_err();

        assert_eq!(error.kind, ErrorKind::InvalidArgument);
        assert_eq!(error.message, "Another export replaces this file now.");
    }

    #[test]
    fn a_replacing_job_is_not_tried_again_while_another_reads_its_target() {
        let harness = harness(acts(&[(1, Act::Fail), (2, Act::Wait)]));
        enqueue_to(&harness, "other.mkv", "film.mkv", true).unwrap();
        assert_eq!(harness.next_start(), 1);
        harness.ended(1);
        enqueue_to(&harness, "film.mkv", "one.mp4", false).unwrap();
        assert_eq!(harness.next_start(), 2);

        harness.exports.retry(1);

        harness.no_start();
        assert_eq!(harness.states(), ["1: failed", "2: running"]);
    }

    #[test]
    fn a_job_is_not_tried_again_while_another_replaces_its_source() {
        let harness = harness(acts(&[(1, Act::Fail), (2, Act::Wait)]));
        enqueue_to(&harness, "film.mkv", "one.mp4", false).unwrap();
        assert_eq!(harness.next_start(), 1);
        harness.ended(1);
        enqueue_to(&harness, "other.mkv", "film.mkv", true).unwrap();
        assert_eq!(harness.next_start(), 2);

        harness.exports.retry(1);

        harness.no_start();
        assert_eq!(harness.states(), ["1: failed", "2: running"]);
    }

    #[test]
    fn a_job_that_ended_neither_reads_nor_replaces_a_file() {
        let harness = harness(acts(&[(1, Act::Print(Vec::new())), (2, Act::Fail)]));
        enqueue_to(&harness, "film.mkv", "one.mp4", false).unwrap();
        harness.ended(1);
        enqueue_to(&harness, "other.mkv", "clip.mkv", true).unwrap();
        harness.ended(2);

        enqueue_to(&harness, "third.mkv", "film.mkv", true).unwrap();
        enqueue_to(&harness, "clip.mkv", "two.mp4", false).unwrap();
    }

    mod background {
        //! The lanes of background work (issue #98). Scenarios and the attributes they check (the
        //! pieces report to a channel and can be held at a gate until the test lets it go; every
        //! wait for a report is limited to 5 seconds; a lane not named is `Thumbnails`):
        //! 1. Pieces run first in, first out, one at a time, with their payloads: order of the
        //!    reports, payloads, pieces running alongside, no second piece starting while the
        //!    first is held.
        //! 2. A key that is waiting or running is refused, and nothing is queued for it: return
        //!    values of `submit`, pieces that ran and their payloads.
        //! 3. After a piece finished, its key can be submitted again and runs again: return value
        //!    of `submit`, reports.
        //! 4. Cancelling a waiting key drops it: its work never runs, and the key can be
        //!    submitted again: pieces that ran, return value of `submit`.
        //! 5. Cancelling the running key cancels its token: the report of the held piece says it
        //!    saw the cancel.
        //! 6. Cancelling another key, waiting or unknown, leaves the running piece's token alone:
        //!    the running piece's report, pieces that ran.
        //! 7. A new run of a key that was cancelled gets a token that is not cancelled: its
        //!    report.
        //! 8. A piece that panics does not end the lane: the next piece still runs, and the key
        //!    that panicked can be submitted again: reports, return value of `submit`.
        //! 9. A running key that was cancelled but has not stopped yet can be submitted again;
        //!    the new piece waits and runs once the cancelled one has ended, not alongside it,
        //!    and a third submit while it waits is refused: return values of `submit`, no report
        //!    while the cancelled piece is held, order of the reports, payloads, `alongside`.
        //! 10. A running key that is not cancelled is still refused, also when it is the new run
        //!     of a key that was cancelled: return value of `submit`, pieces that ran.
        //!
        //! Limits (issue #92)
        //! 11. No more than `MAX_WAITING` pieces wait: of a flood the ones past it are refused,
        //!     the running one does not count, and a cancelled one makes room: return values of
        //!     `submit`.
        //! 12. A whole flood that is submitted, submitted again and cancelled is handled in well
        //!     under the time that comparing every key with every other takes: time, pieces that
        //!     ran.
        //!
        //! `shutdown` (issue #92)
        //! 13. It cancels the running piece and returns once that has ended; what waited never
        //!     runs: return value, reports already there when it returns, no report after them.
        //! 14. After it nothing is accepted: return value of `submit`, no report.
        //! 15. A piece that does not stop is waited for no longer than the given time: return
        //!     value, time it took.
        //! 16. With nothing to do, and a second time, it returns at once: return values, time.
        //! 17. It cancels a running export and a running piece alike, and returns once both have
        //!     ended: return value, reports, state of the job.
        //!
        //! Lanes and exports (issue #98)
        //! 18. The two lanes, and an export, run alongside each other, and a key is its lane's
        //!     own: starts, `alongside`, return value of `submit`, cancelled tokens.
        //! 19. Pieces are no jobs: the list, `is_busy` and the `Changed` events do not show them:
        //!     list, return value, events.

        use super::super::*;
        use super::{acts, harness, Act, Harness};
        use std::collections::HashSet;
        use std::sync::mpsc::{self, Receiver, Sender};
        use std::sync::{Arc, Condvar, Mutex};
        use std::time::{Duration, Instant};
        use vc_core::export::Class;

        /// How long a report is waited for at most.
        const WAIT: Duration = Duration::from_secs(5);

        /// What a piece of work tells the test.
        #[derive(Debug, Clone, PartialEq, Eq)]
        enum Report {
            Started {
                key: String,
                payload: u32,
                /// How many other pieces of its lane were running when this one started.
                alongside: usize,
            },
            Finished {
                key: String,
                /// Whether its token was cancelled when it ended.
                cancelled: bool,
            },
        }

        fn started(key: &str, payload: u32) -> Report {
            Report::Started {
                key: key.to_owned(),
                payload,
                alongside: 0,
            }
        }

        fn finished(key: &str, cancelled: bool) -> Report {
            Report::Finished {
                key: key.to_owned(),
                cancelled,
            }
        }

        /// Which keys are held at their gate.
        #[derive(Default)]
        struct Held {
            keys: HashSet<String>,
            /// Held keys whose work also ignores a cancel, as slow work does until it next looks.
            past_cancel: HashSet<String>,
        }

        /// Keys whose work waits until the test lets it go, or until its token is cancelled.
        #[derive(Clone, Default)]
        struct Gates(Arc<(Mutex<Held>, Condvar)>);

        impl Gates {
            fn hold(&self, key: &str) {
                self.0 .0.lock().unwrap().keys.insert(key.to_owned());
            }

            /// Holds `key` until it is released, cancelled or not.
            fn hold_past_cancel(&self, key: &str) {
                let mut held = self.0 .0.lock().unwrap();
                held.keys.insert(key.to_owned());
                held.past_cancel.insert(key.to_owned());
            }

            /// Keeps `key` held, but lets a cancelled piece of it through.
            fn let_cancel_through(&self, key: &str) {
                self.0 .0.lock().unwrap().past_cancel.remove(key);
                self.0 .1.notify_all();
            }

            fn release(&self, key: &str) {
                let mut held = self.0 .0.lock().unwrap();
                held.keys.remove(key);
                held.past_cancel.remove(key);
                self.0 .1.notify_all();
            }

            /// Waits while `key` is held and `cancel` is not cancelled (or is, but the key is
            /// held past a cancel). Says whether it is cancelled.
            fn pass(&self, key: &str, cancel: &CancelToken) -> bool {
                let (held, changed) = &*self.0;
                let mut held = held.lock().unwrap();
                while held.keys.contains(key)
                    && (!cancel.is_cancelled() || held.past_cancel.contains(key))
                {
                    held = changed
                        .wait_timeout(held, Duration::from_millis(5))
                        .unwrap()
                        .0;
                }
                cancel.is_cancelled()
            }
        }

        /// The export queue of [`super::harness`], whose pieces report their start, wait at
        /// their gate, and report their end.
        struct Lanes {
            jobs: Harness,
            reports: Receiver<Report>,
            sender: Sender<Report>,
            gates: Gates,
            /// How many pieces of each lane run.
            running: Arc<Mutex<HashMap<Background, usize>>>,
        }

        fn lanes() -> Lanes {
            lanes_with(HashMap::new())
        }

        /// Lanes beside exports that do as `acts` says.
        fn lanes_with(acts: HashMap<JobId, Act>) -> Lanes {
            let (sender, reports) = mpsc::channel();
            Lanes {
                jobs: harness(acts),
                reports,
                sender,
                gates: Gates::default(),
                running: Arc::default(),
            }
        }

        impl Lanes {
            fn exports(&self) -> &Exports {
                &self.jobs.exports
            }

            fn piece(&self, lane: Background, key: &str, payload: u32) -> Piece {
                let key = key.to_owned();
                let sender = self.sender.clone();
                let gates = self.gates.clone();
                let running = Arc::clone(&self.running);
                Box::new(move |cancel: &CancelToken| {
                    let alongside = {
                        let mut running = running.lock().unwrap();
                        let count = running.entry(lane).or_default();
                        *count += 1;
                        *count - 1
                    };
                    let _ = sender.send(Report::Started {
                        key: key.clone(),
                        payload,
                        alongside,
                    });
                    let cancelled = gates.pass(&key, cancel);
                    *running.lock().unwrap().entry(lane).or_default() -= 1;
                    let _ = sender.send(Report::Finished { key, cancelled });
                })
            }

            fn submit_to(&self, lane: Background, key: &str, payload: u32) -> bool {
                self.exports()
                    .submit(lane, key, self.piece(lane, key, payload))
            }

            fn submit(&self, key: &str, payload: u32) -> bool {
                self.submit_to(Background::Thumbnails, key, payload)
            }

            fn cancel(&self, key: &str) {
                self.exports().cancel_key(Background::Thumbnails, key);
            }

            fn next(&self) -> Report {
                self.reports
                    .recv_timeout(WAIT)
                    .expect("no report within 5 seconds")
            }

            /// Asserts that no report comes for a short while.
            fn assert_quiet(&self) {
                if let Ok(report) = self.reports.recv_timeout(Duration::from_millis(100)) {
                    panic!("unexpected {report:?}");
                }
            }

            /// The reports up to and including the end of `key`.
            fn until_finished(&self, key: &str) -> Vec<Report> {
                let mut seen = Vec::new();
                loop {
                    let report = self.next();
                    let done = matches!(&report, Report::Finished { key: k, .. } if k == key);
                    seen.push(report);
                    if done {
                        return seen;
                    }
                }
            }

            /// Runs a last piece under the new key `marker` and returns every report up to its
            /// end. Once its start is reported, every piece before it has ended.
            fn drain(&self, marker: &str) -> Vec<Report> {
                assert!(self.submit(marker, 0), "{marker} refused");
                let mut seen = self.until_finished(marker);
                // The marker's own reports are not what the caller asked about.
                seen.truncate(seen.len() - 2);
                seen
            }
        }

        #[test]
        fn pieces_run_first_in_first_out_one_at_a_time_with_their_payloads() {
            let l = lanes();
            l.gates.hold("a");

            assert!(l.submit("a", 1));
            assert!(l.submit("b", 2));
            assert!(l.submit("c", 3));

            assert_eq!(l.next(), started("a", 1));
            l.assert_quiet();
            l.gates.release("a");
            assert_eq!(
                l.until_finished("c"),
                [
                    finished("a", false),
                    started("b", 2),
                    finished("b", false),
                    started("c", 3),
                    finished("c", false),
                ]
            );
        }

        #[test]
        fn a_key_that_is_waiting_or_running_is_refused_and_nothing_is_queued_for_it() {
            let l = lanes();
            l.gates.hold("a");
            assert!(l.submit("a", 1));
            assert_eq!(l.next(), started("a", 1));

            let running_again = l.submit("a", 9);
            let waiting = l.submit("b", 2);
            let waiting_again = l.submit("b", 8);
            l.gates.release("a");

            assert!(!running_again, "a running key was accepted");
            assert!(waiting);
            assert!(!waiting_again, "a waiting key was accepted");
            assert_eq!(
                l.drain("end"),
                [finished("a", false), started("b", 2), finished("b", false)]
            );
        }

        #[test]
        fn a_finished_key_can_be_submitted_again() {
            let l = lanes();
            assert!(l.submit("a", 1));
            assert_eq!(
                l.drain("first end"),
                [started("a", 1), finished("a", false)]
            );

            let again = l.submit("a", 2);

            assert!(again, "the key of a finished piece was refused");
            assert_eq!(
                l.drain("second end"),
                [started("a", 2), finished("a", false)]
            );
        }

        #[test]
        fn cancelling_a_waiting_key_drops_it() {
            let l = lanes();
            l.gates.hold("a");
            assert!(l.submit("a", 1));
            assert!(l.submit("b", 2));
            assert!(l.submit("c", 3));
            assert_eq!(l.next(), started("a", 1));

            l.cancel("b");
            let again = l.submit("b", 4);
            l.gates.release("a");

            assert!(again, "a dropped key was still refused");
            assert_eq!(
                l.drain("end"),
                [
                    finished("a", false),
                    started("c", 3),
                    finished("c", false),
                    started("b", 4),
                    finished("b", false),
                ]
            );
        }

        #[test]
        fn cancelling_the_running_key_cancels_its_token() {
            let l = lanes();
            l.gates.hold("a");
            assert!(l.submit("a", 1));
            assert_eq!(l.next(), started("a", 1));

            l.cancel("a");

            // The gate stays closed: only the cancel can end the piece.
            assert_eq!(l.next(), finished("a", true));
        }

        #[test]
        fn cancelling_another_key_leaves_the_running_piece_alone() {
            let l = lanes();
            l.gates.hold("a");
            assert!(l.submit("a", 1));
            assert!(l.submit("b", 2));
            assert_eq!(l.next(), started("a", 1));

            l.cancel("b");
            l.cancel("never submitted");
            l.gates.release("a");

            assert_eq!(l.drain("end"), [finished("a", false)]);
        }

        #[test]
        fn a_new_run_of_a_cancelled_key_gets_a_token_that_is_not_cancelled() {
            let l = lanes();
            l.gates.hold("a");
            assert!(l.submit("a", 1));
            assert_eq!(l.next(), started("a", 1));
            l.cancel("a");
            assert_eq!(l.next(), finished("a", true));
            l.gates.release("a");
            assert_eq!(l.drain("between"), Vec::<Report>::new());

            assert!(l.submit("a", 2));

            assert_eq!(l.drain("end"), [started("a", 2), finished("a", false)]);
        }

        #[test]
        fn a_piece_that_panics_does_not_end_the_lane() {
            let l = lanes();
            let lane = Background::Thumbnails;
            let boom = || -> Piece {
                Box::new(|_: &CancelToken| panic!("a piece of work failed (on purpose, in a test)"))
            };

            assert!(l.exports().submit(lane, "boom", boom()));
            assert!(l.submit("after", 2));
            let after = l.until_finished("after");
            let boom_again = l.exports().submit(lane, "boom", boom());
            let last = l.drain("last");

            assert_eq!(
                after,
                [started("after", 2), finished("after", false)],
                "the lane ended"
            );
            assert!(boom_again, "the key that panicked is still taken");
            assert_eq!(last, Vec::<Report>::new());
        }

        #[test]
        fn a_cancelled_key_that_still_runs_can_be_submitted_again_and_runs_after_it() {
            let l = lanes();
            l.gates.hold_past_cancel("a");
            assert!(l.submit("a", 1));
            assert_eq!(l.next(), started("a", 1));

            l.cancel("a");
            let again = l.submit("a", 2);
            let third = l.submit("a", 3);

            assert!(again, "the key of a cancelled piece was refused");
            assert!(!third, "a waiting key was accepted");
            // The cancelled piece is still held: the new one must not start beside it.
            l.assert_quiet();
            l.gates.release("a");
            assert_eq!(
                l.drain("end"),
                [finished("a", true), started("a", 2), finished("a", false)]
            );
        }

        #[test]
        fn a_running_key_that_is_not_cancelled_is_still_refused() {
            let l = lanes();
            l.gates.hold_past_cancel("a");
            assert!(l.submit("a", 1));
            assert_eq!(l.next(), started("a", 1));
            l.cancel("a");
            assert!(l.submit("a", 2));
            // The cancelled piece ends; the new one starts and stays at the gate.
            l.gates.let_cancel_through("a");
            assert_eq!(l.next(), finished("a", true));
            assert_eq!(l.next(), started("a", 2));

            let while_running = l.submit("a", 3);
            l.gates.release("a");

            assert!(!while_running, "a running key was accepted");
            assert_eq!(l.drain("end"), [finished("a", false)]);
        }

        /// Submits `count` pieces called `0`, `1`, … and says how many were accepted.
        fn flood(l: &Lanes, count: usize) -> usize {
            (0..count)
                .filter(|number| l.submit(&number.to_string(), 0))
                .count()
        }

        #[test]
        fn only_so_many_pieces_wait() {
            let l = lanes();
            l.gates.hold("a");
            assert!(l.submit("a", 1));
            assert_eq!(l.next(), started("a", 1));

            assert_eq!(flood(&l, MAX_WAITING + 5), MAX_WAITING);
            assert!(!l.submit("one more", 1));

            l.cancel("0");
            assert!(l.submit("one more", 1));
            assert!(!l.submit("and another", 1));
            assert!(l.exports().shutdown(WAIT));
        }

        #[test]
        fn a_flood_stays_cheap() {
            let l = lanes();
            l.gates.hold("a");
            assert!(l.submit("a", 1));
            assert_eq!(l.next(), started("a", 1));
            let before = Instant::now();

            assert_eq!(flood(&l, MAX_WAITING), MAX_WAITING);
            assert_eq!(flood(&l, MAX_WAITING), 0);
            for number in 0..MAX_WAITING {
                l.cancel(&number.to_string());
            }

            let took = before.elapsed();
            assert!(took < Duration::from_secs(1), "{took:?}");
            l.gates.release("a");
            assert_eq!(l.drain("end"), [finished("a", false)]);
        }

        #[test]
        fn shutdown_cancels_the_running_piece_waits_for_it_and_drops_the_rest() {
            let l = lanes();
            l.gates.hold("a");
            assert!(l.submit("a", 1));
            assert!(l.submit("b", 2));
            assert_eq!(l.next(), started("a", 1));

            assert!(l.exports().shutdown(WAIT), "the piece did not end in time");

            assert_eq!(l.reports.try_recv(), Ok(finished("a", true)));
            l.assert_quiet();
        }

        #[test]
        fn nothing_is_accepted_after_a_shutdown() {
            let l = lanes();
            assert!(l.exports().shutdown(WAIT));

            assert!(!l.submit("a", 1));
            assert!(!l.submit_to(Background::Proxies, "a", 1));
            l.assert_quiet();
        }

        #[test]
        fn a_piece_that_does_not_stop_is_not_waited_for_longer_than_told() {
            let l = lanes();
            l.gates.hold_past_cancel("a");
            assert!(l.submit("a", 1));
            assert_eq!(l.next(), started("a", 1));
            let before = Instant::now();

            let ended = l.exports().shutdown(Duration::from_millis(100));

            let took = before.elapsed();
            l.gates.release("a");
            assert!(!ended);
            assert!(took >= Duration::from_millis(100), "{took:?}");
            assert!(took < Duration::from_secs(2), "{took:?}");
        }

        #[test]
        fn a_shutdown_with_nothing_to_do_returns_at_once() {
            let l = lanes();
            assert!(l.submit("a", 1));
            assert_eq!(l.drain("end"), [started("a", 1), finished("a", false)]);
            let before = Instant::now();

            assert!(l.exports().shutdown(WAIT));
            assert!(l.exports().shutdown(WAIT));

            let took = before.elapsed();
            assert!(took < Duration::from_secs(1), "{took:?}");
        }

        #[test]
        fn shutdown_stops_an_export_and_a_piece_alike_and_waits_for_both() {
            let l = lanes_with(acts(&[(1, Act::Wait)]));
            l.jobs.add("film", Class::Remux);
            assert_eq!(l.jobs.next_start(), 1);
            l.gates.hold("a");
            assert!(l.submit_to(Background::Proxies, "a", 1));
            assert_eq!(l.next(), started("a", 1));

            assert!(l.exports().shutdown(WAIT));

            assert_eq!(l.reports.try_recv(), Ok(finished("a", true)));
            assert_eq!(l.jobs.states(), ["1: cancelled"]);
        }

        #[test]
        fn the_lanes_and_an_export_run_alongside_each_other() {
            let l = lanes_with(acts(&[(1, Act::Wait)]));
            l.jobs.add("film", Class::FullTranscode);
            assert_eq!(l.jobs.next_start(), 1);
            l.gates.hold("thumbs");
            l.gates.hold("proxy");

            assert!(l.submit_to(Background::Thumbnails, "thumbs", 1));
            assert!(l.submit_to(Background::Proxies, "proxy", 2));
            let mut both = [l.next(), l.next()];
            both.sort_by_key(|report| format!("{report:?}"));
            // The same key in the other lane is not taken, and a cancel there leaves this one be.
            let other_lane = l.submit_to(Background::Proxies, "thumbs", 3);
            l.exports().cancel_key(Background::Proxies, "thumbs");
            l.gates.release("thumbs");
            l.gates.release("proxy");
            l.jobs.finish(1);

            assert_eq!(both, [started("proxy", 2), started("thumbs", 1)]);
            assert!(other_lane, "a key of the other lane was refused");
            let rest = [l.next(), l.next()];
            assert!(rest.contains(&finished("thumbs", false)), "{rest:?}");
            assert!(rest.contains(&finished("proxy", false)), "{rest:?}");
            // The piece of the other lane was dropped before it ran.
            l.assert_quiet();
            assert!(
                matches!(l.jobs.ended(1), JobState::Done { .. }),
                "the export did not run on"
            );
        }

        #[test]
        fn pieces_are_no_jobs() {
            let l = lanes();
            l.gates.hold("a");
            assert!(l.submit("a", 1));
            assert!(l.submit_to(Background::Proxies, "b", 2));
            l.next();
            l.next();

            let listed = l.exports().list();
            let busy = l.exports().is_busy();
            l.gates.release("a");
            l.gates.release("b");

            assert_eq!(listed, Vec::<Job>::new());
            assert!(!busy, "background work made the queue busy");
            assert_eq!(l.jobs.changes(), Vec::<Vec<String>>::new());
        }
    }
}
