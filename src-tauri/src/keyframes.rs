//! The keyframes of a source for the editor: where they are cached, and what the UI is told.
//!
//! They are read on the [`crate::exports::Background::Keyframes`] lane (see `lib.rs`) and reach
//! the UI as an event with the times, in seconds of the source.

use std::path::{Path, PathBuf};

use serde::Serialize;
use vc_core::media::MediaInfo;
use vc_ffmpeg::job::CancelToken;

use crate::error::CommandError;
use crate::thumbnails::{source_key, stamp_of};

/// The event that says a file's keyframes are known. Its payload is [`KeyframesReady`].
pub const READY_EVENT: &str = "keyframes://ready";

/// The event that says a file's keyframes could not be read. Its payload is
/// [`KeyframesFailed`].
pub const FAILED_EVENT: &str = "keyframes://failed";

/// The folder of the app's cache directory that holds the keyframe lists.
const KEYFRAMES_DIR: &str = "keyframes";

/// Mirrored in `onKeyframes` in `ui/src/backend.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyframesReady {
    /// The source file, as the UI named it.
    pub path: String,
    /// Seconds of the source, sorted.
    pub times: Vec<f64>,
}

/// Mirrored in `onKeyframes` in `ui/src/backend.ts`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyframesFailed {
    pub path: String,
    pub error: CommandError,
}

/// The cache folder for the keyframes of `source`, named like its thumbnails' folder: a file
/// that changed gets a new one.
pub fn keyframes_dir(cache_dir: &Path, source: &Path) -> Result<PathBuf, CommandError> {
    Ok(cache_dir.join(KEYFRAMES_DIR).join(source_key(source)?))
}

/// The keyframes of the main video of `source`, which holds `media`: from the cache when they
/// are there, otherwise read now with `ffprobe` and cached. `Ok(None)` means it was cancelled.
pub fn make(
    ffprobe: &Path,
    source: &Path,
    media: &MediaInfo,
    cache_dir: &Path,
    cancel: &CancelToken,
) -> Result<Option<Vec<f64>>, CommandError> {
    let Some(video) = media.main_video() else {
        return Err(CommandError::new(
            vc_core::error::ErrorKind::CannotConvert,
            "This file has no video, so it has no keyframes to cut at.",
        ));
    };
    let dir = keyframes_dir(cache_dir, source)?;
    let stamp = stamp_of(source)?;
    // INVARIANT: `vc_ffmpeg::export::export` adds the same start back to the pieces of a cut.
    let start = media.start_time.unwrap_or(0.0);
    Ok(vc_ffmpeg::keyframes::make(
        ffprobe,
        source,
        video.index,
        start,
        &dir,
        &stamp,
        cancel,
    )?)
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (real files in temporary folders; ffprobe is a
    //! path where there is none, so a test that reaches it fails or is cancelled):
    //!
    //! 1. The events are `keyframes://ready` and `keyframes://failed`: the constants.
    //! 2. "Ready" reaches the UI as `path` and `times`; "failed" as `path` and the error: JSON.
    //! 3. The folder is `keyframes/<cache_key>` in the cache, another one after the file
    //!    changed: returned paths.
    //! 4. A file without video is refused before ffprobe runs: `kind`.
    //! 5. Without a cache and with a cancelled token there are no keyframes: `Ok(None)`.
    //! 6. Without a cache, a missing ffprobe is an error: `Err`.

    use super::*;
    use serde_json::json;
    use std::fs;
    use tempfile::TempDir;
    use vc_core::error::ErrorKind;
    use vc_core::media::{Rational, Stream, StreamKind, VideoProps};

    /// A cache folder, and a folder with `film.mp4` in it.
    fn setup() -> (TempDir, TempDir, PathBuf) {
        let cache = tempfile::tempdir().unwrap();
        let videos = tempfile::tempdir().unwrap();
        let source = videos.path().join("film.mp4");
        fs::write(&source, b"not really a film").unwrap();
        (cache, videos, source)
    }

    /// What a probe says of a file whose streams are `kinds`, numbered in order.
    fn media(kinds: &[StreamKind]) -> MediaInfo {
        let streams = (0..)
            .zip(kinds)
            .map(|(index, &kind)| Stream {
                index,
                kind,
                codec: Some("h264".to_owned()),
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
                video: (kind == StreamKind::Video).then(|| VideoProps {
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
                audio: None,
            })
            .collect();
        MediaInfo {
            container: "mov,mp4,m4a,3gp,3g2,mj2".to_owned(),
            container_name: None,
            duration: Some(6.0),
            size: None,
            start_time: None,
            bit_rate: None,
            streams,
            tags: Vec::new(),
            chapters: Vec::new(),
            mp4_layout: None,
            left_out: None,
        }
    }

    #[test]
    fn the_events_are_keyframes_ready_and_failed() {
        assert_eq!(READY_EVENT, "keyframes://ready");
        assert_eq!(FAILED_EVENT, "keyframes://failed");
    }

    #[test]
    fn the_events_reach_the_ui_as_path_and_times_or_the_error() {
        let ready = KeyframesReady {
            path: "/videos/film.mp4".to_owned(),
            times: vec![0.0, 1.0, 2.5],
        };
        let failed = KeyframesFailed {
            path: "/videos/film.mp4".to_owned(),
            error: CommandError::new(ErrorKind::FfmpegFailed, "ffprobe failed."),
        };

        assert_eq!(
            serde_json::to_value(&ready).unwrap(),
            json!({"path": "/videos/film.mp4", "times": [0.0, 1.0, 2.5]})
        );
        let failed = serde_json::to_value(&failed).unwrap();
        assert_eq!(failed["path"], "/videos/film.mp4");
        assert_eq!(failed["error"]["kind"], "ffmpeg_failed");
    }

    #[test]
    fn the_folder_is_named_after_the_file_and_changes_with_it() {
        let (cache, _videos, source) = setup();

        let first = keyframes_dir(cache.path(), &source).unwrap();
        fs::write(&source, b"a longer film than before").unwrap();
        let second = keyframes_dir(cache.path(), &source).unwrap();

        assert_eq!(
            first.parent(),
            Some(cache.path().join("keyframes").as_path())
        );
        assert_ne!(first, second);
    }

    #[test]
    fn a_file_without_video_is_refused_before_ffprobe_runs() {
        let (cache, videos, source) = setup();
        let no_ffprobe = videos.path().join("no-such-ffprobe");

        let error = make(
            &no_ffprobe,
            &source,
            &media(&[StreamKind::Audio]),
            cache.path(),
            &CancelToken::default(),
        )
        .expect_err("no video");

        assert_eq!(error.kind, ErrorKind::CannotConvert);
    }

    #[test]
    fn a_cancelled_token_gives_no_keyframes() {
        let (cache, videos, source) = setup();
        let cancel = CancelToken::default();
        cancel.cancel();

        let made = make(
            &videos.path().join("no-such-ffprobe"),
            &source,
            &media(&[StreamKind::Video, StreamKind::Audio]),
            cache.path(),
            &cancel,
        );

        assert!(matches!(made, Ok(None)), "{made:?}");
    }

    #[test]
    fn a_missing_ffprobe_is_an_error() {
        let (cache, videos, source) = setup();

        let made = make(
            &videos.path().join("no-such-ffprobe"),
            &source,
            &media(&[StreamKind::Video]),
            cache.path(),
            &CancelToken::default(),
        );

        assert!(made.is_err(), "{made:?}");
    }
}
