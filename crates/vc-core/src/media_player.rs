//! The Media Player compatibility profile: whether Media Player plays a file, and if not, why.
//!
//! The rules come from `juthoff/Media-Player` and are documented, with sources, in
//! `docs/media-player-compatibility.md`. They mirror `server/internal/media/verdict.go` there;
//! change both together.

use std::path::Path;

use serde::Serialize;

use crate::media::{MediaInfo, Stream, StreamKind};

/// File extensions Media Player indexes. Anything else is never scanned.
pub const SUPPORTED_EXTENSIONS: [&str; 2] = ["mp4", "m4v"];

/// `supportedVideoCodecs` in `verdict.go`.
const VIDEO_CODECS: [&str; 2] = ["h264", "hevc"];

/// `supportedAudioCodec` in `verdict.go`.
pub const AUDIO_CODEC: &str = "aac";

/// `coverArtCodecs` in `verdict.go`: a video stream in one of these is a picture.
const PICTURE_CODECS: [&str; 6] = ["mjpeg", "png", "bmp", "gif", "webp", "tiff"];

/// Whether Media Player would index a file with this name.
///
/// Only the extension is judged, ignoring case. The container and codecs are a separate check.
pub fn has_supported_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            SUPPORTED_EXTENSIONS
                .iter()
                .any(|supported| supported.eq_ignore_ascii_case(ext))
        })
}

/// What Media Player makes of a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    /// Why it does not play, in the order Media Player checks; the first is the one it shows.
    /// Empty when the file plays.
    pub reasons: Vec<Reason>,
    /// One for each audio stream, in the file's order.
    pub tracks: Vec<TrackVerdict>,
    /// What does not keep it from playing but may keep it from playing well.
    pub warnings: Vec<Warning>,
}

impl Verdict {
    pub fn plays(&self) -> bool {
        self.reasons.is_empty()
    }
}

/// A rule of Media Player, named after what it is about. The comments give the words in which
/// `verdict.go` refuses a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    /// "unsupported container: …", and files with another extension are never looked at.
    Container,
    /// "no video stream"
    VideoStream,
    /// "encrypted or DRM-protected video track"
    VideoEncryption,
    /// "unsupported video codec: …"
    VideoCodec,
    /// "no audio stream"
    AudioStream,
    /// "encrypted or DRM-protected audio track"
    AudioEncryption,
    /// "unsupported audio codec: …"
    AudioCodec,
}

/// A rule that a file or track fails.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reason {
    pub rule: Rule,
    /// A sentence for the user.
    pub message: String,
}

impl Reason {
    fn new(rule: Rule, message: impl Into<String>) -> Self {
        Self {
            rule,
            message: message.into(),
        }
    }
}

/// Whether one audio track can be selected in Media Player.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackVerdict {
    /// The stream's number in the file.
    pub stream: u32,
    /// Why not, or nothing when it can.
    pub reason: Option<Reason>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WarningKind {
    /// The index comes after the media data.
    NotFaststart,
    Fragmented,
    /// HEVC with the tag `hev1`, which Safari does not play.
    Hev1,
    /// The picture has more colour detail than devices decode.
    PixelFormat,
    /// An audio track does not say its language.
    NoLanguage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Warning {
    pub kind: WarningKind,
    /// The number of the stream it is about, if it is about one.
    pub stream: Option<u32>,
    /// A sentence for the user.
    pub message: String,
}

/// Whether Media Player plays the file at `path`, which holds `media`.
///
/// The path counts because the extension does. Files that are not there are not a matter for
/// this: nothing is read.
pub fn verdict(path: &Path, media: &MediaInfo) -> Verdict {
    let audio = media.main_audio();
    // INVARIANT: the order is Media Player's: from the container inwards, video before audio.
    // Each of the three names one reason at most, as it does there.
    let reasons = [
        container_reason(path, media),
        video_reason(main_video(media)),
        audio_reason(audio),
    ];
    Verdict {
        reasons: reasons.into_iter().flatten().collect(),
        tracks: audio_streams(media)
            .map(|stream| TrackVerdict {
                stream: stream.index,
                reason: audio_reason(Some(stream)),
            })
            .collect(),
        warnings: warnings(media),
    }
}

/// The stream Media Player takes for the film: like [`MediaInfo::main_video`], but a stream
/// that only looks like a picture is none either.
pub fn main_video(media: &MediaInfo) -> Option<&Stream> {
    media.main_of(|stream| stream.kind == StreamKind::Video && !is_picture(stream))
}

/// Whether a video stream is a picture for Media Player: `isCoverArt` in `verdict.go`.
pub fn is_picture(stream: &Stream) -> bool {
    stream.is_cover_art()
        || stream.has_disposition("still_image")
        || has_codec(stream, &PICTURE_CODECS)
}

/// Whether the video of `stream` can be kept as it is: Media Player takes its codec, and the
/// devices it plays on decode its pixels.
pub fn video_can_be_copied(stream: &Stream) -> bool {
    has_codec(stream, &VIDEO_CODECS) && devices_decode_pixels(stream)
}

fn audio_streams(media: &MediaInfo) -> impl Iterator<Item = &Stream> {
    media
        .streams
        .iter()
        .filter(|stream| stream.kind == StreamKind::Audio)
}

fn has_codec(stream: &Stream, codecs: &[&str]) -> bool {
    stream
        .codec
        .as_deref()
        .is_some_and(|codec| codecs.contains(&codec))
}

fn container_reason(path: &Path, media: &MediaInfo) -> Option<Reason> {
    // ffprobe names the whole MP4 family alike, a `.mov` too: only the extension tells them
    // apart. And a Matroska file does not become an MP4 by being called one.
    let is_mp4 = media.container.split(',').any(|name| name == "mp4");
    if is_mp4 && has_supported_extension(path) {
        return None;
    }
    let message = if is_mp4 {
        "Media Player only looks at files that end in .mp4 or .m4v.".to_owned()
    } else {
        match media.container_name.as_deref().unwrap_or(&media.container) {
            "" => "The container is unknown. Media Player plays MP4 only.".to_owned(),
            name => format!("The container is {name}. Media Player plays MP4 only."),
        }
    };
    Some(Reason::new(Rule::Container, message))
}

fn video_reason(video: Option<&Stream>) -> Option<Reason> {
    let Some(video) = video else {
        return Some(Reason::new(Rule::VideoStream, "It holds no video."));
    };
    if video.encrypted {
        return Some(Reason::new(
            Rule::VideoEncryption,
            "The video is copy-protected (DRM).",
        ));
    }
    if !has_codec(video, &VIDEO_CODECS) {
        return Some(Reason::new(
            Rule::VideoCodec,
            format!(
                "The video is {}. Media Player plays H.264 and HEVC.",
                codec_name(video)
            ),
        ));
    }
    None
}

fn audio_reason(audio: Option<&Stream>) -> Option<Reason> {
    let Some(audio) = audio else {
        return Some(Reason::new(
            Rule::AudioStream,
            "It has no sound. Media Player only plays files with an audio track.",
        ));
    };
    if audio.encrypted {
        return Some(Reason::new(
            Rule::AudioEncryption,
            "The audio track is copy-protected (DRM).",
        ));
    }
    if !has_codec(audio, &[AUDIO_CODEC]) {
        return Some(Reason::new(
            Rule::AudioCodec,
            format!(
                "The audio track is {}. Media Player plays AAC only.",
                codec_name(audio)
            ),
        ));
    }
    None
}

/// The stream's codec as a sentence shows it.
fn codec_name(stream: &Stream) -> &str {
    stream
        .codec
        .as_deref()
        // ffprobe's word for a codec it does not know.
        .filter(|codec| *codec != "none")
        .unwrap_or("in an unknown format")
}

/// Whether the pixels of a H.264 or HEVC stream are such that Apple's decoders take them; see
/// "Device limits" in `docs/media-player-compatibility.md`. A stream that does not
/// say its format counts as one they take: encoding a film again for a guess costs hours and
/// quality.
fn devices_decode_pixels(stream: &Stream) -> bool {
    let Some(format) = stream
        .video
        .as_ref()
        .and_then(|video| video.pixel_format.as_deref())
    else {
        return true;
    };
    let eight_bit = matches!(format, "yuv420p" | "yuvj420p" | "nv12" | "nv21");
    let ten_bit = matches!(format, "yuv420p10le" | "yuv420p10be" | "p010le" | "p010be");
    eight_bit || (ten_bit && has_codec(stream, &["hevc"]))
}

fn warnings(media: &MediaInfo) -> Vec<Warning> {
    let about_file = |kind, message: &str| Warning {
        kind,
        stream: None,
        message: message.to_owned(),
    };
    let about = |stream: &Stream, kind, message: String| Warning {
        kind,
        stream: Some(stream.index),
        message,
    };
    let mut warnings = Vec::new();
    if let Some(layout) = media.mp4_layout {
        if layout.fragmented {
            warnings.push(about_file(
                WarningKind::Fragmented,
                "The file is cut into fragments, which Media Player does not support.",
            ));
        } else if !layout.faststart {
            warnings.push(about_file(
                WarningKind::NotFaststart,
                "The file starts slowly, because its index is at the end.",
            ));
        }
    }
    if let Some(video) = main_video(media) {
        if has_codec(video, &["hevc"]) && video.codec_tag.as_deref() == Some("hev1") {
            warnings.push(about(
                video,
                WarningKind::Hev1,
                "The video is marked hev1, which iPhone, iPad and Safari do not play.".to_owned(),
            ));
        }
        if has_codec(video, &VIDEO_CODECS) && !devices_decode_pixels(video) {
            warnings.push(about(
                video,
                WarningKind::PixelFormat,
                "The video has more colour detail than iPhone, iPad and Safari can play."
                    .to_owned(),
            ));
        }
    }
    for (position, stream) in audio_streams(media).enumerate() {
        if stream.language.is_none() {
            warnings.push(about(
                stream,
                WarningKind::NoLanguage,
                format!("Audio track {} does not say its language.", position + 1),
            ));
        }
    }
    warnings
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. `.mp4` and `.m4v` are indexed in any letter case, other names are not:
    //!    `has_supported_extension()`.
    //!
    //! `verdict`
    //! 2. An MP4 with H.264 or HEVC video and AAC audio plays: `reasons`, `plays()`.
    //! 3. Container: another container, whatever its extension, and an MP4 with another
    //!    extension do not play: `reasons`, the message names the container.
    //! 4. No video stream, or one that is a picture by its disposition (`attached_pic`,
    //!    `still_image`) or by its codec, is no video: `reasons`.
    //! 5. The picture is passed over for the film behind it: `reasons`.
    //! 6. Encrypted video is its own reason, before the codec: `reasons`.
    //! 7. Other video codecs, and one ffprobe does not know: `reasons`, `message`.
    //! 8. No audio stream: `reasons`.
    //! 9. Encrypted audio is its own reason, before the codec: `reasons`.
    //! 10. Other audio codecs: `reasons`, `message`.
    //! 11. An AAC track behind an AC-3 track marked default does not help; one marked default
    //!     does, wherever it is; without a mark the first is judged: `reasons`.
    //! 12. A file that fails everywhere gives its reasons in Media Player's order: `reasons`.
    //! 13. Every audio track has a verdict of its own, in the file's order: `tracks`.
    //!
    //! Warnings
    //! 14. A well-made file has none: `warnings`.
    //! 15. Missing faststart, and fragments instead of it; none where the layout is not known:
    //!     `warnings`.
    //! 16. HEVC tagged `hev1`, not `hvc1`, and not H.264: `warnings`.
    //! 17. Pixels that devices do not decode: `warnings`, `video_can_be_copied()`.
    //! 18. An audio track without a language, by its place among the audio tracks: `warnings`.
    //!
    //! 19. The wire form, with the name of every rule and warning: JSON value.
    //! 20. Of several films the one marked default counts, else the first: `reasons`.

    use super::*;
    use crate::media::{AudioProps, Mp4Layout, VideoProps};
    use serde_json::json;

    const MP4: &str = "mov,mp4,m4a,3gp,3g2,mj2";

    fn stream(index: u32, kind: StreamKind, codec: &str) -> Stream {
        Stream {
            index,
            kind,
            codec: Some(codec.to_owned()),
            profile: None,
            codec_tag: None,
            language: None,
            title: None,
            start_time: None,
            duration: None,
            bit_rate: None,
            dispositions: Vec::new(),
            tags: Vec::new(),
            encrypted: false,
            video: None,
            audio: None,
        }
    }

    fn video(index: u32, codec: &str) -> Stream {
        Stream {
            video: Some(VideoProps {
                width: 1920,
                height: 1080,
                pixel_format: Some("yuv420p".to_owned()),
                frame_rate: None,
                bit_depth: Some(8),
                color_transfer: None,
                color_primaries: None,
                color_space: None,
                cover_art: false,
                level: None,
                field_order: None,
                variable_frame_rate: false,
            }),
            ..stream(index, StreamKind::Video, codec)
        }
    }

    fn audio(index: u32, codec: &str) -> Stream {
        Stream {
            language: Some("eng".to_owned()),
            audio: Some(AudioProps {
                channels: Some(2),
                channel_layout: Some("stereo".to_owned()),
                sample_rate: Some(48_000),
            }),
            ..stream(index, StreamKind::Audio, codec)
        }
    }

    fn with(disposition: &str, mut stream: Stream) -> Stream {
        stream.dispositions.push(disposition.to_owned());
        stream
    }

    fn encrypted(mut stream: Stream) -> Stream {
        stream.encrypted = true;
        stream
    }

    fn pixels(format: Option<&str>, mut stream: Stream) -> Stream {
        stream.video.as_mut().unwrap().pixel_format = format.map(str::to_owned);
        stream
    }

    fn cover(mut stream: Stream) -> Stream {
        stream.video.as_mut().unwrap().cover_art = true;
        stream
    }

    fn media(streams: Vec<Stream>) -> MediaInfo {
        MediaInfo {
            container: MP4.to_owned(),
            container_name: Some("QuickTime / MOV".to_owned()),
            start_time: None,
            duration: Some(60.0),
            size: None,
            bit_rate: None,
            streams,
            tags: Vec::new(),
            chapters: Vec::new(),
            mp4_layout: Some(Mp4Layout {
                faststart: true,
                fragmented: false,
            }),
            left_out: None,
        }
    }

    /// The verdict on a file `Film.mp4` with `streams`.
    fn judged(streams: Vec<Stream>) -> Verdict {
        verdict(Path::new("Film.mp4"), &media(streams))
    }

    fn rules(verdict: &Verdict) -> Vec<Rule> {
        verdict.reasons.iter().map(|reason| reason.rule).collect()
    }

    /// Kind and stream of every warning.
    fn warned(media: &MediaInfo) -> Vec<(WarningKind, Option<u32>)> {
        verdict(Path::new("Film.mp4"), media)
            .warnings
            .iter()
            .map(|warning| (warning.kind, warning.stream))
            .collect()
    }

    #[test]
    fn accepts_mp4_and_m4v_in_any_case() {
        for name in [
            "Film (2020).mp4",
            "Film.M4V",
            "Show/Season 01/01 - Pilot.Mp4",
        ] {
            assert!(has_supported_extension(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn rejects_other_containers_and_missing_extensions() {
        for name in ["Film.mkv", "Film.mov", "Film", "Film.mp4.part", ".mp4"] {
            assert!(!has_supported_extension(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn an_mp4_with_h264_or_hevc_and_aac_plays() {
        for codec in ["h264", "hevc"] {
            let verdict = judged(vec![video(0, codec), audio(1, "aac")]);

            assert_eq!(verdict.reasons, [], "{codec}");
            assert!(verdict.plays(), "{codec}");
        }
    }

    #[test]
    fn another_container_or_extension_does_not_play() {
        let mut matroska = media(vec![video(0, "h264"), audio(1, "aac")]);
        matroska.container = "matroska,webm".to_owned();
        matroska.container_name = Some("Matroska / WebM".to_owned());
        for name in ["Film.mkv", "Film.mp4"] {
            let verdict = verdict(Path::new(name), &matroska);

            assert_eq!(rules(&verdict), [Rule::Container], "{name}");
            assert!(!verdict.plays());
            let message = &verdict.reasons[0].message;
            assert!(message.contains("Matroska / WebM"), "{message}");
        }

        // A `.mov` is the same to ffprobe as a `.mp4`.
        let mp4 = media(vec![video(0, "h264"), audio(1, "aac")]);
        for name in ["Film.mov", "Film"] {
            let verdict = verdict(Path::new(name), &mp4);

            assert_eq!(rules(&verdict), [Rule::Container], "{name}");
            let message = &verdict.reasons[0].message;
            assert!(message.contains(".mp4"), "{message}");
        }

        // Only a whole name in ffprobe's list counts.
        let mut odd = media(vec![video(0, "h264"), audio(1, "aac")]);
        odd.container = "xmp4,mp4x".to_owned();
        assert_eq!(
            rules(&verdict(Path::new("Film.mp4"), &odd)),
            [Rule::Container]
        );
    }

    #[test]
    fn a_picture_is_no_video() {
        let mut cases = vec![
            vec![],
            vec![cover(video(1, "h264"))],
            vec![with("still_image", video(1, "hevc"))],
        ];
        for codec in ["mjpeg", "png", "bmp", "gif", "webp", "tiff"] {
            cases.push(vec![video(1, codec)]);
        }
        for pictures in cases {
            let mut streams = vec![audio(0, "aac")];
            streams.extend(pictures.clone());

            let verdict = judged(streams);

            assert_eq!(rules(&verdict), [Rule::VideoStream], "{pictures:?}");
        }
    }

    #[test]
    fn the_film_behind_a_picture_is_what_counts() {
        let verdict = judged(vec![
            with("default", video(0, "png")),
            video(1, "h264"),
            audio(2, "aac"),
        ]);

        assert_eq!(rules(&verdict), []);
    }

    #[test]
    fn of_several_films_the_default_one_counts() {
        let two = |first, second| rules(&judged(vec![first, second, audio(2, "aac")]));

        assert_eq!(
            two(video(0, "mpeg4"), with("default", video(1, "h264"))),
            []
        );
        assert_eq!(two(video(0, "h264"), video(1, "mpeg4")), []);
        assert_eq!(two(video(0, "mpeg4"), video(1, "h264")), [Rule::VideoCodec]);
    }

    #[test]
    fn every_rule_and_warning_has_a_fixed_name_on_the_wire() {
        for (rule, name) in [
            (Rule::Container, "container"),
            (Rule::VideoStream, "video_stream"),
            (Rule::VideoEncryption, "video_encryption"),
            (Rule::VideoCodec, "video_codec"),
            (Rule::AudioStream, "audio_stream"),
            (Rule::AudioEncryption, "audio_encryption"),
            (Rule::AudioCodec, "audio_codec"),
        ] {
            assert_eq!(serde_json::to_value(rule).unwrap(), json!(name));
        }
        for (kind, name) in [
            (WarningKind::NotFaststart, "not_faststart"),
            (WarningKind::Fragmented, "fragmented"),
            (WarningKind::Hev1, "hev1"),
            (WarningKind::PixelFormat, "pixel_format"),
            (WarningKind::NoLanguage, "no_language"),
        ] {
            assert_eq!(serde_json::to_value(kind).unwrap(), json!(name));
        }
    }

    #[test]
    fn encrypted_video_does_not_play_whatever_its_codec() {
        for codec in ["h264", "mpeg4"] {
            let verdict = judged(vec![encrypted(video(0, codec)), audio(1, "aac")]);

            assert_eq!(rules(&verdict), [Rule::VideoEncryption], "{codec}");
        }
    }

    #[test]
    fn other_video_codecs_do_not_play() {
        for codec in ["mpeg4", "prores", "av1", "vp9", "H264"] {
            let verdict = judged(vec![video(0, codec), audio(1, "aac")]);

            assert_eq!(rules(&verdict), [Rule::VideoCodec], "{codec}");
            let message = &verdict.reasons[0].message;
            assert!(message.contains(codec), "{message}");
        }

        for unknown in [None, Some("none")] {
            let mut film = video(0, "h264");
            film.codec = unknown.map(str::to_owned);
            let verdict = judged(vec![film, audio(1, "aac")]);
            assert_eq!(rules(&verdict), [Rule::VideoCodec]);
            let message = &verdict.reasons[0].message;
            assert!(message.contains("unknown format"), "{message}");
        }
    }

    #[test]
    fn a_file_without_audio_does_not_play() {
        let verdict = judged(vec![video(0, "h264")]);

        assert_eq!(rules(&verdict), [Rule::AudioStream]);
        assert_eq!(verdict.tracks, []);
    }

    #[test]
    fn encrypted_audio_does_not_play_whatever_its_codec() {
        for codec in ["aac", "ac3"] {
            let verdict = judged(vec![video(0, "h264"), encrypted(audio(1, codec))]);

            assert_eq!(rules(&verdict), [Rule::AudioEncryption], "{codec}");
        }
    }

    #[test]
    fn other_audio_codecs_do_not_play() {
        for codec in ["ac3", "eac3", "dts", "mp3", "opus"] {
            let verdict = judged(vec![video(0, "h264"), audio(1, codec)]);

            assert_eq!(rules(&verdict), [Rule::AudioCodec], "{codec}");
            let message = &verdict.reasons[0].message;
            assert!(message.contains(codec), "{message}");
        }
    }

    #[test]
    fn only_the_default_audio_track_decides() {
        let film = |tracks: [Stream; 2]| {
            let mut streams = vec![video(0, "h264")];
            streams.extend(tracks);
            rules(&judged(streams))
        };
        let default = |stream| with("default", stream);

        // The trap: there is an AAC track, but it is not the one that counts.
        assert_eq!(
            film([default(audio(1, "ac3")), audio(2, "aac")]),
            [Rule::AudioCodec]
        );
        assert_eq!(film([audio(1, "ac3"), audio(2, "aac")]), [Rule::AudioCodec]);
        assert_eq!(film([audio(1, "ac3"), default(audio(2, "aac"))]), []);
        assert_eq!(film([audio(1, "aac"), audio(2, "ac3")]), []);
    }

    #[test]
    fn several_reasons_come_in_media_players_order() {
        let mut everything_wrong = media(vec![audio(0, "dts"), video(1, "mpeg4")]);
        everything_wrong.container = "avi".to_owned();

        let verdict = verdict(Path::new("Film.avi"), &everything_wrong);

        assert_eq!(
            rules(&verdict),
            [Rule::Container, Rule::VideoCodec, Rule::AudioCodec]
        );
    }

    #[test]
    fn every_audio_track_has_its_own_verdict() {
        let verdict = judged(vec![
            video(0, "h264"),
            audio(1, "aac"),
            audio(2, "ac3"),
            encrypted(audio(4, "aac")),
        ]);

        assert!(verdict.plays());
        let tracks: Vec<(u32, Option<Rule>)> = verdict
            .tracks
            .iter()
            .map(|track| {
                (
                    track.stream,
                    track.reason.as_ref().map(|reason| reason.rule),
                )
            })
            .collect();
        assert_eq!(
            tracks,
            [
                (1, None),
                (2, Some(Rule::AudioCodec)),
                (4, Some(Rule::AudioEncryption))
            ]
        );
    }

    #[test]
    fn a_well_made_file_has_no_warnings() {
        assert_eq!(warned(&media(vec![video(0, "h264"), audio(1, "aac")])), []);
    }

    #[test]
    fn the_layout_of_an_mp4_is_warned_about() {
        let layouts = [
            (None, vec![]),
            (Some((true, false)), vec![]),
            (
                Some((false, false)),
                vec![(WarningKind::NotFaststart, None)],
            ),
            // Faststart means nothing for fragments.
            (Some((true, true)), vec![(WarningKind::Fragmented, None)]),
            (Some((false, true)), vec![(WarningKind::Fragmented, None)]),
        ];
        for (layout, expected) in layouts {
            let mut film = media(vec![video(0, "h264"), audio(1, "aac")]);
            film.mp4_layout = layout.map(|(faststart, fragmented)| Mp4Layout {
                faststart,
                fragmented,
            });

            assert_eq!(warned(&film), expected, "{layout:?}");
        }
    }

    #[test]
    fn hevc_tagged_hev1_is_warned_about() {
        for (codec, tag, expected) in [
            ("hevc", Some("hev1"), vec![(WarningKind::Hev1, Some(0))]),
            ("hevc", Some("hvc1"), vec![]),
            ("hevc", None, vec![]),
            ("h264", Some("hev1"), vec![]),
        ] {
            let mut film = video(0, codec);
            film.codec_tag = tag.map(str::to_owned);

            let found = warned(&media(vec![film, audio(1, "aac")]));

            assert_eq!(found, expected, "{codec} {tag:?}");
        }
    }

    #[test]
    fn pixels_that_devices_do_not_decode_are_warned_about() {
        for (codec, format, decoded) in [
            ("h264", Some("yuv420p"), true),
            ("h264", Some("yuvj420p"), true),
            ("h264", Some("nv12"), true),
            ("h264", None, true),
            ("h264", Some("yuv420p10le"), false),
            ("h264", Some("yuv422p"), false),
            ("h264", Some("yuv444p"), false),
            ("hevc", Some("yuv420p"), true),
            ("hevc", Some("yuv420p10le"), true),
            ("hevc", Some("p010le"), true),
            ("hevc", None, true),
            ("hevc", Some("yuv420p12le"), false),
            ("hevc", Some("yuv422p10le"), false),
        ] {
            let film = pixels(format, video(0, codec));
            assert_eq!(video_can_be_copied(&film), decoded, "{codec} {format:?}");

            let found = warned(&media(vec![film, audio(1, "aac")]));

            let expected = if decoded {
                vec![]
            } else {
                vec![(WarningKind::PixelFormat, Some(0))]
            };
            assert_eq!(found, expected, "{codec} {format:?}");
        }
        // Not H.264 or HEVC: refused for its codec, so its pixels are not worth a warning.
        let prores = pixels(Some("yuv422p10le"), video(0, "prores"));
        assert!(!video_can_be_copied(&prores));
        assert_eq!(warned(&media(vec![prores, audio(1, "aac")])), []);
    }

    #[test]
    fn an_audio_track_without_a_language_is_warned_about() {
        let mut silent = audio(3, "aac");
        silent.language = None;
        let film = media(vec![video(0, "h264"), audio(1, "aac"), silent]);

        assert_eq!(warned(&film), [(WarningKind::NoLanguage, Some(3))]);
        let message = &verdict(Path::new("Film.mp4"), &film).warnings[0].message;
        assert!(message.contains("track 2"), "{message}");
    }

    #[test]
    fn the_verdict_is_on_the_wire_as_the_ui_reads_it() {
        let mut film = media(vec![video(0, "h264"), audio(1, "ac3")]);
        film.mp4_layout = None;
        film.streams[1].language = None;

        let wire = serde_json::to_value(verdict(Path::new("Film.mp4"), &film)).unwrap();

        let reason = json!({
            "rule": "audio_codec",
            "message": "The audio track is ac3. Media Player plays AAC only."
        });
        assert_eq!(
            wire,
            json!({
                "reasons": [reason],
                "tracks": [{"stream": 1, "reason": reason}],
                "warnings": [{
                    "kind": "no_language",
                    "stream": 1,
                    "message": "Audio track 1 does not say its language."
                }]
            })
        );
    }
}
