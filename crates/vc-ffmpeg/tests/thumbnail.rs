//! Makes thumbnails with the real `ffmpeg` on PATH.
//!
//! The films are written by the tests themselves: ten seconds with a keyframe every second, so
//! that the keyframe seeks of the poster and of most strip frames find a picture. (The clips of
//! `vc-testkit` last two seconds with a single keyframe at the start, and a keyframe seek to any
//! later time finds none there.) The audio-only clip comes from `vc-testkit`.
//!
//! Scenarios and the attributes they check:
//! 1. An MP4 with H.264 gives a poster and a strip of at most 20 frames, every one a JPEG of the
//!    expected size (poster 320 × 180, strip frames 160 × 90), with `complete` listing the strip
//!    and no `.part` file left; `cached` then returns the same: returned `Thumbnails`, length of
//!    `strip`, JPEG start and size of each file, lines of `complete`, `.part` files, `cached()`.
//! 2. A film with cover art takes its poster from the video, not from the 64 × 64 cover: size of
//!    the poster.
//! 3. An audio-only file and a text file are failed jobs with FFmpeg's complaint as detail:
//!    error `kind()`, `detail()`.
//! 4. A token cancelled before the start gives no thumbnails and leaves no `.part` and no
//!    `complete`: `Ok(None)`, entries of the folder.
//! 5. A token cancelled from another thread shortly after the start gives no thumbnails and
//!    leaves no `.part` and no `complete`; if the work was faster than the cancel, it is
//!    complete: result, entries of the folder.
//! 6. A two-second clip whose only keyframe is at 0 (the `vc-testkit` clip, checked with
//!    `ffprobe`) still gets a poster, taken at the start, and is complete: number of keyframes,
//!    returned `poster`, JPEG start and size of the poster, size of each strip frame, `complete`
//!    exists, `.part` files.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use vc_core::error::ErrorKind;
use vc_core::preview::STRIP_FRAMES;
use vc_ffmpeg::error::FfmpegError;
use vc_ffmpeg::job::CancelToken;
use vc_ffmpeg::thumbnail::{cached, generate, Thumbnails};
use vc_testkit::Clip;

const FFMPEG: &str = "ffmpeg";
const FFPROBE: &str = "ffprobe";

/// What the tests call the file the pictures are of.
const STAMP: &str = "stamp";

/// Writes ten seconds of 320 × 180 test picture at 25 frames per second with a keyframe every
/// second as an MP4 to `path`, with a 64 × 64 cover picture when `cover` is set.
fn write_film(path: &Path, cover: bool) {
    let mut args: Vec<&str> = vec![
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=10:size=320x180:rate=25",
    ];
    #[rustfmt::skip] // one option and its value per line
    let cover_args = [
        "-f", "lavfi", "-i", "color=c=blue:size=64x64:duration=0.04:rate=25",
        "-map", "0:v",
        "-map", "1:v",
        "-c:v:1", "mjpeg",
        "-disposition:v:1", "attached_pic",
    ];
    #[rustfmt::skip] // one option and its value per line
    let video_args = [
        "-c:v:0", "libx264",
        "-preset:v:0", "ultrafast",
        "-pix_fmt:v:0", "yuv420p",
        "-g:v:0", "25",
        "-f", "mp4",
    ];
    if cover {
        args.extend(cover_args);
    }
    args.extend(video_args);
    let output = Command::new(FFMPEG)
        .args(&args)
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|error| panic!("ffmpeg could not be started: {error}"));
    assert!(
        output.status.success(),
        "ffmpeg could not write the film:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A folder with a film in it, and where its thumbnails go (not created yet).
struct Setup {
    /// Holds the film and the thumbnails; removed when the test ends.
    _dir: tempfile::TempDir,
    film: PathBuf,
    out: PathBuf,
}

fn setup(cover: bool) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let film = dir.path().join("film.mp4");
    write_film(&film, cover);
    let out = dir.path().join("thumbs").join("0123456789abcdef");
    Setup {
        _dir: dir,
        film,
        out,
    }
}

fn make(
    source: &Path,
    duration: Option<f64>,
    out: &Path,
    cancel: &CancelToken,
) -> Result<Option<Thumbnails>, FfmpegError> {
    generate(Path::new(FFMPEG), source, duration, out, STAMP, cancel)
}

/// Width and height from the start-of-frame segment of a JPEG, or `None` when `bytes` is not
/// one.
fn jpeg_size(bytes: &[u8]) -> Option<(u16, u16)> {
    if bytes.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut at = 2;
    loop {
        if *bytes.get(at)? != 0xFF {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        if marker == 0xFF {
            // A fill byte before the marker.
            at += 1;
            continue;
        }
        let length = usize::from(u16::from_be_bytes([
            *bytes.get(at + 2)?,
            *bytes.get(at + 3)?,
        ]));
        // SOF0 to SOF15, except DHT (C4), JPG (C8) and DAC (CC), which share the range.
        let start_of_frame =
            (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker);
        if start_of_frame {
            // Length (2 bytes), precision (1), height (2), width (2).
            let height = u16::from_be_bytes([*bytes.get(at + 5)?, *bytes.get(at + 6)?]);
            let width = u16::from_be_bytes([*bytes.get(at + 7)?, *bytes.get(at + 8)?]);
            return Some((width, height));
        }
        at += 2 + length;
    }
}

fn assert_jpeg_of_size(path: &Path, size: (u16, u16)) {
    let bytes = fs::read(path).unwrap_or_else(|error| panic!("{path:?}: {error}"));
    assert!(bytes.starts_with(&[0xFF, 0xD8]), "{path:?} is no JPEG");
    assert_eq!(jpeg_size(&bytes), Some(size), "{path:?}: (width, height)");
}

/// The names of the entries of `dir`; none when there is no `dir`.
fn entries(dir: &Path) -> Vec<String> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    read.map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

fn assert_nothing_unfinished(dir: &Path) {
    let names = entries(dir);
    assert!(
        names
            .iter()
            .all(|name| !name.ends_with(".part") && name != "complete"),
        "{names:?}"
    );
}

#[test]
fn an_mp4_with_h264_gives_a_poster_and_a_strip_of_small_jpegs() {
    let setup = setup(false);

    let thumbnails = make(&setup.film, Some(10.0), &setup.out, &CancelToken::default())
        .unwrap_or_else(|error| panic!("{error}: {:?}", error.detail()))
        .expect("not cancelled");

    assert_eq!(thumbnails.poster, setup.out.join("poster.jpg"));
    assert_jpeg_of_size(&thumbnails.poster, (320, 180));
    assert!(!thumbnails.strip.is_empty(), "no strip frame");
    assert!(
        thumbnails.strip.len() <= STRIP_FRAMES,
        "{:?}",
        thumbnails.strip
    );
    for frame in &thumbnails.strip {
        assert_eq!(frame.parent(), Some(setup.out.as_path()), "{frame:?}");
        assert_jpeg_of_size(frame, (160, 90));
    }
    let listed: Vec<String> = fs::read_to_string(setup.out.join("complete"))
        .expect("a complete file")
        .lines()
        .skip(1) // the stamp
        .map(str::to_owned)
        .collect();
    let strip_names: Vec<String> = thumbnails
        .strip
        .iter()
        .map(|frame| frame.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(listed, strip_names);
    assert!(
        entries(&setup.out)
            .iter()
            .all(|name| !name.ends_with(".part")),
        "{:?}",
        entries(&setup.out)
    );
    assert_eq!(cached(&setup.out, STAMP), Some(thumbnails));
}

#[test]
fn a_film_with_cover_art_takes_its_poster_from_the_video() {
    let setup = setup(true);

    let thumbnails = make(&setup.film, Some(10.0), &setup.out, &CancelToken::default())
        .unwrap_or_else(|error| panic!("{error}: {:?}", error.detail()))
        .expect("not cancelled");

    // The cover, scaled to the poster's height, would be 180 × 180.
    assert_jpeg_of_size(&thumbnails.poster, (320, 180));
}

#[test]
fn an_audio_only_file_and_a_text_file_are_failed_jobs_with_a_detail() {
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("notes.mp4");
    fs::write(&text, "This is not a video.\n").unwrap();

    for source in [vc_testkit::clip(Clip::M4aAac), text] {
        let out = dir.path().join("thumbs").join(source.file_name().unwrap());

        let error = make(&source, Some(2.0), &out, &CancelToken::default())
            .expect_err("no picture to take");

        assert_eq!(
            error.kind(),
            ErrorKind::FfmpegFailed,
            "{source:?}: {error:?}"
        );
        let detail = error.detail().unwrap_or_default();
        assert!(!detail.trim().is_empty(), "{source:?}: {error:?}");
    }
}

#[test]
fn a_token_cancelled_before_the_start_gives_nothing_and_leaves_nothing() {
    let setup = setup(false);
    let cancel = CancelToken::default();
    cancel.cancel();

    let result = make(&setup.film, Some(10.0), &setup.out, &cancel);

    assert!(matches!(result, Ok(None)), "{result:?}");
    assert_nothing_unfinished(&setup.out);
}

#[test]
fn a_token_cancelled_from_another_thread_leaves_no_part_file() {
    let setup = setup(false);
    let cancel = CancelToken::default();
    let (sender, receiver) = mpsc::channel();
    let (film, out, token) = (setup.film.clone(), setup.out.clone(), cancel.clone());
    thread::spawn(move || {
        let _ = sender.send(make(&film, Some(10.0), &out, &token));
    });

    thread::sleep(Duration::from_millis(50));
    cancel.cancel();
    let result = receiver
        .recv_timeout(Duration::from_secs(30))
        .expect("generate did not return after cancel");

    match result {
        Ok(None) => assert_nothing_unfinished(&setup.out),
        // The work was faster than the cancel.
        Ok(Some(thumbnails)) => {
            assert!(setup.out.join("complete").is_file(), "{thumbnails:?}");
            assert!(
                entries(&setup.out)
                    .iter()
                    .all(|name| !name.ends_with(".part")),
                "{:?}",
                entries(&setup.out)
            );
        }
        Err(error) => panic!("{error}: {:?}", error.detail()),
    }
}

/// How many packets of the first video stream of `path` are keyframes, as `ffprobe` says.
fn keyframes(path: &Path) -> usize {
    let output = Command::new(FFPROBE)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=flags",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|error| panic!("ffprobe could not be started: {error}"));
    assert!(
        output.status.success(),
        "ffprobe could not read {path:?}:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|flags| flags.starts_with('K'))
        .count()
}

#[test]
fn a_clip_whose_only_keyframe_is_at_the_start_still_gets_a_poster() {
    let clip = vc_testkit::clip(Clip::Mp4H264NoAudio);
    assert_eq!(keyframes(&clip), 1, "premise: {clip:?} has one keyframe");
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("thumbs").join("0123456789abcdef");
    let duration = f64::from(vc_testkit::DURATION_SECONDS);

    let thumbnails = make(&clip, Some(duration), &out, &CancelToken::default())
        .unwrap_or_else(|error| panic!("{error}: {:?}", error.detail()))
        .expect("not cancelled");

    assert_eq!(thumbnails.poster, out.join("poster.jpg"));
    assert_jpeg_of_size(&thumbnails.poster, (320, 180));
    for frame in &thumbnails.strip {
        assert_jpeg_of_size(frame, (160, 90));
    }
    assert!(out.join("complete").is_file(), "{:?}", entries(&out));
    assert!(
        entries(&out).iter().all(|name| !name.ends_with(".part")),
        "{:?}",
        entries(&out)
    );
}
