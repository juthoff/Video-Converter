//! The preview of a file: whether the webview plays it as it is or through a proxy, where
//! proxies are cached, and what the UI is told while one is made.
//!
//! The rule is `vc_core::preview::playback`; the proxy is made by `vc_ffmpeg::proxy` in the
//! lane of the proxies of the export queue (see `lib.rs`).

use std::path::{Path, PathBuf};

use serde::Serialize;
use vc_core::media::MediaInfo;
use vc_core::preview::{playback, Playback, ProxyReason};
use vc_ffmpeg::proxy::is_cached;

use crate::error::CommandError;
use crate::thumbnails::{source_key, stamp_of};

/// The event that says how far a proxy is. Its payload is [`ProxyProgress`].
pub const PROGRESS_EVENT: &str = "proxy://progress";

/// The event that says a proxy is there. Its payload is [`ProxyReady`].
pub const READY_EVENT: &str = "proxy://ready";

/// The event that says a proxy could not be made. Its payload is [`ProxyFailed`].
pub const FAILED_EVENT: &str = "proxy://failed";

/// The folder of the app's cache directory that holds all proxies. `media_scheme.rs` serves the
/// proxies in it by the same name.
pub const PROXIES_DIR: &str = "proxies";

/// Which file the player is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PreviewKind {
    /// The source file itself.
    Direct,
    /// The proxy made of it.
    Proxy,
}

/// What `open_preview` answers. Mirrors `PreviewSource` in `ui/src/backend.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewSource {
    pub kind: PreviewKind,
    /// The file to play. `None` while the proxy is being made: events follow.
    pub path: Option<String>,
    /// Why a proxy is needed; `None` for a file that is played directly.
    pub reason: Option<ProxyReason>,
    /// What `cancel_preview` takes to stop the making of the proxy; `None` when none is made.
    pub ticket: Option<u64>,
}

/// Mirrored in `onProxy` in `ui/src/backend.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyProgress {
    /// The source file, as the UI named it.
    pub path: String,
    /// From 0 to 1.
    pub fraction: f64,
}

/// Mirrored in `onProxy` in `ui/src/backend.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyReady {
    pub path: String,
    /// The proxy file in the cache.
    pub file: String,
}

/// Mirrored in `onProxy` in `ui/src/backend.ts`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyFailed {
    pub path: String,
    pub error: CommandError,
}

/// Where the proxy of `source` lives in the cache. Named after the source's path, size and
/// modification time, like its thumbnails: a file that changed gets a new proxy.
pub fn proxy_file(cache_dir: &Path, source: &Path) -> Result<PathBuf, CommandError> {
    let key = source_key(source)?;
    Ok(cache_dir.join(PROXIES_DIR).join(format!("{key}.mp4")))
}

/// What the player is given for `source`, whose contents are `media`. The ticket is left to the
/// caller, who has the proxy made.
///
/// A proxy from an earlier session is found here, which is what makes the second opening of a
/// file quick.
pub fn source_for(
    cache_dir: &Path,
    source: &Path,
    media: &MediaInfo,
) -> Result<PreviewSource, CommandError> {
    let reason = match playback(media) {
        Playback::Direct => {
            return Ok(PreviewSource {
                kind: PreviewKind::Direct,
                path: Some(source.to_string_lossy().into_owned()),
                reason: None,
                ticket: None,
            })
        }
        Playback::Proxy { reason } => reason,
    };
    let proxy = proxy_file(cache_dir, source)?;
    Ok(PreviewSource {
        kind: PreviewKind::Proxy,
        path: is_cached(&proxy, &stamp_of(source)?).then(|| proxy.to_string_lossy().into_owned()),
        reason: Some(reason),
        ticket: None,
    })
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (real files in temporary folders; no FFmpeg):
    //!
    //! Events and folders
    //! 1. The events are `proxy://progress`, `proxy://ready` and `proxy://failed`, and proxies
    //!    live in the cache folder `proxies`: `PROGRESS_EVENT`, `READY_EVENT`, `FAILED_EVENT`,
    //!    `PROXIES_DIR`.
    //! 2. "Progress" reaches the UI as `path` and `fraction`: JSON value.
    //! 3. "Ready" reaches the UI as `path` and `file`: JSON value.
    //! 4. "Failed" reaches the UI as `path` and the error's `kind`, `message` and `detail`: JSON
    //!    value.
    //!
    //! `proxy_file`
    //! 5. The file is `proxies/<cache_key(path, size, modification time in ms)>.mp4` in the
    //!    cache, with the key `thumbs_dir` uses for the same file: returned path.
    //! 6. The same unchanged file gives the same proxy file; after its length or its
    //!    modification time changed, another one: returned paths.
    //! 7. A missing source is an I/O error: `kind`.
    //!
    //! `source_for` (its answer checked as the JSON the UI gets)
    //! 8. A file the webview plays is played from where it is, with no reason: `kind`, `path`,
    //!    `reason`.
    //! 9. A file that needs a proxy whose proxy is in the cache is played from the proxy, with
    //!    the reason: `kind`, `path`, `reason`.
    //! 10. A file that needs a proxy without one in the cache has no path yet, and `path` is
    //!     there as `null`: `kind`, `path`, `reason`, the keys of the object.
    //! 11. A proxy made before the source changed is not used for it: `path`.
    //! 12. A file that needs a proxy and is missing is an I/O error: `kind`.
    //! 13. A proxy that was made from another file is not used, should that file have the same
    //!     key: `path`.

    use super::*;
    use crate::error::CommandError;
    use crate::thumbnails::thumbs_dir;
    use serde_json::json;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, UNIX_EPOCH};
    use tempfile::TempDir;
    use vc_core::error::ErrorKind;
    use vc_core::media::{AudioProps, MediaInfo, Rational, Stream, StreamKind, VideoProps};
    use vc_core::preview::cache_key;

    /// A cache folder and a folder with a source file `film.mkv` holding `contents`.
    struct Setup {
        _dirs: (TempDir, TempDir),
        cache: PathBuf,
        source: PathBuf,
    }

    fn setup(contents: &[u8]) -> Setup {
        let cache = tempfile::tempdir().unwrap();
        let videos = tempfile::tempdir().unwrap();
        let source = videos.path().join("film.mkv");
        fs::write(&source, contents).unwrap();
        Setup {
            cache: cache.path().to_owned(),
            source,
            _dirs: (cache, videos),
        }
    }

    fn modified_ms(path: &Path) -> u64 {
        let modified = fs::metadata(path).unwrap().modified().unwrap();
        let since = modified.duration_since(UNIX_EPOCH).unwrap();
        u64::try_from(since.as_millis()).unwrap()
    }

    fn file_of(setup: &Setup) -> PathBuf {
        proxy_file(&setup.cache, &setup.source).unwrap_or_else(|error| panic!("{error:?}"))
    }

    /// Puts a proxy at `proxy` as a build does for the file that `stamp` says.
    fn put(proxy: &Path, stamp: &str) {
        fs::create_dir_all(proxy.parent().unwrap()).unwrap();
        fs::write(proxy, b"a proxy").unwrap();
        fs::write(proxy.with_extension("mp4.source"), stamp).unwrap();
    }

    fn text(path: &Path) -> String {
        path.to_str().unwrap().to_owned()
    }

    fn bare(index: u32, kind: StreamKind, codec: &str) -> Stream {
        Stream {
            index,
            kind,
            codec: Some(codec.to_owned()),
            profile: None,
            codec_tag: None,
            language: None,
            title: None,
            duration: None,
            start_time: None,
            bit_rate: None,
            dispositions: Vec::new(),
            tags: Vec::new(),
            encrypted: false,
            video: None,
            audio: None,
        }
    }

    /// A 2-second film in `container` with H.264 video and sound in `audio_codec`.
    fn film(container: &str, audio_codec: &str) -> MediaInfo {
        let video = Stream {
            video: Some(VideoProps {
                width: 320,
                height: 180,
                pixel_format: Some("yuv420p".to_owned()),
                frame_rate: Some(Rational { num: 25, den: 1 }),
                bit_depth: Some(8),
                color_transfer: None,
                color_primaries: None,
                color_space: None,
                cover_art: false,
                level: None,
                field_order: None,
                variable_frame_rate: false,
            }),
            ..bare(0, StreamKind::Video, "h264")
        };
        let audio = Stream {
            audio: Some(AudioProps {
                channels: Some(2),
                channel_layout: Some("stereo".to_owned()),
                sample_rate: Some(48_000),
            }),
            ..bare(1, StreamKind::Audio, audio_codec)
        };
        MediaInfo {
            container: container.to_owned(),
            container_name: None,
            duration: Some(2.0),
            size: None,
            start_time: None,
            bit_rate: None,
            streams: vec![video, audio],
            tags: Vec::new(),
            chapters: Vec::new(),
            mp4_layout: None,
            left_out: None,
        }
    }

    /// An MP4 with H.264 and AAC: the webview plays it.
    fn playable() -> MediaInfo {
        film("mov,mp4,m4a,3gp,3g2,mj2", "aac")
    }

    /// A Matroska file with H.264 and AC-3: it needs a proxy for its sound.
    fn needs_proxy() -> MediaInfo {
        film("matroska,webm", "ac3")
    }

    fn source_json(setup: &Setup, media: &MediaInfo) -> serde_json::Value {
        let source = source_for(&setup.cache, &setup.source, media)
            .unwrap_or_else(|error| panic!("{error:?}"));
        serde_json::to_value(&source).unwrap()
    }

    // ----- events and folders -----

    #[test]
    fn the_events_are_proxy_progress_ready_and_failed_and_the_folder_is_proxies() {
        assert_eq!(PROGRESS_EVENT, "proxy://progress");
        assert_eq!(READY_EVENT, "proxy://ready");
        assert_eq!(FAILED_EVENT, "proxy://failed");
        assert_eq!(PROXIES_DIR, "proxies");
    }

    #[test]
    fn progress_reaches_the_ui_as_path_and_fraction() {
        let progress = ProxyProgress {
            path: "/videos/film.mkv".to_owned(),
            fraction: 0.25,
        };

        assert_eq!(
            serde_json::to_value(&progress).unwrap(),
            json!({"path": "/videos/film.mkv", "fraction": 0.25})
        );
    }

    #[test]
    fn ready_reaches_the_ui_as_path_and_file() {
        let ready = ProxyReady {
            path: "/videos/film.mkv".to_owned(),
            file: "/cache/proxies/0123456789abcdef.mp4".to_owned(),
        };

        assert_eq!(
            serde_json::to_value(&ready).unwrap(),
            json!({
                "path": "/videos/film.mkv",
                "file": "/cache/proxies/0123456789abcdef.mp4",
            })
        );
    }

    #[test]
    fn failed_reaches_the_ui_as_path_and_the_error() {
        let failed = ProxyFailed {
            path: "/videos/film.mkv".to_owned(),
            error: CommandError::new(ErrorKind::FfmpegFailed, "FFmpeg could not finish.")
                .with_detail("Conversion failed!"),
        };

        assert_eq!(
            serde_json::to_value(&failed).unwrap(),
            json!({
                "path": "/videos/film.mkv",
                "error": {
                    "kind": "ffmpeg_failed",
                    "message": "FFmpeg could not finish.",
                    "detail": "Conversion failed!",
                },
            })
        );
    }

    // ----- proxy_file -----

    #[test]
    fn the_proxy_file_is_named_by_the_cache_key_of_path_size_and_time() {
        let setup = setup(b"twelve bytes");

        let file = file_of(&setup);

        let key = cache_key(
            setup.source.to_str().unwrap(),
            12,
            modified_ms(&setup.source),
        );
        assert_eq!(file, setup.cache.join("proxies").join(format!("{key}.mp4")));
        let thumbs = thumbs_dir(&setup.cache, &setup.source).unwrap();
        assert_eq!(
            file.file_stem(),
            thumbs.file_name(),
            "the same key as the thumbnails"
        );
    }

    #[test]
    fn the_same_file_gives_the_same_proxy_and_a_changed_one_another() {
        let setup = setup(b"a");

        let first = file_of(&setup);
        let again = file_of(&setup);
        fs::write(&setup.source, b"abc").unwrap();
        let longer = file_of(&setup);
        let modified = fs::metadata(&setup.source).unwrap().modified().unwrap();
        let later = modified + Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(&setup.source)
            .unwrap()
            .set_modified(later)
            .unwrap();
        let touched = file_of(&setup);

        assert_eq!(again, first);
        assert_ne!(longer, first, "after the length changed");
        assert_ne!(touched, longer, "after the modification time changed");
    }

    #[test]
    fn proxy_file_of_a_missing_source_is_an_io_error() {
        let setup = setup(b"x");
        fs::remove_file(&setup.source).unwrap();

        let error = proxy_file(&setup.cache, &setup.source).expect_err("no source");

        assert_eq!(error.kind, ErrorKind::Io, "{error:?}");
    }

    // ----- source_for -----

    #[test]
    fn a_playable_file_is_played_from_where_it_is() {
        let setup = setup(b"a film");

        assert_eq!(
            source_json(&setup, &playable()),
            json!({"kind": "direct", "path": text(&setup.source), "reason": null, "ticket": null})
        );
    }

    #[test]
    fn a_file_whose_proxy_is_in_the_cache_is_played_from_the_proxy() {
        let setup = setup(b"a film");
        let proxy = file_of(&setup);
        put(&proxy, &stamp_of(&setup.source).unwrap());

        assert_eq!(
            source_json(&setup, &needs_proxy()),
            json!({
                "kind": "proxy",
                "path": text(&proxy),
                "reason": {"kind": "audio", "value": "ac3"},
                "ticket": null,
            })
        );
    }

    #[test]
    fn a_file_without_its_proxy_has_no_path_yet() {
        let setup = setup(b"a film");

        let wire = source_json(&setup, &needs_proxy());

        assert_eq!(
            wire,
            json!({
                "kind": "proxy",
                "path": null,
                "reason": {"kind": "audio", "value": "ac3"},
                "ticket": null,
            })
        );
        // `null`, not left out: the UI reads the key.
        assert!(wire.as_object().unwrap().contains_key("path"), "{wire}");
    }

    #[test]
    fn a_proxy_made_before_the_source_changed_is_not_used() {
        let setup = setup(b"a film");
        let proxy = file_of(&setup);
        put(&proxy, &stamp_of(&setup.source).unwrap());

        fs::write(&setup.source, b"a film, edited since").unwrap();

        assert_eq!(source_json(&setup, &needs_proxy())["path"], json!(null));
    }

    #[test]
    fn a_proxy_of_another_file_under_the_same_key_is_not_used() {
        let setup = setup(b"a film");
        let other = setup.source.with_file_name("other.mkv");
        fs::write(&other, b"another film").unwrap();

        put(&file_of(&setup), &stamp_of(&other).unwrap());

        assert_eq!(source_json(&setup, &needs_proxy())["path"], json!(null));
    }

    #[test]
    fn a_missing_file_that_needs_a_proxy_is_an_io_error() {
        let setup = setup(b"x");
        fs::remove_file(&setup.source).unwrap();

        let error = source_for(&setup.cache, &setup.source, &needs_proxy()).expect_err("no source");

        assert_eq!(error.kind, ErrorKind::Io, "{error:?}");
    }
}
