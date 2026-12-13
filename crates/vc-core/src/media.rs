//! What a media file holds: its container, streams, tags and chapters, as ffprobe reports them.
//!
//! The model is filled by `vc_ffmpeg::probe` and sent to the UI as JSON, where
//! `ui/src/backend.ts` mirrors it. Names follow ffprobe (`yuv420p`, `5.1(side)`, `hvc1`) so that
//! a value can be looked up; turning them into plain language is the UI's job.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The file extensions a folder is searched for when it is imported, lower case and without
/// the dot. A file the user picks by itself is read whatever its name; this list only keeps a
/// folder's pictures, subtitles and notes out of the library. It is also the file dialog's
/// filter.
pub const VIDEO_EXTENSIONS: [&str; 17] = [
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "flv", "mpg", "mpeg", "ts", "m2ts", "mts",
    "vob", "3gp", "ogv", "mxf",
];

/// Whether `path` is named like a video file, by [`VIDEO_EXTENSIONS`] in any letter case.
pub fn has_video_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            VIDEO_EXTENSIONS
                .iter()
                .any(|video| extension.eq_ignore_ascii_case(video))
        })
}

/// The endings of a picture that can be a cover file, lower case and without the dot, in the
/// order they are preferred when a folder has several.
pub const COVER_EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

/// The file names that make a picture beside a video its cover: `cover` with one of
/// [`COVER_EXTENSIONS`], in the order they are looked for.
///
/// A fixed list of the usual spellings (`cover.jpg`, `Cover.jpg`, `COVER.JPG`, …) and not a
/// search through the folder: a folder may hold ten thousand files, and the question is asked
/// once for every video in it. On Windows and macOS the file system ignores the case anyway.
pub fn cover_file_names() -> Vec<String> {
    let mut names = Vec::new();
    for extension in COVER_EXTENSIONS {
        let upper = extension.to_uppercase();
        for stem in ["cover", "Cover", "COVER"] {
            // The lower-case ending first, except for the all-capitals name.
            let (first, second) = if stem == "COVER" {
                (upper.as_str(), extension)
            } else {
                (extension, upper.as_str())
            };
            names.push(format!("{stem}.{first}"));
            names.push(format!("{stem}.{second}"));
        }
    }
    names
}

/// Everything the app knows about one media file. Mirrored in `ui/src/backend.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaInfo {
    /// ffprobe's format name. One demuxer reads several containers, so this is a list such as
    /// `mov,mp4,m4a,3gp,3g2,mj2`.
    pub container: String,
    /// ffprobe's long name for the container, for example `QuickTime / MOV`.
    pub container_name: Option<String>,
    /// Where the file's timeline starts, in seconds: the zero that FFmpeg counts from. Not sent
    /// to the UI.
    #[serde(skip)]
    pub start_time: Option<f64>,
    /// In seconds.
    pub duration: Option<f64>,
    /// In bytes.
    pub size: Option<u64>,
    /// Of the whole file, in bits per second.
    pub bit_rate: Option<u64>,
    pub streams: Vec<Stream>,
    /// The container's tags, in the order the file has them.
    pub tags: Vec<Tag>,
    pub chapters: Vec<Chapter>,
    /// For MP4-family files: where the index is and whether the file is fragmented. `None` for
    /// other containers and when the file could not be read for it.
    pub mp4_layout: Option<Mp4Layout>,
    /// What the file holds beyond what is kept of it. `None` for every normal file, and then
    /// absent from the JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_out: Option<LeftOut>,
}

/// How much of a file is not in its [`MediaInfo`]. A file can be made to hold any number of
/// streams, chapters and tags, and texts of any length, while the app keeps the description of
/// thousands of files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeftOut {
    pub streams: u32,
    pub chapters: u32,
    /// Of the container and of the streams that are kept.
    pub tags: u32,
    /// The texts that are kept in part: the start of each, followed by `…`.
    pub texts: u32,
}

/// One tag of a container or stream, for example `title` = `Film`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamKind {
    Video,
    Audio,
    Subtitle,
    /// Anything else with a timeline, such as timecode or the chapter track of an MP4.
    Data,
    /// A file carried inside the container, such as a font in Matroska.
    Attachment,
}

/// One stream of a file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stream {
    /// The stream's number in the file, which FFmpeg's `-map` uses.
    pub index: u32,
    pub kind: StreamKind,
    /// ffprobe's codec name, for example `h264` or `ac3`.
    pub codec: Option<String>,
    pub profile: Option<String>,
    /// The four-character code the container stores for the codec, for example `hvc1`. Media
    /// Player needs to know it: Safari plays HEVC as `hvc1` but not as `hev1`.
    pub codec_tag: Option<String>,
    /// From the `language` tag. `None` when the file says nothing or says `und`.
    pub language: Option<String>,
    /// From the `title` tag.
    pub title: Option<String>,
    /// Where on the file's timeline the stream starts, in seconds. Not sent to the UI.
    #[serde(skip)]
    pub start_time: Option<f64>,
    /// In seconds.
    pub duration: Option<f64>,
    /// In bits per second.
    pub bit_rate: Option<u64>,
    /// The dispositions that are set, by ffprobe's names, for example `default` or `forced`.
    pub dispositions: Vec<String>,
    /// All of the stream's tags, `language` and `title` included, in the file's order.
    pub tags: Vec<Tag>,
    /// The stream is encrypted (DRM); the app can neither play nor convert it.
    pub encrypted: bool,
    /// Set for video streams only.
    pub video: Option<VideoProps>,
    /// Set for audio streams only.
    pub audio: Option<AudioProps>,
}

impl Stream {
    /// Whether the disposition `name` is set.
    pub fn has_disposition(&self, name: &str) -> bool {
        self.dispositions.iter().any(|set| set == name)
    }

    /// A picture attached to the file, which ffprobe lists as a one-frame video stream.
    pub fn is_cover_art(&self) -> bool {
        self.video.as_ref().is_some_and(|video| video.cover_art)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoProps {
    pub width: u32,
    pub height: u32,
    /// ffprobe's pixel format name, for example `yuv420p10le`.
    pub pixel_format: Option<String>,
    /// Frames per second, as the exact fraction.
    pub frame_rate: Option<Rational>,
    /// Bits per colour component.
    pub bit_depth: Option<u8>,
    /// ffprobe's name for how brightness is encoded, for example `bt709`, or `smpte2084` (PQ)
    /// and `arib-std-b67` (HLG) for HDR. Not sent to the UI.
    #[serde(skip)]
    pub color_transfer: Option<String>,
    /// ffprobe's name for the range of colours, for example `bt709` or the wider `bt2020`. Not
    /// sent to the UI.
    #[serde(skip)]
    pub color_primaries: Option<String>,
    /// ffprobe's name for the matrix the colours are stored with, for example `bt709`,
    /// `bt2020nc`, or `gbr` for RGB. Not sent to the UI.
    #[serde(skip)]
    pub color_space: Option<String>,
    /// The stream is a cover picture, not video to play.
    pub cover_art: bool,
    /// ffprobe's number for the codec level: ten times the level for H.264 (`40` is 4.0),
    /// thirty times for HEVC (`120` is 4). An encode that joins the stream must match it. Not
    /// sent to the UI.
    #[serde(skip)]
    pub level: Option<i32>,
    /// ffprobe's word for how the frames are scanned: `progressive`, or an interlaced order such
    /// as `tt`. Not sent to the UI.
    #[serde(skip)]
    pub field_order: Option<String>,
    /// The frames do not come at one steady rate: the average differs from the nominal rate.
    /// Not sent to the UI.
    #[serde(skip)]
    pub variable_frame_rate: bool,
}

impl VideoProps {
    /// HDR video: brighter than a normal picture can be, and flat and grey if shown as one.
    pub fn is_hdr(&self) -> bool {
        matches!(
            self.color_transfer.as_deref(),
            Some("smpte2084" | "arib-std-b67")
        )
    }

    /// Whether the colours are those of BT.2020, as in HDR and some UHD video: more than a normal
    /// picture has, and pale if shown as one.
    pub fn has_wide_gamut(&self) -> bool {
        self.color_primaries.as_deref() == Some("bt2020")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioProps {
    pub channels: Option<u32>,
    /// ffprobe's layout name, for example `stereo` or `5.1(side)`.
    pub channel_layout: Option<String>,
    /// In hertz.
    pub sample_rate: Option<u32>,
}

/// A named section of the timeline. Times are in seconds and never below zero.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chapter {
    pub start: f64,
    pub end: f64,
    pub title: Option<String>,
}

/// How an MP4-family file is laid out, which decides whether it can start playing while it is
/// still downloading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mp4Layout {
    /// The index (`moov`) comes before the media data.
    pub faststart: bool,
    /// The media data is split into fragments, each with its own piece of the index.
    pub fragmented: bool,
}

/// A fraction, as FFmpeg writes frame rates: 30000/1001 is exact where 29.97 is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rational {
    pub num: u32,
    pub den: u32,
}

impl Rational {
    pub fn as_f64(self) -> f64 {
        f64::from(self.num) / f64::from(self.den)
    }
}

impl MediaInfo {
    /// The video stream a player shows: the one marked default, else the first. Cover art is
    /// never it. What Media Player takes for cover art is more; see
    /// [`crate::media_player::main_video`].
    pub fn main_video(&self) -> Option<&Stream> {
        self.main_of(|stream| stream.kind == StreamKind::Video && !stream.is_cover_art())
    }

    /// The audio stream a player picks: the one marked default, else the first.
    pub fn main_audio(&self) -> Option<&Stream> {
        self.main_of(|stream| stream.kind == StreamKind::Audio)
    }

    /// Of the streams that are `wanted`, the one marked default, else the first.
    pub(crate) fn main_of(&self, wanted: impl Fn(&Stream) -> bool) -> Option<&Stream> {
        let mut candidates = self.streams.iter().filter(|stream| wanted(stream));
        candidates
            .clone()
            .find(|stream| stream.has_disposition("default"))
            .or_else(|| candidates.next())
    }
}

/// Pixel formats that have 8 bits per component and no number in their name to say so.
const EIGHT_BIT_FORMATS: [&str; 19] = [
    "nv12", "nv21", "nv16", "nv24", "nv42", "rgb24", "bgr24", "rgba", "bgra", "argb", "abgr",
    "rgb0", "bgr0", "0rgb", "0bgr", "pal8", "uyvy422", "yuyv422", "yvyu422",
];

/// Format families whose name is followed by the bit depth, or by nothing for 8 bits:
/// `yuv420p` and `yuv420p10`, `gbrp` and `gbrp16`, `yuva420p` and `yuva420p10`.
const PLANAR_FAMILIES: [&str; 15] = [
    "yuv420p", "yuv422p", "yuv444p", "yuv440p", "yuv411p", "yuv410p", "yuvj420p", "yuvj422p",
    "yuvj444p", "yuva420p", "yuva422p", "yuva444p", "gbrp", "gbrap", "gray",
];

/// Bits per colour component of an FFmpeg pixel format, or `None` for a name not known here.
///
/// ffprobe leaves `bits_per_raw_sample` out for some codecs and containers (HEVC in Matroska,
/// for one), and the pixel format is then the only place that says whether a video is 10-bit.
/// Only known names are answered: guessing from digits would read `nv12` as 12 bits.
pub fn bit_depth_of_pixel_format(pixel_format: &str) -> Option<u8> {
    let name = pixel_format
        .strip_suffix("le")
        .or_else(|| pixel_format.strip_suffix("be"))
        .unwrap_or(pixel_format);
    if EIGHT_BIT_FORMATS.contains(&name) {
        return Some(8);
    }
    // Semi-planar high bit depth: p010, p012, p016 and their 4:2:2 and 4:4:4 siblings.
    if let Some(digits) = name.strip_prefix('p') {
        // Bytes, not a `&str` slice: a name such as `pé1` would cut `é` in two and panic.
        if digits.len() == 3 && matches!(digits.as_bytes()[0], b'0' | b'2' | b'4') {
            return known_depth(&digits[1..]);
        }
    }
    let depth = PLANAR_FAMILIES
        .iter()
        .filter_map(|family| name.strip_prefix(family))
        // A family only counts when what follows it is digits or nothing: `gbrapf32` is not
        // `gbrap` at some depth.
        .find(|rest| rest.bytes().all(|byte| byte.is_ascii_digit()))?;
    if depth.is_empty() {
        Some(8)
    } else {
        known_depth(depth)
    }
}

/// `digits` as a bit depth FFmpeg has formats for.
///
/// 8 is left out on purpose: an 8-bit format of these families has no number in its name, so
/// a name that spells one out (`yuv420p8`) is not a format.
fn known_depth(digits: &str) -> Option<u8> {
    digits
        .parse()
        .ok()
        .filter(|depth| matches!(depth, 9 | 10 | 12 | 14 | 16))
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. A full `MediaInfo` serialises with camelCase keys, kinds as snake_case names and
    //!    absent values as `null`: the whole JSON value.
    //! 2. A full `MediaInfo` and one with every optional value absent read back unchanged:
    //!    the deserialised value.
    //! 3. Each stream kind has a fixed wire name and reads back: JSON text, deserialised kind.
    //! 4. The main video is the first video stream when none is marked default: `index` of
    //!    `main_video()`.
    //! 5. A video stream marked default wins over an earlier one that is not; of two marked
    //!    default the first wins: `index` of `main_video()`.
    //! 6. Cover art is never the main video, even when marked default; a file with only cover
    //!    art, only audio or no streams has none: `main_video()`.
    //! 7. The main audio is the one marked default, else the first audio stream: `index` of
    //!    `main_audio()`.
    //! 8. A file without audio, or without any stream, has no main audio: `main_audio()`.
    //! 9. A rational frame rate converts to frames per second: `Rational::as_f64()`.
    //! 10. The bit depth is read from the pixel format name (planar, semi-planar, with alpha,
    //!     grey, little and big endian), and unknown, float, empty or multi-byte names have none
    //!     without panicking: `bit_depth_of_pixel_format()`.
    //! 11. A folder is searched for exactly the 17 video extensions, lower case, without the dot,
    //!     each once: `VIDEO_EXTENSIONS`.
    //! 12. Every listed extension counts as video in any letter case, also behind folders and a
    //!     name with spaces or non-ASCII letters: `has_video_extension()`.
    //! 13. Other extensions, no extension, an extension only as part of a longer one (`mp4.part`,
    //!     `.mp4x`), a trailing dot and a dotted folder name do not count: `has_video_extension()`.
    //! 14. A name whose extension is not text does not count and does not panic (Unix only):
    //!     `has_video_extension()`.
    //! 15. What was left out of a file is on the wire by its count, and absent when nothing was;
    //!     both read back: JSON value, deserialised value.

    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn tag(key: &str, value: &str) -> Tag {
        Tag {
            key: key.to_owned(),
            value: value.to_owned(),
        }
    }

    /// A stream of `kind` with nothing known about it but its kind and index.
    fn bare(index: u32, kind: StreamKind) -> Stream {
        Stream {
            index,
            kind,
            codec: None,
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

    fn video(index: u32) -> Stream {
        Stream {
            codec: Some("h264".to_owned()),
            video: Some(VideoProps {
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
            ..bare(index, StreamKind::Video)
        }
    }

    /// A cover picture, as ffprobe reports it: a one-frame video stream with the disposition
    /// `attached_pic`.
    fn cover(index: u32) -> Stream {
        Stream {
            codec: Some("mjpeg".to_owned()),
            dispositions: vec!["attached_pic".to_owned()],
            video: Some(VideoProps {
                width: 64,
                height: 64,
                pixel_format: Some("yuvj420p".to_owned()),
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
            ..bare(index, StreamKind::Video)
        }
    }

    fn audio(index: u32) -> Stream {
        Stream {
            codec: Some("aac".to_owned()),
            audio: Some(AudioProps {
                channels: Some(2),
                channel_layout: Some("stereo".to_owned()),
                sample_rate: Some(48_000),
            }),
            ..bare(index, StreamKind::Audio)
        }
    }

    /// `stream` with the disposition `default` added.
    fn marked_default(mut stream: Stream) -> Stream {
        stream.dispositions.insert(0, "default".to_owned());
        stream
    }

    fn info(streams: Vec<Stream>) -> MediaInfo {
        MediaInfo {
            container: "mov,mp4,m4a,3gp,3g2,mj2".to_owned(),
            container_name: None,
            duration: None,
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
    fn what_was_left_out_is_on_the_wire_only_when_something_was() {
        let whole = info(Vec::new());
        let mut part = info(Vec::new());
        part.left_out = Some(LeftOut {
            streams: 1,
            chapters: 2,
            tags: 3,
            texts: 4,
        });

        let whole_json = serde_json::to_value(&whole).unwrap();
        let part_json = serde_json::to_value(&part).unwrap();

        assert!(whole_json.get("leftOut").is_none(), "{whole_json}");
        assert_eq!(
            part_json["leftOut"],
            json!({"streams": 1, "chapters": 2, "tags": 3, "texts": 4})
        );
        for (json, info) in [(whole_json, whole), (part_json, part)] {
            assert_eq!(serde_json::from_value::<MediaInfo>(json).unwrap(), info);
        }
    }

    fn main_video_index(streams: Vec<Stream>) -> Option<u32> {
        info(streams).main_video().map(|stream| stream.index)
    }

    fn main_audio_index(streams: Vec<Stream>) -> Option<u32> {
        info(streams).main_audio().map(|stream| stream.index)
    }

    /// A `MediaInfo` with every field set, and its expected wire form.
    fn full_info() -> (MediaInfo, serde_json::Value) {
        let info = MediaInfo {
            container: "mov,mp4,m4a,3gp,3g2,mj2".to_owned(),
            container_name: Some("QuickTime / MOV".to_owned()),
            duration: Some(2.5),
            size: Some(169_753),
            start_time: None,
            bit_rate: Some(679_012),
            streams: vec![
                Stream {
                    index: 0,
                    kind: StreamKind::Video,
                    codec: Some("hevc".to_owned()),
                    profile: Some("Main 10".to_owned()),
                    codec_tag: Some("hvc1".to_owned()),
                    language: Some("eng".to_owned()),
                    title: Some("Main".to_owned()),
                    duration: Some(2.5),
                    start_time: None,
                    bit_rate: Some(599_040),
                    dispositions: vec!["default".to_owned()],
                    tags: vec![tag("language", "eng"), tag("title", "Main")],
                    encrypted: false,
                    video: Some(VideoProps {
                        width: 1920,
                        height: 1080,
                        pixel_format: Some("yuv420p10le".to_owned()),
                        frame_rate: Some(Rational {
                            num: 30_000,
                            den: 1001,
                        }),
                        bit_depth: Some(10),
                        color_transfer: None,
                        color_primaries: None,
                        color_space: None,
                        cover_art: false,
                        level: None,
                        field_order: None,
                        variable_frame_rate: false,
                    }),
                    audio: None,
                },
                Stream {
                    index: 1,
                    kind: StreamKind::Audio,
                    codec: Some("aac".to_owned()),
                    profile: Some("LC".to_owned()),
                    codec_tag: Some("enca".to_owned()),
                    language: Some("deu".to_owned()),
                    title: None,
                    duration: Some(2.5),
                    start_time: None,
                    bit_rate: Some(128_000),
                    dispositions: Vec::new(),
                    tags: vec![tag("language", "deu")],
                    encrypted: true,
                    video: None,
                    audio: Some(AudioProps {
                        channels: Some(6),
                        channel_layout: Some("5.1(side)".to_owned()),
                        sample_rate: Some(48_000),
                    }),
                },
            ],
            tags: vec![tag("major_brand", "isom"), tag("title", "Film")],
            chapters: vec![Chapter {
                start: 0.0,
                end: 1.5,
                title: Some("Opening".to_owned()),
            }],
            mp4_layout: Some(Mp4Layout {
                faststart: true,
                fragmented: false,
            }),
            left_out: None,
        };
        let wire = json!({
            "container": "mov,mp4,m4a,3gp,3g2,mj2",
            "containerName": "QuickTime / MOV",
            "duration": 2.5,
            "size": 169_753,
            "bitRate": 679_012,
            "streams": [
                {
                    "index": 0,
                    "kind": "video",
                    "codec": "hevc",
                    "profile": "Main 10",
                    "codecTag": "hvc1",
                    "language": "eng",
                    "title": "Main",
                    "duration": 2.5,
                    "bitRate": 599_040,
                    "dispositions": ["default"],
                    "tags": [
                        {"key": "language", "value": "eng"},
                        {"key": "title", "value": "Main"}
                    ],
                    "encrypted": false,
                    "video": {
                        "width": 1920,
                        "height": 1080,
                        "pixelFormat": "yuv420p10le",
                        "frameRate": {"num": 30_000, "den": 1001},
                        "bitDepth": 10,
                        "coverArt": false
                    },
                    "audio": null
                },
                {
                    "index": 1,
                    "kind": "audio",
                    "codec": "aac",
                    "profile": "LC",
                    "codecTag": "enca",
                    "language": "deu",
                    "title": null,
                    "duration": 2.5,
                    "bitRate": 128_000,
                    "dispositions": [],
                    "tags": [{"key": "language", "value": "deu"}],
                    "encrypted": true,
                    "video": null,
                    "audio": {
                        "channels": 6,
                        "channelLayout": "5.1(side)",
                        "sampleRate": 48_000
                    }
                }
            ],
            "tags": [
                {"key": "major_brand", "value": "isom"},
                {"key": "title", "value": "Film"}
            ],
            "chapters": [{"start": 0.0, "end": 1.5, "title": "Opening"}],
            "mp4Layout": {"faststart": true, "fragmented": false}
        });
        (info, wire)
    }

    #[test]
    fn a_full_media_info_serialises_with_camel_case_keys_and_snake_case_kinds() {
        let (info, wire) = full_info();

        let serialised = serde_json::to_value(&info).unwrap();

        assert_eq!(serialised, wire, "{serialised:#}");
    }

    #[test]
    fn a_media_info_reads_back_unchanged() {
        let (full, _) = full_info();
        let sparse = MediaInfo {
            streams: vec![bare(0, StreamKind::Data)],
            ..info(Vec::new())
        };
        for original in [full, sparse] {
            let json = serde_json::to_string(&original).unwrap();

            let back: MediaInfo = serde_json::from_str(&json).unwrap();

            assert_eq!(back, original, "{json}");
        }
    }

    #[test]
    fn each_stream_kind_has_a_fixed_wire_name() {
        for (kind, wire) in [
            (StreamKind::Video, "video"),
            (StreamKind::Audio, "audio"),
            (StreamKind::Subtitle, "subtitle"),
            (StreamKind::Data, "data"),
            (StreamKind::Attachment, "attachment"),
        ] {
            let json = serde_json::to_string(&kind).unwrap();
            assert_eq!(json, format!("\"{wire}\""), "{kind:?}");
            let back: StreamKind = serde_json::from_str(&json).unwrap();
            assert_eq!(back, kind, "{json}");
        }
    }

    #[test]
    fn the_main_video_is_the_first_video_stream_when_none_is_default() {
        let streams = vec![audio(0), video(1), video(2)];

        assert_eq!(main_video_index(streams), Some(1));
    }

    #[test]
    fn a_default_video_stream_wins_over_an_earlier_one_without() {
        let later_default = vec![video(0), marked_default(video(1))];
        let both_default = vec![marked_default(video(0)), marked_default(video(1))];

        assert_eq!(main_video_index(later_default), Some(1));
        assert_eq!(main_video_index(both_default), Some(0));
    }

    #[test]
    fn cover_art_is_never_the_main_video() {
        let cases: [(Vec<Stream>, Option<u32>); 5] = [
            (vec![cover(0), video(1)], Some(1)),
            (vec![marked_default(cover(0)), video(1)], Some(1)),
            (vec![audio(0), cover(1)], None),
            (vec![audio(0)], None),
            (Vec::new(), None),
        ];
        for (streams, expected) in cases {
            let described = format!("{streams:?}");

            assert_eq!(main_video_index(streams), expected, "{described}");
        }
    }

    #[test]
    fn the_main_audio_is_the_default_one_else_the_first() {
        let later_default = vec![video(0), audio(1), marked_default(audio(2))];
        let none_default = vec![video(0), audio(1), audio(2)];

        assert_eq!(main_audio_index(later_default), Some(2));
        assert_eq!(main_audio_index(none_default), Some(1));
    }

    #[test]
    fn a_file_without_audio_has_no_main_audio() {
        assert_eq!(main_audio_index(vec![video(0), cover(1)]), None);
        assert_eq!(main_audio_index(Vec::new()), None);
    }

    #[test]
    fn a_rational_frame_rate_converts_to_frames_per_second() {
        let ntsc = Rational {
            num: 30_000,
            den: 1001,
        };
        let pal = Rational { num: 25, den: 1 };

        assert!(
            (ntsc.as_f64() - 29.970_029_970_029_97).abs() < 1e-12,
            "{}",
            ntsc.as_f64()
        );
        assert_eq!(pal.as_f64(), 25.0);
    }

    #[test]
    fn the_bit_depth_is_read_from_the_pixel_format_name() {
        for (pixel_format, depth) in [
            ("yuv420p", Some(8)),
            ("nv12", Some(8)),
            ("yuv420p10le", Some(10)),
            ("yuv422p10le", Some(10)),
            ("p010le", Some(10)),
            ("yuv422p12be", Some(12)),
            ("gbrp16le", Some(16)),
            ("yuva420p", Some(8)),
            ("yuva420p10le", Some(10)),
            ("yuva422p12be", Some(12)),
            ("yuva444p9be", Some(9)),
            ("yuva444p16le", Some(16)),
            ("gray", Some(8)),
            ("gray10le", Some(10)),
            ("gbrap10le", Some(10)),
            // A float format is not `gbrap` at some depth.
            ("gbrapf32le", None),
            ("", None),
            ("no-such-format", None),
            // Multi-byte letters where the semi-planar rule looks at single bytes.
            ("pé1", None),
            ("p0é", None),
        ] {
            assert_eq!(
                bit_depth_of_pixel_format(pixel_format),
                depth,
                "{pixel_format:?}"
            );
        }
    }

    const EXPECTED_VIDEO_EXTENSIONS: [&str; 17] = [
        "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "flv", "mpg", "mpeg", "ts", "m2ts",
        "mts", "vob", "3gp", "ogv", "mxf",
    ];

    #[test]
    fn a_folder_is_searched_for_exactly_the_17_video_extensions() {
        assert_eq!(VIDEO_EXTENSIONS, EXPECTED_VIDEO_EXTENSIONS);
        for extension in VIDEO_EXTENSIONS {
            assert_eq!(extension, extension.to_lowercase(), "lower case");
            assert!(!extension.contains('.'), "{extension:?} has a dot");
        }
        let mut unique = VIDEO_EXTENSIONS.to_vec();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), VIDEO_EXTENSIONS.len(), "listed twice");
    }

    #[test]
    fn a_cover_file_is_named_cover_with_one_of_four_picture_endings() {
        assert_eq!(COVER_EXTENSIONS, ["jpg", "jpeg", "png", "webp"]);
        let names = cover_file_names();
        // The spelling most libraries use comes first; every ending has its spellings.
        assert_eq!(names[0], "cover.jpg");
        for expected in [
            "cover.jpg",
            "Cover.jpg",
            "COVER.JPG",
            "cover.JPG",
            "cover.jpeg",
            "cover.png",
            "Cover.PNG",
            "cover.webp",
            "COVER.WEBP",
        ] {
            assert!(names.iter().any(|name| name == expected), "{expected}");
        }
        assert_eq!(names.len(), 24, "three stems, two cases, four endings");
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "listed twice");
    }

    #[test]
    fn cover_file_names_prefer_jpg_and_never_name_a_folder_or_another_file() {
        let names = cover_file_names();
        let at = |name: &str| names.iter().position(|listed| listed == name).unwrap();
        assert!(at("cover.jpg") < at("cover.jpeg"));
        assert!(at("COVER.JPG") < at("cover.png"));
        assert!(at("cover.png") < at("cover.webp"));
        for name in &names {
            assert!(!name.contains(['/', '\\']), "{name:?} leaves the folder");
            assert!(name.to_lowercase().starts_with("cover."), "{name:?}");
        }
        for other in [
            "folder.jpg",
            "poster.jpg",
            "cover.gif",
            "cover",
            "cover.jpg.part",
        ] {
            assert!(!names.iter().any(|name| name == other), "{other}");
        }
    }

    #[test]
    fn every_listed_extension_counts_as_video_in_any_letter_case() {
        for extension in VIDEO_EXTENSIONS {
            for name in [
                format!("film.{extension}"),
                format!("FILM.{}", extension.to_uppercase()),
                format!("/Users/me/Movies/Holiday 2024/Ünïcødé clip.{extension}"),
            ] {
                assert!(has_video_extension(Path::new(&name)), "{name:?}");
            }
        }
        assert!(has_video_extension(Path::new("Film (2020).Mkv")));
        assert!(has_video_extension(Path::new("archive.tar.mov")));
    }

    #[test]
    fn other_or_missing_extensions_do_not_count_as_video() {
        for name in [
            "notes.txt",
            "cover.jpg",
            "song.mp3",
            "subtitles.srt",
            "Makefile",
            "/Users/me/Movies/mp4",
            "film.mp4.part",
            "film.mp4x",
            "film.",
            "",
            "/Users/me/Movies.mp4/readme",
        ] {
            assert!(!has_video_extension(Path::new(name)), "{name:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_extension_that_is_not_text_does_not_count() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let path = Path::new(OsStr::from_bytes(b"/videos/film.mp\xFF"));

        assert!(!has_video_extension(path));
    }
}
