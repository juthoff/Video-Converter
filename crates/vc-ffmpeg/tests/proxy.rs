//! Builds preview proxies with the real `ffmpeg` and `ffprobe` on PATH.
//!
//! The sources are `vc-testkit` clips (two seconds, 320 × 180), read with `probe` as the app
//! reads them. The cancel scenario writes a longer film of its own, so that the work is still
//! running when the cancel comes.
//!
//! Scenarios and the attributes they check:
//! 1. The proxy of the MKV with H.264 and AC-3 is an MP4 with faststart and exactly one H.264
//!    `yuv420p` video stream and one stereo AAC stream, as many video frames as the source, the
//!    source's height (it is below 540), and plays directly: container names, `mp4_layout`,
//!    kind, codec, pixel format and channels of every stream, packet counts of both files,
//!    `height`, `playback()`; returned path, `.part` files left.
//! 2. The progress reported while it is built lies within 0..=1 and never goes back: the
//!    fractions received.
//! 3. The QuickTime file with ProRes and PCM gets a proxy that plays directly: kinds and codecs
//!    of the streams, `playback()`.
//! 4. The source file is left as it was: its size and modification time before and after.
//! 5. A token cancelled once FFmpeg has started writing gives no proxy and leaves no file:
//!    `Ok(None)`, entries of the proxy folder.
//! 6. A transport stream without sound that starts after 10 s and has B-frames (written by the
//!    test) gives a proxy with the same video frames, counted from zero (ADR 0009): its first
//!    video frame is at 0, and every frame lies as far from the first as in the source: number
//!    of frames and of packets, time of the first frame, times of all frames against the
//!    source's minus its first.
//! 7. The same holds for files whose sound starts before the video (issue #103): a transport
//!    stream where it does by a part of a frame, as they usually are, and by half a second, also
//!    next to another sound that starts earlier still, and a Matroska file. Sound and picture
//!    stay together: the time of the first frame, times of all frames against the source's minus
//!    its first, the time at which a tone sets in against its time in the source.
//! 8. HDR video (PQ and HLG) and BT.2020 video gets a proxy that says it is BT.709, plays
//!    directly, and shows a grey that is neither black nor white and a red that is red; also
//!    through tone mapping, where this FFmpeg can do that (issue #100): color tags, `playback()`,
//!    mean brightness and colours.
//! 11. PQ video stored with another matrix than BT.2020 non-constant luminance (`bt2020c`,
//!     `bt709`) or as RGB (`gbrp10le`, `gbr`) gets a proxy that plays directly; one that says it
//!     is BT.709 and shows a grey and a red as scenario 8 does, with and without tone mapping
//!     (issue #130), except RGB without tone mapping, which `colorspace` cannot take; and,
//!     except for `bt2020c`, whose clip holds non-constant-luminance values, colours within 3 of
//!     the same clip stored as `bt2020nc`: `playback()`, color tags, mean colours.
//! 9. A second without any sound in the middle of it is filled with silence, so that no player
//!    has to, and the sound after it stays where it was (issue #101): the longest time between
//!    two audio packets, the time at which a tone sets in.
//! 10. A file that is longer than it says gets no proxy, also when its sound starts so late that
//!     FFmpeg reports no progress before that (issue #95): error variant, files left.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use vc_core::media::{MediaInfo, Mp4Layout, StreamKind};
use vc_core::preview::{playback, proxy_height, Playback};
use vc_ffmpeg::error::FfmpegError;
use vc_ffmpeg::job::CancelToken;
use vc_ffmpeg::probe::{probe, PROBE_TIMEOUT};
use vc_ffmpeg::proxy::{build, Ffmpeg};
use vc_ffmpeg::run::SystemRunner;
use vc_testkit::Clip;

const FFMPEG: &str = "ffmpeg";
const FFPROBE: &str = "ffprobe";

/// What says which file a proxy is made from.
const STAMP: &str = "12 34 \"/videos/film.mkv\"";

fn probed(path: &Path) -> MediaInfo {
    let runner = SystemRunner {
        timeout: PROBE_TIMEOUT,
        ..SystemRunner::default()
    };
    probe(Path::new(FFPROBE), &runner, path)
        .unwrap_or_else(|error| panic!("{path:?}: {error} ({:?})", error.detail()))
}

/// Runs `command` to its end, which has to be a good one, and returns what it printed.
fn run(command: &mut Command) -> Output {
    let output = command
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|error| panic!("{command:?} could not be started: {error}"));
    assert!(
        output.status.success(),
        "{command:?} failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// Has FFmpeg write a clip to `path`, as `args` say.
fn write_clip(path: &Path, args: &[&str]) {
    run(Command::new(FFMPEG)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(args)
        .arg(path));
}

/// What `ffprobe` with `args` prints about the stream `stream` of `path`, as bare values.
fn ffprobe(path: &Path, stream: &str, args: &[&str]) -> String {
    let output = run(Command::new(FFPROBE)
        .args(["-v", "error", "-select_streams", stream])
        .args(args)
        .args(["-of", "csv=p=0"])
        .arg(path));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Where the proxy of a test goes in `dir`; its folder does not exist yet.
fn out_in(dir: &Path) -> PathBuf {
    dir.join("proxies").join("0123456789abcdef.mp4")
}

/// The real FFmpeg, said to be able to do tone mapping or not.
fn ffmpeg(tone_mapping: bool) -> Ffmpeg<'static> {
    Ffmpeg {
        path: Path::new(FFMPEG),
        tone_mapping,
        ffprobe: None,
        questions: None,
    }
}

/// Builds the proxy of `source` into `out`, with a token nobody cancels.
fn make(
    ffmpeg: Ffmpeg,
    source: &Path,
    out: &Path,
) -> (Result<Option<PathBuf>, FfmpegError>, Vec<f64>) {
    let media = probed(source);
    let mut fractions = Vec::new();
    let result = build(
        ffmpeg,
        source,
        &media,
        out,
        STAMP,
        &CancelToken::default(),
        &mut |fraction| fractions.push(fraction),
    );
    (result, fractions)
}

fn made(source: &Path, out: &Path) -> (PathBuf, Vec<f64>) {
    let (result, fractions) = make(ffmpeg(false), source, out);
    let path = result
        .unwrap_or_else(|error| panic!("{error}: {:?}", error.detail()))
        .expect("not cancelled");
    (path, fractions)
}

/// The names of the entries of `dir`; none when there is no `dir`.
fn entries(dir: &Path) -> Vec<String> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    read.map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

/// How many packets the first video stream of `path` has, as `ffprobe` counts them.
fn video_packets(path: &Path) -> u64 {
    let args = ["-count_packets", "-show_entries", "stream=nb_read_packets"];
    let text = ffprobe(path, "v:0", &args);
    text.trim()
        .parse()
        .unwrap_or_else(|_| panic!("{path:?}: packet count {text:?}"))
}

/// Kind, codec, pixel format and channels of every stream, in order.
#[allow(clippy::type_complexity)] // one row of facts per stream, read only by the test beside it
fn streams(info: &MediaInfo) -> Vec<(StreamKind, Option<&str>, Option<&str>, Option<u32>)> {
    info.streams
        .iter()
        .map(|stream| {
            (
                stream.kind,
                stream.codec.as_deref(),
                stream
                    .video
                    .as_ref()
                    .and_then(|video| video.pixel_format.as_deref()),
                stream.audio.as_ref().and_then(|audio| audio.channels),
            )
        })
        .collect()
}

#[test]
fn the_proxy_of_an_mkv_with_ac3_is_an_h264_aac_mp4_with_every_frame_that_plays_directly() {
    let source = vc_testkit::clip(Clip::MkvH264Ac3);
    let dir = tempfile::tempdir().unwrap();
    let out = out_in(dir.path());

    let (path, _) = made(&source, &out);

    assert_eq!(path, out);
    let proxy = probed(&out);
    assert!(
        proxy.container.split(',').any(|name| name == "mp4"),
        "{:?}",
        proxy.container
    );
    assert_eq!(
        proxy.mp4_layout,
        Some(Mp4Layout {
            faststart: true,
            fragmented: false
        })
    );
    assert_eq!(
        streams(&proxy),
        [
            (StreamKind::Video, Some("h264"), Some("yuv420p"), None),
            (StreamKind::Audio, Some("aac"), None, Some(2)),
        ]
    );
    assert_eq!(video_packets(&out), video_packets(&source), "video frames");
    let source_height = probed(&source)
        .main_video()
        .and_then(|stream| stream.video.as_ref())
        .map(|video| video.height)
        .expect("premise: the source has a video");
    assert!(source_height <= 540, "premise: {source_height}");
    let height = proxy
        .main_video()
        .and_then(|stream| stream.video.as_ref())
        .map(|video| video.height);
    assert_eq!(height, Some(source_height));
    assert_eq!(height, Some(proxy_height(source_height)));
    assert_eq!(playback(&proxy), Playback::Direct);
    assert!(
        entries(dir.path().join("proxies").as_path())
            .iter()
            .all(|name| !name.ends_with(".part")),
        "{:?}",
        entries(&dir.path().join("proxies"))
    );
}

#[test]
fn the_progress_lies_within_0_and_1_and_never_goes_back() {
    let source = vc_testkit::clip(Clip::MkvH264Ac3);
    let dir = tempfile::tempdir().unwrap();
    let out = out_in(dir.path());

    let (_, fractions) = made(&source, &out);

    assert!(!fractions.is_empty(), "no progress was reported");
    assert!(
        fractions
            .iter()
            .all(|fraction| (0.0..=1.0).contains(fraction)),
        "{fractions:?}"
    );
    assert!(
        fractions.windows(2).all(|pair| pair[0] <= pair[1]),
        "{fractions:?}"
    );
}

#[test]
fn a_quicktime_file_with_prores_and_pcm_gets_a_proxy_that_plays_directly() {
    let source = vc_testkit::clip(Clip::MovProresPcm);
    let dir = tempfile::tempdir().unwrap();
    let out = out_in(dir.path());
    assert_ne!(
        playback(&probed(&source)),
        Playback::Direct,
        "premise: the source needs a proxy"
    );

    made(&source, &out);

    let proxy = probed(&out);
    let kinds: Vec<(StreamKind, Option<&str>)> = proxy
        .streams
        .iter()
        .map(|stream| (stream.kind, stream.codec.as_deref()))
        .collect();
    assert_eq!(
        kinds,
        [
            (StreamKind::Video, Some("h264")),
            (StreamKind::Audio, Some("aac"))
        ]
    );
    assert_eq!(playback(&proxy), Playback::Direct);
}

#[test]
fn the_source_file_is_left_as_it_was() {
    let source = vc_testkit::clip(Clip::MkvH264Ac3);
    let before = fs::metadata(&source).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let out = out_in(dir.path());

    made(&source, &out);

    let after = fs::metadata(&source).unwrap();
    assert_eq!(after.len(), before.len(), "size");
    assert_eq!(
        after.modified().unwrap(),
        before.modified().unwrap(),
        "modification time"
    );
}

/// Writes 30 seconds of 1280 × 720 test picture with AC-3 sound as a Matroska file to `path`:
/// long enough that building its proxy takes a while.
fn write_long_film(path: &Path) {
    #[rustfmt::skip] // one option and its value per line
    let args = [
        "-f", "lavfi", "-i", "testsrc2=duration=30:size=1280x720:rate=25",
        "-f", "lavfi", "-i", "sine=frequency=440:duration=30",
        "-c:v", "libx264",
        "-preset", "ultrafast",
        "-pix_fmt", "yuv420p",
        "-c:a", "ac3",
        "-f", "matroska",
    ];
    write_clip(path, &args);
}

#[test]
fn a_token_cancelled_once_ffmpeg_writes_gives_no_proxy_and_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("long.mkv");
    write_long_film(&source);
    let media = probed(&source);
    let folder = dir.path().join("proxies");
    let out = folder.join("0123456789abcdef.mp4");
    let cancel = CancelToken::default();
    let (sender, receiver) = mpsc::channel();
    let (from, to, token) = (source.clone(), out.clone(), cancel.clone());
    thread::spawn(move || {
        let result = build(
            ffmpeg(false),
            &from,
            &media,
            &to,
            STAMP,
            &token,
            &mut |_| {},
        );
        let _ = sender.send(result);
    });
    let part = folder.join("0123456789abcdef.mp4.part");
    let deadline = Instant::now() + Duration::from_secs(30);
    // The file itself is there before FFmpeg starts.
    while !fs::metadata(&part).is_ok_and(|file| file.len() > 0) {
        assert!(Instant::now() < deadline, "ffmpeg never started writing");
        thread::sleep(Duration::from_millis(5));
    }

    cancel.cancel();
    let result = receiver
        .recv_timeout(Duration::from_secs(30))
        .expect("build did not return after cancel");

    assert!(matches!(result, Ok(None)), "{result:?}");
    assert_eq!(entries(&folder), Vec::<String>::new());
}

/// The times of the video frames of `path` in the order they are shown, in seconds, as the
/// decoder hands them out.
fn frame_times(path: &Path) -> Vec<f64> {
    let args = ["-show_entries", "frame=best_effort_timestamp_time"];
    ffprobe(path, "v:0", &args)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            line.trim()
                .trim_end_matches(',')
                .parse()
                .unwrap_or_else(|_| panic!("{path:?}: frame time {line:?}"))
        })
        .collect()
}

/// How many B-frames the video of `path` has.
fn b_frames(path: &Path) -> usize {
    ffprobe(path, "v:0", &["-show_entries", "frame=pict_type"])
        .lines()
        .filter(|line| line.trim().trim_end_matches(',') == "B")
        .count()
}

/// Writes 2.4 seconds of 320 × 180 H.264 with B-frames, and no sound, as an MPEG transport
/// stream to `path`, its timestamps shifted to start after 10 seconds.
fn write_late_transport_stream(path: &Path) {
    #[rustfmt::skip] // one option and its value per line
    let args = [
        "-f", "lavfi", "-i", "testsrc2=duration=2.4:size=320x180:rate=25",
        "-c:v", "libx264",
        "-preset", "veryfast",
        "-bf", "3",
        "-pix_fmt", "yuv420p",
        "-output_ts_offset", "10",
        "-f", "mpegts",
    ];
    write_clip(path, &args);
}

#[test]
fn a_source_that_starts_late_with_b_frames_gives_a_proxy_counted_from_zero() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("late.ts");
    write_late_transport_stream(&source);
    let source_times = frame_times(&source);
    let first = *source_times
        .first()
        .expect("premise: the source has frames");
    assert!(first >= 10.0, "premise: the source starts at {first} s");
    assert!(b_frames(&source) > 0, "premise: the source has B-frames");
    let out = out_in(dir.path());

    made(&source, &out);

    assert_counted_from_zero(&out, &source);
    assert_eq!(video_packets(&out), video_packets(&source), "video packets");
}

/// Checks that the proxy `out` has the video frames of `source`, the first one at 0 and every
/// other one as far from it as in the source.
fn assert_counted_from_zero(out: &Path, source: &Path) {
    let proxy_times = frame_times(out);
    let source_times = frame_times(source);
    let first = source_times[0];
    assert_eq!(proxy_times.len(), source_times.len(), "{source:?}: frames");
    assert!(
        proxy_times[0].abs() < 1e-6,
        "{source:?}: the proxy's first frame is at {} s",
        proxy_times[0]
    );
    for (index, (proxy, source)) in proxy_times.iter().zip(&source_times).enumerate() {
        assert!(
            (proxy - (source - first)).abs() < 1e-3,
            "frame {index}: {proxy} s in the proxy, {} s from the source's first",
            source - first
        );
    }
}

/// Whether the FFmpeg on PATH has the filters that tone mapping takes.
fn can_map_tones() -> bool {
    let output = run(Command::new(FFMPEG).args(["-hide_banner", "-filters"]));
    let filters = String::from_utf8_lossy(&output.stdout);
    [" zscale ", " tonemap "]
        .into_iter()
        .all(|name| filters.contains(name))
}

/// Writes a few frames of `color` as 10-bit BT.2020 video with the transfer `transfer`, stored
/// with the matrix `matrix`, without loss, as a Matroska file to `path`.
///
/// `gbr` stores the picture as RGB (`gbrp10le`, full range). `bt2020c` is only the tag: neither
/// `scale` nor `colorspace` can write constant luminance, so its values are those of `bt2020nc`.
fn write_wide_color(path: &Path, color: &str, transfer: &str, matrix: &str) {
    let source = format!("color=c={color}:duration=0.4:size=320x180:rate=25");
    let tags = format!("color_primaries=bt2020:color_trc={transfer}:colorspace={matrix}");
    let filters = match matrix {
        "gbr" => format!("format=gbrp10le,setparams={tags}:range=pc"),
        _ => {
            let written = if matrix == "bt709" { "bt709" } else { "bt2020" };
            format!(
                "scale=out_color_matrix={written}:out_range=tv,format=yuv420p10le,\
                 setparams={tags}:range=tv"
            )
        }
    };
    #[rustfmt::skip] // one option and its value per line
    let args = [
        "-f", "lavfi", "-i", &source,
        "-vf", &filters,
        "-c:v", "ffv1",
        "-f", "matroska",
    ];
    write_clip(path, &args);
}

/// The mean red, green and blue of the first frame of `path`, as a player shows it.
fn mean_color(path: &Path) -> [u8; 3] {
    let output = run(Command::new(FFMPEG)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-vf", "scale=1:1", "-pix_fmt", "rgb24"])
        .args(["-f", "rawvideo", "pipe:1"]));
    output.stdout[..]
        .try_into()
        .unwrap_or_else(|_| panic!("{path:?}: {}", String::from_utf8_lossy(&output.stderr)))
}

/// Writes 6 seconds of video to `path`, as a Matroska file, whose sound has nothing at all
/// between 1 and 2 seconds. It is silent up to 4 seconds, and then a tone.
fn write_with_a_gap_in_the_sound(path: &Path) {
    #[rustfmt::skip] // one option and its value per line
    let args = [
        "-f", "lavfi", "-i", "testsrc2=duration=6:size=320x180:rate=25",
        "-f", "lavfi", "-i", "aevalsrc='if(gte(t,4),0.5*sin(2*PI*440*t),0)':duration=6",
        "-af", "aselect='not(between(t,1,2))'",
        "-c:v", "libx264",
        "-preset", "veryfast",
        "-pix_fmt", "yuv420p",
        "-c:a", "ac3",
        "-f", "matroska",
    ];
    write_clip(path, &args);
}

/// The times of the audio packets of `path`, in seconds.
fn sound_times(path: &Path) -> Vec<f64> {
    ffprobe(path, "a:0", &["-show_entries", "packet=pts_time"])
        .lines()
        .filter_map(|line| line.trim().trim_end_matches(',').parse().ok())
        .collect()
}

/// The longest time between two of `times`.
fn longest_gap(times: &[f64]) -> f64 {
    times
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .fold(0.0, f64::max)
}

#[test]
fn a_gap_in_the_sound_is_filled_and_what_follows_stays_in_sync() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("gap.mkv");
    write_with_a_gap_in_the_sound(&source);
    let gap = longest_gap(&sound_times(&source));
    assert!(gap > 0.9, "premise: a gap, {gap} s");
    let out = out_in(dir.path());

    made(&source, &out);

    let gap = longest_gap(&sound_times(&out));
    assert!(gap < 0.05, "{gap} s without sound");
    let heard = sound_sets_in(&out);
    assert!((heard - 4.0).abs() < 0.05, "the tone sets in at {heard} s");
}

#[test]
fn a_file_longer_than_it_says_gets_no_proxy_also_when_its_sound_comes_late() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("late.mkv");
    #[rustfmt::skip] // one option and its value per line
    let args = [
        "-f", "lavfi", "-i", "testsrc2=duration=20:size=320x180:rate=25",
        "-itsoffset", "19",
        "-f", "lavfi", "-i", "sine=duration=1",
        "-c:v", "libx264",
        "-preset", "ultrafast",
        "-c:a", "ac3",
        "-f", "matroska",
    ];
    write_clip(&source, &args);
    let mut media = probed(&source);
    media.duration = Some(2.0);
    let out = out_in(dir.path());

    let result = build(
        ffmpeg(false),
        &source,
        &media,
        &out,
        "a stamp",
        &CancelToken::default(),
        &mut |_| {},
    );

    assert!(
        matches!(&result, Err(FfmpegError::JobFailed { reason }) if reason.contains("longer")),
        "{result:?}"
    );
    let left = fs::read_dir(out.parent().unwrap()).unwrap().count();
    assert_eq!(left, 0, "files left");
}

#[test]
fn hdr_and_wide_gamut_video_gets_a_proxy_in_normal_colors() {
    let ways = if can_map_tones() {
        &[false, true][..]
    } else {
        eprintln!("this ffmpeg cannot map tones: only tried without");
        &[false][..]
    };
    for &tone_mapping in ways {
        for transfer in ["smpte2084", "arib-std-b67", "bt2020-10"] {
            for color in ["0x808080", "0xB04040"] {
                let what = format!("{color} as {transfer}, tone mapping: {tone_mapping}");
                let dir = tempfile::tempdir().unwrap();
                let source = dir.path().join("wide.mkv");
                write_wide_color(&source, color, transfer, "bt2020nc");
                let out = out_in(dir.path());
                let read = probed(&source);
                let video = read.main_video().and_then(|stream| stream.video.as_ref());
                assert!(
                    video.is_some_and(|video| video.has_wide_gamut()),
                    "premise: {what}: {video:?}"
                );

                let (result, _) = make(ffmpeg(tone_mapping), &source, &out);

                result.unwrap_or_else(|error| panic!("{what}: {error}: {:?}", error.detail()));
                let tags = "stream=color_space,color_transfer,color_primaries";
                let said = ffprobe(&out, "v:0", &["-show_entries", tags]);
                assert_eq!(said.trim(), "bt709,bt709,bt709", "{what}");
                assert_eq!(playback(&probed(&out)), Playback::Direct, "{what}");
                let [red, green, blue] = mean_color(&out);
                let shown = format!("{what}: {red}, {green}, {blue}");
                if color == "0x808080" {
                    assert!((50..=220).contains(&green), "{shown}");
                    assert!(red.abs_diff(green) < 12, "{shown}");
                    assert!(blue.abs_diff(green) < 12, "{shown}");
                } else {
                    assert!(red > green.saturating_add(40), "{shown}");
                    assert!(red > blue.saturating_add(40), "{shown}");
                }
            }
        }
    }
}

/// The mean colour of the proxy of `color` written as PQ video with the matrix `matrix`, built
/// in `dir` with or without tone mapping, and the probed source; the build has to succeed.
fn proxy_color_of(
    dir: &Path,
    color: &str,
    matrix: &str,
    tone_mapping: bool,
) -> (PathBuf, MediaInfo, [u8; 3]) {
    let source = dir.join(format!("{matrix}.mkv"));
    write_wide_color(&source, color, "smpte2084", matrix);
    let out = dir.join(matrix).join("0123456789abcdef.mp4");
    let read = probed(&source);

    let (result, _) = make(ffmpeg(tone_mapping), &source, &out);

    let what = format!("{color} in {matrix}, tone mapping: {tone_mapping}");
    result.unwrap_or_else(|error| panic!("{what}: {error}: {:?}", error.detail()));
    (out.clone(), read, mean_color(&out))
}

/// Checks scenario 11 for PQ video stored with `matrix`: with and without tone mapping (with only
/// where this FFmpeg can), a grey and a red each get a proxy that plays directly, says it is
/// BT.709 and shows the colour within the bounds of scenario 8. Where the clip holds what its tag
/// says (all but `bt2020c`), it also looks like the same colour stored as `bt2020nc`, the matrix
/// the proxy has always read right, to within 3 per channel: the bounds alone cannot tell
/// matrices apart (the red of `bt709` read as `bt2020nc` is 7 to 10 off, read as itself 0).
/// An RGB source without tone mapping only has to play: `colorspace` takes YUV alone.
fn assert_hdr_in_matrix_gets_a_proxy_in_its_colors(matrix: &str) {
    let ways = if can_map_tones() {
        &[false, true][..]
    } else {
        eprintln!("this ffmpeg cannot map tones: only tried without");
        &[false][..]
    };
    for &tone_mapping in ways {
        for color in ["0x808080", "0xB04040"] {
            let what = format!("{color} in {matrix}, tone mapping: {tone_mapping}");
            let dir = tempfile::tempdir().unwrap();
            let (_, _, expected) = proxy_color_of(dir.path(), color, "bt2020nc", tone_mapping);

            let (out, read, shown) = proxy_color_of(dir.path(), color, matrix, tone_mapping);

            let video = read.main_video().and_then(|stream| stream.video.as_ref());
            assert!(
                video.is_some_and(|video| video.is_hdr()),
                "premise: {what}: {video:?}"
            );
            let format = video.and_then(|video| video.pixel_format.as_deref());
            assert_eq!(
                format.is_some_and(|format| format.starts_with("gbr")),
                matrix == "gbr",
                "premise: {what}: {format:?}"
            );
            assert_eq!(playback(&probed(&out)), Playback::Direct, "{what}");
            if matrix == "gbr" && !tone_mapping {
                continue;
            }
            let tags = "stream=color_space,color_transfer,color_primaries";
            let said = ffprobe(&out, "v:0", &["-show_entries", tags]);
            assert_eq!(said.trim(), "bt709,bt709,bt709", "{what}");
            let [red, green, blue] = shown;
            let shown = format!("{what}: {red}, {green}, {blue}; as bt2020nc: {expected:?}");
            if color == "0x808080" {
                assert!((50..=220).contains(&green), "{shown}");
                assert!(red.abs_diff(green) < 12, "{shown}");
                assert!(blue.abs_diff(green) < 12, "{shown}");
            } else {
                assert!(red > green.saturating_add(40), "{shown}");
                assert!(red > blue.saturating_add(40), "{shown}");
            }
            if matrix != "bt2020c" {
                let close = [red, green, blue]
                    .iter()
                    .zip(expected)
                    .all(|(shown, expected)| shown.abs_diff(expected) < 4);
                assert!(close, "{shown}");
            }
        }
    }
}

#[test]
fn hdr_with_constant_luminance_gets_a_proxy_in_normal_colors() {
    assert_hdr_in_matrix_gets_a_proxy_in_its_colors("bt2020c");
}

#[test]
fn hdr_with_the_bt709_matrix_gets_a_proxy_in_its_own_colors() {
    assert_hdr_in_matrix_gets_a_proxy_in_its_colors("bt709");
}

#[test]
fn hdr_stored_as_rgb_gets_a_proxy_that_plays_and_in_its_own_colors_when_tone_mapped() {
    assert_hdr_in_matrix_gets_a_proxy_in_its_colors("gbr");
}

/// Writes a file in `format` to `path` whose video, 2.4 seconds of it, starts `lead` seconds
/// after its sound. The sound is silent for a second, and then a tone. `earlier` adds a second
/// sound that starts 0.3 seconds before the first one.
fn write_with_leading_sound(path: &Path, format: &str, lead: f64, earlier: bool) {
    let sound_at = if earlier { 0.3 } else { 0.0 };
    let video_at = (sound_at + lead).to_string();
    let sound_at = sound_at.to_string();
    let tone = "aevalsrc='if(gte(t,1),0.5*sin(2*PI*440*t),0)':duration=3";
    #[rustfmt::skip] // one option and its value per line
    let mut args = vec![
        "-itsoffset", &video_at,
        "-f", "lavfi", "-i", "testsrc2=duration=2.4:size=320x180:rate=25",
        "-itsoffset", &sound_at,
        "-f", "lavfi", "-i", tone,
        "-f", "lavfi", "-i", "anullsrc=duration=3",
        "-map", "0:v",
        "-map", "1:a",
    ];
    if earlier {
        args.extend(["-map", "2:a"]);
    }
    #[rustfmt::skip]
    args.extend([
        "-c:v", "libx264",
        "-preset", "veryfast",
        "-bf", "3",
        "-pix_fmt", "yuv420p",
        "-c:a", "aac",
        "-t", "4",
        "-f", format,
    ]);
    write_clip(path, &args);
}

/// When the sound of `path` is first more than silence, in seconds.
fn sound_sets_in(path: &Path) -> f64 {
    let output = run(Command::new(FFMPEG)
        .args(["-hide_banner", "-nostdin", "-nostats", "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-af", "silencedetect=noise=-30dB:d=0.1"])
        .args(["-f", "null", "-"]));
    let said = String::from_utf8_lossy(&output.stderr);
    said.split("silence_end: ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
        .unwrap_or_else(|| panic!("{path:?}: no end of the silence in:\n{said}"))
}

#[test]
fn a_source_whose_sound_starts_before_the_video_gives_a_proxy_counted_from_zero() {
    for (name, format, lead, earlier) in [
        ("usual.ts", "mpegts", 0.0, false),
        ("half.ts", "mpegts", 0.5, false),
        ("third.ts", "mpegts", 0.5, true),
        ("half.mkv", "matroska", 0.5, false),
        ("third.mkv", "matroska", 0.5, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join(name);
        write_with_leading_sound(&source, format, lead, earlier);
        let start = |kind| {
            let media = probed(&source);
            let stream = media.streams.into_iter().find(|s| s.kind == kind).unwrap();
            stream.start_time.unwrap()
        };
        assert!(
            start(StreamKind::Audio) < start(StreamKind::Video),
            "premise: the sound of {name} starts first"
        );
        let out = out_in(dir.path());

        made(&source, &out);

        assert_counted_from_zero(&out, &source);
        let heard = sound_sets_in(&out);
        assert!(
            (heard - (1.0 - lead)).abs() < 0.05,
            "{name}: the tone sets in at {heard} s, {} s after the first frame in the source",
            1.0 - lead
        );
    }
}
