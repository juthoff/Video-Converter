//! Thumbnails for the Library: where they are cached, and what the UI is told about them.
//!
//! The pictures are made on the preview worker (see `lib.rs`) and reach the UI as events
//! that carry file paths; the UI loads the files through the `media` scheme (`media_scheme.rs`).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use vc_core::preview::{cache_key, source_stamp};
use vc_ffmpeg::job::CancelToken;
use vc_ffmpeg::thumbnail::{cached, generate, Thumbnails};

use crate::error::CommandError;

/// The event that says a file's thumbnails are there. Its payload is [`ThumbnailsReady`].
pub const READY_EVENT: &str = "thumbnails://ready";

/// The event that says a file's thumbnails could not be made. Its payload is
/// [`ThumbnailsFailed`].
pub const FAILED_EVENT: &str = "thumbnails://failed";

/// The folder of the app's cache directory that holds all thumbnails. `media_scheme.rs` serves
/// the pictures in it by the same name.
const THUMBS_DIR: &str = "thumbs";

/// Mirrored in `onThumbnails` in `ui/src/backend.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbnailsReady {
    /// The source file, as the UI named it.
    pub path: String,
    /// Paths of picture files in the cache.
    pub poster: String,
    pub strip: Vec<String>,
}

/// Mirrored in `onThumbnails` in `ui/src/backend.ts`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbnailsFailed {
    pub path: String,
    pub error: CommandError,
}

/// The cache folder for the thumbnails of `source`, named after its path, size and
/// modification time: a file that changed gets a new folder.
pub fn thumbs_dir(cache_dir: &Path, source: &Path) -> Result<PathBuf, CommandError> {
    Ok(cache_dir.join(THUMBS_DIR).join(source_key(source)?))
}

/// The name everything cached for `source` goes by: its `vc_core::preview::cache_key`.
pub(crate) fn source_key(source: &Path) -> Result<String, CommandError> {
    identify(source, cache_key)
}

/// What is noted with everything cached for `source`, since two files may go by the same key:
/// its `vc_core::preview::source_stamp`.
pub(crate) fn stamp_of(source: &Path) -> Result<String, CommandError> {
    identify(source, source_stamp)
}

/// What `name` makes of the path, size and modification time (in milliseconds) of `source`.
fn identify(
    source: &Path,
    name: impl Fn(&str, u64, u64) -> String,
) -> Result<String, CommandError> {
    let file = fs::metadata(source)?;
    let modified_ms = file
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        // A system without modification times still gets a key from path and size.
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        });
    Ok(name(&source.to_string_lossy(), file.len(), modified_ms))
}

/// The thumbnails of `source`: from the cache when they are there, otherwise made now with
/// `ffmpeg`. `Ok(None)` means the work was cancelled.
pub fn make(
    cache_dir: &Path,
    ffmpeg: &Path,
    source: &Path,
    duration: Option<f64>,
    cancel: &CancelToken,
) -> Result<Option<Thumbnails>, CommandError> {
    let dir = thumbs_dir(cache_dir, source)?;
    let stamp = stamp_of(source)?;
    if let Some(found) = cached(&dir, &stamp) {
        return Ok(Some(found));
    }
    Ok(generate(ffmpeg, source, duration, &dir, &stamp, cancel)?)
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (real files in temporary folders; FFmpeg is a
    //! path where there is none, so a test that reaches it fails or is cancelled):
    //!
    //! Events
    //! 1. The events are `thumbnails://ready` and `thumbnails://failed`: `READY_EVENT`,
    //!    `FAILED_EVENT`.
    //! 2. "Ready" reaches the UI as `path`, `poster` and `strip`: JSON value.
    //! 3. "Failed" reaches the UI as `path` and the error's `kind`, `message` and `detail`: JSON
    //!    value.
    //!
    //! `thumbs_dir`
    //! 4. The folder is `thumbs/<cache_key(path, size, modification time in ms)>` in the cache:
    //!    returned path.
    //! 5. The same unchanged file gives the same folder; after its length changed, another one:
    //!    returned paths.
    //! 6. A missing source is an I/O error: `kind`.
    //!
    //! `make`
    //! 7. A complete cache entry is returned without starting FFmpeg: returned `Thumbnails`
    //!    (FFmpeg does not exist).
    //! 8. Without a cache entry FFmpeg is run: a missing FFmpeg is an error, and nothing is
    //!    complete: `Err`, `complete` exists.
    //! 9. Without a cache entry and with a cancelled token there are no thumbnails: `Ok(None)`.
    //! 10. A missing source is an I/O error: `kind`.
    //! 11. A cache entry that says it is of another file is not used (issue #91): `Err`, since
    //!     FFmpeg does not exist.

    use super::*;
    use crate::error::CommandError;
    use serde_json::json;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::UNIX_EPOCH;
    use tempfile::TempDir;
    use vc_core::error::ErrorKind;
    use vc_core::preview::cache_key;
    use vc_ffmpeg::job::CancelToken;
    use vc_ffmpeg::thumbnail::Thumbnails;

    /// A cache folder and a folder with a source file `film.mkv` holding `contents`.
    struct Setup {
        _dirs: (TempDir, TempDir),
        cache: PathBuf,
        source: PathBuf,
        /// An FFmpeg that does not exist.
        no_ffmpeg: PathBuf,
    }

    fn setup(contents: &[u8]) -> Setup {
        let cache = tempfile::tempdir().unwrap();
        let videos = tempfile::tempdir().unwrap();
        let source = videos.path().join("film.mkv");
        fs::write(&source, contents).unwrap();
        Setup {
            cache: cache.path().to_owned(),
            no_ffmpeg: videos.path().join("no-such-ffmpeg"),
            source,
            _dirs: (cache, videos),
        }
    }

    fn modified_ms(path: &Path) -> u64 {
        let modified = fs::metadata(path).unwrap().modified().unwrap();
        let since = modified.duration_since(UNIX_EPOCH).unwrap();
        u64::try_from(since.as_millis()).unwrap()
    }

    fn dir_of(setup: &Setup) -> PathBuf {
        thumbs_dir(&setup.cache, &setup.source).unwrap_or_else(|error| panic!("{error:?}"))
    }

    // ----- events -----

    #[test]
    fn the_events_are_thumbnails_ready_and_failed() {
        assert_eq!(READY_EVENT, "thumbnails://ready");
        assert_eq!(FAILED_EVENT, "thumbnails://failed");
    }

    #[test]
    fn ready_reaches_the_ui_as_path_poster_and_strip() {
        let ready = ThumbnailsReady {
            path: "/videos/film.mkv".to_owned(),
            poster: "/cache/thumbs/0123456789abcdef/poster.jpg".to_owned(),
            strip: vec![
                "/cache/thumbs/0123456789abcdef/strip-00.jpg".to_owned(),
                "/cache/thumbs/0123456789abcdef/strip-01.jpg".to_owned(),
            ],
        };

        assert_eq!(
            serde_json::to_value(&ready).unwrap(),
            json!({
                "path": "/videos/film.mkv",
                "poster": "/cache/thumbs/0123456789abcdef/poster.jpg",
                "strip": [
                    "/cache/thumbs/0123456789abcdef/strip-00.jpg",
                    "/cache/thumbs/0123456789abcdef/strip-01.jpg",
                ],
            })
        );
    }

    #[test]
    fn failed_reaches_the_ui_as_path_and_the_error() {
        let failed = ThumbnailsFailed {
            path: "/videos/notes.mp4".to_owned(),
            error: CommandError::new(ErrorKind::FfmpegFailed, "FFmpeg could not finish.")
                .with_detail("Invalid data found when processing input"),
        };

        assert_eq!(
            serde_json::to_value(&failed).unwrap(),
            json!({
                "path": "/videos/notes.mp4",
                "error": {
                    "kind": "ffmpeg_failed",
                    "message": "FFmpeg could not finish.",
                    "detail": "Invalid data found when processing input",
                },
            })
        );
    }

    // ----- thumbs_dir -----

    #[test]
    fn the_folder_is_named_by_the_cache_key_of_path_size_and_time() {
        let setup = setup(b"twelve bytes");

        let dir = dir_of(&setup);

        let key = cache_key(
            setup.source.to_str().unwrap(),
            12,
            modified_ms(&setup.source),
        );
        assert_eq!(dir, setup.cache.join("thumbs").join(key));
    }

    #[test]
    fn the_same_file_gives_the_same_folder_and_a_changed_one_another() {
        let setup = setup(b"a");

        let first = dir_of(&setup);
        let again = dir_of(&setup);
        fs::write(&setup.source, b"abc").unwrap();
        let changed = dir_of(&setup);

        assert_eq!(again, first);
        assert_ne!(changed, first);
    }

    #[test]
    fn thumbs_dir_of_a_missing_source_is_an_io_error() {
        let setup = setup(b"x");
        fs::remove_file(&setup.source).unwrap();

        let error = thumbs_dir(&setup.cache, &setup.source).expect_err("no source");

        assert_eq!(error.kind, ErrorKind::Io, "{error:?}");
    }

    // ----- make -----

    #[test]
    fn a_complete_cache_entry_is_returned_without_starting_ffmpeg() {
        let setup = setup(b"a film");
        let dir = dir_of(&setup);
        fs::create_dir_all(&dir).unwrap();
        for name in ["poster.jpg", "strip-00.jpg", "strip-01.jpg"] {
            fs::write(dir.join(name), b"\xFF\xD8").unwrap();
        }
        let stamp = source_stamp(
            setup.source.to_str().unwrap(),
            6,
            modified_ms(&setup.source),
        );
        let listed = format!("{stamp}\nstrip-00.jpg\nstrip-01.jpg\n");
        fs::write(dir.join("complete"), listed).unwrap();

        let found = make(
            &setup.cache,
            &setup.no_ffmpeg,
            &setup.source,
            Some(10.0),
            &CancelToken::default(),
        );

        assert_eq!(
            found,
            Ok(Some(Thumbnails {
                poster: dir.join("poster.jpg"),
                strip: vec![dir.join("strip-00.jpg"), dir.join("strip-01.jpg")],
            }))
        );
    }

    #[test]
    fn a_cache_entry_of_another_file_is_not_used() {
        let setup = setup(b"a film");
        let dir = dir_of(&setup);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("poster.jpg"), b"\xFF\xD8").unwrap();
        let stamp = source_stamp("/videos/other.mkv", 6, modified_ms(&setup.source));
        fs::write(dir.join("complete"), stamp).unwrap();

        let result = make(
            &setup.cache,
            &setup.no_ffmpeg,
            &setup.source,
            Some(10.0),
            &CancelToken::default(),
        );

        assert!(result.is_err(), "{result:?}");
    }

    #[test]
    fn without_a_cache_entry_ffmpeg_is_run_and_a_missing_one_is_an_error() {
        let setup = setup(b"a film");

        let result = make(
            &setup.cache,
            &setup.no_ffmpeg,
            &setup.source,
            Some(10.0),
            &CancelToken::default(),
        );

        assert!(result.is_err(), "{result:?}");
        assert!(!dir_of(&setup).join("complete").exists());
    }

    #[test]
    fn without_a_cache_entry_a_cancelled_token_gives_no_thumbnails() {
        let setup = setup(b"a film");
        let cancel = CancelToken::default();
        cancel.cancel();

        let result = make(
            &setup.cache,
            &setup.no_ffmpeg,
            &setup.source,
            Some(10.0),
            &cancel,
        );

        assert_eq!(result, Ok(None));
    }

    #[test]
    fn make_for_a_missing_source_is_an_io_error() {
        let setup = setup(b"x");
        fs::remove_file(&setup.source).unwrap();

        let result = make(
            &setup.cache,
            &setup.no_ffmpeg,
            &setup.source,
            Some(10.0),
            &CancelToken::default(),
        );

        assert_eq!(result.map_err(|error| error.kind), Err(ErrorKind::Io));
    }
}
