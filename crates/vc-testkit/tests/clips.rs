//! Generates clips with the real `ffmpeg` on PATH and checks them with `ffprobe`.
//!
//! Scenarios and the attributes they check:
//! 1. Every clip is generated as its recipe says: returned path, file length, stream types and
//!    codecs from ffprobe, duration from ffprobe.
//! 2. `moov` comes before `mdat` exactly in the faststart clips: order of the top-level ISO BMFF
//!    boxes.
//! 3. A clip is generated once and reused: returned path, modified time and length.
//! 4. Parallel requests for one clip yield one intact file: every returned path, entries in the
//!    dir, ffprobe streams.
//! 5. A failing ffmpeg leaves nothing behind: error variant, `to_string()`, entries in the dir.
//! 6. `clip()` caches in the repo's fixtures: returned path, the file exists.
//! 7. A missing target directory is created: returned path, the file exists.
//! 8. Top-level `moof` boxes are in exactly the fragmented clips: types of the top-level ISO
//!    BMFF boxes.
//! 9. The rich clip carries its languages, dispositions, cover picture, container tags and
//!    chapters, and the side files are gone: ffprobe's stream, chapter and format lines,
//!    entries in the dir.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Barrier;
use std::thread;

use vc_testkit::{fixtures_dir, generate, Clip, ClipError};

const FFMPEG: &str = "ffmpeg";

/// Runs `ffprobe -v error -show_entries <entries> -of csv=p=0 <path>` and returns its stdout.
fn ffprobe(path: &Path, entries: &str) -> String {
    ffprobe_as(path, entries, "csv=p=0")
}

/// Runs `ffprobe -v error -show_entries <entries> -of <format> <path>` and returns its stdout.
fn ffprobe_as(path: &Path, entries: &str, format: &str) -> String {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", entries, "-of", format])
        .arg(path)
        .output()
        .expect("ffprobe must be on PATH");
    assert!(
        output.status.success(),
        "ffprobe rejects {path:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// `(codec_type, codec_name)` of every stream in the file, sorted.
fn streams(path: &Path) -> Vec<(String, String)> {
    let mut streams: Vec<(String, String)> = ffprobe(path, "stream=codec_type,codec_name")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            // ffprobe prints the entries in its own order: codec_name, then codec_type.
            let (codec, kind) = line
                .split_once(',')
                .unwrap_or_else(|| panic!("{path:?}: unexpected ffprobe line {line:?}"));
            (kind.to_owned(), codec.to_owned())
        })
        .collect();
    streams.sort();
    streams
}

/// The streams the clip's recipe promises, in the form `streams` returns.
fn expected_streams(clip: Clip) -> Vec<(String, String)> {
    let spec = clip.spec();
    let codecs: [(&str, Option<&str>); 2] = [("video", spec.video), ("audio", spec.audio)];
    let mut streams: Vec<(String, String)> = codecs
        .into_iter()
        .filter_map(|(kind, codec)| Some((kind.to_owned(), codec?.to_owned())))
        .chain(
            spec.other_streams
                .iter()
                .map(|(kind, codec)| ((*kind).to_owned(), (*codec).to_owned())),
        )
        .collect();
    streams.sort();
    streams
}

fn duration_seconds(path: &Path) -> f64 {
    let duration = ffprobe(path, "format=duration");
    duration
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("{path:?}: duration {duration:?}"))
}

/// Types of the top-level ISO BMFF boxes (`ftyp`, `moov`, `mdat`, ...), in file order.
fn top_level_boxes(path: &Path) -> Vec<String> {
    let bytes = fs::read(path).unwrap();
    let mut boxes = Vec::new();
    let mut offset = 0;
    while offset + 8 <= bytes.len() {
        let header = &bytes[offset..];
        let size = match u32::from_be_bytes(header[0..4].try_into().unwrap()) {
            0 => (bytes.len() - offset) as u64, // the box runs to the end of the file
            1 => u64::from_be_bytes(header[8..16].try_into().unwrap()), // 64-bit size
            size => u64::from(size),
        };
        let name = String::from_utf8_lossy(&header[4..8]).into_owned();
        assert!(
            size >= 8,
            "{path:?}: box {name:?} at {offset} has size {size}"
        );
        boxes.push(name);
        offset += usize::try_from(size).unwrap();
    }
    boxes
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    entries
}

#[test]
fn every_clip_is_generated_as_its_recipe_says() {
    let dir = tempfile::tempdir().unwrap();
    for clip in Clip::ALL {
        let path = generate(dir.path(), clip, OsStr::new(FFMPEG))
            .unwrap_or_else(|error| panic!("{clip:?}: {error}"));

        assert_eq!(path, dir.path().join(clip.file_name()), "{clip:?}");
        assert!(
            fs::metadata(&path).unwrap().len() > 0,
            "{clip:?}: empty file"
        );
        assert_eq!(streams(&path), expected_streams(clip), "{clip:?}");
        let duration = duration_seconds(&path);
        let seconds = clip.seconds();
        assert!(
            (duration - f64::from(seconds)).abs() <= 0.5,
            "{clip:?}: lasts {duration} s, not about {seconds} s"
        );
    }
}

#[test]
fn moov_comes_before_mdat_exactly_in_faststart_clips() {
    let dir = tempfile::tempdir().unwrap();
    for clip in Clip::ALL {
        let Some(faststart) = clip.spec().faststart else {
            continue;
        };
        let path = generate(dir.path(), clip, OsStr::new(FFMPEG))
            .unwrap_or_else(|error| panic!("{clip:?}: {error}"));

        let boxes = top_level_boxes(&path);
        let position = |name: &str| {
            boxes
                .iter()
                .position(|found| found == name)
                .unwrap_or_else(|| panic!("{clip:?}: no {name} box in {boxes:?}"))
        };
        assert_eq!(
            position("moov") < position("mdat"),
            faststart,
            "{clip:?}: moov before mdat? boxes are {boxes:?}"
        );
    }
}

#[test]
fn top_level_moof_boxes_are_in_exactly_the_fragmented_clips() {
    let dir = tempfile::tempdir().unwrap();
    for clip in Clip::ALL {
        if clip.spec().faststart.is_none() {
            continue; // not an ISO BMFF file
        }
        let path = generate(dir.path(), clip, OsStr::new(FFMPEG))
            .unwrap_or_else(|error| panic!("{clip:?}: {error}"));

        let boxes = top_level_boxes(&path);
        assert_eq!(
            boxes.iter().any(|name| name == "moof"),
            clip.spec().fragmented,
            "{clip:?}: boxes are {boxes:?}"
        );
    }
}

#[test]
fn the_rich_clip_carries_languages_cover_tags_and_chapters() {
    let dir = tempfile::tempdir().unwrap();

    let path = generate(dir.path(), Clip::Mp4Rich, OsStr::new(FFMPEG)).unwrap();

    let entries_shown = "stream=index,codec_type:stream_tags=language\
                         :stream_disposition=default,attached_pic\
                         :format_tags=title,artist\
                         :chapter=start_time,end_time:chapter_tags=title";
    let described = ffprobe_as(&path, entries_shown, "compact=p=0");
    // The chapters make the MP4 muxer add a chapter text track (index 4), and it puts the cover
    // picture last.
    assert_eq!(
        described.lines().collect::<Vec<_>>(),
        [
            "index=0|codec_type=video|disposition:default=1|disposition:attached_pic=0|tag:language=und",
            "index=1|codec_type=audio|disposition:default=1|disposition:attached_pic=0|tag:language=eng",
            "index=2|codec_type=audio|disposition:default=0|disposition:attached_pic=0|tag:language=deu",
            "index=3|codec_type=subtitle|disposition:default=1|disposition:attached_pic=0|tag:language=eng",
            "index=4|codec_type=data|disposition:default=0|disposition:attached_pic=0|tag:language=eng",
            "index=5|codec_type=video|disposition:default=0|disposition:attached_pic=1",
            "start_time=0.000000|end_time=1.000000|tag:title=Opening",
            "start_time=1.000000|end_time=2.000000|tag:title=Ending",
            "tag:title=Rich clip|tag:artist=vc-testkit",
        ],
        "{described}"
    );
    assert_eq!(entries(dir.path()), vec![path]);
}

#[test]
fn a_clip_is_generated_once_and_reused() {
    let dir = tempfile::tempdir().unwrap();
    let first = generate(dir.path(), Clip::Mp4H264Aac, OsStr::new(FFMPEG)).unwrap();
    let before = fs::metadata(&first).unwrap();

    let second = generate(dir.path(), Clip::Mp4H264Aac, OsStr::new(FFMPEG)).unwrap();

    let after = fs::metadata(&second).unwrap();
    assert_eq!(second, first);
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());
    assert_eq!(after.len(), before.len());
}

#[test]
fn a_missing_directory_is_created() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("not").join("there yet");

    let path = generate(&nested, Clip::M4aAac, OsStr::new(FFMPEG)).unwrap();

    assert_eq!(path, nested.join(Clip::M4aAac.file_name()));
    assert!(path.is_file(), "{}", path.display());
}

#[test]
fn parallel_requests_for_one_clip_yield_one_intact_file() {
    const THREADS: usize = 8;
    let dir = tempfile::tempdir().unwrap();
    let start = Barrier::new(THREADS);

    let results: Vec<_> = thread::scope(|scope| {
        let handles: Vec<_> = (0..THREADS)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    generate(dir.path(), Clip::Mp4H264Aac, OsStr::new(FFMPEG))
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect()
    });

    let expected = dir.path().join(Clip::Mp4H264Aac.file_name());
    for result in &results {
        assert_eq!(result.as_ref().ok(), Some(&expected), "{result:?}");
    }
    assert_eq!(entries(dir.path()), vec![expected.clone()]);
    assert_eq!(streams(&expected), expected_streams(Clip::Mp4H264Aac));
}

#[test]
fn a_failing_ffmpeg_leaves_nothing_behind() {
    // `ffprobe` stands in for an ffmpeg that fails: it rejects ffmpeg's output options and exits
    // non-zero. Being a real program rather than a script, it behaves the same on every platform.
    let dir = tempfile::tempdir().unwrap();
    let file_name = Clip::Mp4H264Aac.file_name();

    let error = generate(dir.path(), Clip::Mp4H264Aac, OsStr::new("ffprobe"))
        .expect_err("ffprobe cannot generate a clip");

    let ClipError::FfmpegFailed { stderr, .. } = &error else {
        panic!("expected FfmpegFailed, got {error:?}");
    };
    let message = error.to_string();
    assert!(
        message.contains(&file_name),
        "{file_name} not in {message:?}"
    );
    let last_line = stderr
        .trim()
        .lines()
        .last()
        .unwrap_or_else(|| panic!("no stderr kept: {error:?}"));
    assert!(
        message.contains(last_line),
        "{last_line:?} not in {message:?}"
    );
    assert_eq!(entries(dir.path()), Vec::<PathBuf>::new());
}

#[test]
fn clip_is_cached_in_the_fixtures_dir() {
    let path = vc_testkit::clip(Clip::Mp4H264Aac);

    assert_eq!(path, fixtures_dir().join(Clip::Mp4H264Aac.file_name()));
    assert!(path.is_file(), "{path:?}");
}
