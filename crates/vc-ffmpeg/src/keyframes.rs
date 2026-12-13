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
    // EXTERNAL: ffprobe writes the flags as letters, `_` where one is unset; `K` (key) is first.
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
/// there. `Ok(None)` when `cancel` was set; nothing is stored then. A list that cannot be stored
/// is still returned.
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
    // The cache only saves the next listing. A list that cannot be stored is still the answer:
    // the editor and an export may list the same file at once, and one of the two stores
    // fails when the other replaces its part file.
    let _ = store(dir, stamp, &times);
    Ok(Some(times))
}

/// Stores `times` in `dir` after `stamp`, unless the list is longer than [`cached`] reads.
fn store(dir: &Path, stamp: &str, times: &[f64]) -> Result<(), FfmpegError> {
    let mut text = String::from(stamp);
    for time in times {
        text.push('\n');
        text.push_str(&time.to_string());
    }
    // A list longer than `cached` reads would never be used; it is listed again next time.
    if text.len() as u64 > MAX_CACHE_BYTES {
        return Ok(());
    }
    // Its own: this folder, the one of all keyframe lists, and the app's cache folder around it.
    cache::create_folder(dir, 3).map_err(|source| FfmpegError::Io {
        context: format!("Could not create the keyframes folder {}", dir.display()),
        source,
    })?;
    cache::store(&dir.join(KEYFRAMES_NAME), text.as_bytes())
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
    //!
    //! Size rule (`MAX_CACHE_BYTES`)
    //! 13. A valid `keyframes.txt` longer than the most that is read gives none: `None`.
    //! 14. `make` with a fake ffprobe (a shell script, Unix only) stores a short list after the
    //!     stamp, from `start` on: returned times, contents of `keyframes.txt`.
    //! 15. A list too long to store is returned but not stored: returned times (count, first,
    //!     last), `keyframes.txt` exists.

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

    // ----- size rule -----

    #[test]
    fn a_cache_longer_than_the_most_that_is_read_gives_none() {
        // Every line a valid time: only the length makes it unusable.
        let mut text = format!("{STAMP}\n");
        while text.len() as u64 <= MAX_CACHE_BYTES {
            text.push_str("1234.5\n");
        }
        let dir = cache_with(&text);

        assert_eq!(cached(dir.path(), STAMP), None);
    }

    #[cfg(unix)]
    mod make_with_a_fake_ffprobe {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        /// A folder with a fake ffprobe that ignores its arguments and runs `act`, and the
        /// cache folder `cache` in it, which `make` creates.
        struct Fake {
            dir: tempfile::TempDir,
            program: PathBuf,
        }

        impl Fake {
            fn new(act: &str) -> Self {
                let dir = tempfile::tempdir().unwrap();
                let program = dir.path().join("fake-ffprobe");
                fs::write(&program, format!("#!/bin/sh\n{act}\n")).unwrap();
                fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
                Self { dir, program }
            }

            fn cache(&self) -> PathBuf {
                self.dir.path().join("cache")
            }

            fn make(&self, start: f64) -> Option<Vec<f64>> {
                make(
                    &self.program,
                    &absolute("/videos/film.mkv"),
                    0,
                    start,
                    &self.cache(),
                    STAMP,
                    &CancelToken::default(),
                )
                .unwrap_or_else(|error| panic!("{error}"))
            }
        }

        #[test]
        fn a_list_that_cannot_be_stored_is_still_returned() {
            let fake = Fake::new("printf '1.5,K__\\n2.5,K__\\n'");
            // The cache folder cannot be made: a file has its name. The same goes for a store
            // that loses to another writer of the same list.
            fs::write(fake.cache(), "in the way").unwrap();

            let times = fake.make(0.5);

            assert_eq!(times, Some(vec![1.0, 2.0]));
        }

        #[test]
        fn a_short_list_is_stored_after_the_stamp() {
            let fake = Fake::new("printf '1.5,K__\\n1.54,___\\n2.5,K__\\n3.5,K_\\n'");

            let times = fake.make(0.5);

            assert_eq!(times, Some(vec![1.0, 2.0, 3.0]));
            let stored = fs::read_to_string(fake.cache().join(KEYFRAMES_NAME)).unwrap();
            assert_eq!(stored, format!("{STAMP}\n1\n2\n3"));
        }

        #[test]
        fn a_list_too_long_to_store_is_returned_but_not_stored() {
            // 600 000 keyframes, most of them 9 bytes a stored line (`123456.5`): about 4.5 MB,
            // more than 4 MiB.
            let fake =
                Fake::new("awk 'BEGIN { for (i = 0; i < 600000; i++) printf \"%d.5,K__\\n\", i }'");

            let times = fake.make(0.0).expect("not cancelled");

            assert_eq!(times.len(), 600_000);
            assert_eq!(times.first(), Some(&0.5));
            assert_eq!(times.last(), Some(&599_999.5));
            assert!(!fake.cache().join(KEYFRAMES_NAME).exists());
        }
    }
}
