//! Exports `vc-testkit` clips with the real `ffmpeg` and `ffprobe` on PATH.
//!
//! Scenarios and the attributes they check:
//! 1. Every clip that holds a film becomes a file that Media Player plays, as long as the film
//!    and with its index first, and the clip stays as it was: `verdict()`, warnings, `duration`,
//!    `mp4_layout`, size and modification time of the source, what is in the folder.
//! 2. What can be copied is copied: the hash of the video packets on both sides.
//! 3. The rich clip keeps its languages, its default track, subtitle, cover, tags and chapters.
//! 4. HEVC marked `hev1` becomes `hvc1`: codec tag.
//! 5. 5.1 sound stays 5.1, in the order of speakers that AAC has: codec, channels, layout.
//! 6. A cancelled export leaves nothing: result, what is in the folder. FFmpeg may be done
//!    before the cancel comes; the fake FFmpeg of the unit tests pins the cancel itself.
//! 7. Of a file whose main track is AC-3, the AAC made of it is the main track, beside the AAC
//!    there was: codec of the main audio, codecs of all audio.
//! 8. Every encoder that works here, in hardware or software, makes a film that Media Player
//!    plays, in 8 bits and, for HEVC from a 10-bit source, in 10; HEVC from each is `hvc1`:
//!    `verdict()`, no fallback, bit depth, codec tag. Where no hardware passes its test (CI),
//!    the software ones still run.
//! 9. Every export is checked (ffprobe and the verdict). A deliberately wrong one (AC-3 copied as
//!    the main track) fails with what is wrong and leaves nothing; a right one passes with the
//!    warnings that remain: error variant, reason, what is in the folder, `warnings`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use vc_core::export::{
    plan, Action, Capabilities, Choices, Encoder, ExportPlan, StreamChoice, VideoCodec,
};
use vc_core::media::{MediaInfo, Stream, StreamKind};
use vc_core::media_player::{verdict, WarningKind};
use vc_ffmpeg::encoders::{candidates, working};
use vc_ffmpeg::error::FfmpegError;
use vc_ffmpeg::export::{export, Exported, Target};
use vc_ffmpeg::job::CancelToken;
use vc_ffmpeg::probe::{probe, PROBE_TIMEOUT};
use vc_ffmpeg::proxy::Ffmpeg;
use vc_ffmpeg::run::SystemRunner;
use vc_testkit::Clip;

fn ffmpeg() -> Ffmpeg<'static> {
    Ffmpeg {
        path: Path::new("ffmpeg"),
        tone_mapping: false,
        // Every export of these tests is checked as in the app.
        ffprobe: Some(Path::new("ffprobe")),
        questions: None,
    }
}

fn probed(path: &Path) -> MediaInfo {
    let runner = SystemRunner {
        timeout: PROBE_TIMEOUT,
        ..SystemRunner::default()
    };
    probe(Path::new("ffprobe"), &runner, path)
        .unwrap_or_else(|error| panic!("{path:?}: {error} ({:?})", error.detail()))
}

/// Software only: the same on every computer.
const SOFTWARE: Capabilities = Capabilities {
    x265: true,
    hardware_h264: None,
    hardware_hevc: None,
    preferred: None,
};

fn planned(path: &Path, media: &MediaInfo) -> ExportPlan {
    plan(path, media, &Choices::default(), SOFTWARE).unwrap()
}

/// Exports `source` to `film.mp4` in `dir`, calling `on_line` for every line of progress.
fn export_to(
    source: &Path,
    dir: &Path,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(&str),
) -> Result<Option<PathBuf>, FfmpegError> {
    let media = probed(source);
    let plan = planned(source, &media);
    export_plan(source, &media, &plan, dir, cancel, on_line).map(|done| done.map(|done| done.path))
}

fn export_plan(
    source: &Path,
    media: &MediaInfo,
    plan: &ExportPlan,
    dir: &Path,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(&str),
) -> Result<Option<Exported>, FfmpegError> {
    let target = Target {
        path: dir.join("film.mp4"),
        replace: false,
    };
    export(
        ffmpeg(),
        source,
        media,
        plan,
        None,
        &target,
        cancel,
        on_line,
    )
}

fn exported(source: &Path, dir: &Path) -> PathBuf {
    export_to(source, dir, &CancelToken::default(), &mut |_| {})
        .unwrap_or_else(|error| panic!("{source:?}: {error} ({:?})", error.detail()))
        .expect("nobody cancelled it")
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A hash of the packets of the main video.
fn video_hash(path: &Path) -> String {
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        // The same form of H.264 in MP4 and Matroska.
        .args(["-map", "0:v:0", "-c", "copy", "-bsf:v", "h264_mp4toannexb"])
        .args(["-f", "hash", "-"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{path:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn every_film_becomes_one_that_media_player_plays() {
    for clip in Clip::ALL {
        if clip.spec().video.is_none() {
            continue;
        }
        let dir = tempfile::tempdir().unwrap();
        let source = vc_testkit::clip(clip);
        let before = fs::metadata(&source).unwrap();

        let path = exported(&source, dir.path());

        let media = probed(&path);
        let verdict = verdict(&path, &media);
        assert!(verdict.plays(), "{clip:?}: {:?}", verdict.reasons);
        let troubles: Vec<_> = verdict
            .warnings
            .iter()
            .filter(|warning| warning.kind != WarningKind::NoLanguage)
            .collect();
        assert!(troubles.is_empty(), "{clip:?}: {troubles:?}");
        assert_eq!(media.mp4_layout.map(|layout| layout.faststart), Some(true));
        let length = media.duration.unwrap();
        assert!(
            (length - f64::from(clip.seconds())).abs() < 0.2,
            "{clip:?}: {length}"
        );
        assert_eq!(names(dir.path()), ["film.mp4"], "{clip:?}");
        let after = fs::metadata(&source).unwrap();
        assert_eq!(
            (before.len(), before.modified().unwrap()),
            (after.len(), after.modified().unwrap()),
            "{clip:?}"
        );
    }
}

#[test]
fn what_can_be_copied_is_copied() {
    for clip in [Clip::MkvH264Ac3, Clip::Mp4H264AacNoFaststart] {
        let dir = tempfile::tempdir().unwrap();
        let source = vc_testkit::clip(clip);

        let path = exported(&source, dir.path());

        assert_eq!(video_hash(&path), video_hash(&source), "{clip:?}");
    }
}

#[test]
fn the_rich_clip_keeps_what_it_has() {
    let dir = tempfile::tempdir().unwrap();

    let media = probed(&exported(&vc_testkit::clip(Clip::Mp4Rich), dir.path()));

    let languages = |kind| -> Vec<Option<&str>> {
        media
            .streams
            .iter()
            .filter(|stream| stream.kind == kind && !stream.is_cover_art())
            .map(|stream| stream.language.as_deref())
            .collect()
    };
    assert_eq!(languages(StreamKind::Audio), [Some("eng"), Some("deu")]);
    assert_eq!(languages(StreamKind::Subtitle), [Some("eng")]);
    assert_eq!(
        media
            .main_audio()
            .and_then(|audio| audio.language.as_deref()),
        Some("eng")
    );
    assert!(media.streams.iter().any(Stream::is_cover_art));
    for (key, value) in [("title", "Rich clip"), ("artist", "vc-testkit")] {
        assert!(
            media
                .tags
                .iter()
                .any(|tag| tag.key == key && tag.value == value),
            "{key}: {:?}",
            media.tags
        );
    }
    let chapters: Vec<_> = media
        .chapters
        .iter()
        .map(|chapter| chapter.title.as_deref())
        .collect();
    assert_eq!(chapters, [Some("Opening"), Some("Ending")]);
}

#[test]
fn hev1_becomes_hvc1() {
    let dir = tempfile::tempdir().unwrap();
    let source = vc_testkit::clip(Clip::Mp4Hev1Aac);
    let tag = |media: &MediaInfo| media.main_video().unwrap().codec_tag.clone();
    assert_eq!(tag(&probed(&source)).as_deref(), Some("hev1"));

    let path = exported(&source, dir.path());

    assert_eq!(tag(&probed(&path)).as_deref(), Some("hvc1"));
}

#[test]
fn surround_sound_stays_surround_sound() {
    let dir = tempfile::tempdir().unwrap();

    let path = exported(&vc_testkit::clip(Clip::MkvH264Surround), dir.path());

    let media = probed(&path);
    let audio = media.main_audio().unwrap();
    let props = audio.audio.as_ref().unwrap();
    assert_eq!(
        (
            audio.codec.as_deref(),
            props.channels,
            props.channel_layout.as_deref()
        ),
        (Some("aac"), Some(6), Some("5.1"))
    );
}

#[test]
fn the_main_track_stays_the_main_track() {
    let dir = tempfile::tempdir().unwrap();
    let source = vc_testkit::clip(Clip::Mp4Ac3ThenAac);
    let main = |media: &MediaInfo| media.main_audio().unwrap().index;
    let before = probed(&source);

    let after = probed(&exported(&source, dir.path()));

    let codecs = |media: &MediaInfo| -> Vec<Option<String>> {
        media
            .streams
            .iter()
            .filter(|stream| stream.kind == StreamKind::Audio)
            .map(|stream| stream.codec.clone())
            .collect()
    };
    assert_eq!(
        codecs(&after),
        [Some("aac".to_owned()), Some("aac".to_owned())]
    );
    // The first track, as in the source.
    assert_eq!(
        main(&after) - after.main_video().unwrap().index,
        main(&before) - before.main_video().unwrap().index
    );
}

#[test]
fn a_wrong_file_is_caught_by_the_check_and_not_kept() {
    let dir = tempfile::tempdir().unwrap();
    let source = vc_testkit::clip(Clip::MkvH264Ac3);
    let media = probed(&source);
    let mut wrong = planned(&source, &media);
    // A mistake in planning: the AC-3 main track copied, which Media Player refuses.
    for stream in &mut wrong.streams {
        if matches!(stream.action, Action::EncodeAudio { .. }) {
            stream.action = Action::Copy;
        }
    }

    let error = export_plan(
        &source,
        &media,
        &wrong,
        dir.path(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap_err();

    match &error {
        FfmpegError::ExportCheckFailed { reason } => {
            assert!(reason.contains("would not play"), "{reason}");
            assert!(
                reason.contains("AC-3") || reason.contains("ac3"),
                "{reason}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(names(dir.path()), Vec::<String>::new());

    let right = planned(&source, &media);
    let done = export_plan(
        &source,
        &media,
        &right,
        dir.path(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap()
    .unwrap();
    assert!(done.path.is_file());
    // The check's result: it plays; what it still says is that no track names a language.
    assert!(!done.warnings.is_empty());
    assert!(
        done.warnings
            .iter()
            .all(|warning| warning.contains("language")),
        "{:?}",
        done.warnings
    );
}

#[test]
fn every_encoder_that_works_here_makes_a_film_that_plays() {
    let encoders = working(
        Path::new("ffmpeg"),
        candidates(std::env::consts::OS),
        &CancelToken::default(),
    );
    assert!(encoders.contains(&Encoder::Libx264), "{encoders:?}");
    let capabilities = Capabilities::of(&encoders);
    for encoder in encoders {
        // 10-bit ProRes becomes 8-bit H.264, or 10-bit HEVC. 8-bit H.264 is encoded again, so
        // that HEVC is made in 8 bits too.
        let clips: &[Clip] = match encoder.codec() {
            VideoCodec::H264 => &[Clip::MovProresPcm],
            VideoCodec::Hevc => &[Clip::MovProresPcm, Clip::MkvH264Ac3],
        };
        for clip in clips {
            let dir = tempfile::tempdir().unwrap();
            let source = vc_testkit::clip(*clip);
            let media = probed(&source);
            let film = media.main_video().unwrap().index;
            let choices = Choices {
                streams: [(film, StreamChoice::Encode)].into(),
                encoder: Some(encoder),
                ..Choices::default()
            };
            let plan = plan(&source, &media, &choices, capabilities).unwrap();

            let done = export_plan(
                &source,
                &media,
                &plan,
                dir.path(),
                &CancelToken::default(),
                &mut |_| {},
            )
            .unwrap_or_else(|error| panic!("{encoder:?} {clip:?}: {error} ({:?})", error.detail()))
            .expect("nobody cancelled it");

            assert_eq!(done.instead_of, None, "{encoder:?} passed its test");
            let after = probed(&done.path);
            assert!(verdict(&done.path, &after).plays(), "{encoder:?} {clip:?}");
            let video = after.main_video().unwrap();
            let bits = video.video.as_ref().and_then(|props| props.bit_depth);
            let hevc = encoder.codec() == VideoCodec::Hevc;
            let expected = if hevc && *clip == Clip::MovProresPcm {
                10
            } else {
                8
            };
            assert_eq!(bits, Some(expected), "{encoder:?} {clip:?}");
            if hevc {
                let tag = video.codec_tag.as_deref();
                assert_eq!(tag, Some("hvc1"), "{encoder:?} {clip:?}");
            }
        }
    }
}

#[test]
fn a_cancelled_export_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let source = vc_testkit::clip(Clip::MovProresPcm);
    let cancel = CancelToken::default();

    // At the first word from FFmpeg.
    let result = export_to(&source, dir.path(), &cancel, &mut |_| cancel.cancel());

    // It may have been done already.
    match result {
        Ok(None) => assert!(names(dir.path()).is_empty()),
        Ok(Some(_)) => assert_eq!(names(dir.path()), ["film.mp4"]),
        Err(error) => panic!("{error}"),
    }
}
