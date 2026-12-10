//! Makes the small pictures that stand for a file: one poster frame and a strip of frames
//! spread over its length.
//!
//! Every picture is one short FFmpeg run that seeks to a keyframe and decodes that single
//! frame, so a strip costs the same for a two-hour film as for a clip.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use vc_core::preview::{poster_time, strip_times, POSTER_HEIGHT, STRIP_FRAMES, STRIP_HEIGHT};

use crate::error::FfmpegError;
use crate::job::{self, CancelToken, JobEnd, Priority};

/// The pictures of one file, as files in its cache folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumbnails {
    pub poster: PathBuf,
    /// In the order of the film. Shorter than asked for when frames could not be made.
    pub strip: Vec<PathBuf>,
}

/// The poster's file name in a cache folder.
const POSTER_NAME: &str = "poster.jpg";

/// The file that marks a cache folder as finished. Its first line says which file the pictures
/// are of, the others list the strip's file names; a folder without it holds the leftovers of a
/// run that was interrupted.
const COMPLETE_NAME: &str = "complete";

/// The file name of strip frame `index`.
// INVARIANT: two digits, which is all `is_strip_name` accepts: `cached` drops any other name
// without a word, so `STRIP_FRAMES` must stay at or below 100.
fn strip_name(index: usize) -> String {
    format!("strip-{index:02}.jpg")
}

/// Whether `name` is the name of a strip frame, and nothing else: no folders, no other files.
fn is_strip_name(name: &str) -> bool {
    name.strip_prefix("strip-")
        .and_then(|rest| rest.strip_suffix(".jpg"))
        .is_some_and(|digits| digits.len() == 2 && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// `path` as FFmpeg is given it. See the invariant in [`crate::probe::probe_args`].
pub(crate) fn file_argument(path: &Path) -> Result<String, FfmpegError> {
    path.to_str()
        .filter(|_| path.is_absolute())
        .map(|text| format!("file:{text}"))
        .ok_or_else(|| FfmpegError::InvalidPath {
            path: path.to_owned(),
        })
}

/// The arguments that print the first keyframe of `source` at or after `time` (in seconds) as a
/// JPEG `height` pixels high. FFmpeg fails when there is no keyframe from `time` on.
pub fn frame_args(source: &Path, time: f64, height: u32) -> Result<Vec<String>, FfmpegError> {
    let source = file_argument(source)?;
    let time = if time.is_finite() && time > 0.0 {
        time
    } else {
        0.0
    };
    let args = [
        "-hide_banner",
        "-nostdin",
        "-v",
        "error",
        // Before `-i` this limits the decoder, which would otherwise take every core for one
        // small picture.
        "-threads",
        "1",
        // INVARIANT: these two come before `-i`. There they make FFmpeg jump to the keyframe
        // before the time and decode keyframes only, so the picture is the first keyframe from
        // the time on. After `-i` it would decode the whole film up to the time.
        "-skip_frame",
        "nokey",
        "-ss",
        &format!("{time:.3}"),
        "-i",
        &source,
        // The first real video stream. `V` leaves out cover art.
        "-map",
        "0:V:0",
        "-an",
        "-sn",
        "-dn",
        "-frames:v",
        "1",
        // -2: the width that keeps the shape, rounded to an even number.
        "-vf",
        &format!("scale=-2:{height}"),
        // JPEG quality on FFmpeg's scale from 2 (best) to 31.
        "-q:v",
        "5",
        // After `-i` this limits the encoder.
        "-threads",
        "1",
        "-f",
        "mjpeg",
        // INVARIANT: FFmpeg gets no file to write. It would follow a link that another program
        // planted in the cache, so only `store` creates files there.
        "pipe:1",
    ];
    Ok(args.map(str::to_owned).into())
}

/// What one attempt at a picture came to.
pub(crate) enum Frame {
    Written,
    /// FFmpeg found no picture, for example because the time is past the real end.
    Missing,
    Cancelled,
    /// FFmpeg was still at it after [`FRAME_TIME_LIMIT`] and was stopped.
    TimedOut,
}

/// How long FFmpeg gets for one picture. A keyframe seek takes well under a second; a run that
/// needs this long is reading the whole file (a stream without keyframes, a stalled network
/// drive), and all other files wait behind it.
// The 30 seconds are also stated in `docs/architecture.md` ("Thumbnails"); change both.
const FRAME_TIME_LIMIT: Duration = Duration::from_secs(30);

/// Whether `path` is there and is `kind` itself, not a link to one.
pub(crate) fn is_real(path: &Path, kind: fn(&fs::Metadata) -> bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|found| kind(&found))
}

/// Creates the folder `dir` and the one it lies in, unless they are there.
///
/// Both are the app's own, so a link in the place of one was planted by somebody else, to make
/// the app write where the link leads: an error.
pub(crate) fn create_folder(dir: &Path) -> io::Result<()> {
    let around = dir.parent().unwrap_or(dir);
    if let Some(cache) = around.parent() {
        fs::create_dir_all(cache)?;
    }
    for folder in [around, dir] {
        match fs::create_dir(folder) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ if is_real(folder, fs::Metadata::is_dir) => {}
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::NotADirectory,
                    format!("{} is not a folder", folder.display()),
                ))
            }
        }
    }
    Ok(())
}

/// Puts a file with `contents` in `dir`, through `name.part` so that a file with the final name
/// is always whole. A link that has either name is replaced, not followed.
fn store(dir: &Path, name: &str, contents: &[u8]) -> Result<(), FfmpegError> {
    let target = dir.join(name);
    let part = dir.join(format!("{name}.part"));
    // What an interrupted run left there, or a link.
    let _ = fs::remove_file(&part);
    // `create_new` never opens what is there already, neither a file nor through a link.
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part)
        .and_then(|mut file| file.write_all(contents))
        .and_then(|()| fs::rename(&part, &target));
    written.map_err(|source| {
        let _ = fs::remove_file(&part);
        FfmpegError::Io {
            context: format!("Could not store {}", target.display()),
            source,
        }
    })
}

/// Makes one frame and stores it as `dir/name`.
fn write_frame(
    ffmpeg: &Path,
    source: &Path,
    time: f64,
    height: u32,
    dir: &Path,
    name: &str,
    cancel: &CancelToken,
) -> Result<Frame, FfmpegError> {
    let args = frame_args(source, time, height)?;
    make_picture(ffmpeg, &args, dir, name, cancel)
}

/// Makes one picture, which FFmpeg prints when given `args`, and stores it as `dir/name`.
pub(crate) fn make_picture(
    ffmpeg: &Path,
    args: &[String],
    dir: &Path,
    name: &str,
    cancel: &CancelToken,
) -> Result<Frame, FfmpegError> {
    let mut picture = Vec::new();
    let end = job::run_within(
        ffmpeg,
        args,
        Priority::Low,
        cancel,
        FRAME_TIME_LIMIT,
        &mut picture,
    );
    match end? {
        JobEnd::Finished if picture.is_empty() => Ok(Frame::Missing),
        JobEnd::Finished => store(dir, name, &picture).map(|()| Frame::Written),
        JobEnd::Cancelled => Ok(Frame::Cancelled),
        JobEnd::TimedOut => Ok(Frame::TimedOut),
    }
}

/// Makes the poster and the strip of `source` in `dir`, one low-priority FFmpeg run after the
/// other. `Ok(None)` means it was cancelled; the folder is then not marked as finished.
///
/// `duration` is the length of the file in seconds, if known; it decides where the frames are
/// taken. `stamp` is one line that says which file it is
/// ([`vc_core::preview::source_stamp`]), for [`cached`].
pub fn generate(
    ffmpeg: &Path,
    source: &Path,
    duration: Option<f64>,
    dir: &Path,
    stamp: &str,
    cancel: &CancelToken,
) -> Result<Option<Thumbnails>, FfmpegError> {
    create_folder(dir).map_err(|source| FfmpegError::Io {
        context: format!("Could not create the preview folder {}", dir.display()),
        source,
    })?;

    let poster_at = poster_time(duration);
    let mut poster = write_frame(
        ffmpeg,
        source,
        poster_at,
        POSTER_HEIGHT,
        dir,
        POSTER_NAME,
        cancel,
    );
    // A keyframe seek gives the first keyframe from the time on, and FFmpeg fails when there is
    // none: a clip whose only keyframe is at its start has no picture a tenth in. The first
    // frame is a poster too.
    // Not after a timeout or an I/O error, which a second run would only repeat. The outcome of
    // the second try replaces that of the first, its error included.
    if poster_at > 0.0
        && matches!(
            poster,
            Ok(Frame::Missing) | Err(FfmpegError::JobFailed { .. })
        )
    {
        poster = write_frame(ffmpeg, source, 0.0, POSTER_HEIGHT, dir, POSTER_NAME, cancel);
    }
    match poster? {
        Frame::Written => {}
        Frame::Cancelled => return Ok(None),
        // Without a poster the file has no picture to show at all.
        Frame::Missing => {
            return Err(FfmpegError::JobFailed {
                reason: "FFmpeg wrote no picture for the poster frame.".to_owned(),
            })
        }
        Frame::TimedOut => {
            return Err(FfmpegError::JobFailed {
                reason: format!(
                    "FFmpeg needed more than {} seconds for the poster frame and was stopped.",
                    FRAME_TIME_LIMIT.as_secs()
                ),
            })
        }
    }

    let mut names = Vec::new();
    for (index, time) in strip_times(duration, STRIP_FRAMES).into_iter().enumerate() {
        let name = strip_name(index);
        // One frame that cannot be made is no reason to lose the others.
        match write_frame(ffmpeg, source, time, STRIP_HEIGHT, dir, &name, cancel) {
            Ok(Frame::Written) => names.push(name),
            Ok(Frame::Missing) | Err(FfmpegError::JobFailed { .. }) => {}
            // The frames after a slow one would be as slow. The strip ends here.
            Ok(Frame::TimedOut) => break,
            Ok(Frame::Cancelled) => return Ok(None),
            Err(error) => return Err(error),
        }
    }

    let complete: Vec<&str> = [stamp]
        .into_iter()
        .chain(names.iter().map(String::as_str))
        .collect();
    store(dir, COMPLETE_NAME, complete.join("\n").as_bytes())?;
    Ok(Some(Thumbnails {
        poster: dir.join(POSTER_NAME),
        strip: names.iter().map(|name| dir.join(name)).collect(),
    }))
}

/// The pictures in `dir`, if an earlier [`generate`] finished there for the file that `stamp`
/// says, and they are all still in place, the files themselves and not links to some.
pub fn cached(dir: &Path, stamp: &str) -> Option<Thumbnails> {
    let is_file = |path: &Path| is_real(path, fs::Metadata::is_file);
    let complete = dir.join(COMPLETE_NAME);
    let poster = dir.join(POSTER_NAME);
    if !is_real(dir, fs::Metadata::is_dir) || !is_file(&complete) || !is_file(&poster) {
        return None;
    }
    let complete = fs::read_to_string(complete).ok()?;
    let mut lines = complete.lines();
    if lines.next() != Some(stamp) {
        return None;
    }
    let strip: Vec<PathBuf> = lines
        // INVARIANT: only names of strip frames are joined to the folder. The file could have
        // been changed by anyone, and a name like `../x` must not lead out of the folder.
        .filter(|name| is_strip_name(name))
        .map(|name| dir.join(name))
        .collect();
    strip
        .iter()
        .all(|frame| is_file(frame))
        .then_some(Thumbnails { poster, strip })
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (no real FFmpeg: `generate` runs a fake ffmpeg,
    //! a shell script that logs its niceness and arguments and prints, or does not print, a
    //! picture, so those scenarios are Unix only; `tests/thumbnail.rs` runs the real one):
    //!
    //! `frame_args`
    //! 1. One frame is read with a keyframe seek and written as a small JPEG: the whole list.
    //! 2. `-skip_frame nokey` and `-ss` come before `-i`, which makes the seek a keyframe seek:
    //!    positions of `-skip_frame`, `-ss` and `-i`, their values.
    //! 3. The time always has three decimals: the value after `-ss` for 0, 7, 62.5, 1/3, 2/3 and
    //!    7200.
    //! 4. A negative, NaN or infinite time is written as 0.000: the value after `-ss`.
    //! 5. The height goes into the scale filter, the width follows it: the value after `-vf`.
    //! 6. A source whose name looks like an option is still read through `file:`: the argument
    //!    after `-i`.
    //! 7. A relative or empty source is refused naming it: error variant, `path`.
    //! 8. A source that is not UTF-8 is refused (Unix only): error variant, `path`.
    //!
    //! `cached`
    //! 9. A complete entry is the poster and the listed strip files, in the listed order:
    //!    returned `Thumbnails`.
    //! 10. Without `complete`, without the poster, with a listed file missing, or without the
    //!     folder, there is no entry: `None`.
    //! 11. Names in `complete` that are not `strip-NN.jpg` are ignored and never lead outside
    //!     the folder: `strip` of the returned `Thumbnails`.
    //! 12. A `complete` that lists no frame is an entry with an empty strip: returned
    //!     `Thumbnails`.
    //! 28. An entry that is of another file is none, and neither is one that says nothing about
    //!     its file, as they were written once (issue #91): `None`.
    //!
    //! `generate` (fake ffmpeg)
    //! 13. A poster and 20 strip frames are made one after another and leave no `.part` file,
    //!     each with `frame_args` at `poster_time` / `strip_times` and the poster or strip
    //!     height, into a folder that is created; `complete` says which file it is and lists the strip files; `cached`
    //!     then returns the same: returned `Thumbnails`, arguments of every run in order, runs
    //!     that overlapped, file contents, lines of `complete`, `.part` files left, `cached()`.
    //! 14. Every run is niced by 10 (low priority): niceness each run reports.
    //! 15. A strip frame that fails or comes out empty is left out, and the
    //!     strip and `complete` list the others in order: `strip`, lines of `complete`.
    //! 16. A poster that fails, at its time and again at 0, is a failed job with FFmpeg's
    //!     complaint, and nothing is complete: error variant, `reason`, `complete` exists.
    //! 17. An unknown duration takes the poster at 0 and a strip of one frame at 0: arguments of
    //!     every run, returned `Thumbnails`, lines of `complete`.
    //! 18. A token cancelled before the start runs nothing and leaves nothing: `Ok(None)`, runs,
    //!     `complete` exists, `.part` files left.
    //! 19. A token cancelled while a strip frame is made ends the work within seconds; no later
    //!     frame is made, no `.part` file is left and nothing is complete: `Ok(None)`, time from
    //!     cancel to return, number of runs, `.part` files left, `complete` exists, `cached()`.
    //!
    //! `frame_args`, threads
    //! 20. The decoder and the encoder get one thread each: `-threads` once before `-i` and once
    //!     after it, both with the value 1.
    //!
    //! `generate`, poster retry (fake ffmpeg; it can act on the poster at one `-ss` time only)
    //! 21. A poster after the start that fails or comes out empty is taken again
    //!     at 0.000, and that one is the poster; the strip follows as usual: returned
    //!     `Thumbnails`, arguments of every run in order, poster contents, lines of `complete`,
    //!     `.part` files left.
    //! 22. When the poster at 0.000 is not made either, the error is that of the second try:
    //!     its complaint, or "wrote no picture" when it wrote none, whatever the first try did:
    //!     error variant, `reason`, number of runs, `complete` exists.
    //! 23. A poster that is already at 0 (unknown duration) is not tried again: error variant,
    //!     `reason`, number of runs.
    //! 24. A token cancelled while the poster is made gives `Ok(None)`, and no FFmpeg runs after
    //!     it: result, time from cancel to return, number of runs, `.part` files left,
    //!     `complete` exists. (A second try with the cancelled token would start nothing either,
    //!     so this guards the outcome, not the absence of the attempt.)
    //!
    //! Links planted in the cache (issue #89, Unix only)
    //! 25. Where a picture, its `.part` or `complete` is a link, the link is replaced and what it
    //!     points to stays as it was: returned `Thumbnails`, contents of the link's target, kind
    //!     of each file in the folder.
    //! 26. Where the folder, or the one it lies in, is a link, nothing is made: error variant,
    //!     entries of the link's target, number of runs.
    //! 27. An entry that is, lies in or consists of links is no entry: `cached()`.
    //!
    //! Not covered here: a frame that times out (poster: failed job; strip: the strip ends, the
    //! frames before it kept). `FRAME_TIME_LIMIT` is 30 seconds and private, so a test would
    //! wait 30 seconds per timeout; `run_within` itself is covered in `job.rs`.

    use super::*;
    use crate::error::FfmpegError;
    // The scenarios with a fake ffmpeg are Unix only, and so are the imports and helpers that
    // only they use: on Windows those would be flagged as unused.
    #[cfg(unix)]
    use crate::job::CancelToken;
    use std::fs;
    use std::path::{Path, PathBuf};
    #[cfg(unix)]
    use vc_core::preview::{poster_time, strip_times, POSTER_HEIGHT, STRIP_FRAMES, STRIP_HEIGHT};

    /// `path` as an absolute path on this platform: as is, or on drive `C:` on Windows.
    fn absolute(path: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!("C:{}", path.replace('/', "\\")))
        } else {
            PathBuf::from(path)
        }
    }

    fn file_arg(path: &Path) -> String {
        format!("file:{}", path.to_str().unwrap())
    }

    fn args_for(time: f64, height: u32) -> Vec<String> {
        frame_args(&absolute("/videos/film.mkv"), time, height)
            .unwrap_or_else(|error| panic!("{error}"))
    }

    fn position(args: &[String], word: &str) -> usize {
        args.iter()
            .position(|arg| arg == word)
            .unwrap_or_else(|| panic!("{word} missing in {args:?}"))
    }

    fn value_after(args: &[String], word: &str) -> String {
        args[position(args, word) + 1].clone()
    }

    /// The names of the strip files `indexes` stands for: `strip-00.jpg` …
    #[cfg(unix)]
    fn strip_names(indexes: impl IntoIterator<Item = usize>) -> Vec<String> {
        indexes
            .into_iter()
            .map(|index| format!("strip-{index:02}.jpg"))
            .collect()
    }

    /// What the tests call the file the pictures are of.
    const STAMP: &str = "12 34 \"/videos/film.mkv\"";

    /// The names in `dir/complete`, or `None` when there is no such file.
    #[cfg(unix)]
    fn complete_lines(dir: &Path) -> Option<Vec<String>> {
        let text = fs::read_to_string(dir.join("complete")).ok()?;
        let mut lines = text.lines().map(str::to_owned);
        assert_eq!(lines.next().as_deref(), Some(STAMP));
        Some(lines.collect())
    }

    /// The names of the `.part` files in `dir`; none when there is no `dir`.
    #[cfg(unix)]
    fn part_files(dir: &Path) -> Vec<String> {
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        entries
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".part"))
            .collect()
    }

    // ----- frame_args -----

    #[test]
    fn a_frame_is_read_with_a_keyframe_seek_and_written_as_a_small_jpeg() {
        let source = absolute("/videos/film.mkv");

        let args = frame_args(&source, 7.0, 90).unwrap();

        let input = file_arg(&source);
        #[rustfmt::skip] // one option and its value per line
        let expected = [
            "-hide_banner",
            "-nostdin",
            "-v", "error",
            "-threads", "1",
            "-skip_frame", "nokey",
            "-ss", "7.000",
            "-i", &input,
            "-map", "0:V:0",
            "-an",
            "-sn",
            "-dn",
            "-frames:v", "1",
            "-vf", "scale=-2:90",
            "-q:v", "5",
            "-threads", "1",
            "-f", "mjpeg",
            "pipe:1",
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn the_seek_and_the_keyframe_skip_come_before_the_input() {
        let args = args_for(7.0, 90);

        let input = position(&args, "-i");
        assert!(position(&args, "-ss") < input, "{args:?}");
        assert!(position(&args, "-skip_frame") < input, "{args:?}");
        assert_eq!(value_after(&args, "-ss"), "7.000");
        assert_eq!(value_after(&args, "-skip_frame"), "nokey");
    }

    #[test]
    fn the_decoder_and_the_encoder_get_one_thread_each() {
        let args = args_for(7.0, 90);

        let input = position(&args, "-i");
        let threads: Vec<usize> = args
            .iter()
            .enumerate()
            .filter(|(_, arg)| *arg == "-threads")
            .map(|(at, _)| at)
            .collect();
        assert_eq!(threads.len(), 2, "{args:?}");
        assert!(threads[0] < input, "no -threads for the decoder: {args:?}");
        assert!(threads[1] > input, "no -threads for the encoder: {args:?}");
        for at in threads {
            assert_eq!(args[at + 1], "1", "{args:?}");
        }
    }

    #[test]
    fn the_time_always_has_three_decimals() {
        for (time, text) in [
            (0.0, "0.000"),
            (7.0, "7.000"),
            (62.5, "62.500"),
            (1.0 / 3.0, "0.333"),
            (2.0 / 3.0, "0.667"),
            (7200.0, "7200.000"),
        ] {
            assert_eq!(value_after(&args_for(time, 90), "-ss"), text, "{time}");
        }
    }

    #[test]
    fn a_negative_nan_or_infinite_time_is_written_as_0() {
        for time in [-1.0, -0.001, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(value_after(&args_for(time, 90), "-ss"), "0.000", "{time}");
        }
    }

    #[test]
    fn the_height_goes_into_the_scale_filter() {
        assert_eq!(value_after(&args_for(1.0, 180), "-vf"), "scale=-2:180");
        assert_eq!(value_after(&args_for(1.0, 90), "-vf"), "scale=-2:90");
    }

    #[test]
    fn a_name_that_looks_like_an_option_is_still_a_file() {
        let source = absolute("/videos/-version.mp4");

        let args = frame_args(&source, 1.0, 90).unwrap();

        assert_eq!(value_after(&args, "-i"), file_arg(&source));
    }

    #[test]
    fn a_relative_or_empty_path_is_refused_naming_it() {
        for name in ["film.mkv", "-version", ""] {
            let relative = Path::new(name);

            let error = frame_args(relative, 1.0, 90).expect_err("relative source");

            assert!(
                matches!(&error, FfmpegError::InvalidPath { path } if path == relative),
                "{name:?}: {error:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_utf8_is_refused() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let bad = Path::new(OsStr::from_bytes(b"/videos/\xFFfilm.mkv"));

        let error = frame_args(bad, 1.0, 90).expect_err("non-UTF-8 source");

        assert!(
            matches!(&error, FfmpegError::InvalidPath { path } if path == bad),
            "{error:?}"
        );
    }

    // ----- cached -----

    /// A folder with `poster.jpg`, the strip files `strips` and a `complete` listing `listed`.
    fn cache_entry(strips: &[&str], listed: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("poster.jpg"), b"poster").unwrap();
        for name in strips {
            fs::write(dir.path().join(name), b"frame").unwrap();
        }
        fs::write(dir.path().join("complete"), format!("{STAMP}\n{listed}")).unwrap();
        dir
    }

    #[test]
    fn a_complete_entry_is_the_poster_and_the_listed_strip_in_the_listed_order() {
        let dir = cache_entry(
            &["strip-00.jpg", "strip-01.jpg", "strip-02.jpg"],
            "strip-02.jpg\nstrip-00.jpg\nstrip-01.jpg\n",
        );
        let at = dir.path();

        let found = cached(at, STAMP);

        assert_eq!(
            found,
            Some(Thumbnails {
                poster: at.join("poster.jpg"),
                strip: vec![
                    at.join("strip-02.jpg"),
                    at.join("strip-00.jpg"),
                    at.join("strip-01.jpg")
                ],
            })
        );
    }

    #[test]
    fn without_complete_poster_a_listed_file_or_the_folder_there_is_no_entry() {
        let strips = ["strip-00.jpg", "strip-01.jpg"];
        let listed = "strip-00.jpg\nstrip-01.jpg\n";

        let no_complete = cache_entry(&strips, listed);
        fs::remove_file(no_complete.path().join("complete")).unwrap();
        let no_poster = cache_entry(&strips, listed);
        fs::remove_file(no_poster.path().join("poster.jpg")).unwrap();
        let listed_missing = cache_entry(&strips, "strip-00.jpg\nstrip-01.jpg\nstrip-02.jpg\n");
        let gone = tempfile::tempdir().unwrap();

        assert_eq!(cached(no_complete.path(), STAMP), None, "no complete");
        assert_eq!(cached(no_poster.path(), STAMP), None, "no poster");
        assert_eq!(
            cached(listed_missing.path(), STAMP),
            None,
            "strip-02.jpg is missing"
        );
        assert_eq!(
            cached(&gone.path().join("thumbs").join("0123456789abcdef"), STAMP),
            None
        );
    }

    #[test]
    fn names_that_are_not_strip_files_are_ignored_and_never_lead_outside() {
        // The entry sits in `outside`, next to files that a name in `complete` could reach.
        let outside = tempfile::tempdir().unwrap();
        let entry = outside.path().join("0123456789abcdef");
        let sub = entry.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(outside.path().join("strip-50.jpg"), b"not of this entry").unwrap();
        fs::write(outside.path().join("elsewhere.jpg"), b"not of this entry").unwrap();
        fs::write(sub.join("strip-00.jpg"), b"nested").unwrap();
        fs::write(entry.join("poster.jpg"), b"poster").unwrap();
        // Each of these names a file that exists, so only the name can be why it is left out.
        let odd = [
            "strip-1.jpg",
            "strip-001.jpg",
            "strip-ab.jpg",
            "strip-00.jpg.part",
            "strip-00.png",
            "notes.txt",
        ];
        for name in odd.iter().chain(&["strip-00.jpg"]) {
            fs::write(entry.join(name), b"frame").unwrap();
        }
        let mut listed: Vec<String> = odd.iter().map(|name| (*name).to_owned()).collect();
        listed.extend(
            [
                "",
                "poster.jpg",
                "complete",
                "../strip-50.jpg",
                "../elsewhere.jpg",
                "sub/strip-00.jpg",
                outside.path().join("elsewhere.jpg").to_str().unwrap(),
                "strip-00.jpg",
            ]
            .map(str::to_owned),
        );
        listed.insert(0, STAMP.to_owned());
        fs::write(entry.join("complete"), listed.join("\n")).unwrap();

        let found = cached(&entry, STAMP).expect("an entry: the odd names do not count");

        assert_eq!(found.poster, entry.join("poster.jpg"));
        assert_eq!(found.strip, vec![entry.join("strip-00.jpg")]);
    }

    #[test]
    fn a_complete_entry_without_frames_has_an_empty_strip() {
        let dir = cache_entry(&[], "");

        let found = cached(dir.path(), STAMP);

        assert_eq!(
            found,
            Some(Thumbnails {
                poster: dir.path().join("poster.jpg"),
                strip: Vec::new(),
            })
        );
    }

    #[test]
    fn an_entry_of_another_file_is_none() {
        let dir = cache_entry(&["strip-00.jpg"], "strip-00.jpg");
        assert!(cached(dir.path(), STAMP).is_some(), "premise: an entry");

        assert_eq!(cached(dir.path(), "12 34 \"/videos/other.mkv\""), None);
        for nothing_said in ["strip-00.jpg", ""] {
            fs::write(dir.path().join("complete"), nothing_said).unwrap();
            assert_eq!(cached(dir.path(), STAMP), None, "{nothing_said:?}");
        }
    }

    // ----- generate, with a fake ffmpeg -----

    #[cfg(unix)]
    mod generate_with_a_fake_ffmpeg {
        use super::*;
        use std::os::unix::fs::{symlink, PermissionsExt};
        use std::process::Command;
        use std::sync::mpsc;
        use std::thread;
        use std::time::{Duration, Instant};
        use tempfile::TempDir;

        /// What the fake prints when nothing special is asked of it: the start of a JPEG.
        const FAKE_JPEG: &[u8] = b"\xFF\xD8\xFF\xE0fake";

        /// What the fake does instead for one picture.
        #[derive(Debug, Clone, Copy)]
        enum Act {
            /// Complains on stderr and exits with 1.
            Fail,
            /// Says this on stderr and exits with 1.
            Complain(&'static str),
            /// Prints [`FAKE_JPEG`] as for any other; to make an exception to a later act.
            Print,
            /// Prints nothing and exits with 0, as FFmpeg does when a seek finds no frame.
            Empty,
            /// Sleeps for 30 seconds.
            Hang,
        }

        struct Fake {
            /// Holds everything below; removed when the test ends.
            _dir: TempDir,
            program: PathBuf,
            log: PathBuf,
            overlaps: PathBuf,
            source: PathBuf,
            /// Where the thumbnails go; does not exist yet.
            out: PathBuf,
        }

        /// The run that makes the picture `name`, as the fake sees it: the value after `-vf`,
        /// `@` and the one after `-ss`. A strip frame is known by its time, as in a film of two
        /// hours; the poster counts at any time.
        fn run_of(name: &str) -> String {
            match name.strip_prefix("strip-") {
                Some(rest) => {
                    let index: usize = rest.trim_end_matches(".jpg").parse().unwrap();
                    let time = strip_times(Some(7200.0), STRIP_FRAMES)[index];
                    format!("scale=-2:{STRIP_HEIGHT}@{time:.3}")
                }
                None => format!("scale=-2:{POSTER_HEIGHT}@*"),
            }
        }

        /// A fake ffmpeg that acts as `acts` says for the pictures named there, and prints
        /// [`FAKE_JPEG`] for every other one. `poster.jpg@time` stands for the poster at that
        /// `-ss` value only. The first act that fits a run is the one done.
        fn fake(acts: &[(&str, Act)]) -> Fake {
            let dir = tempfile::tempdir().unwrap();
            let program = dir.path().join("fake-ffmpeg");
            let log = dir.path().join("runs.log");
            let overlaps = dir.path().join("overlaps.log");
            let lock = dir.path().join("running");
            let source = dir.path().join("film.mkv");
            fs::write(&source, b"not really a film").unwrap();
            let out = dir
                .path()
                .join("cache")
                .join("thumbs")
                .join("0123456789abcdef");

            let mut cases = String::new();
            for (key, act) in acts {
                let action = match act {
                    Act::Fail => "echo 'no frame at this time' >&2; exit 1".to_owned(),
                    Act::Complain(text) => format!("echo '{text}' >&2; exit 1"),
                    Act::Print => ":".to_owned(),
                    Act::Empty => "exit 0".to_owned(),
                    Act::Hang => "exec /bin/sleep 30".to_owned(),
                };
                let run = match key.split_once('@') {
                    Some((name, time)) => run_of(name).replace('*', time),
                    None => run_of(key),
                };
                cases.push_str(&format!("  {run}) {action} ;;\n"));
            }
            let script = format!(
                r#"#!/bin/sh
# A fake ffmpeg: logs its niceness and its arguments, then prints a picture or not.
log='{log}'
if mkdir '{lock}' 2>/dev/null; then trap "rmdir '{lock}'" EXIT; else echo overlap >> '{overlaps}'; fi
prev=; ss=; vf=
for arg in "$@"; do
  case "$prev" in -ss) ss="$arg" ;; -vf) vf="$arg" ;; esac
  prev="$arg"
done
echo "nice=$(ps -o nice= -p $$ | tr -d ' ')" >> "$log"
for arg in "$@"; do printf '%s\n' "$arg" >> "$log"; done
echo '--end--' >> "$log"
case "$vf@$ss" in
{cases}esac
printf '\377\330\377\340fake'
"#,
                log = log.display(),
                lock = lock.display(),
                overlaps = overlaps.display(),
            );
            fs::write(&program, script).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            Fake {
                _dir: dir,
                program,
                log,
                overlaps,
                source,
                out,
            }
        }

        /// One run of the fake: the niceness it ran at and its arguments.
        #[derive(Debug)]
        struct Run {
            nice: i32,
            args: Vec<String>,
        }

        /// The runs the fake logged, in order.
        fn runs(fake: &Fake) -> Vec<Run> {
            let Ok(text) = fs::read_to_string(&fake.log) else {
                return Vec::new();
            };
            let mut runs = Vec::new();
            let mut current: Option<Run> = None;
            for line in text.lines() {
                if let Some(nice) = line.strip_prefix("nice=") {
                    current = Some(Run {
                        nice: nice.parse().unwrap_or_else(|_| panic!("niceness {nice:?}")),
                        args: Vec::new(),
                    });
                } else if line == "--end--" {
                    runs.push(current.take().expect("a run ends before it began"));
                } else {
                    current
                        .as_mut()
                        .expect("an argument outside a run")
                        .args
                        .push(line.to_owned());
                }
            }
            runs
        }

        fn run_args(fake: &Fake) -> Vec<Vec<String>> {
            runs(fake).into_iter().map(|run| run.args).collect()
        }

        /// The arguments `generate` should run FFmpeg with, in order, for `duration`.
        fn expected_runs(fake: &Fake, duration: Option<f64>) -> Vec<Vec<String>> {
            let poster = frame_args(&fake.source, poster_time(duration), POSTER_HEIGHT);
            let strip = strip_times(duration, STRIP_FRAMES);
            let strip = strip
                .iter()
                .map(|time| frame_args(&fake.source, *time, STRIP_HEIGHT));
            [poster]
                .into_iter()
                .chain(strip)
                .map(Result::unwrap)
                .collect()
        }

        fn generated(fake: &Fake, duration: Option<f64>) -> Option<Thumbnails> {
            generate(
                &fake.program,
                &fake.source,
                duration,
                &fake.out,
                STAMP,
                &CancelToken::default(),
            )
            .unwrap_or_else(|error| panic!("{error}: {:?}", error.detail()))
        }

        fn thumbnails(fake: &Fake, strip: &[String]) -> Thumbnails {
            Thumbnails {
                poster: fake.out.join("poster.jpg"),
                strip: strip.iter().map(|name| fake.out.join(name)).collect(),
            }
        }

        fn own_niceness() -> i32 {
            let output = Command::new("ps")
                .args(["-o", "nice=", "-p", &std::process::id().to_string()])
                .output()
                .expect("ps could not be started");
            let text = String::from_utf8_lossy(&output.stdout);
            text.trim()
                .parse()
                .unwrap_or_else(|_| panic!("niceness {text:?}"))
        }

        #[test]
        fn makes_a_poster_and_20_strip_frames_one_after_another() {
            let fake = fake(&[]);

            let found = generated(&fake, Some(7200.0));

            let names = strip_names(0..20);
            assert_eq!(found, Some(thumbnails(&fake, &names)));
            assert_eq!(run_args(&fake), expected_runs(&fake, Some(7200.0)));
            assert!(!fake.overlaps.exists(), "two runs overlapped");
            assert_eq!(fs::read(fake.out.join("poster.jpg")).unwrap(), FAKE_JPEG);
            for name in &names {
                assert_eq!(fs::read(fake.out.join(name)).unwrap(), FAKE_JPEG, "{name}");
            }
            assert_eq!(complete_lines(&fake.out), Some(names));
            assert_eq!(part_files(&fake.out), Vec::<String>::new());
            assert_eq!(cached(&fake.out, STAMP), found);
        }

        #[test]
        fn every_run_is_niced_by_10() {
            let fake = fake(&[]);
            let expected = (own_niceness() + 10).min(19);

            generated(&fake, Some(60.0));

            let niceness: Vec<i32> = runs(&fake).iter().map(|run| run.nice).collect();
            assert_eq!(niceness, vec![expected; 21]);
        }

        #[test]
        fn a_strip_frame_that_fails_or_comes_out_empty_is_left_out() {
            let fake = fake(&[("strip-02.jpg", Act::Fail), ("strip-05.jpg", Act::Empty)]);

            let found = generated(&fake, Some(7200.0));

            let kept = strip_names((0..20).filter(|index| ![2, 5].contains(index)));
            assert_eq!(found, Some(thumbnails(&fake, &kept)));
            assert_eq!(complete_lines(&fake.out), Some(kept));
            // Every frame was tried.
            assert_eq!(run_args(&fake).len(), 21);
        }

        #[test]
        fn a_poster_that_fails_is_a_failed_job_and_nothing_is_complete() {
            let fake = fake(&[("poster.jpg", Act::Fail)]);

            let result = generate(
                &fake.program,
                &fake.source,
                Some(7200.0),
                &fake.out,
                STAMP,
                &CancelToken::default(),
            );

            match result {
                Err(FfmpegError::JobFailed { reason }) => {
                    assert_eq!(reason, "no frame at this time");
                }
                other => panic!("expected a failed job, got {other:?}"),
            }
            assert_eq!(complete_lines(&fake.out), None);
        }

        #[test]
        fn an_unknown_duration_takes_the_poster_and_one_strip_frame_at_0() {
            let fake = fake(&[]);

            let found = generated(&fake, None);

            assert_eq!(run_args(&fake), expected_runs(&fake, None));
            for args in run_args(&fake) {
                assert_eq!(value_after(&args, "-ss"), "0.000", "{args:?}");
            }
            let one = strip_names([0]);
            assert_eq!(found, Some(thumbnails(&fake, &one)));
            assert_eq!(complete_lines(&fake.out), Some(one));
        }

        #[test]
        fn a_token_cancelled_before_the_start_runs_nothing_and_leaves_nothing() {
            let fake = fake(&[]);
            let cancel = CancelToken::default();
            cancel.cancel();

            let result = generate(
                &fake.program,
                &fake.source,
                Some(7200.0),
                &fake.out,
                STAMP,
                &cancel,
            );

            assert!(matches!(result, Ok(None)), "{result:?}");
            assert_eq!(runs(&fake).len(), 0, "ffmpeg ran");
            assert_eq!(complete_lines(&fake.out), None);
            assert_eq!(part_files(&fake.out), Vec::<String>::new());
        }

        #[test]
        fn a_token_cancelled_while_a_frame_is_made_ends_the_work_and_leaves_no_part_file() {
            let fake = fake(&[("strip-03.jpg", Act::Hang)]);
            let cancel = CancelToken::default();
            let (sender, receiver) = mpsc::channel();
            let (program, source, out, token) = (
                fake.program.clone(),
                fake.source.clone(),
                fake.out.clone(),
                cancel.clone(),
            );
            thread::spawn(move || {
                let _ = sender.send(generate(
                    &program,
                    &source,
                    Some(7200.0),
                    &out,
                    STAMP,
                    &token,
                ));
            });
            // The poster and strip-00 to strip-02 are done; strip-03 hangs.
            let deadline = Instant::now() + Duration::from_secs(10);
            while runs(&fake).len() < 5 {
                assert!(Instant::now() < deadline, "strip-03 never started");
                thread::sleep(Duration::from_millis(10));
            }

            let cancelled_at = Instant::now();
            cancel.cancel();
            let result = receiver
                .recv_timeout(Duration::from_secs(10))
                .expect("generate did not return after cancel");

            assert!(matches!(result, Ok(None)), "{result:?}");
            let took = cancelled_at.elapsed();
            assert!(took < Duration::from_secs(3), "took {took:?}");
            assert_eq!(runs(&fake).len(), 5, "a frame was made after the cancel");
            assert_eq!(part_files(&fake.out), Vec::<String>::new());
            assert_eq!(complete_lines(&fake.out), None);
            assert_eq!(cached(&fake.out, STAMP), None);
        }

        // ----- generate, poster retry -----

        /// `generate` with the fake and a token nobody cancels, its result as it is.
        fn attempt(fake: &Fake, duration: Option<f64>) -> Result<Option<Thumbnails>, FfmpegError> {
            generate(
                &fake.program,
                &fake.source,
                duration,
                &fake.out,
                STAMP,
                &CancelToken::default(),
            )
        }

        fn failure_reason(result: Result<Option<Thumbnails>, FfmpegError>) -> String {
            match result {
                Err(FfmpegError::JobFailed { reason }) => reason,
                other => panic!("expected a failed job, got {other:?}"),
            }
        }

        #[test]
        fn a_poster_after_the_start_that_is_not_made_is_taken_again_at_0() {
            assert!(
                poster_time(Some(7200.0)) > 0.0,
                "premise: the poster is not at 0"
            );
            for act in [Act::Fail, Act::Empty] {
                let fake = fake(&[("poster.jpg@0.000", Act::Print), ("poster.jpg", act)]);

                let found = generated(&fake, Some(7200.0));

                let names = strip_names(0..20);
                assert_eq!(found, Some(thumbnails(&fake, &names)), "{act:?}");
                let mut expected = expected_runs(&fake, Some(7200.0));
                expected.insert(1, frame_args(&fake.source, 0.0, POSTER_HEIGHT).unwrap());
                assert_eq!(run_args(&fake), expected, "{act:?}");
                assert_eq!(
                    fs::read(fake.out.join("poster.jpg")).unwrap(),
                    FAKE_JPEG,
                    "{act:?}"
                );
                assert_eq!(complete_lines(&fake.out), Some(names), "{act:?}");
                assert_eq!(part_files(&fake.out), Vec::<String>::new(), "{act:?}");
            }
        }

        #[test]
        fn when_the_poster_at_0_is_not_made_either_the_error_is_that_of_the_second_try() {
            let no_picture = "FFmpeg wrote no picture for the poster frame.";
            let at_start = "nothing at the start";
            let cases = [
                (Act::Fail, Act::Complain(at_start), at_start),
                (Act::Empty, Act::Complain(at_start), at_start),
                (Act::Fail, Act::Empty, no_picture),
            ];
            for (first, second, reason) in cases {
                let fake = fake(&[("poster.jpg@0.000", second), ("poster.jpg", first)]);

                let result = attempt(&fake, Some(7200.0));

                let case = format!("{first:?}, then {second:?}");
                assert_eq!(failure_reason(result), reason, "{case}");
                assert_eq!(run_args(&fake).len(), 2, "{case}");
                assert_eq!(complete_lines(&fake.out), None, "{case}");
            }
        }

        #[test]
        fn a_poster_already_at_0_is_not_tried_again() {
            assert_eq!(poster_time(None), 0.0, "premise: the poster is at 0");
            let fake = fake(&[("poster.jpg", Act::Fail)]);

            let result = attempt(&fake, None);

            assert_eq!(failure_reason(result), "no frame at this time");
            assert_eq!(run_args(&fake).len(), 1, "the poster was tried again");
        }

        #[test]
        fn a_token_cancelled_while_the_poster_is_made_gives_nothing_and_runs_nothing_after() {
            let fake = fake(&[("poster.jpg", Act::Hang)]);
            let cancel = CancelToken::default();
            let (sender, receiver) = mpsc::channel();
            let (program, source, out, token) = (
                fake.program.clone(),
                fake.source.clone(),
                fake.out.clone(),
                cancel.clone(),
            );
            thread::spawn(move || {
                let _ = sender.send(generate(
                    &program,
                    &source,
                    Some(7200.0),
                    &out,
                    STAMP,
                    &token,
                ));
            });
            let deadline = Instant::now() + Duration::from_secs(10);
            while runs(&fake).is_empty() {
                assert!(Instant::now() < deadline, "the poster never started");
                thread::sleep(Duration::from_millis(10));
            }

            let cancelled_at = Instant::now();
            cancel.cancel();
            let result = receiver
                .recv_timeout(Duration::from_secs(10))
                .expect("generate did not return after cancel");

            assert!(matches!(result, Ok(None)), "{result:?}");
            let took = cancelled_at.elapsed();
            assert!(took < Duration::from_secs(3), "took {took:?}");
            assert_eq!(runs(&fake).len(), 1, "ffmpeg ran after the cancel");
            assert_eq!(part_files(&fake.out), Vec::<String>::new());
            assert_eq!(complete_lines(&fake.out), None);
        }

        // ----- links planted in the cache -----

        #[test]
        fn a_planted_link_is_replaced_and_not_written_through() {
            let planted = ["poster.jpg", "strip-03.jpg", "complete"];
            let links = planted
                .iter()
                .flat_map(|name| [(*name).to_owned(), format!("{name}.part")]);
            for link in links {
                let fake = fake(&[]);
                let precious = fake.source.with_file_name("precious.txt");
                fs::write(&precious, "precious").unwrap();
                fs::create_dir_all(&fake.out).unwrap();
                symlink(&precious, fake.out.join(&link)).unwrap();

                let found = generated(&fake, Some(7200.0));

                assert_eq!(
                    found,
                    Some(thumbnails(&fake, &strip_names(0..20))),
                    "{link}"
                );
                assert_eq!(fs::read_to_string(&precious).unwrap(), "precious", "{link}");
                for entry in fs::read_dir(&fake.out).unwrap() {
                    let entry = entry.unwrap();
                    assert!(entry.file_type().unwrap().is_file(), "{link}: {entry:?}");
                }
                assert_eq!(cached(&fake.out, STAMP), found, "{link}");
            }
        }

        #[test]
        fn nothing_is_made_where_the_folder_or_the_one_around_it_is_a_link() {
            for depth in 0..2 {
                let fake = fake(&[]);
                let elsewhere = fake.source.with_file_name("elsewhere");
                fs::create_dir(&elsewhere).unwrap();
                let link = fake.out.ancestors().nth(depth).unwrap();
                fs::create_dir_all(link.parent().unwrap()).unwrap();
                symlink(&elsewhere, link).unwrap();

                let result = attempt(&fake, Some(7200.0));

                assert!(
                    matches!(result, Err(FfmpegError::Io { .. })),
                    "{link:?}: {result:?}"
                );
                assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0, "{link:?}");
                assert_eq!(runs(&fake).len(), 0, "{link:?}");
            }
        }

        #[test]
        fn an_entry_with_a_link_in_it_is_no_entry() {
            for link in ["", "poster.jpg", "strip-00.jpg", "complete"] {
                let fake = fake(&[]);
                generated(&fake, None).expect("not cancelled");
                assert!(cached(&fake.out, STAMP).is_some(), "premise: an entry");
                let at = match link {
                    "" => fake.out.clone(),
                    name => fake.out.join(name),
                };
                let moved = fake.source.with_file_name("moved");
                fs::rename(&at, &moved).unwrap();
                symlink(&moved, &at).unwrap();

                assert_eq!(cached(&fake.out, STAMP), None, "{link:?}");
            }
        }
    }
}
