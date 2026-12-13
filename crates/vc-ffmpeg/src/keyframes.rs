//! Where the keyframes of a file are: the times a cut can start without encoding (ADR 0005).
//!
//! ffprobe lists the packets of the video stream with their flags. Only the container is read,
//! nothing is decoded, so even a long film is listed in seconds. The list is cached per file,
//! like thumbnails, because the editor asks for it every time the file is opened.

use std::path::Path;

use crate::cache;
use crate::error::FfmpegError;
use crate::input::input_arguments;
use crate::job::{self, CancelToken, JobEnd, Priority};

/// The file in a cache folder that holds the keyframe times: the stamp of the source on its first
/// line, then one time in seconds per line.
pub const KEYFRAMES_NAME: &str = "keyframes.txt";

/// The ffprobe arguments that print the time and flags of every packet of stream `stream` of
/// `source`, one `<time>,<flags>` line each.
///
/// `source` must be absolute and valid UTF-8, or this is [`FfmpegError::InvalidPath`].
pub fn keyframe_args(source: &Path, stream: u32) -> Result<Vec<String>, FfmpegError> {
    let input = input_arguments(source)?;
    let mut args: Vec<String> = [
        "-v",
        "error",
        "-select_streams",
        &stream.to_string(),
        // Packets, not frames: the flags are in the container, so nothing is decoded.
        "-show_entries",
        "packet=pts_time,flags",
        "-of",
        "csv=p=0",
    ]
    .map(str::to_owned)
    .into();
    args.extend(input);
    Ok(args)
}

/// The time of the packet on `line` of ffprobe's output, if it is a keyframe. `None` for any
/// other packet, and for a line without a usable time.
pub fn parse_line(line: &str) -> Option<f64> {
    let (time, flags) = line.trim_end().split_once(',')?;
    if !flags.starts_with('K') {
        return None;
    }
    time.parse::<f64>().ok().filter(|time| time.is_finite())
}

/// Lists the keyframes of stream `stream` of `source` with `ffprobe`, as seconds from
/// `start`, the time the file starts at. Sorted, each time once. `Ok(None)` when `cancel` was
/// set.
pub fn read(
    ffprobe: &Path,
    source: &Path,
    stream: u32,
    start: f64,
    cancel: &CancelToken,
) -> Result<Option<Vec<f64>>, FfmpegError> {
    let args = keyframe_args(source, stream)?;
    let mut times = Vec::new();
    // Line by line: a long film has a packet line per frame, far more than is worth keeping.
    let mut on_line = |line: &str| times.extend(parse_line(line).map(|time| time - start));
    match job::run_with_output(ffprobe, &args, Priority::Low, cancel, &mut on_line)? {
        JobEnd::Finished => {}
        JobEnd::Cancelled => return Ok(None),
        // `run_with_output` sets no time limit.
        JobEnd::TimedOut => {
            return Err(FfmpegError::JobFailed {
                reason: "ffprobe took too long to list the keyframes.".to_owned(),
            })
        }
    }
    // Packets come in decoding order, which B-frames make differ from the order of their times.
    times.sort_by(f64::total_cmp);
    times.dedup();
    Ok(Some(times))
}

/// The keyframes cached in `dir` for the file that `stamp` says
/// ([`vc_core::preview::source_stamp`]). `None` when there are none, or they are of another file.
pub fn cached(dir: &Path, stamp: &str) -> Option<Vec<f64>> {
    let text = cache::read_text_within(&dir.join(KEYFRAMES_NAME), MAX_CACHE_BYTES)?;
    let mut lines = text.lines();
    if lines.next() != Some(stamp) {
        return None;
    }
    // One line that is no number means the file is damaged: none of it is used.
    lines
        .map(|line| line.parse::<f64>().ok().filter(|time| time.is_finite()))
        .collect()
}

/// The most that is read of a cached list: a keyframe every half second for a day, with room.
const MAX_CACHE_BYTES: u64 = 4 * 1024 * 1024;

/// The keyframes of `source`: from `dir` when [`cached`] has them, otherwise [`read`] and stored
/// there. `Ok(None)` when `cancel` was set; nothing is stored then.
pub fn make(
    ffprobe: &Path,
    source: &Path,
    stream: u32,
    start: f64,
    dir: &Path,
    stamp: &str,
    cancel: &CancelToken,
) -> Result<Option<Vec<f64>>, FfmpegError> {
    if let Some(found) = cached(dir, stamp) {
        return Ok(Some(found));
    }
    let Some(times) = read(ffprobe, source, stream, start, cancel)? else {
        return Ok(None);
    };
    // Its own: this folder, the one of all keyframe lists, and the app's cache folder around it.
    cache::create_folder(dir, 3).map_err(|source| FfmpegError::Io {
        context: format!("Could not create the keyframes folder {}", dir.display()),
        source,
    })?;
    let mut text = String::from(stamp);
    for time in &times {
        text.push('\n');
        text.push_str(&time.to_string());
    }
    cache::store(&dir.join(KEYFRAMES_NAME), text.as_bytes())?;
    Ok(Some(times))
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (no real ffprobe: `make` only gets a path where
    //! there is none, so it fails as soon as it runs one; `tests/keyframes.rs` runs the real one):
    //!
    //! `keyframe_args`
    //! 1. The packets of one stream are listed as `<time>,<flags>` lines, the file read through
    //!    `file:`: the whole list, the value after `-select_streams` for streams 0 and 3.
    //! 2. A relative or empty source is refused naming it: error variant, `path`.
    //!
    //! `parse_line`
    //! 3. A keyframe line gives its time, a line of any other packet none: returned time.
    //! 4. A line without a usable time (empty, no comma, `N/A`, `inf`, `nan`) gives none:
    //!    returned value.
    //! 5. A negative time is kept, for `read` to deal with: returned time.
    //! 6. Trailing white space and a carriage return are tolerated: returned time.
    //!
    //! `cached`
    //! 7. A `keyframes.txt` that starts with the stamp gives the times after it, in order:
    //!    returned times.
    //! 8. One of another file, a missing one, and one with a line that is no finite number give
    //!    none: `None`.
    //! 9. A link in the place of `keyframes.txt` is not followed (Unix only): `None`.
    //!
    //! `make`
    //! 10. Cached keyframes are returned without running ffprobe: returned times.
    //! 11. A cancelled token without a cache gives nothing and stores nothing: `Ok(None)`,
    //!     `keyframes.txt` exists.
    //! 12. An ffprobe that cannot be run, without a cache, is an error and stores nothing:
    //!     `is_err()`, `keyframes.txt` exists.

    use super::*;
    use std::fs;
    use std::path::PathBuf;

    /// `path` as an absolute path on this platform: as is, or on drive `C:` on Windows.
    fn absolute(path: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!("C:{}", path.replace('/', "\\")))
        } else {
            PathBuf::from(path)
        }
    }

    /// What the tests call the file the keyframes are of.
    const STAMP: &str = "12 34 \"/videos/film.mkv\"";

    /// A path where there is no ffprobe.
    fn no_ffprobe() -> PathBuf {
        absolute("/nonexistent/vc-test/ffprobe")
    }

    /// A folder whose `keyframes.txt` holds `text`.
    fn cache_with(text: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(KEYFRAMES_NAME), text).unwrap();
        dir
    }

    // ----- keyframe_args -----

    #[test]
    fn the_packets_of_one_stream_are_listed_with_time_and_flags() {
        let source = absolute("/videos/film.mkv");

        let args = keyframe_args(&source, 0).unwrap();

        let input = format!("file:{}", source.to_str().unwrap());
        #[rustfmt::skip] // one option and its value per line
        let expected = [
            "-v", "error",
            "-select_streams", "0",
            "-show_entries", "packet=pts_time,flags",
            "-of", "csv=p=0",
            "-protocol_whitelist", "file",
            "-i", &input,
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn the_stream_is_selected_by_its_absolute_index() {
        let args = keyframe_args(&absolute("/videos/film.mkv"), 3).unwrap();

        let at = args
            .iter()
            .position(|arg| arg == "-select_streams")
            .unwrap_or_else(|| panic!("-select_streams missing in {args:?}"));
        assert_eq!(args[at + 1], "3", "{args:?}");
    }

    #[test]
    fn a_relative_or_empty_path_is_refused_naming_it() {
        for name in ["film.mkv", "-version", ""] {
            let relative = Path::new(name);

            let error = keyframe_args(relative, 0).expect_err("relative source");

            assert!(
                matches!(&error, FfmpegError::InvalidPath { path } if path == relative),
                "{name:?}: {error:?}"
            );
        }
    }

    // ----- parse_line -----

    #[test]
    fn a_keyframe_line_gives_its_time_and_other_packets_none() {
        assert_eq!(parse_line("1.000000,K__"), Some(1.0));
        assert_eq!(parse_line("2.5,K_"), Some(2.5));
        assert_eq!(parse_line("0.040000,___"), None);
    }

    #[test]
    fn a_line_without_a_usable_time_gives_none() {
        for line in ["N/A,K__", "", "garbage", "inf,K__", "nan,K__"] {
            assert_eq!(parse_line(line), None, "{line:?}");
        }
    }

    #[test]
    fn a_negative_time_is_kept() {
        assert_eq!(parse_line("-0.080000,K__"), Some(-0.08));
    }

    #[test]
    fn trailing_white_space_and_a_carriage_return_are_tolerated() {
        for line in ["1.000000,K__\r", "1.000000,K__ ", "1.000000,K__\t\r"] {
            assert_eq!(parse_line(line), Some(1.0), "{line:?}");
        }
    }

    // ----- cached -----

    #[test]
    fn a_cache_with_the_stamp_gives_the_times_after_it() {
        let dir = cache_with(&format!("{STAMP}\n0\n1\n2.5\n"));

        assert_eq!(cached(dir.path(), STAMP), Some(vec![0.0, 1.0, 2.5]));
    }

    #[test]
    fn a_cache_of_another_file_a_missing_or_a_damaged_one_gives_none() {
        let other = cache_with("12 34 \"/videos/other.mkv\"\n0\n1\n");
        let missing = tempfile::tempdir().unwrap();
        let damaged = ["0\nabc\n", "0\ninf\n", "0\nNaN\n", "0\n\n1\n"]
            .map(|times| (times, cache_with(&format!("{STAMP}\n{times}"))));

        assert_eq!(cached(other.path(), STAMP), None, "another file");
        assert_eq!(cached(missing.path(), STAMP), None, "no keyframes.txt");
        for (times, dir) in &damaged {
            assert_eq!(cached(dir.path(), STAMP), None, "{times:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_place_of_the_cache_file_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = dir.path().join("elsewhere.txt");
        fs::write(&elsewhere, format!("{STAMP}\n0\n1\n")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.path().join(KEYFRAMES_NAME)).unwrap();

        assert_eq!(cached(dir.path(), STAMP), None);
    }

    // ----- make -----

    #[test]
    fn cached_keyframes_are_returned_without_running_ffprobe() {
        let dir = cache_with(&format!("{STAMP}\n0\n1\n2\n"));

        let found = make(
            &no_ffprobe(),
            &absolute("/videos/film.mkv"),
            0,
            0.0,
            dir.path(),
            STAMP,
            &CancelToken::default(),
        );

        assert_eq!(
            found.unwrap_or_else(|error| panic!("{error}")),
            Some(vec![0.0, 1.0, 2.0])
        );
    }

    #[test]
    fn a_cancelled_token_without_a_cache_gives_nothing_and_stores_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = CancelToken::default();
        cancel.cancel();

        let result = make(
            &no_ffprobe(),
            &absolute("/videos/film.mkv"),
            0,
            0.0,
            dir.path(),
            STAMP,
            &cancel,
        );

        assert!(matches!(result, Ok(None)), "{result:?}");
        assert!(!dir.path().join(KEYFRAMES_NAME).exists());
    }

    #[test]
    fn an_ffprobe_that_cannot_be_run_is_an_error_and_stores_nothing() {
        let dir = tempfile::tempdir().unwrap();

        let result = make(
            &no_ffprobe(),
            &absolute("/videos/film.mkv"),
            0,
            0.0,
            dir.path(),
            STAMP,
            &CancelToken::default(),
        );

        assert!(result.is_err(), "{result:?}");
        assert!(!dir.path().join(KEYFRAMES_NAME).exists());
    }
}
