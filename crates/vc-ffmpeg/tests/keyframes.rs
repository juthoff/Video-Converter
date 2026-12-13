//! Lists keyframes with the real `ffprobe` on PATH.
//!
//! Scenarios and the attributes they check:
//! 1. The clip for cutting (`Clip::Mp4Gop`, a keyframe exactly every second) has its six
//!    keyframes at 0 to 5 seconds, sorted: returned times, each within 1 ms.
//! 2. The start the file starts at is subtracted from every time, and none is left out:
//!    returned times with `start` 1.0, each within 1 ms.
//! 3. `make` lists the keyframes and stores them under the stamp; a second `make` takes them
//!    from there without running ffprobe: returned times, first line and number of lines of
//!    `keyframes.txt`, result of the second `make`.
//! 4. A token cancelled before the start gives nothing: `Ok(None)`.
//! 5. A two-second clip with x264's default keyframe interval has at least one keyframe, the
//!    first at its start: number of times, first time within 1 ms.

use std::fs;
use std::path::{Path, PathBuf};

use vc_ffmpeg::job::CancelToken;
use vc_ffmpeg::keyframes::{make, read, KEYFRAMES_NAME};
use vc_ffmpeg::probe::{probe, PROBE_TIMEOUT};
use vc_ffmpeg::run::SystemRunner;
use vc_testkit::Clip;

const FFPROBE: &str = "ffprobe";

/// What the tests call the file the keyframes are of.
const STAMP: &str = "stamp";

/// How far a time may be from the one expected, in seconds.
const TOLERANCE: f64 = 0.001;

/// The index of the main video stream of `clip`, as `probe` sees it.
fn video_stream(clip: &Path) -> u32 {
    let runner = SystemRunner {
        timeout: PROBE_TIMEOUT,
        ..SystemRunner::default()
    };
    let media = probe(Path::new(FFPROBE), &runner, clip)
        .unwrap_or_else(|error| panic!("{clip:?}: {error} ({:?})", error.detail()));
    media
        .main_video()
        .unwrap_or_else(|| panic!("{clip:?} has no main video"))
        .index
}

fn listed(clip: &Path, start: f64) -> Vec<f64> {
    read(
        Path::new(FFPROBE),
        clip,
        video_stream(clip),
        start,
        &CancelToken::default(),
    )
    .unwrap_or_else(|error| panic!("{clip:?}: {error} ({:?})", error.detail()))
    .expect("not cancelled")
}

fn assert_times_near(found: &[f64], expected: &[f64]) {
    assert_eq!(found.len(), expected.len(), "{found:?} vs {expected:?}");
    for (time, want) in found.iter().zip(expected) {
        assert!(
            (time - want).abs() <= TOLERANCE,
            "{found:?} vs {expected:?}"
        );
    }
}

fn gop_clip() -> PathBuf {
    vc_testkit::clip(Clip::Mp4Gop)
}

#[test]
fn the_clip_for_cutting_has_a_keyframe_every_second() {
    let found = listed(&gop_clip(), 0.0);

    assert_times_near(&found, &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
    assert!(found.is_sorted(), "{found:?}");
}

#[test]
fn the_start_is_subtracted_and_no_time_is_left_out() {
    let found = listed(&gop_clip(), 1.0);

    assert_times_near(&found, &[-1.0, 0.0, 1.0, 2.0, 3.0, 4.0]);
}

#[test]
fn make_stores_the_keyframes_and_takes_them_from_there_the_next_time() {
    let clip = gop_clip();
    let stream = video_stream(&clip);
    let dir = tempfile::tempdir().unwrap();
    let cancel = CancelToken::default();

    let first = make(
        Path::new(FFPROBE),
        &clip,
        stream,
        0.0,
        dir.path(),
        STAMP,
        &cancel,
    )
    .unwrap_or_else(|error| panic!("{error} ({:?})", error.detail()))
    .expect("not cancelled");

    assert_times_near(&first, &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
    let stored = fs::read_to_string(dir.path().join(KEYFRAMES_NAME)).expect("keyframes.txt");
    let lines: Vec<&str> = stored.lines().collect();
    assert_eq!(lines.first(), Some(&STAMP), "{stored:?}");
    assert_eq!(lines.len(), 1 + first.len(), "{stored:?}");

    let no_ffprobe = dir.path().join("no-ffprobe-here");
    let second = make(&no_ffprobe, &clip, stream, 0.0, dir.path(), STAMP, &cancel)
        .unwrap_or_else(|error| panic!("not from the cache: {error}"));

    assert_eq!(second, Some(first));
}

#[test]
fn a_token_cancelled_before_the_start_gives_nothing() {
    let clip = gop_clip();
    let stream = video_stream(&clip);
    let cancel = CancelToken::default();
    cancel.cancel();

    let result = read(Path::new(FFPROBE), &clip, stream, 0.0, &cancel);

    assert!(matches!(result, Ok(None)), "{result:?}");
}

#[test]
fn a_clip_with_the_default_keyframe_interval_has_its_first_keyframe_at_the_start() {
    let found = listed(&vc_testkit::clip(Clip::Mp4H264Aac), 0.0);

    assert!(!found.is_empty(), "no keyframe");
    assert!(found[0].abs() <= TOLERANCE, "{found:?}");
}
