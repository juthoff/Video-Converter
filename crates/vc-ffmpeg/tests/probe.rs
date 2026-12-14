//! Probes the clips of `vc-testkit` with the real `ffprobe` on PATH.
//!
//! Scenarios and the attributes they check:
//! 1. Every clip of the catalogue is probed as its spec says: container family, `duration`,
//!    main video `codec`, `width`, `height`, `frame_rate`, `pixel_format` and `bit_depth`, main
//!    audio `codec`, `mp4_layout`.
//! 2. The rich clip shows its two audio languages, the default one as main audio, the subtitle,
//!    the container tags, the chapters with their times, and the cover art, which is not the
//!    main video: `language`, `main_audio()`, subtitle `codec` and `language`, `tags`,
//!    `chapters`, `cover_art`, `main_video()`.
//! 3. The plain, the index-at-end and the fragmented MP4 have the layout they were written
//!    with: `mp4_layout`.
//! 4. A file whose name starts with a dash and holds spaces, `%`, `#` and non-ASCII letters is
//!    read as that file: number of streams, `container`.
//! 5. A text file named `.mp4` is unreadable media with ffprobe's reason as detail: `kind()`,
//!    `detail()`.
//! 6. A missing file is an I/O error: `kind()`.
//! 7. A relative path is an invalid argument: `kind()`.
//! 8. An MP4 that FFmpeg encrypted (CENC, AES-CTR) has its video and audio flagged, though
//!    ffprobe names their plain codecs, and the plain MP4 clip has nothing flagged: `kind`,
//!    `codec` and `encrypted` of every stream.
//! 9. The clip for cutting (x264, progressive, 25 fps) reports what a smart cut must match: a
//!    positive `level`, `field_order` `progressive`, `variable_frame_rate` false.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use vc_core::error::ErrorKind;
use vc_core::media::{MediaInfo, Mp4Layout, Rational, StreamKind, Tag};
use vc_ffmpeg::error::FfmpegError;
use vc_ffmpeg::probe::{probe, PROBE_TIMEOUT};
use vc_ffmpeg::run::SystemRunner;
use vc_testkit::Clip;

const FFPROBE: &str = "ffprobe";

fn try_probe(path: &Path) -> Result<MediaInfo, FfmpegError> {
    let runner = SystemRunner {
        timeout: PROBE_TIMEOUT,
        ..SystemRunner::default()
    };
    probe(Path::new(FFPROBE), &runner, path)
}

fn probed(path: &Path) -> MediaInfo {
    try_probe(path).unwrap_or_else(|error| panic!("{path:?}: {error} ({:?})", error.detail()))
}

/// The name ffprobe's `format_name` lists for files with `extension`.
fn container_family(extension: &str) -> &'static str {
    match extension {
        "mkv" => "matroska",
        "avi" => "avi",
        // mp4, m4v, m4a and mov all read as "mov,mp4,m4a,3gp,3g2,mj2".
        _ => "mp4",
    }
}

fn tag(key: &str, value: &str) -> Tag {
    Tag {
        key: key.to_owned(),
        value: value.to_owned(),
    }
}

#[test]
fn every_clip_of_the_catalogue_is_probed_as_its_spec_says() {
    for clip in Clip::ALL {
        let spec = clip.spec();

        let info = probed(&vc_testkit::clip(clip));

        let family = container_family(spec.extension);
        assert!(
            info.container.split(',').any(|name| name == family),
            "{clip:?}: {family} not in {:?}",
            info.container
        );
        let duration = info
            .duration
            .unwrap_or_else(|| panic!("{clip:?}: no duration"));
        assert!(
            (duration - f64::from(clip.seconds())).abs() <= 0.2,
            "{clip:?}: lasts {duration} s"
        );

        let video = info.main_video();
        assert_eq!(
            video.and_then(|stream| stream.codec.as_deref()),
            spec.video,
            "{clip:?}: {video:?}"
        );
        if let Some(codec) = spec.video {
            let props = video.and_then(|stream| stream.video.as_ref());
            let (pixel_format, bit_depth) = match codec {
                _ if clip == Clip::MkvH264TenBit => ("yuv420p10le", 10),
                "prores" => ("yuv422p10le", 10),
                _ => ("yuv420p", 8),
            };
            assert_eq!(
                props.map(|props| (
                    props.width,
                    props.height,
                    props.frame_rate,
                    props.pixel_format.as_deref(),
                    props.bit_depth,
                    props.cover_art
                )),
                Some((
                    320,
                    180,
                    Some(Rational { num: 25, den: 1 }),
                    Some(pixel_format),
                    Some(bit_depth),
                    false
                )),
                "{clip:?}: (width, height, frame_rate, pixel_format, bit_depth, cover_art)"
            );
        }
        let audio = info.main_audio();
        assert_eq!(
            audio.and_then(|stream| stream.codec.as_deref()),
            spec.audio,
            "{clip:?}: {audio:?}"
        );
        let layout = spec.faststart.map(|faststart| Mp4Layout {
            faststart,
            fragmented: spec.fragmented,
        });
        assert_eq!(info.mp4_layout, layout, "{clip:?}");
    }
}

#[test]
fn the_rich_clip_shows_languages_subtitle_tags_chapters_and_cover_art() {
    let info = probed(&vc_testkit::clip(Clip::Mp4Rich));

    let audio_languages: Vec<Option<&str>> = info
        .streams
        .iter()
        .filter(|stream| stream.kind == StreamKind::Audio)
        .map(|stream| stream.language.as_deref())
        .collect();
    assert_eq!(audio_languages, [Some("eng"), Some("deu")]);
    let main_audio = info.main_audio().expect("an audio stream");
    assert_eq!(
        main_audio.language.as_deref(),
        Some("eng"),
        "{main_audio:?}"
    );

    let subtitles: Vec<(Option<&str>, Option<&str>)> = info
        .streams
        .iter()
        .filter(|stream| stream.kind == StreamKind::Subtitle)
        .map(|stream| (stream.codec.as_deref(), stream.language.as_deref()))
        .collect();
    assert_eq!(subtitles, [(Some("mov_text"), Some("eng"))]);

    for expected in [tag("title", "Rich clip"), tag("artist", "vc-testkit")] {
        assert!(
            info.tags.contains(&expected),
            "{expected:?} missing in {:?}",
            info.tags
        );
    }

    let chapters: Vec<(f64, f64, Option<&str>)> = info
        .chapters
        .iter()
        .map(|chapter| (chapter.start, chapter.end, chapter.title.as_deref()))
        .collect();
    let expected = [(0.0, 1.0, "Opening"), (1.0, 2.0, "Ending")];
    assert_eq!(chapters.len(), expected.len(), "{chapters:?}");
    for ((start, end, title), (expected_start, expected_end, expected_title)) in
        chapters.iter().zip(expected)
    {
        assert_eq!(*title, Some(expected_title), "{chapters:?}");
        assert!(
            (start - expected_start).abs() <= 0.05 && (end - expected_end).abs() <= 0.05,
            "{expected_title}: {start}..{end}, expected {expected_start}..{expected_end}"
        );
    }

    let covers: Vec<u32> = info
        .streams
        .iter()
        .filter(|stream| stream.video.as_ref().is_some_and(|video| video.cover_art))
        .map(|stream| stream.index)
        .collect();
    assert_eq!(covers.len(), 1, "{:#?}", info.streams);
    let main_video = info.main_video().expect("a video stream");
    assert_ne!(main_video.index, covers[0], "{main_video:?}");
    assert_eq!(main_video.codec.as_deref(), Some("h264"), "{main_video:?}");
}

#[test]
fn plain_index_at_end_and_fragmented_mp4s_have_their_layouts() {
    for (clip, faststart, fragmented) in [
        (Clip::Mp4H264Aac, true, false),
        (Clip::Mp4H264AacNoFaststart, false, false),
        (Clip::Mp4Fragmented, true, true),
    ] {
        let info = probed(&vc_testkit::clip(clip));

        assert_eq!(
            info.mp4_layout,
            Some(Mp4Layout {
                faststart,
                fragmented
            }),
            "{clip:?}"
        );
    }
}

#[test]
fn a_file_with_an_awkward_name_is_read_as_that_file() {
    let dir = tempfile::tempdir().unwrap();
    let awkward = dir.path().join("-Mein Film – 50% #1 ü.mp4");
    fs::copy(vc_testkit::clip(Clip::Mp4H264Aac), &awkward).unwrap();

    let info = probed(&awkward);

    assert_eq!(info.streams.len(), 2, "{info:?}");
    assert_eq!(info.container, "mov,mp4,m4a,3gp,3g2,mj2");
}

#[test]
fn a_text_file_named_mp4_is_unreadable_media_with_a_detail() {
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("notes.mp4");
    fs::write(&text, "This is not a video.\n").unwrap();

    let error = try_probe(&text).expect_err("text is not media");

    assert_eq!(error.kind(), ErrorKind::MediaUnreadable, "{error:?}");
    let detail = error.detail().unwrap_or_default();
    assert!(!detail.trim().is_empty(), "{error:?}");
}

#[test]
fn a_missing_file_is_an_io_error() {
    let dir = tempfile::tempdir().unwrap();

    let error = try_probe(&dir.path().join("gone.mp4")).expect_err("nothing there");

    assert_eq!(error.kind(), ErrorKind::Io, "{error:?}");
}

#[test]
fn a_relative_path_is_an_invalid_argument() {
    let error = try_probe(Path::new("film.mp4")).expect_err("a relative path is refused");

    assert_eq!(error.kind(), ErrorKind::InvalidArgument, "{error:?}");
}

#[test]
fn the_clip_for_cutting_reports_its_level_field_order_and_steady_frame_rate() {
    let info = probed(&vc_testkit::clip(Clip::Mp4Gop));

    let video = info
        .main_video()
        .and_then(|stream| stream.video.as_ref())
        .expect("a video stream");
    assert!(
        video.level.is_some_and(|level| level > 0),
        "level {:?}",
        video.level
    );
    assert_eq!(video.field_order.as_deref(), Some("progressive"));
    assert!(!video.variable_frame_rate, "{video:?}");
}

/// Writes a one-second MP4 with H.264 video and AAC audio, both encrypted with a fixed test
/// key, to `path`.
fn write_encrypted_mp4(path: &Path) {
    #[rustfmt::skip] // one option and its value per line
    let args = [
        "-hide_banner", "-loglevel", "error", "-nostdin", "-y",
        "-f", "lavfi", "-i", "testsrc2=duration=1:size=160x90:rate=25",
        "-f", "lavfi", "-i", "sine=frequency=440:duration=1",
        "-c:v", "libx264",
        "-preset", "ultrafast",
        "-pix_fmt", "yuv420p",
        "-c:a", "aac",
        "-encryption_scheme", "cenc-aes-ctr",
        "-encryption_key", "00112233445566778899aabbccddeeff",
        "-encryption_kid", "0123456789abcdef0123456789abcdef",
        "-f", "mp4",
    ];
    let output = Command::new("ffmpeg")
        .args(args)
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|error| panic!("ffmpeg could not be started: {error}"));
    assert!(
        output.status.success(),
        "ffmpeg could not write the encrypted MP4:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_really_encrypted_mp4_has_its_streams_flagged_and_a_plain_one_has_none() {
    let dir = tempfile::tempdir().unwrap();
    let encrypted = dir.path().join("encrypted.mp4");
    write_encrypted_mp4(&encrypted);

    let info = probed(&encrypted);
    let plain = probed(&vc_testkit::clip(Clip::Mp4H264Aac));

    let summary = |info: &MediaInfo| -> Vec<(StreamKind, Option<String>, bool)> {
        info.streams
            .iter()
            .map(|stream| (stream.kind, stream.codec.clone(), stream.encrypted))
            .collect()
    };
    let streams = |encrypted| {
        vec![
            (StreamKind::Video, Some("h264".to_owned()), encrypted),
            (StreamKind::Audio, Some("aac".to_owned()), encrypted),
        ]
    };
    assert_eq!(
        summary(&info),
        streams(true),
        "encrypted file, codec tags {:?}",
        info.streams
            .iter()
            .map(|stream| &stream.codec_tag)
            .collect::<Vec<_>>()
    );
    assert_eq!(summary(&plain), streams(false), "plain clip");
}
