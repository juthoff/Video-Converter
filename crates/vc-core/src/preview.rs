//! Cheap previews: which frames stand for a file, and where their cache lives.
//!
//! Only the arithmetic is here. `vc-ffmpeg` makes the pictures and the shell stores them.

use serde::Serialize;

use crate::media::MediaInfo;

/// Height of a file's poster frame, in pixels: enough for a row of the Library on a dense
/// display.
pub const POSTER_HEIGHT: u32 = 180;

/// Height of one frame of a thumbnail strip, in pixels.
pub const STRIP_HEIGHT: u32 = 90;

/// How many frames a thumbnail strip has. Each one costs a seek to a keyframe and the decoding
/// of one picture, so the time for a strip does not grow with the length of the file.
pub const STRIP_FRAMES: usize = 20;

/// The furthest into a file its poster frame is taken, in seconds.
const LATEST_POSTER: f64 = 60.0;

/// The name of the cache folder for the previews of one file.
///
/// A file that was replaced or edited has another size or modification time and so gets another
/// key; the stale previews are simply never asked for again.
///
/// The hash is FNV-1a 64, written out here and not taken from `std`: `DefaultHasher` may change
/// between Rust versions, and every change would orphan the whole cache.
pub fn cache_key(path: &str, size: u64, modified_ms: u64) -> String {
    // INVARIANT: the FNV-1a 64 offset basis and prime (isthe.com/chongo/tech/comp/fnv) and the
    // order of the bytes below name folders on disk: a change orphans every cached preview.
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let bytes = path
        .bytes()
        // Ends the path, so that it cannot run into the numbers that follow.
        .chain([0])
        .chain(size.to_le_bytes())
        .chain(modified_ms.to_le_bytes());
    let hash = bytes.fold(OFFSET_BASIS, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(PRIME)
    });
    format!("{hash:016x}")
}

/// One line that says which file the previews in a cache folder are of.
///
/// [`cache_key`] names the folder, but it is a short hash: a file name can be made up that has
/// the key of another file. The stamp tells the two apart.
pub fn source_stamp(path: &str, size: u64, modified_ms: u64) -> String {
    // As Rust writes a string in its source, which leaves no line break as it is.
    format!("{size} {modified_ms} {path:?}")
}

/// A duration that can be divided up: known, finite and above zero.
fn usable(duration: Option<f64>) -> Option<f64> {
    duration.filter(|seconds| seconds.is_finite() && *seconds > 0.0)
}

/// Where in a file its poster frame is taken, in seconds: a tenth in, which is past most
/// logos and black openings, but never more than a minute.
pub fn poster_time(duration: Option<f64>) -> f64 {
    usable(duration).map_or(0.0, |seconds| (seconds / 10.0).min(LATEST_POSTER))
}

/// Where the `count` frames of a strip are taken, in seconds: the middle of each of `count`
/// equal parts. A file of unknown length gets one frame, from its start.
pub fn strip_times(duration: Option<f64>, count: usize) -> Vec<f64> {
    if count == 0 {
        return Vec::new();
    }
    match usable(duration) {
        #[allow(clippy::cast_precision_loss)] // A strip has a handful of frames.
        Some(seconds) => (0..count)
            .map(|index| (index as f64 + 0.5) * seconds / count as f64)
            .collect(),
        None => vec![0.0],
    }
}

/// The largest height of a preview proxy, in pixels. A proxy is for looking and cutting, not
/// for judging quality, so it stays small and quick to make.
pub const PROXY_MAX_HEIGHT: u32 = 540;

/// What keeps the webview from playing a file as it is. The value is the name FFmpeg gives
/// the offending part, for the UI to put into a sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum ProxyReason {
    /// The video codec.
    Video(String),
    /// The pixel format of the video.
    PixelFormat(String),
    /// The audio codec.
    Audio(String),
    /// The container, as ffprobe's list of format names.
    Container(String),
}

/// How a file is played in the preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Playback {
    /// The webview plays the file itself.
    Direct,
    /// The webview cannot be trusted with the file: a proxy is made and played instead.
    Proxy { reason: ProxyReason },
}

/// The name of a codec or format that ffprobe did not name.
const UNKNOWN: &str = "unknown";

/// Whether the webview plays `media` itself or needs a proxy.
///
/// The rule is narrow on purpose, so that it holds on WebKit (macOS, Linux) and Chromium
/// (Windows) alike: an MP4-family container with 8-bit 4:2:0 H.264 and AAC or MP3, where video
/// and audio may each be missing. See `docs/decisions/0009-preview-playback.md`.
pub fn playback(media: &MediaInfo) -> Playback {
    let named = |name: &Option<String>| name.clone().unwrap_or_else(|| UNKNOWN.to_owned());
    // INVARIANT: the order is the order of what a person would call the problem: a film in
    // Matroska with AC-3 sound "has sound that cannot be played", not "is in the wrong box".
    let reason = if let Some(video) = media.main_video() {
        let pixel_format = video.video.as_ref().and_then(|v| v.pixel_format.as_deref());
        if video.codec.as_deref() != Some("h264") {
            Some(ProxyReason::Video(named(&video.codec)))
        } else if !matches!(pixel_format, Some("yuv420p" | "yuvj420p")) {
            Some(ProxyReason::PixelFormat(
                pixel_format.unwrap_or(UNKNOWN).to_owned(),
            ))
        } else {
            None
        }
    } else {
        None
    };
    let reason = reason.or_else(|| {
        let audio = media.main_audio()?;
        (!matches!(audio.codec.as_deref(), Some("aac" | "mp3")))
            .then(|| ProxyReason::Audio(named(&audio.codec)))
    });
    let reason = reason.or_else(|| {
        // ffprobe names the MP4 family as one list: `mov,mp4,m4a,3gp,3g2,mj2`.
        (!media.container.split(',').any(|name| name == "mp4"))
            .then(|| ProxyReason::Container(media.container.clone()))
    });
    reason.map_or(Playback::Direct, |reason| Playback::Proxy { reason })
}

/// The height of the proxy for a video `source_height` pixels high: the source's own height up
/// to [`PROXY_MAX_HEIGHT`], and even, as 4:2:0 video must be.
pub fn proxy_height(source_height: u32) -> u32 {
    (source_height.min(PROXY_MAX_HEIGHT) & !1).max(2)
}

/// The size a proxy may reach, in bytes, for a file of this length in seconds.
///
/// A file may hold far more than it says, and its proxy would fill the disk. No real film comes
/// near: the limit is about twenty times what a proxy normally takes.
pub fn proxy_max_bytes(duration: Option<f64>) -> u64 {
    const PER_SECOND: f64 = (4 * 1024 * 1024) as f64;
    const LEAST: u64 = 64 * 1024 * 1024;
    const MOST: u64 = 4 * 1024 * 1024 * 1024;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to the two
    usable(duration).map_or(MOST, |seconds| {
        ((seconds * PER_SECOND) as u64).clamp(LEAST, MOST)
    })
}

/// How long a proxy may become, in seconds, for a file of this length: the length with a tenth
/// and five seconds to spare, since containers round and guess, but no more than a day.
pub fn proxy_max_duration(duration: Option<f64>) -> f64 {
    const MOST: f64 = 24.0 * 60.0 * 60.0;
    usable(duration).map_or(MOST, |seconds| (seconds * 1.1 + 5.0).min(MOST))
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //!
    //! Sizes
    //! 1. A poster is 180 pixels high, a strip frame 90, and a strip has 20 frames:
    //!    `POSTER_HEIGHT`, `STRIP_HEIGHT`, `STRIP_FRAMES`.
    //!
    //! `cache_key`
    //! 2. The test's own FNV-1a 64 gives the published test vectors, so it can stand in as the
    //!    independent implementation: return value of `fnv1a64` (a test helper).
    //! 3. The key is FNV-1a 64 over the path's UTF-8 bytes, one 0 byte, the size and the
    //!    modification time as 8 little-endian bytes each, written as 16 lowercase hex digits, for
    //!    plain, Unicode and empty paths and for zero and the largest numbers: `cache_key()`
    //!    against the reference, its length and characters.
    //! 4. The same input gives the same key: `cache_key()` twice.
    //! 5. A change of the path, the size or the modification time alone gives another key:
    //!    `cache_key()`.
    //!
    //! `source_stamp` (issue #91)
    //! 12. A change of the path, the size or the modification time alone gives another stamp:
    //!     `source_stamp()`.
    //! 13. It is one line whatever the path holds, and does not mix up a path with the numbers
    //!     before it: `source_stamp()`.
    //!
    //! `poster_time`
    //! 6. A tenth of the duration, at most 60 seconds: return value for 20, 0.5, 599, 600, 601
    //!    and 7200 seconds.
    //! 7. An unknown, NaN, infinite, zero or negative duration gives 0: return value.
    //!
    //! `strip_times`
    //! 8. The middles of `count` equal parts: return value for (100, 4), (10, 1) and (7200, 20).
    //! 9. Every time of a 20-frame strip lies inside the film and the times rise: return value.
    //! 10. A count of 0 gives no times, whatever the duration: return value.
    //! 11. An unknown, NaN, infinite, zero or negative duration gives the single time 0 for any
    //!     count above 0: return value.
    //!
    //! `playback` (hand-built `MediaInfo` values shaped like the `vc-testkit` clips)
    //! 12. The clips of the catalogue: MP4, M4V, MP4 without audio and M4A play directly; MKV with
    //!     AC-3 needs a proxy for its audio, MKV with AAC for its container, MOV ProRes/PCM, AVI
    //!     MPEG-4/MP2 and MP4 HEVC for their video, a 10-bit H.264 MP4 for its pixel format:
    //!     return value.
    //! 13. The first reason found wins, in the order video codec, pixel format, audio codec,
    //!     container: the reason returned when several hold.
    //! 14. `yuvj420p` plays like `yuv420p`, MP3 like AAC: return value.
    //! 15. A missing codec name or pixel format is not playable and named "unknown": the reason.
    //! 16. Cover art never counts as the video, whether next to a video or alone: return value.
    //! 17. Only the main video and the main audio count: a second, unplayable track that is not
    //!     the default is ignored, and one marked default decides: return value.
    //! 18. The container must name `mp4` exactly among its comma-separated names: the reason for
    //!     `mov`, `mp4a`, `xmp4,mov` and `matroska,webm`; none for `mp4` alone.
    //!
    //! `ProxyReason`
    //! 19. Serialises as `{"kind": <camelCase name>, "value": <text>}` for all four reasons:
    //!     JSON value.
    //!
    //! `proxy_height`
    //! 20. A proxy is at most 540 pixels high: `PROXY_MAX_HEIGHT`.
    //! 21. The height is the source's, at most 540, rounded down to an even number and never
    //!     below 2: return value for 2160, 1080, 541, 540, 539, 361, 360, 180, 3, 2, 1 and 0.
    //!
    //! `proxy_max_bytes` and `proxy_max_duration` (issue #95)
    //! 22. A proxy may take 4 MiB for every second, but always 64 MiB and never more than 4 GiB;
    //!     an unknown length gets the most: return value.
    //! 23. It may be a tenth and 5 seconds longer than the file says, and never longer than a day;
    //!     an unknown length gets the day: return value.

    use super::*;
    use crate::media::{AudioProps, MediaInfo, Rational, Stream, StreamKind, VideoProps};
    use serde_json::json;

    /// How far two times may be apart and still count as the same: far below a frame.
    const TOLERANCE: f64 = 1e-9;

    fn assert_time(actual: f64, expected: f64, what: &str) {
        assert!(
            (actual - expected).abs() <= TOLERANCE,
            "{what}: {actual} is not {expected}"
        );
    }

    fn assert_times(actual: &[f64], expected: &[f64], what: &str) {
        assert_eq!(actual.len(), expected.len(), "{what}: {actual:?}");
        for (index, (got, want)) in actual.iter().zip(expected).enumerate() {
            assert_time(*got, *want, &format!("{what}, time {index} of {actual:?}"));
        }
    }

    /// FNV-1a with 64 bits, written here from its definition: the reference `cache_key` must
    /// agree with.
    fn fnv1a64(bytes: &[u8]) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    }

    /// The key as the contract defines it, computed with [`fnv1a64`].
    fn reference_key(path: &str, size: u64, modified_ms: u64) -> String {
        let mut bytes = path.as_bytes().to_vec();
        bytes.push(0);
        bytes.extend_from_slice(&size.to_le_bytes());
        bytes.extend_from_slice(&modified_ms.to_le_bytes());
        format!("{:016x}", fnv1a64(&bytes))
    }

    // ----- limits of a proxy -----

    #[test]
    fn a_proxy_may_take_4_mib_a_second_between_64_mib_and_4_gib() {
        const MIB: u64 = 1024 * 1024;
        for (seconds, bytes) in [
            (0.04, 64 * MIB),
            (16.0, 64 * MIB),
            (16.5, 66 * MIB),
            (100.0, 400 * MIB),
            (1024.0, 4096 * MIB),
            (7200.0, 4096 * MIB),
            (1e300, 4096 * MIB),
        ] {
            assert_eq!(proxy_max_bytes(Some(seconds)), bytes, "{seconds}");
        }
        for unknown in [None, Some(0.0), Some(-1.0), Some(f64::NAN)] {
            assert_eq!(proxy_max_bytes(unknown), 4096 * MIB, "{unknown:?}");
        }
    }

    #[test]
    fn a_proxy_may_be_a_tenth_and_5_seconds_longer_than_the_file() {
        assert_time(proxy_max_duration(Some(2.0)), 7.2, "2 s");
        assert_time(proxy_max_duration(Some(7200.0)), 7925.0, "2 h");
        for seconds in [None, Some(0.0), Some(-1.0), Some(f64::NAN), Some(1e300)] {
            let longest = proxy_max_duration(seconds);
            assert_time(longest, 86_400.0, &format!("{seconds:?}"));
        }
    }

    // ----- sizes -----

    #[test]
    fn a_poster_is_180_high_a_strip_frame_90_and_a_strip_has_20_frames() {
        assert_eq!(POSTER_HEIGHT, 180);
        assert_eq!(STRIP_HEIGHT, 90);
        assert_eq!(STRIP_FRAMES, 20);
    }

    // ----- cache_key -----

    #[test]
    fn the_reference_fnv1a64_gives_the_published_test_vectors() {
        // From the FNV reference test suite (also in Go's hash/fnv tests).
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a64(b"abc"), 0xe71f_a219_0541_574b);
    }

    #[test]
    fn the_key_is_fnv1a64_over_path_zero_byte_size_and_time_as_16_lowercase_hex_digits() {
        for (path, size, modified_ms) in [
            (
                "/Users/me/Movies/Film (2020).mkv",
                4_831_838_208,
                1_733_745_600_123,
            ),
            ("/Volumes/NAS/Filme/Über – Ein Film ü.mp4", 1, 0),
            (
                "C:\\Users\\me\\Videos\\clip.mov",
                169_753,
                1_700_000_000_000,
            ),
            ("", 0, 0),
            ("/x", u64::MAX, u64::MAX),
        ] {
            let key = cache_key(path, size, modified_ms);

            assert_eq!(
                key,
                reference_key(path, size, modified_ms),
                "{path:?}, {size}, {modified_ms}"
            );
            assert_eq!(key.len(), 16, "{key:?}");
            assert!(
                key.chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
                "{key:?} is not lowercase hex"
            );
        }
    }

    #[test]
    fn the_same_input_gives_the_same_key() {
        let first = cache_key("/videos/film.mkv", 1_000, 1_733_745_600_000);
        let second = cache_key("/videos/film.mkv", 1_000, 1_733_745_600_000);

        assert_eq!(first, second);
    }

    #[test]
    fn a_change_of_path_size_or_time_alone_gives_another_key() {
        let base = cache_key("/videos/film.mkv", 1_000, 1_733_745_600_000);

        for (what, other) in [
            (
                "path",
                cache_key("/videos/film2.mkv", 1_000, 1_733_745_600_000),
            ),
            (
                "path case",
                cache_key("/videos/Film.mkv", 1_000, 1_733_745_600_000),
            ),
            (
                "size",
                cache_key("/videos/film.mkv", 1_001, 1_733_745_600_000),
            ),
            (
                "time",
                cache_key("/videos/film.mkv", 1_000, 1_733_745_600_001),
            ),
            // Size and time swapped: each number has its own place.
            (
                "swapped",
                cache_key("/videos/film.mkv", 1_733_745_600_000, 1_000),
            ),
        ] {
            assert_ne!(other, base, "{what}");
        }
    }

    #[test]
    fn a_change_of_path_size_or_time_alone_gives_another_stamp() {
        let base = source_stamp("/videos/film.mkv", 1_000, 2_000);

        assert_eq!(source_stamp("/videos/film.mkv", 1_000, 2_000), base);
        for other in [
            source_stamp("/videos/film2.mkv", 1_000, 2_000),
            source_stamp("/videos/film.mkv", 1_001, 2_000),
            source_stamp("/videos/film.mkv", 1_000, 2_001),
            source_stamp("/videos/film.mkv", 2_000, 1_000),
        ] {
            assert_ne!(other, base);
        }
    }

    #[test]
    fn a_stamp_is_one_line_whatever_the_path_holds() {
        for path in [
            "",
            "/a\nb.mkv",
            "/a\r\nb.mkv",
            "/a\\nb.mkv",
            "/ü \"x\".mkv",
            "2 /x",
        ] {
            let stamp = source_stamp(path, 1, 2);
            assert_eq!(stamp.lines().collect::<Vec<_>>(), [&stamp], "{path:?}");
        }
        assert_ne!(
            source_stamp("/a\nb.mkv", 1, 2),
            source_stamp("/a\\nb.mkv", 1, 2)
        );
        assert_ne!(source_stamp("2 x", 1, 2), source_stamp("x", 1, 22));
    }

    // ----- poster_time -----

    #[test]
    fn the_poster_is_taken_a_tenth_into_the_film_at_most_60_seconds() {
        for (duration, expected) in [
            (20.0, 2.0),
            (0.5, 0.05),
            (599.0, 59.9),
            (600.0, 60.0),
            (601.0, 60.0),
            (7200.0, 60.0),
        ] {
            assert_time(
                poster_time(Some(duration)),
                expected,
                &format!("{duration} s"),
            );
        }
    }

    #[test]
    fn an_unusable_duration_puts_the_poster_at_0() {
        for duration in [
            None,
            Some(f64::NAN),
            Some(f64::INFINITY),
            Some(f64::NEG_INFINITY),
            Some(0.0),
            Some(-5.0),
        ] {
            assert_time(poster_time(duration), 0.0, &format!("{duration:?}"));
        }
    }

    // ----- strip_times -----

    #[test]
    fn the_strip_takes_the_middles_of_equal_parts() {
        assert_times(
            &strip_times(Some(100.0), 4),
            &[12.5, 37.5, 62.5, 87.5],
            "100 s, 4",
        );
        assert_times(&strip_times(Some(10.0), 1), &[5.0], "10 s, 1");
        let two_hours: Vec<f64> = (0..20).map(|i| 180.0 + 360.0 * f64::from(i)).collect();
        assert_times(&strip_times(Some(7200.0), 20), &two_hours, "7200 s, 20");
    }

    #[test]
    fn every_time_of_a_strip_lies_inside_the_film_and_the_times_rise() {
        let duration = 6730.48;

        let times = strip_times(Some(duration), 20);

        assert_eq!(times.len(), 20, "{times:?}");
        assert!(
            times.iter().all(|time| *time > 0.0 && *time < duration),
            "{times:?}"
        );
        assert!(times.windows(2).all(|pair| pair[0] < pair[1]), "{times:?}");
    }

    #[test]
    fn a_count_of_0_gives_no_times() {
        for duration in [Some(100.0), None, Some(f64::NAN)] {
            assert_eq!(strip_times(duration, 0), Vec::<f64>::new(), "{duration:?}");
        }
    }

    #[test]
    fn an_unusable_duration_gives_the_single_time_0() {
        for duration in [
            None,
            Some(f64::NAN),
            Some(f64::INFINITY),
            Some(f64::NEG_INFINITY),
            Some(0.0),
            Some(-5.0),
        ] {
            for count in [1, 20] {
                assert_times(
                    &strip_times(duration, count),
                    &[0.0],
                    &format!("{duration:?}, {count}"),
                );
            }
        }
    }

    // ----- playback -----

    /// What ffprobe names the container of MP4, M4V, M4A and MOV files.
    const MOV_FAMILY: &str = "mov,mp4,m4a,3gp,3g2,mj2";
    const MATROSKA: &str = "matroska,webm";

    fn bare(index: u32, kind: StreamKind, codec: Option<&str>) -> Stream {
        Stream {
            index,
            kind,
            codec: codec.map(str::to_owned),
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

    /// A 320 × 180 video stream at 25 frames per second, as the testkit clips have.
    fn video(index: u32, codec: Option<&str>, pixel_format: Option<&str>) -> Stream {
        Stream {
            video: Some(VideoProps {
                width: 320,
                height: 180,
                pixel_format: pixel_format.map(str::to_owned),
                frame_rate: Some(Rational { num: 25, den: 1 }),
                bit_depth: None,
                color_transfer: None,
                color_primaries: None,
                color_space: None,
                cover_art: false,
                level: None,
                field_order: None,
                variable_frame_rate: false,
            }),
            ..bare(index, StreamKind::Video, codec)
        }
    }

    fn h264(index: u32) -> Stream {
        video(index, Some("h264"), Some("yuv420p"))
    }

    /// A cover picture: a one-frame MJPEG video stream with `attached_pic`.
    fn cover(index: u32) -> Stream {
        Stream {
            dispositions: vec!["attached_pic".to_owned()],
            video: Some(VideoProps {
                width: 64,
                height: 64,
                pixel_format: Some("yuvj444p".to_owned()),
                frame_rate: None,
                bit_depth: Some(8),
                color_transfer: None,
                color_primaries: None,
                color_space: None,
                cover_art: true,
                level: None,
                field_order: None,
                variable_frame_rate: false,
            }),
            ..bare(index, StreamKind::Video, Some("mjpeg"))
        }
    }

    fn audio(index: u32, codec: Option<&str>) -> Stream {
        Stream {
            audio: Some(AudioProps {
                channels: Some(2),
                channel_layout: Some("stereo".to_owned()),
                sample_rate: Some(48_000),
            }),
            ..bare(index, StreamKind::Audio, codec)
        }
    }

    fn marked_default(mut stream: Stream) -> Stream {
        stream.dispositions.insert(0, "default".to_owned());
        stream
    }

    fn file(container: &str, streams: Vec<Stream>) -> MediaInfo {
        MediaInfo {
            container: container.to_owned(),
            container_name: None,
            duration: Some(2.0),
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

    fn proxy(reason: ProxyReason) -> Playback {
        Playback::Proxy { reason }
    }

    fn video_reason(codec: &str) -> Playback {
        proxy(ProxyReason::Video(codec.to_owned()))
    }

    fn pixel_reason(format: &str) -> Playback {
        proxy(ProxyReason::PixelFormat(format.to_owned()))
    }

    fn audio_reason(codec: &str) -> Playback {
        proxy(ProxyReason::Audio(codec.to_owned()))
    }

    fn container_reason(container: &str) -> Playback {
        proxy(ProxyReason::Container(container.to_owned()))
    }

    #[test]
    fn the_clips_of_the_catalogue_play_directly_or_get_a_proxy_for_their_reason() {
        let cases = [
            (
                "MP4 H.264/AAC",
                file(MOV_FAMILY, vec![h264(0), audio(1, Some("aac"))]),
                Playback::Direct,
            ),
            (
                "M4V H.264/AAC",
                file(MOV_FAMILY, vec![h264(0), audio(1, Some("aac"))]),
                Playback::Direct,
            ),
            (
                "MP4 H.264 without audio",
                file(MOV_FAMILY, vec![h264(0)]),
                Playback::Direct,
            ),
            (
                "M4A AAC without video",
                file(MOV_FAMILY, vec![audio(0, Some("aac"))]),
                Playback::Direct,
            ),
            (
                "MKV H.264/AC-3",
                file(MATROSKA, vec![h264(0), audio(1, Some("ac3"))]),
                audio_reason("ac3"),
            ),
            (
                "MKV H.264/AAC",
                file(MATROSKA, vec![h264(0), audio(1, Some("aac"))]),
                container_reason(MATROSKA),
            ),
            (
                "MOV ProRes/PCM",
                file(
                    MOV_FAMILY,
                    vec![
                        video(0, Some("prores"), Some("yuv422p10le")),
                        audio(1, Some("pcm_s16le")),
                    ],
                ),
                video_reason("prores"),
            ),
            (
                "MP4 10-bit H.264/AAC",
                file(
                    MOV_FAMILY,
                    vec![
                        video(0, Some("h264"), Some("yuv420p10le")),
                        audio(1, Some("aac")),
                    ],
                ),
                pixel_reason("yuv420p10le"),
            ),
            (
                "AVI MPEG-4/MP2",
                file(
                    "avi",
                    vec![
                        video(0, Some("mpeg4"), Some("yuv420p")),
                        audio(1, Some("mp2")),
                    ],
                ),
                video_reason("mpeg4"),
            ),
            (
                "MP4 HEVC/AAC",
                file(
                    MOV_FAMILY,
                    vec![
                        video(0, Some("hevc"), Some("yuv420p")),
                        audio(1, Some("aac")),
                    ],
                ),
                video_reason("hevc"),
            ),
        ];
        for (name, media, expected) in cases {
            assert_eq!(playback(&media), expected, "{name}");
        }
    }

    #[test]
    fn the_first_reason_found_wins_video_then_pixel_format_then_audio_then_container() {
        let cases = [
            (
                "HEVC, 10-bit, AC-3, Matroska",
                file(
                    MATROSKA,
                    vec![
                        video(0, Some("hevc"), Some("yuv420p10le")),
                        audio(1, Some("ac3")),
                    ],
                ),
                video_reason("hevc"),
            ),
            (
                "H.264 4:2:2, AC-3, Matroska",
                file(
                    MATROSKA,
                    vec![
                        video(0, Some("h264"), Some("yuv422p")),
                        audio(1, Some("ac3")),
                    ],
                ),
                pixel_reason("yuv422p"),
            ),
            (
                "H.264, AC-3, Matroska",
                file(MATROSKA, vec![h264(0), audio(1, Some("ac3"))]),
                audio_reason("ac3"),
            ),
            (
                "H.264, AAC, Matroska",
                file(MATROSKA, vec![h264(0), audio(1, Some("aac"))]),
                container_reason(MATROSKA),
            ),
        ];
        for (name, media, expected) in cases {
            assert_eq!(playback(&media), expected, "{name}");
        }
    }

    #[test]
    fn yuvj420p_plays_like_yuv420p_and_mp3_like_aac() {
        let full_range = file(
            MOV_FAMILY,
            vec![
                video(0, Some("h264"), Some("yuvj420p")),
                audio(1, Some("aac")),
            ],
        );
        let mp3 = file(MOV_FAMILY, vec![h264(0), audio(1, Some("mp3"))]);

        assert_eq!(playback(&full_range), Playback::Direct, "yuvj420p");
        assert_eq!(playback(&mp3), Playback::Direct, "mp3");
    }

    #[test]
    fn a_missing_codec_or_pixel_format_is_not_playable_and_named_unknown() {
        let cases = [
            (
                "no video codec",
                file(
                    MOV_FAMILY,
                    vec![video(0, None, Some("yuv420p")), audio(1, Some("aac"))],
                ),
                video_reason("unknown"),
            ),
            (
                "no pixel format",
                file(
                    MOV_FAMILY,
                    vec![video(0, Some("h264"), None), audio(1, Some("aac"))],
                ),
                pixel_reason("unknown"),
            ),
            (
                "no audio codec",
                file(MOV_FAMILY, vec![h264(0), audio(1, None)]),
                audio_reason("unknown"),
            ),
        ];
        for (name, media, expected) in cases {
            assert_eq!(playback(&media), expected, "{name}");
        }
    }

    #[test]
    fn cover_art_never_counts_as_the_video() {
        // MJPEG and `yuvj444p` would each be a reason if the cover counted.
        let film_with_cover = file(
            MOV_FAMILY,
            vec![marked_default(cover(0)), h264(1), audio(2, Some("aac"))],
        );
        let song_with_cover = file(MOV_FAMILY, vec![audio(0, Some("aac")), cover(1)]);

        assert_eq!(playback(&film_with_cover), Playback::Direct, "film");
        assert_eq!(playback(&song_with_cover), Playback::Direct, "song");
    }

    #[test]
    fn only_the_main_video_and_the_main_audio_count() {
        let second_audio_ignored = file(
            MOV_FAMILY,
            vec![h264(0), audio(1, Some("aac")), audio(2, Some("ac3"))],
        );
        let default_audio_decides = file(
            MOV_FAMILY,
            vec![
                h264(0),
                audio(1, Some("aac")),
                marked_default(audio(2, Some("ac3"))),
            ],
        );
        let second_video_ignored = file(
            MOV_FAMILY,
            vec![
                h264(0),
                video(1, Some("hevc"), Some("yuv420p")),
                audio(2, Some("aac")),
            ],
        );
        let default_video_decides = file(
            MOV_FAMILY,
            vec![
                h264(0),
                marked_default(video(1, Some("hevc"), Some("yuv420p"))),
                audio(2, Some("aac")),
            ],
        );

        assert_eq!(playback(&second_audio_ignored), Playback::Direct);
        assert_eq!(playback(&default_audio_decides), audio_reason("ac3"));
        assert_eq!(playback(&second_video_ignored), Playback::Direct);
        assert_eq!(playback(&default_video_decides), video_reason("hevc"));
    }

    #[test]
    fn the_container_must_name_mp4_exactly_among_its_names() {
        for container in ["mov", "mp4a", "xmp4,mov", MATROSKA, ""] {
            let media = file(container, vec![h264(0), audio(1, Some("aac"))]);

            assert_eq!(
                playback(&media),
                container_reason(container),
                "{container:?}"
            );
        }
        for container in ["mp4", MOV_FAMILY] {
            let media = file(container, vec![h264(0), audio(1, Some("aac"))]);

            assert_eq!(playback(&media), Playback::Direct, "{container:?}");
        }
    }

    // ----- ProxyReason -----

    #[test]
    fn a_proxy_reason_serialises_as_kind_and_value() {
        let cases = [
            (
                ProxyReason::Video("prores".to_owned()),
                json!({"kind": "video", "value": "prores"}),
            ),
            (
                ProxyReason::PixelFormat("yuv420p10le".to_owned()),
                json!({"kind": "pixelFormat", "value": "yuv420p10le"}),
            ),
            (
                ProxyReason::Audio("ac3".to_owned()),
                json!({"kind": "audio", "value": "ac3"}),
            ),
            (
                ProxyReason::Container("matroska,webm".to_owned()),
                json!({"kind": "container", "value": "matroska,webm"}),
            ),
        ];
        for (reason, wire) in cases {
            assert_eq!(serde_json::to_value(&reason).unwrap(), wire, "{reason:?}");
        }
    }

    // ----- proxy_height -----

    #[test]
    fn a_proxy_is_at_most_540_high() {
        assert_eq!(PROXY_MAX_HEIGHT, 540);
    }

    #[test]
    fn the_proxy_height_is_the_source_height_at_most_540_even_and_at_least_2() {
        for (source, expected) in [
            (2160, 540),
            (1080, 540),
            (541, 540),
            (540, 540),
            (539, 538),
            (361, 360),
            (360, 360),
            (180, 180),
            (3, 2),
            (2, 2),
            (1, 2),
            (0, 2),
        ] {
            assert_eq!(proxy_height(source), expected, "{source}");
        }
    }
}
