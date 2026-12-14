//! Exports cuts of `Clip::Mp4Gop` (a keyframe exactly every second) with the real `ffmpeg` and
//! `ffprobe` on PATH.
//!
//! Scenarios and the attributes they check:
//! 1. Two pieces on keyframes become one file that Media Player plays, as long as the pieces,
//!    with its sound as long as its picture and its subtitles kept: `duration` of the file and
//!    of its video, the audio's against the video's, a subtitle stream, `verdict()`,
//!    `mp4_layout.faststart`.
//! 2. No frame of the cut is encoded again: the hashes of its 100 video packets appear among
//!    the source's, in the same order.
//! 3. A cut that is not on a keyframe starts at the keyframe before it: `duration`, the hash
//!    of the first video packet against the source's packet at 1 s.
//! 4. A cancelled token exports nothing: `Ok(None)`, what is in the folder.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use vc_core::cut::{copy_cut, CutPlan};
use vc_core::export::{plan, Capabilities, Choices};
use vc_core::media::{MediaInfo, StreamKind};
use vc_core::media_player::verdict;
use vc_core::project::Range;
use vc_ffmpeg::error::FfmpegError;
use vc_ffmpeg::export::{export, Exported, Target};
use vc_ffmpeg::job::CancelToken;
use vc_ffmpeg::probe::{probe, PROBE_TIMEOUT};
use vc_ffmpeg::proxy::Ffmpeg;
use vc_ffmpeg::run::SystemRunner;
use vc_testkit::Clip;

/// The keyframes of `Clip::Mp4Gop`.
const KEYFRAMES: [f64; 6] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];

/// One frame at 25 fps.
const FRAME: f64 = 0.04;

/// The packets of one second.
const PER_SECOND: usize = 25;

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

fn cut_of(kept: &[(f64, f64)]) -> CutPlan {
    let kept: Vec<Range> = kept
        .iter()
        .map(|&(start, end)| Range { start, end })
        .collect();
    copy_cut(&kept, &KEYFRAMES).unwrap()
}

/// Exports the `cut` of `source` to `film.mp4` in `dir`.
fn export_cut(
    source: &Path,
    cut: &CutPlan,
    dir: &Path,
    cancel: &CancelToken,
) -> Result<Option<Exported>, FfmpegError> {
    let media = probed(source);
    let plan = plan(source, &media, &Choices::default(), SOFTWARE).unwrap();
    let target = Target {
        path: dir.join("film.mp4"),
        replace: false,
    };
    export(
        ffmpeg(),
        source,
        &media,
        &plan,
        Some(cut),
        &target,
        cancel,
        &mut |_| {},
    )
}

fn exported(source: &Path, cut: &CutPlan, dir: &Path) -> Exported {
    export_cut(source, cut, dir, &CancelToken::default())
        .unwrap_or_else(|error| panic!("{error} ({:?})", error.detail()))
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

/// A hash of each packet of the main video, in order.
fn packet_hashes(path: &Path) -> Vec<String> {
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        // The same form of H.264 whether the parameter sets travel in the packets or beside
        // them: a copy may move them, an encode changes the pictures.
        .args(["-map", "0:v:0", "-c", "copy", "-bsf:v", "h264_mp4toannexb"])
        .args(["-f", "framemd5", "-"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{path:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.rsplit(',').next().unwrap().trim().to_owned())
        .collect()
}

/// Whether every one of `part` occurs in `whole`, in the same order.
fn in_order_within(part: &[String], whole: &[String]) -> bool {
    let mut rest = whole.iter();
    part.iter().all(|hash| rest.any(|other| other == hash))
}

#[test]
fn pieces_on_keyframes_become_a_film_that_plays() {
    let dir = tempfile::tempdir().unwrap();
    let cut = cut_of(&[(1.0, 3.0), (4.0, 6.0)]);

    let done = exported(&vc_testkit::clip(Clip::Mp4Gop), &cut, dir.path());

    let media = probed(&done.path);
    let length = media.duration.unwrap();
    assert!((length - 4.0).abs() <= FRAME, "{length}");
    let video = media.main_video().unwrap().duration.unwrap();
    assert!((video - 4.0).abs() <= FRAME, "{video}");
    let audio = media.main_audio().unwrap().duration.unwrap();
    assert!(
        (audio - video).abs() <= FRAME,
        "audio {audio}, video {video}"
    );
    assert!(
        media
            .streams
            .iter()
            .any(|stream| stream.kind == StreamKind::Subtitle),
        "{:?}",
        media.streams
    );
    let verdict = verdict(&done.path, &media);
    assert!(verdict.plays(), "{:?}", verdict.reasons);
    assert_eq!(media.mp4_layout.map(|layout| layout.faststart), Some(true));
}

#[test]
fn no_frame_of_a_cut_is_encoded_again() {
    let dir = tempfile::tempdir().unwrap();
    let source = vc_testkit::clip(Clip::Mp4Gop);
    let cut = cut_of(&[(1.0, 3.0), (4.0, 6.0)]);

    let done = exported(&source, &cut, dir.path());

    let made = packet_hashes(&done.path);
    let original = packet_hashes(&source);
    assert_eq!(made.len(), 4 * PER_SECOND);
    assert!(in_order_within(&made, &original), "{made:?}");
}

#[test]
fn a_cut_between_keyframes_starts_at_the_keyframe_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let source = vc_testkit::clip(Clip::Mp4Gop);
    let cut = cut_of(&[(1.5, 3.0)]);

    let done = exported(&source, &cut, dir.path());

    let length = probed(&done.path).duration.unwrap();
    assert!((length - 2.0).abs() <= FRAME, "{length}");
    let first = packet_hashes(&done.path)[0].clone();
    // The keyframe at 1 s.
    assert_eq!(first, packet_hashes(&source)[PER_SECOND]);
}

#[test]
fn a_cancelled_cut_exports_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let cut = cut_of(&[(1.0, 3.0)]);
    let cancel = CancelToken::default();
    cancel.cancel();

    let result = export_cut(&vc_testkit::clip(Clip::Mp4Gop), &cut, dir.path(), &cancel);

    assert!(matches!(result, Ok(None)), "{result:?}");
    assert_eq!(names(dir.path()), Vec::<String>::new());
}
