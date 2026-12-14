//! The export planner: what an export does with each stream of a file, so that Media Player plays
//! the result and as little as possible is encoded (ADR 0005).
//!
//! A plan is plain data. The UI shows it, and `vc_ffmpeg::export` turns it into arguments.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::media::{MediaInfo, Stream, StreamKind};
use crate::media_player::{self, Rule, WarningKind};

/// What the user wants other than the planner. Everything left out is the planner's choice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Choices {
    /// By the stream's number in the file.
    pub streams: BTreeMap<u32, StreamChoice>,
    /// The audio stream to play unless the viewer picks another.
    pub default_audio: Option<u32>,
    /// The languages of streams, as codes such as `eng`.
    pub languages: BTreeMap<u32, String>,
    /// For video that is encoded. It does not have it encoded; `streams` does.
    pub video_codec: Option<VideoCodec>,
    /// Left out, the fastest that works. One for another codec than `video_codec` is refused.
    pub encoder: Option<Encoder>,
    /// From 0, the smallest file, to [`MAX_QUALITY`], the best picture.
    pub quality: Option<u8>,
    /// The most rows of pixels that encoded video may have; a larger one is scaled down.
    pub max_height: Option<u32>,
    /// For audio that is encoded: kbit/s of each track.
    pub audio_kbps: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamChoice {
    /// Video and audio that MP4 has no place for is encoded all the same.
    Copy,
    Encode,
    Drop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoCodec {
    H264,
    Hevc,
}

/// The video encoders the app knows, by FFmpeg's names.
// INVARIANT: a closed list. The name reaches FFmpeg's command line and can come from the webview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Encoder {
    #[serde(rename = "libx264")]
    Libx264,
    #[serde(rename = "libx265")]
    Libx265,
    #[serde(rename = "h264_videotoolbox")]
    H264VideoToolbox,
    #[serde(rename = "hevc_videotoolbox")]
    HevcVideoToolbox,
    #[serde(rename = "h264_nvenc")]
    H264Nvenc,
    #[serde(rename = "hevc_nvenc")]
    HevcNvenc,
    #[serde(rename = "h264_qsv")]
    H264Qsv,
    #[serde(rename = "hevc_qsv")]
    HevcQsv,
    #[serde(rename = "h264_amf")]
    H264Amf,
    #[serde(rename = "hevc_amf")]
    HevcAmf,
    #[serde(rename = "h264_vaapi")]
    H264Vaapi,
    #[serde(rename = "hevc_vaapi")]
    HevcVaapi,
}

impl Encoder {
    pub const ALL: [Encoder; 12] = [
        Encoder::Libx264,
        Encoder::Libx265,
        Encoder::H264VideoToolbox,
        Encoder::HevcVideoToolbox,
        Encoder::H264Nvenc,
        Encoder::HevcNvenc,
        Encoder::H264Qsv,
        Encoder::HevcQsv,
        Encoder::H264Amf,
        Encoder::HevcAmf,
        Encoder::H264Vaapi,
        Encoder::HevcVaapi,
    ];

    /// What FFmpeg calls it, and the wire.
    pub fn name(self) -> &'static str {
        match self {
            Encoder::Libx264 => "libx264",
            Encoder::Libx265 => "libx265",
            Encoder::H264VideoToolbox => "h264_videotoolbox",
            Encoder::HevcVideoToolbox => "hevc_videotoolbox",
            Encoder::H264Nvenc => "h264_nvenc",
            Encoder::HevcNvenc => "hevc_nvenc",
            Encoder::H264Qsv => "h264_qsv",
            Encoder::HevcQsv => "hevc_qsv",
            Encoder::H264Amf => "h264_amf",
            Encoder::HevcAmf => "hevc_amf",
            Encoder::H264Vaapi => "h264_vaapi",
            Encoder::HevcVaapi => "hevc_vaapi",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|encoder| encoder.name() == name)
    }

    pub fn codec(self) -> VideoCodec {
        match self {
            Encoder::Libx264
            | Encoder::H264VideoToolbox
            | Encoder::H264Nvenc
            | Encoder::H264Qsv
            | Encoder::H264Amf
            | Encoder::H264Vaapi => VideoCodec::H264,
            Encoder::Libx265
            | Encoder::HevcVideoToolbox
            | Encoder::HevcNvenc
            | Encoder::HevcQsv
            | Encoder::HevcAmf
            | Encoder::HevcVaapi => VideoCodec::Hevc,
        }
    }

    pub fn is_hardware(self) -> bool {
        !matches!(self, Encoder::Libx264 | Encoder::Libx265)
    }

    /// The encoder of `codec` that runs on the processor, and so on every computer.
    pub fn software(codec: VideoCodec) -> Self {
        match codec {
            VideoCodec::H264 => Encoder::Libx264,
            VideoCodec::Hevc => Encoder::Libx265,
        }
    }
}

pub const MAX_QUALITY: u8 = 100;

/// Good enough to not see a difference from a chair, at a fraction of the best's size.
pub const DEFAULT_QUALITY: u8 = 65;

/// What the FFmpeg and the machine at hand can encode. H.264 in software always: the app does
/// not use an FFmpeg without `libx264`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// `libx265` is there.
    pub x265: bool,
    /// The hardware encoder of each codec that passed its test, which is several times faster.
    pub hardware_h264: Option<Encoder>,
    pub hardware_hevc: Option<Encoder>,
    /// The encoder the settings name, used for its codec where it works here. It does not
    /// choose the codec: that stays the film's and the user's.
    pub preferred: Option<Encoder>,
}

impl Capabilities {
    /// Of the encoders that work: in software those FFmpeg has, in hardware those that passed a
    /// test. The first hardware encoder of each codec is used.
    pub fn of(working: &[Encoder]) -> Self {
        let hardware = |codec| {
            working
                .iter()
                .copied()
                .find(|encoder| encoder.is_hardware() && encoder.codec() == codec)
        };
        Self {
            x265: working.contains(&Encoder::Libx265),
            hardware_h264: hardware(VideoCodec::H264),
            hardware_hevc: hardware(VideoCodec::Hevc),
            preferred: None,
        }
    }

    /// Whether HEVC can be encoded at all.
    pub fn hevc(self) -> bool {
        self.x265 || self.hardware_hevc.is_some()
    }

    pub fn can_use(self, encoder: Encoder) -> bool {
        match encoder {
            Encoder::Libx264 => true,
            Encoder::Libx265 => self.x265,
            _ => [self.hardware_h264, self.hardware_hevc].contains(&Some(encoder)),
        }
    }

    /// The encoder for `codec` when the user names none: the preferred one, else hardware first
    /// (ADR 0005).
    pub fn encoder_for(self, codec: VideoCodec) -> Encoder {
        if let Some(preferred) = self
            .preferred
            .filter(|preferred| preferred.codec() == codec && self.can_use(*preferred))
        {
            return preferred;
        }
        let hardware = match codec {
            VideoCodec::H264 => self.hardware_h264,
            VideoCodec::Hevc => self.hardware_hevc,
        };
        hardware.unwrap_or(Encoder::software(codec))
    }
}

/// How much work an export is: the path of `docs/architecture.md`, "How it stays fast".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    /// Media Player plays the file well as it is, and the user wants nothing else.
    Nothing,
    /// Every stream that is kept is copied.
    Remux,
    AudioTranscode,
    FullTranscode,
}

/// What an export does.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportPlan {
    pub class: Class,
    /// One for each stream of the file, in its order.
    pub streams: Vec<StreamPlan>,
    /// A silent audio track is added, because Media Player plays no file without one.
    pub add_silence: bool,
    /// Roughly how long it takes, in seconds, also where none is needed. `None` when the length of the file is not known.
    pub estimate: Option<u64>,
    /// The choices of the user that keep the result from playing. Empty when it will play.
    pub broken_by: Vec<Broken>,
    /// One sentence on why the export has its class, for the user.
    pub reason: String,
}

impl ExportPlan {
    /// What happens to the stream with this number.
    pub fn stream(&self, index: u32) -> Option<&StreamPlan> {
        self.streams.iter().find(|stream| stream.stream == index)
    }
}

/// What an export does with one stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamPlan {
    /// The stream's number in the file.
    pub stream: u32,
    pub action: Action,
    /// The track to play unless the viewer picks another. One video and one audio stream are.
    pub is_default: bool,
    pub language: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Action {
    Copy,
    EncodeVideo(VideoEncode),
    /// To AAC.
    EncodeAudio {
        kbps: u32,
        channels: u32,
    },
    /// To `mov_text`, the subtitle format of MP4.
    EncodeSubtitle,
    Drop {
        /// A sentence for the user.
        reason: String,
    },
}

impl Action {
    pub fn keeps(&self) -> bool {
        !matches!(self, Action::Drop { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoEncode {
    pub codec: VideoCodec,
    /// The user's ([`Choices::encoder`]), or the best that works here.
    pub encoder: Encoder,
    pub quality: u8,
    /// 10 bits per colour instead of 8. Only ever with HEVC.
    pub ten_bit: bool,
    /// HDR or wide colours become normal ones.
    pub normal_colors: bool,
    /// Scaled down to this many rows of pixels.
    pub height: Option<u32>,
}

/// A choice of the user that keeps the result from playing in Media Player.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Broken {
    /// The stream the choice is about.
    pub stream: u32,
    /// The rule of Media Player that fails. `None` when Media Player lists the file as playable
    /// but the devices it plays on cannot decode it.
    pub rule: Option<Rule>,
    /// A sentence for the user that names the choice.
    pub message: String,
}

/// `path` with a number behind its name, for when the name is taken: `Film (2).mp4`. The first is
/// `path` itself.
pub fn numbered_name(path: &Path, number: u32) -> PathBuf {
    if number < 2 {
        return path.to_owned();
    }
    let mut name = path.file_stem().unwrap_or_default().to_owned();
    name.push(format!(" ({number})"));
    if let Some(extension) = path.extension() {
        name.push(".");
        name.push(extension);
    }
    path.with_file_name(name)
}

/// Checks the file an export made, read as `output`, before it gets the name `name`: Media Player
/// plays it, it starts at once (faststart), and it lasts `expected` seconds (ADR 0004: "done"
/// means "will play"). Gives what the verdict still warns about, as sentences.
///
/// `expected` is the source's length, or the length of the pieces a cut keeps
/// ([`crate::cut::CutPlan::output_duration`]). An unknown length is not checked.
///
/// Fails with [`CoreError::ExportCheckFailed`], whose text says what is wrong.
pub fn check_export(
    name: &Path,
    expected: Option<f64>,
    output: &MediaInfo,
) -> Result<Vec<String>, CoreError> {
    let failed = |why: String| Err(CoreError::ExportCheckFailed(why));
    let verdict = media_player::verdict(name, output);
    if let Some(reason) = verdict.reasons.first() {
        return failed(format!(
            "The finished file would not play in Media Player: {}",
            reason.message
        ));
    }
    if !output.mp4_layout.is_some_and(|layout| layout.faststart) {
        return failed(
            "The finished file has its index at the end, so it would not start at once.".to_owned(),
        );
    }
    let usable = |seconds: Option<f64>| seconds.filter(|s| s.is_finite() && *s > 0.0);
    if let Some(film) = usable(expected) {
        // A second covers a frame or two and what containers round; a long film may differ by a
        // thousandth (tracks of unequal length), at most 5 s. Lost minutes are never fine.
        let tolerance = (film / 1000.0).clamp(1.0, 5.0);
        match usable(output.duration) {
            Some(made) if (made - film).abs() <= tolerance => {}
            Some(made) => {
                return failed(format!(
                    "The finished file is {made:.1} s long, but it should be {film:.1} s."
                ))
            }
            None => return failed("The finished file does not say how long it is.".to_owned()),
        }
    }
    Ok(verdict
        .warnings
        .into_iter()
        .map(|warning| warning.message)
        .collect())
}

/// Plans the export of the file at `path`, which holds `media`.
///
/// Fails with [`CoreError::CannotConvert`] for a file that no export makes playable, and with
/// [`CoreError::InvalidArgument`] for `choices` that make no sense.
pub fn plan(
    path: &Path,
    media: &MediaInfo,
    choices: &Choices,
    capabilities: Capabilities,
) -> Result<ExportPlan, CoreError> {
    check(media, choices, capabilities)?;
    let video = video_to_convert(media)?;
    if choices.streams.get(&video.index) == Some(&StreamChoice::Drop) {
        return Err(CoreError::InvalidArgument(
            "The video of a film cannot be left out.".to_owned(),
        ));
    }
    let kept_audio = kept_audio(media, choices)?;
    let default_audio = default_audio(media, &kept_audio, choices)?;

    let streams: Vec<StreamPlan> = media
        .streams
        .iter()
        .map(|stream| {
            let action = match stream.kind {
                StreamKind::Video if stream.index == video.index => {
                    video_action(stream, choices, capabilities)
                }
                StreamKind::Video => other_video_action(stream, choices),
                StreamKind::Audio => audio_action(stream, choices),
                StreamKind::Subtitle => subtitle_action(stream, choices),
                StreamKind::Data => drop("It is data that Media Player does not use."),
                StreamKind::Attachment => drop("An MP4 file cannot carry attached files."),
            };
            StreamPlan {
                stream: stream.index,
                is_default: stream.index == video.index || Some(stream.index) == default_audio,
                language: choices
                    .languages
                    .get(&stream.index)
                    // What a file says can be anything.
                    .or(stream.language.as_ref().filter(|code| is_language(code)))
                    .cloned(),
                action,
            }
        })
        .collect();

    let add_silence = kept_audio.is_empty();
    let class = classify(path, media, choices, &streams, add_silence);
    let broken_by = broken_by(media, &streams, video, default_audio);
    Ok(ExportPlan {
        estimate: estimate(class, media, video, &streams),
        reason: reason(path, media, class),
        class,
        streams,
        add_silence,
        broken_by,
    })
}

fn drop(reason: &str) -> Action {
    Action::Drop {
        reason: reason.to_owned(),
    }
}

fn cannot_convert(reason: &str) -> CoreError {
    CoreError::CannotConvert(reason.to_owned())
}

/// Whether `code` looks like a language code, such as `eng` or `de`.
fn is_language(code: &str) -> bool {
    (2..=3).contains(&code.len()) && code.bytes().all(|byte| byte.is_ascii_lowercase())
}

/// Refuses choices that make no sense. They come from the webview.
fn check(
    media: &MediaInfo,
    choices: &Choices,
    capabilities: Capabilities,
) -> Result<(), CoreError> {
    let invalid = |problem: String| Err(CoreError::InvalidArgument(problem));
    let exists = |index: &u32| media.streams.iter().any(|stream| stream.index == *index);
    let named = choices.streams.keys().chain(choices.languages.keys());
    if let Some(index) = named
        .chain(&choices.default_audio)
        .find(|index| !exists(index))
    {
        return invalid(format!("The file has no stream {index}."));
    }
    if choices.quality.is_some_and(|quality| quality > MAX_QUALITY) {
        return invalid(format!("The quality must be between 0 and {MAX_QUALITY}."));
    }
    // Even, which 4:2:0 needs.
    if choices
        .max_height
        .is_some_and(|height| !(144..=4320).contains(&height) || height % 2 != 0)
    {
        return invalid("The height must be an even number from 144 to 4320.".to_owned());
    }
    if choices
        .audio_kbps
        .is_some_and(|kbps| !(MIN_KBPS..=MAX_KBPS).contains(&kbps))
    {
        return invalid(format!(
            "The audio bit rate must be between {MIN_KBPS} and {MAX_KBPS} kbit/s."
        ));
    }
    if let Some(code) = choices.languages.values().find(|code| !is_language(code)) {
        let start: String = code.chars().take(20).collect();
        return invalid(format!(
            "\"{start}\" is not a language code of two or three letters, such as eng."
        ));
    }
    let encoder_codec = choices.encoder.map(Encoder::codec);
    if let (Some(codec), Some(of_encoder)) = (choices.video_codec, encoder_codec) {
        if codec != of_encoder {
            return invalid("The encoder is not one for the chosen codec.".to_owned());
        }
    }
    if choices.video_codec.or(encoder_codec) == Some(VideoCodec::Hevc) && !capabilities.hevc() {
        return invalid("This FFmpeg cannot encode HEVC. Choose H.264.".to_owned());
    }
    if let Some(encoder) = choices
        .encoder
        .filter(|encoder| !capabilities.can_use(*encoder))
    {
        return invalid(format!(
            "The encoder {} does not work on this computer. Choose another.",
            encoder.name()
        ));
    }
    Ok(())
}

/// The video of the film, if this file can be converted.
fn video_to_convert(media: &MediaInfo) -> Result<&Stream, CoreError> {
    // A plan has to say what becomes of every stream.
    if media.left_out.is_some_and(|left_out| left_out.streams > 0) {
        return Err(cannot_convert("The file has too many streams to convert."));
    }
    let video = media_player::main_video(media)
        // Some cameras film in Motion JPEG, which Media Player takes for pictures.
        .or_else(|| {
            media
                .main_video()
                .filter(|stream| !stream.has_disposition("still_image"))
        })
        .ok_or_else(|| cannot_convert("The file holds no video."))?;
    if video.encrypted {
        return Err(cannot_convert(
            "The video is copy-protected (DRM) and cannot be converted.",
        ));
    }
    Ok(video)
}

/// The numbers of the audio streams that are not dropped.
fn kept_audio(media: &MediaInfo, choices: &Choices) -> Result<Vec<u32>, CoreError> {
    let mut tracks = media
        .streams
        .iter()
        .filter(|stream| stream.kind == StreamKind::Audio)
        .peekable();
    let has_audio = tracks.peek().is_some();
    let (encrypted, readable): (Vec<&Stream>, Vec<&Stream>) =
        tracks.partition(|stream| stream.encrypted);
    // Not made silent: that would pass for the film.
    if has_audio && readable.is_empty() && !encrypted.is_empty() {
        return Err(cannot_convert(
            "The sound is copy-protected (DRM) and cannot be converted.",
        ));
    }
    Ok(readable
        .into_iter()
        .map(|stream| stream.index)
        .filter(|index| choices.streams.get(index) != Some(&StreamChoice::Drop))
        .collect())
}

/// Which of the `kept` audio streams plays unless the viewer picks another.
fn default_audio(
    media: &MediaInfo,
    kept: &[u32],
    choices: &Choices,
) -> Result<Option<u32>, CoreError> {
    if let Some(chosen) = choices.default_audio {
        return if kept.contains(&chosen) {
            Ok(Some(chosen))
        } else {
            Err(CoreError::InvalidArgument(
                "The main audio track must be one that is kept.".to_owned(),
            ))
        };
    }
    Ok(media
        .main_audio()
        .map(|stream| stream.index)
        .filter(|index| kept.contains(index))
        .or_else(|| kept.first().copied()))
}

/// The codecs an MP4 file can carry.
const MP4_VIDEO: [&str; 7] = [
    "h264",
    "hevc",
    "av1",
    "vp9",
    "mpeg4",
    "mpeg2video",
    "mpeg1video",
];
const MP4_AUDIO: [&str; 8] = ["aac", "ac3", "eac3", "mp3", "alac", "dts", "opus", "flac"];

fn fits_mp4(stream: &Stream, codecs: &[&str]) -> bool {
    stream
        .codec
        .as_deref()
        .is_some_and(|codec| codecs.contains(&codec))
}

fn video_action(video: &Stream, choices: &Choices, capabilities: Capabilities) -> Action {
    let encode = match choices.streams.get(&video.index) {
        Some(StreamChoice::Encode) => true,
        Some(StreamChoice::Copy) => !fits_mp4(video, &MP4_VIDEO),
        Some(StreamChoice::Drop) | None => !media_player::video_can_be_copied(video),
    };
    if !encode {
        return Action::Copy;
    }
    let props = video.video.as_ref();
    let special_colors = props.is_some_and(|props| props.is_hdr() || props.has_wide_gamut());
    let hdr = props.is_some_and(|props| props.is_hdr());
    let chosen = choices.video_codec.or(choices.encoder.map(Encoder::codec));
    let codec = chosen.unwrap_or(if hdr && capabilities.hevc() {
        VideoCodec::Hevc
    } else {
        VideoCodec::H264
    });
    // INVARIANT: 10 bits only with HEVC: devices do not play 10-bit H.264. And special colours
    // only with 10 bits, where 8 show bands.
    let ten_bit = codec == VideoCodec::Hevc
        && (hdr
            || props
                .and_then(|props| props.bit_depth)
                .is_some_and(|bits| bits > 8));
    let height = choices
        .max_height
        .filter(|max| props.is_some_and(|props| props.height > *max));
    Action::EncodeVideo(VideoEncode {
        codec,
        encoder: choices
            .encoder
            .unwrap_or_else(|| capabilities.encoder_for(codec)),
        quality: choices.quality.unwrap_or(DEFAULT_QUALITY),
        ten_bit,
        normal_colors: special_colors && !ten_bit,
        height,
    })
}

/// For a video stream that is not the film: a cover, or a second film.
fn other_video_action(stream: &Stream, choices: &Choices) -> Action {
    if choices.streams.get(&stream.index) == Some(&StreamChoice::Drop) {
        return drop(LEFT_OUT);
    }
    let cover = stream.is_cover_art() && !stream.encrypted;
    match stream.codec.as_deref() {
        // The formats that MP4 has a place for.
        Some("mjpeg" | "png") if cover => Action::Copy,
        _ if cover => drop("An MP4 file cannot carry a cover in this format."),
        _ => drop("Media Player shows one video only."),
    }
}

/// The least and the most an audio track may be encoded with, in kbit/s.
const MIN_KBPS: u32 = 32;
const MAX_KBPS: u32 = 512;

/// The most channels of an encoded track: 5.1, the most that the devices Media Player serves
/// take in AAC. More are mixed down.
const MAX_CHANNELS: u32 = 6;

fn audio_action(stream: &Stream, choices: &Choices) -> Action {
    if stream.encrypted {
        return drop("The track is copy-protected (DRM).");
    }
    let is_aac = stream.codec.as_deref() == Some(media_player::AUDIO_CODEC);
    let copy = match choices.streams.get(&stream.index) {
        Some(StreamChoice::Drop) => return drop(LEFT_OUT),
        Some(StreamChoice::Copy) => fits_mp4(stream, &MP4_AUDIO),
        Some(StreamChoice::Encode) => false,
        None => is_aac,
    };
    if copy {
        return Action::Copy;
    }
    let channels = stream
        .audio
        .as_ref()
        .and_then(|audio| audio.channels)
        .unwrap_or(2)
        .clamp(1, MAX_CHANNELS);
    Action::EncodeAudio {
        // 160 for stereo and 416 for 5.1, which nobody tells from the source.
        kbps: choices
            .audio_kbps
            .unwrap_or((32 + 64 * channels).min(MAX_KBPS)),
        channels,
    }
}

/// The subtitles that are text, and can become `mov_text`.
const TEXT_SUBTITLES: [&str; 6] = ["subrip", "ass", "ssa", "webvtt", "text", "eia_608"];

fn subtitle_action(stream: &Stream, choices: &Choices) -> Action {
    if choices.streams.get(&stream.index) == Some(&StreamChoice::Drop) {
        return drop(LEFT_OUT);
    }
    if stream.encrypted {
        return drop("The subtitles are copy-protected (DRM).");
    }
    match stream.codec.as_deref() {
        Some("mov_text") => Action::Copy,
        Some(codec) if TEXT_SUBTITLES.contains(&codec) => Action::EncodeSubtitle,
        Some("hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub") => {
            drop("The subtitles are pictures, which cannot be turned into text.")
        }
        _ => drop("The subtitles are in a format that cannot be converted."),
    }
}

/// The reason of a stream that the user dropped.
const LEFT_OUT: &str = "You left it out.";

fn classify(
    path: &Path,
    media: &MediaInfo,
    choices: &Choices,
    streams: &[StreamPlan],
    add_silence: bool,
) -> Class {
    let any = |wanted: fn(&Action) -> bool| streams.iter().any(|stream| wanted(&stream.action));
    if any(|action| matches!(action, Action::EncodeVideo(_))) {
        return Class::FullTranscode;
    }
    if *choices == Choices::default() && plays_well(path, media) {
        return Class::Nothing;
    }
    if add_silence || any(|action| matches!(action, Action::EncodeAudio { .. })) {
        Class::AudioTranscode
    } else {
        Class::Remux
    }
}

/// Why the export of the file at `path` has `class`, in one sentence: what Media Player says
/// about the file first, else what it warns about first, else that the user chose it.
fn reason(path: &Path, media: &MediaInfo, class: Class) -> String {
    if class == Class::Nothing {
        return "Media Player plays the file as it is.".to_owned();
    }
    let verdict = media_player::verdict(path, media);
    let first_reason = verdict
        .reasons
        .into_iter()
        .next()
        .map(|reason| reason.message);
    // Only the user knows the language: a missing one is no reason to export.
    let first_warning = || {
        verdict
            .warnings
            .into_iter()
            .find(|warning| warning.kind != WarningKind::NoLanguage)
            .map(|warning| warning.message)
    };
    first_reason.or_else(first_warning).unwrap_or_else(|| {
        match class {
            Class::Remux | Class::Nothing => "The streams are copied into a new file, as chosen.",
            Class::AudioTranscode => "The audio is converted, as chosen.",
            Class::FullTranscode => "The video is converted, as chosen.",
        }
        .to_owned()
    })
}

/// Whether Media Player plays the file, and nothing that an export cures gets in the way.
fn plays_well(path: &Path, media: &MediaInfo) -> bool {
    let verdict = media_player::verdict(path, media);
    verdict.plays()
        && verdict.warnings.iter().all(|warning| match warning.kind {
            WarningKind::NotFaststart
            | WarningKind::Fragmented
            | WarningKind::Hev1
            | WarningKind::PixelFormat => false,
            // Only the user knows the language.
            WarningKind::NoLanguage => true,
        })
}

/// What in `streams` keeps the result from playing. Only a choice of the user can.
fn broken_by(
    media: &MediaInfo,
    streams: &[StreamPlan],
    video: &Stream,
    default_audio: Option<u32>,
) -> Vec<Broken> {
    let copied = |index: u32| {
        streams
            .iter()
            .any(|stream| stream.stream == index && stream.action == Action::Copy)
    };
    let mut broken = Vec::new();
    if copied(video.index) && !media_player::video_can_be_copied(video) {
        let takes_codec = matches!(video.codec.as_deref(), Some("h264" | "hevc"));
        let (rule, message) = if takes_codec {
            (
                None,
                "The video is copied, but iPhone, iPad and Safari cannot play it.",
            )
        } else {
            (
                Some(Rule::VideoCodec),
                "The video is copied, but Media Player plays H.264 and HEVC only.",
            )
        };
        broken.push(Broken {
            stream: video.index,
            rule,
            message: message.to_owned(),
        });
    }
    let main_audio = media
        .streams
        .iter()
        .find(|stream| Some(stream.index) == default_audio);
    if let Some(audio) = main_audio {
        if copied(audio.index) && audio.codec.as_deref() != Some(media_player::AUDIO_CODEC) {
            broken.push(Broken {
                stream: audio.index,
                rule: Some(Rule::AudioCodec),
                message: "The main audio track is copied, but Media Player plays AAC only."
                    .to_owned(),
            });
        }
    }
    broken
}

/// Roughly how long the export takes, in seconds. The speeds are those of an ordinary laptop;
/// the Queue shows the real one.
fn estimate(
    class: Class,
    media: &MediaInfo,
    video: &Stream,
    streams: &[StreamPlan],
) -> Option<u64> {
    /// Bytes that are read and written again in a second.
    const COPIED: f64 = 150e6;
    /// Seconds of sound encoded in a second.
    const SOUND: f64 = 50.0;
    /// Pixels encoded in a second.
    const H264: f64 = 250e6;
    const HEVC: f64 = 80e6;
    const HARDWARE: f64 = 500e6;

    let duration = media.duration?;
    let size = media.size.map(|size| size as f64);
    let copying = size.unwrap_or(duration * 1e6) / COPIED;
    let mut seconds = copying;
    if class == Class::AudioTranscode {
        let tracks = streams
            .iter()
            .filter(|stream| matches!(stream.action, Action::EncodeAudio { .. }))
            .count()
            .max(1);
        seconds = seconds.max(duration * tracks as f64 / SOUND);
    }
    let encode = streams.iter().find_map(|stream| match &stream.action {
        Action::EncodeVideo(encode) => Some(encode),
        _ => None,
    });
    if let Some(encode) = encode {
        let props = video.video.as_ref()?;
        let frames = props
            .frame_rate
            .map(crate::media::Rational::as_f64)
            .filter(|rate| rate.is_finite() && *rate > 0.0)
            .unwrap_or(25.0)
            * duration;
        let scale = encode.height.map_or(1.0, |height| {
            f64::from(height) / f64::from(props.height.max(1))
        });
        let pixels = f64::from(props.width) * f64::from(props.height) * scale * scale;
        let speed = match encode.codec {
            _ if encode.encoder.is_hardware() => HARDWARE,
            VideoCodec::H264 => H264,
            VideoCodec::Hevc => HEVC,
        };
        seconds = seconds.max(frames * pixels / speed);
    }
    // A float becomes the nearest whole number that fits, and not a number becomes 0.
    Some(seconds.ceil().max(1.0) as u64)
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (`plan`):
    //!
    //! The path table of `docs/architecture.md`
    //! 1. A file that plays well needs nothing: `class`, every `action`, `broken_by`.
    //! 2. Remux: another container with fine codecs, a missing faststart, fragments, `hev1`, and
    //!    an MP4 that is called `.mov`: `class`, every `action`.
    //! 3. Audio transcode: the main audio is not AAC, also with an AAC track behind it: `class`,
    //!    every `action`, `is_default`.
    //! 4. Full transcode: another video codec, pixels that devices do not decode, or the user
    //!    asks for it: `class`, the video's `action`.
    //! 5. A file that plays stays "nothing" with a second track that is not AAC; the plan says
    //!    that an export would encode it: `class`, `action`.
    //! 6. An unknown pixel format is copied: `class`.
    //!
    //! Streams
    //! 7. A file without audio, or whose audio was all dropped, gets silence: `add_silence`,
    //!    `class`, `broken_by`.
    //! 8. Text subtitles become `mov_text`, `mov_text` is copied, picture subtitles are dropped
    //!    with the reason: `action`.
    //! 9. Covers are kept as JPEG and PNG; another cover, a second film, data and attachments
    //!    are dropped with a reason: `action`.
    //! 10. The main audio: the one marked default, else the first, else the first that is kept,
    //!     else the one chosen: `is_default`.
    //! 11. The language of the file, or the chosen one: `language`.
    //! 12. Audio is encoded with a bit rate that fits its channels: `kbps`, `channels`.
    //!
    //! Encoding video
    //! 13. SDR becomes 8-bit H.264; HDR becomes 10-bit HEVC, or normal colours in H.264 where
    //!     HEVC cannot be encoded: `codec`, `ten_bit`, `normal_colors`.
    //! 14. The user's codec, encoder, quality and height; a height above the picture's does
    //!     nothing: `VideoEncode`.
    //! 15. Motion JPEG film is encoded, and not taken for a cover: `class`, `action`.
    //!
    //! What cannot be
    //! 16. No video, DRM, or streams that were left out: `CoreError::CannotConvert`, message.
    //! 17. A DRM audio track beside others is dropped: `action`, `is_default`.
    //! 18. Choices that make no sense: `CoreError::InvalidArgument`, message.
    //!
    //! What breaks it
    //! 19. Copying video or the main audio that Media Player does not take is named, and so is a
    //!     film that devices do not decode; a second track is not: `broken_by`.
    //!
    //! 20. The estimate grows with the class, is missing without a duration, and is shorter with
    //!     hardware: `estimate`.
    //! 21. The wire form of a plan and of choices: JSON value, deserialised value.
    //! 22. An encoder brings its codec with it, and none but the known ones are read: `codec`,
    //!     wire names, `Encoder::from_name()`.
    //! 23. A taken name gets a number before its extension: `numbered_name()`.
    //! 24. The hardware encoder of the codec that passed its test comes first, then software; an
    //!     encoder the user chose wins, unless it does not work here; the settings' encoder is
    //!     preferred for its own codec only and never picks the codec: `encoder`, error, codec.
    //! 25. The encoders that work become capabilities; the first hardware one per codec counts:
    //!     `Capabilities::of()`, `hevc()`, `can_use()`.
    //! 26. A finished file passes its check when it plays, has faststart and is as long as the
    //!     film within a second (a thousandth of a long film, at most 5 s); otherwise the check says what is wrong; the
    //!     verdict's warnings are kept. A cut is held to its own length: `check_export()` result,
    //!     message.
    //!
    //! Why
    //! 27. A plan says in one sentence why it has its class: a file that plays, the verdict's
    //!     first reason (another container, audio or video to convert), the first warning that is
    //!     not about a language (no faststart), or "as chosen" when the class comes from the
    //!     user's choices; and it is on the wire as `reason`: `reason`, `class`, JSON value.

    use super::*;
    use crate::error::ErrorKind;
    use crate::media::{AudioProps, LeftOut, Mp4Layout, Rational, VideoProps};
    use serde_json::json;

    const ALL: Capabilities = Capabilities {
        x265: true,
        hardware_h264: Some(Encoder::H264VideoToolbox),
        hardware_hevc: Some(Encoder::HevcVideoToolbox),
        preferred: None,
    };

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
            ..stream(index, StreamKind::Video, codec)
        }
    }

    /// A video stream whose properties `change` changed.
    fn video_with(index: u32, codec: &str, change: impl FnOnce(&mut VideoProps)) -> Stream {
        let mut stream = video(index, codec);
        change(stream.video.as_mut().unwrap());
        stream
    }

    fn cover(index: u32, codec: &str) -> Stream {
        video_with(index, codec, |props| props.cover_art = true)
    }

    fn hdr(index: u32, codec: &str) -> Stream {
        video_with(index, codec, |props| {
            props.pixel_format = Some("yuv420p10le".to_owned());
            props.bit_depth = Some(10);
            props.color_transfer = Some("smpte2084".to_owned());
            props.color_primaries = Some("bt2020".to_owned());
        })
    }

    fn audio(index: u32, codec: &str) -> Stream {
        Stream {
            audio: Some(AudioProps {
                channels: Some(2),
                channel_layout: Some("stereo".to_owned()),
                sample_rate: Some(48_000),
            }),
            ..stream(index, StreamKind::Audio, codec)
        }
    }

    fn default(mut stream: Stream) -> Stream {
        stream.dispositions.push("default".to_owned());
        stream
    }

    fn encrypted(mut stream: Stream) -> Stream {
        stream.encrypted = true;
        stream
    }

    fn subtitle(index: u32, codec: &str) -> Stream {
        stream(index, StreamKind::Subtitle, codec)
    }

    fn media(streams: Vec<Stream>) -> MediaInfo {
        MediaInfo {
            container: "mov,mp4,m4a,3gp,3g2,mj2".to_owned(),
            container_name: None,
            start_time: None,
            duration: Some(3600.0),
            size: Some(2_000_000_000),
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

    fn mkv(streams: Vec<Stream>) -> MediaInfo {
        MediaInfo {
            container: "matroska,webm".to_owned(),
            mp4_layout: None,
            ..media(streams)
        }
    }

    /// The plan for `media`, a file called `Film.mp4`, with what the user chose.
    fn plan_with(media: &MediaInfo, choices: &Choices) -> ExportPlan {
        plan(Path::new("Film.mp4"), media, choices, ALL).unwrap_or_else(|error| panic!("{error}"))
    }

    fn planned(media: &MediaInfo) -> ExportPlan {
        plan_with(media, &Choices::default())
    }

    fn error(media: &MediaInfo, choices: &Choices) -> CoreError {
        plan(Path::new("Film.mp4"), media, choices, ALL).expect_err("there is no plan")
    }

    fn choose(choices: &[(u32, StreamChoice)]) -> Choices {
        Choices {
            streams: choices.iter().copied().collect(),
            ..Choices::default()
        }
    }

    /// What happens to each stream, in one word.
    fn actions(plan: &ExportPlan) -> Vec<&'static str> {
        plan.streams
            .iter()
            .map(|stream| match stream.action {
                Action::Copy => "copy",
                Action::EncodeVideo(_) => "video",
                Action::EncodeAudio { .. } => "audio",
                Action::EncodeSubtitle => "subtitle",
                Action::Drop { .. } => "drop",
            })
            .collect()
    }

    fn defaults(plan: &ExportPlan) -> Vec<u32> {
        plan.streams
            .iter()
            .filter(|stream| stream.is_default)
            .map(|stream| stream.stream)
            .collect()
    }

    fn video_encode(plan: &ExportPlan) -> &VideoEncode {
        plan.streams
            .iter()
            .find_map(|stream| match &stream.action {
                Action::EncodeVideo(encode) => Some(encode),
                _ => None,
            })
            .expect("the video is encoded")
    }

    /// The stream and rule of everything that breaks the plan.
    fn broken(plan: &ExportPlan) -> Vec<(u32, Option<Rule>)> {
        plan.broken_by
            .iter()
            .map(|broken| (broken.stream, broken.rule))
            .collect()
    }

    // ----- the path table -----

    #[test]
    fn a_file_that_plays_well_needs_nothing() {
        for codec in ["h264", "hevc"] {
            let plan = planned(&media(vec![video(0, codec), audio(1, "aac")]));

            assert_eq!(plan.class, Class::Nothing, "{codec}");
            assert_eq!(actions(&plan), ["copy", "copy"], "{codec}");
            assert_eq!(plan.broken_by, []);
        }
    }

    #[test]
    fn fine_codecs_in_the_wrong_wrapping_are_remuxed() {
        let streams = || vec![video(0, "h264"), audio(1, "aac")];
        let layout = |faststart, fragmented| {
            let mut media = media(streams());
            media.mp4_layout = Some(Mp4Layout {
                faststart,
                fragmented,
            });
            media
        };
        let mut hev1 = media(vec![video(0, "hevc"), audio(1, "aac")]);
        hev1.streams[0].codec_tag = Some("hev1".to_owned());
        for (media, what) in [
            (mkv(streams()), "Matroska"),
            (layout(false, false), "no faststart"),
            (layout(false, true), "fragments"),
            (hev1, "hev1"),
        ] {
            let plan = planned(&media);

            assert_eq!(plan.class, Class::Remux, "{what}");
            assert_eq!(actions(&plan), ["copy", "copy"], "{what}");
        }

        let mov = plan(
            Path::new("Film.mov"),
            &media(streams()),
            &Choices::default(),
            ALL,
        );
        assert_eq!(mov.unwrap().class, Class::Remux, "called .mov");
    }

    #[test]
    fn main_audio_that_is_not_aac_is_encoded_and_the_video_copied() {
        let plan = planned(&mkv(vec![video(0, "h264"), audio(1, "ac3")]));
        assert_eq!(plan.class, Class::AudioTranscode);
        assert_eq!(actions(&plan), ["copy", "audio"]);

        // The trap: the AAC track is not the one that counts.
        let plan = planned(&media(vec![
            video(0, "hevc"),
            default(audio(1, "ac3")),
            audio(2, "aac"),
        ]));
        assert_eq!(plan.class, Class::AudioTranscode);
        assert_eq!(actions(&plan), ["copy", "audio", "copy"]);
        assert_eq!(defaults(&plan), [0, 1]);
        assert_eq!(plan.broken_by, []);
    }

    #[test]
    fn video_that_cannot_be_kept_is_encoded() {
        let ten_bit_h264 = video_with(0, "h264", |props| {
            props.pixel_format = Some("yuv420p10le".to_owned());
            props.bit_depth = Some(10);
        });
        for film in [video(0, "mpeg4"), video(0, "av1"), ten_bit_h264] {
            let plan = planned(&media(vec![film.clone(), audio(1, "aac")]));

            assert_eq!(plan.class, Class::FullTranscode, "{film:?}");
            assert_eq!(actions(&plan), ["video", "copy"], "{film:?}");
            assert_eq!(plan.broken_by, []);
        }

        let fine = media(vec![video(0, "h264"), audio(1, "aac")]);
        let plan = plan_with(&fine, &choose(&[(0, StreamChoice::Encode)]));
        assert_eq!(plan.class, Class::FullTranscode, "asked for");
    }

    #[test]
    fn a_second_track_that_is_not_aac_does_not_keep_a_file_from_playing() {
        let plan = planned(&media(vec![
            video(0, "h264"),
            audio(1, "aac"),
            audio(2, "ac3"),
        ]));

        assert_eq!(plan.class, Class::Nothing);
        assert_eq!(actions(&plan), ["copy", "copy", "audio"]);
    }

    #[test]
    fn an_unknown_pixel_format_is_copied() {
        let film = video_with(0, "h264", |props| props.pixel_format = None);

        let plan = planned(&media(vec![film, audio(1, "aac")]));

        assert_eq!(plan.class, Class::Nothing);
    }

    // ----- streams -----

    #[test]
    fn a_film_without_sound_gets_silence() {
        let plan = planned(&media(vec![video(0, "h264")]));
        assert!(plan.add_silence);
        assert_eq!(plan.class, Class::AudioTranscode);
        assert_eq!(plan.broken_by, []);

        let dropped = plan_with(
            &media(vec![video(0, "h264"), audio(1, "aac")]),
            &choose(&[(1, StreamChoice::Drop)]),
        );
        assert!(dropped.add_silence);
        assert_eq!(dropped.class, Class::AudioTranscode);

        let sound = planned(&media(vec![video(0, "h264"), audio(1, "ac3")]));
        assert!(!sound.add_silence);
    }

    #[test]
    fn text_subtitles_are_kept_and_pictures_are_not() {
        let mut streams = vec![video(0, "h264"), audio(1, "aac")];
        let codecs = [
            ("mov_text", "copy"),
            ("subrip", "subtitle"),
            ("ass", "subtitle"),
            ("ssa", "subtitle"),
            ("webvtt", "subtitle"),
            ("eia_608", "subtitle"),
            ("hdmv_pgs_subtitle", "drop"),
            ("dvd_subtitle", "drop"),
            ("dvb_subtitle", "drop"),
            ("arib_caption", "drop"),
        ];
        for (index, (codec, _)) in (2..).zip(codecs) {
            streams.push(subtitle(index, codec));
        }

        let plan = planned(&mkv(streams));

        assert_eq!(plan.class, Class::Remux);
        let expected: Vec<&str> = codecs.iter().map(|(_, action)| *action).collect();
        assert_eq!(actions(&plan)[2..], expected);
        let Action::Drop { reason } = &plan.streams[8].action else {
            panic!("{plan:?}");
        };
        assert!(reason.contains("pictures"), "{reason}");
    }

    #[test]
    fn covers_are_kept_and_what_mp4_has_no_place_for_is_not() {
        let plan = planned(&mkv(vec![
            video(0, "h264"),
            audio(1, "aac"),
            cover(2, "mjpeg"),
            cover(3, "png"),
            cover(4, "bmp"),
            video(5, "h264"),
            stream(6, StreamKind::Data, "bin_data"),
            stream(7, StreamKind::Attachment, "ttf"),
        ]));

        assert_eq!(
            actions(&plan),
            ["copy", "copy", "copy", "copy", "drop", "drop", "drop", "drop"]
        );
        for stream in &plan.streams[4..] {
            assert!(
                matches!(&stream.action, Action::Drop { reason } if reason.ends_with('.')),
                "{stream:?}"
            );
        }
        assert_eq!(defaults(&plan), [0, 1]);
    }

    #[test]
    fn one_audio_track_is_the_main_one() {
        let main = |streams: Vec<Stream>, choices: &Choices| {
            let mut all = vec![video(0, "h264")];
            all.extend(streams);
            defaults(&plan_with(&media(all), choices))[1]
        };
        let none = Choices::default();
        let two = || vec![audio(1, "aac"), default(audio(2, "aac"))];

        assert_eq!(main(vec![audio(1, "aac"), audio(2, "aac")], &none), 1);
        assert_eq!(main(two(), &none), 2);
        assert_eq!(main(two(), &choose(&[(2, StreamChoice::Drop)])), 1);
        let chosen = Choices {
            default_audio: Some(1),
            ..Choices::default()
        };
        assert_eq!(main(two(), &chosen), 1);
        // Marked twice, as some files are: still one.
        assert_eq!(
            main(
                vec![default(audio(1, "aac")), default(audio(2, "aac"))],
                &none
            ),
            1
        );
    }

    #[test]
    fn a_language_is_the_files_or_the_chosen_one() {
        let mut english = audio(1, "aac");
        english.language = Some("eng".to_owned());
        let mut odd = audio(3, "aac");
        odd.language = Some("x=y\nz".to_owned());
        let film = media(vec![video(0, "h264"), english, audio(2, "aac"), odd]);
        let choices = Choices {
            languages: [(2, "deu".to_owned())].into(),
            ..Choices::default()
        };

        let plan = plan_with(&film, &choices);

        let languages: Vec<Option<&str>> = plan
            .streams
            .iter()
            .map(|stream| stream.language.as_deref())
            .collect();
        assert_eq!(languages, [None, Some("eng"), Some("deu"), None]);
        assert_eq!(plan.class, Class::Remux, "a tag changes");
    }

    #[test]
    fn audio_is_encoded_with_a_bit_rate_that_fits_its_channels() {
        for (channels, kbps, kept) in [
            (Some(1), 96, 1),
            (Some(2), 160, 2),
            (Some(6), 416, 6),
            (Some(8), 416, 6),
            (Some(16), 416, 6),
            (Some(0), 96, 1),
            (None, 160, 2),
        ] {
            let mut track = audio(1, "dts");
            track.audio.as_mut().unwrap().channels = channels;
            let film = media(vec![video(0, "h264"), track]);

            let plan = planned(&film);

            assert_eq!(
                plan.streams[1].action,
                Action::EncodeAudio {
                    kbps,
                    channels: kept
                },
                "{channels:?}"
            );
            let chosen = Choices {
                audio_kbps: Some(128),
                ..Choices::default()
            };
            assert!(matches!(
                plan_with(&film, &chosen).streams[1].action,
                Action::EncodeAudio { kbps: 128, .. }
            ));
        }
    }

    // ----- encoding video -----

    #[test]
    fn hdr_stays_hdr_where_hevc_can_be_encoded() {
        let look = |film: Stream, hevc: bool, codec: Option<VideoCodec>| {
            let choices = Choices {
                streams: [(0, StreamChoice::Encode)].into(),
                video_codec: codec,
                ..Choices::default()
            };
            let capabilities = Capabilities {
                x265: hevc,
                ..Capabilities::default()
            };
            let plan = plan(
                Path::new("Film.mp4"),
                &media(vec![film, audio(1, "aac")]),
                &choices,
                capabilities,
            )
            .unwrap();
            let encode = video_encode(&plan);
            (encode.codec, encode.ten_bit, encode.normal_colors)
        };
        let wide = || {
            video_with(0, "vp9", |props| {
                props.color_primaries = Some("bt2020".to_owned());
            })
        };
        use VideoCodec::{Hevc, H264};

        assert_eq!(look(video(0, "vp9"), true, None), (H264, false, false));
        assert_eq!(look(hdr(0, "vp9"), true, None), (Hevc, true, false));
        assert_eq!(look(hdr(0, "vp9"), false, None), (H264, false, true));
        assert_eq!(look(hdr(0, "vp9"), true, Some(H264)), (H264, false, true));
        assert_eq!(
            look(video(0, "vp9"), true, Some(Hevc)),
            (Hevc, false, false)
        );
        assert_eq!(look(wide(), true, None), (H264, false, true));
        // 10 bits without HDR are kept by HEVC and not by H.264.
        let ten_bit = || video_with(0, "vp9", |props| props.bit_depth = Some(10));
        assert_eq!(look(ten_bit(), true, None), (H264, false, false));
        assert_eq!(look(ten_bit(), true, Some(Hevc)), (Hevc, true, false));
    }

    #[test]
    fn the_user_decides_how_video_is_encoded() {
        let film = media(vec![video(0, "mpeg4"), audio(1, "aac")]);
        let choices = Choices {
            video_codec: Some(VideoCodec::Hevc),
            encoder: Some(Encoder::HevcVideoToolbox),
            quality: Some(80),
            max_height: Some(720),
            ..Choices::default()
        };

        assert_eq!(
            *video_encode(&plan_with(&film, &choices)),
            VideoEncode {
                codec: VideoCodec::Hevc,
                encoder: Encoder::HevcVideoToolbox,
                quality: 80,
                ten_bit: false,
                normal_colors: false,
                height: Some(720),
            }
        );
        assert_eq!(
            *video_encode(&planned(&film)),
            VideoEncode {
                codec: VideoCodec::H264,
                encoder: Encoder::H264VideoToolbox,
                quality: DEFAULT_QUALITY,
                ten_bit: false,
                normal_colors: false,
                height: None,
            }
        );
        for max in [1080, 2160] {
            let larger = Choices {
                max_height: Some(max),
                ..Choices::default()
            };
            assert_eq!(video_encode(&plan_with(&film, &larger)).height, None);
        }
    }

    #[test]
    fn a_film_in_motion_jpeg_is_encoded() {
        let plan = planned(&media(vec![video(0, "mjpeg"), audio(1, "aac")]));

        assert_eq!(plan.class, Class::FullTranscode);
        assert_eq!(actions(&plan), ["video", "copy"]);
    }

    // ----- what cannot be -----

    #[test]
    fn a_file_that_no_export_makes_playable_is_refused() {
        let still = {
            let mut still = video(0, "png");
            still.dispositions.push("still_image".to_owned());
            still
        };
        let mut too_many = media(vec![video(0, "h264"), audio(1, "aac")]);
        too_many.left_out = Some(LeftOut {
            streams: 1,
            ..LeftOut::default()
        });
        for (media, word) in [
            (media(vec![audio(0, "aac")]), "no video"),
            (media(vec![cover(0, "mjpeg"), audio(1, "aac")]), "no video"),
            (media(vec![still, audio(1, "aac")]), "no video"),
            (
                media(vec![encrypted(video(0, "h264")), audio(1, "aac")]),
                "DRM",
            ),
            (
                media(vec![video(0, "h264"), encrypted(audio(1, "aac"))]),
                "DRM",
            ),
            (too_many, "too many streams"),
        ] {
            let error = error(&media, &Choices::default());

            assert!(matches!(error, CoreError::CannotConvert(_)), "{error:?}");
            assert_eq!(error.kind(), ErrorKind::CannotConvert);
            assert!(error.to_string().contains(word), "{error}");
        }

        // Tags that were left out are no reason.
        let mut tags = media(vec![video(0, "h264"), audio(1, "aac")]);
        tags.left_out = Some(LeftOut {
            tags: 9,
            ..LeftOut::default()
        });
        assert_eq!(planned(&tags).class, Class::Nothing);
    }

    #[test]
    fn an_encrypted_track_beside_others_is_dropped() {
        let plan = planned(&media(vec![
            video(0, "h264"),
            default(encrypted(audio(1, "aac"))),
            audio(2, "aac"),
        ]));

        assert_eq!(actions(&plan), ["copy", "drop", "copy"]);
        assert_eq!(defaults(&plan), [0, 2]);
        assert_eq!(plan.class, Class::Remux);
        assert!(!plan.add_silence);
    }

    #[test]
    fn choices_that_make_no_sense_are_refused() {
        let film = media(vec![video(0, "h264"), audio(1, "aac"), audio(2, "ac3")]);
        let default = Choices::default;
        let language = |code: &str| Choices {
            languages: [(1, code.to_owned())].into(),
            ..default()
        };
        let cases = [
            (choose(&[(9, StreamChoice::Drop)]), "stream 9"),
            (choose(&[(0, StreamChoice::Drop)]), "video"),
            (
                Choices {
                    video_codec: Some(VideoCodec::H264),
                    encoder: Some(Encoder::HevcNvenc),
                    ..default()
                },
                "encoder",
            ),
            (
                Choices {
                    languages: [(7, "eng".to_owned())].into(),
                    ..default()
                },
                "stream 7",
            ),
            (
                Choices {
                    default_audio: Some(8),
                    ..default()
                },
                "stream 8",
            ),
            (
                Choices {
                    default_audio: Some(0),
                    ..default()
                },
                "main audio",
            ),
            (
                Choices {
                    default_audio: Some(2),
                    ..choose(&[(2, StreamChoice::Drop)])
                },
                "main audio",
            ),
            (
                Choices {
                    quality: Some(101),
                    ..default()
                },
                "quality",
            ),
            (
                Choices {
                    max_height: Some(719),
                    ..default()
                },
                "height",
            ),
            (
                Choices {
                    max_height: Some(0),
                    ..default()
                },
                "height",
            ),
            (
                Choices {
                    audio_kbps: Some(10_000),
                    ..default()
                },
                "bit rate",
            ),
            (language(""), "language"),
            (language("english"), "language"),
            (language("-y"), "language"),
            (language("ENG"), "language"),
        ];
        for (choices, word) in cases {
            let error = error(&film, &choices);

            assert!(matches!(error, CoreError::InvalidArgument(_)), "{error:?}");
            assert!(error.to_string().contains(word), "{error}");
        }

        let hevc = Choices {
            video_codec: Some(VideoCodec::Hevc),
            ..default()
        };
        let by_encoder = Choices {
            encoder: Some(Encoder::HevcNvenc),
            ..default()
        };
        for choices in [hevc, by_encoder] {
            let error = plan(
                Path::new("Film.mp4"),
                &film,
                &choices,
                Capabilities::default(),
            )
            .expect_err("there is no HEVC encoder");
            assert!(error.to_string().contains("HEVC"), "{error}");
        }
    }

    #[test]
    fn hardware_that_passed_its_test_comes_first() {
        let film = media(vec![video(0, "mpeg4"), audio(1, "aac")]);
        let encoder = |capabilities: Capabilities, choices: &Choices| {
            plan(Path::new("Film.mp4"), &film, choices, capabilities)
                .map(|plan| video_encode(&plan).encoder)
        };
        let codec = |codec| Choices {
            video_codec: Some(codec),
            ..Choices::default()
        };
        let chosen = |encoder| Choices {
            encoder: Some(encoder),
            ..Choices::default()
        };
        let software = Capabilities {
            x265: true,
            ..Capabilities::default()
        };
        use Encoder::*;
        use VideoCodec::{Hevc, H264};

        assert_eq!(encoder(ALL, &codec(H264)).unwrap(), H264VideoToolbox);
        assert_eq!(encoder(ALL, &codec(Hevc)).unwrap(), HevcVideoToolbox);
        assert_eq!(encoder(software, &codec(H264)).unwrap(), Libx264);
        assert_eq!(encoder(software, &codec(Hevc)).unwrap(), Libx265);
        assert_eq!(encoder(ALL, &chosen(Libx264)).unwrap(), Libx264);
        // An encoder that did not pass its test on this computer, or is not there.
        let error = encoder(ALL, &chosen(H264Nvenc)).unwrap_err();
        assert!(matches!(error, CoreError::InvalidArgument(_)), "{error:?}");
        assert!(error.to_string().contains("h264_nvenc"), "{error}");
        let no_x265 = Capabilities { x265: false, ..ALL };
        assert_eq!(encoder(no_x265, &codec(Hevc)).unwrap(), HevcVideoToolbox);
        assert!(encoder(no_x265, &chosen(Libx265)).is_err());

        // The settings' encoder is used for its own codec only, and only where it works.
        let prefers = |preferred| Capabilities {
            preferred: Some(preferred),
            ..ALL
        };
        assert_eq!(encoder(prefers(Libx264), &codec(H264)).unwrap(), Libx264);
        assert_eq!(
            encoder(prefers(Libx264), &codec(Hevc)).unwrap(),
            HevcVideoToolbox
        );
        assert_eq!(
            encoder(prefers(H264Nvenc), &codec(H264)).unwrap(),
            H264VideoToolbox
        );
        let hdr_film = media(vec![hdr(0, "vp9"), audio(1, "aac")]);
        let hdr_plan = plan(
            Path::new("Film.mp4"),
            &hdr_film,
            &Choices::default(),
            prefers(Libx264),
        )
        .unwrap();
        assert_eq!(video_encode(&hdr_plan).codec, Hevc, "HDR stays HEVC");
    }

    #[test]
    fn the_encoders_that_work_become_capabilities() {
        use Encoder::*;

        assert_eq!(
            Capabilities::of(&[Libx264, H264Nvenc, H264Qsv, Libx265]),
            Capabilities {
                x265: true,
                hardware_h264: Some(H264Nvenc),
                hardware_hevc: None,
                preferred: None,
            }
        );
        let hardware_hevc_only = Capabilities::of(&[Libx264, HevcVideoToolbox]);
        assert!(hardware_hevc_only.hevc());
        assert!(!Capabilities::of(&[Libx264]).hevc());
        assert!(Capabilities::default().can_use(Libx264));
        assert!(!Capabilities::default().can_use(Libx265));
    }

    #[test]
    fn a_finished_file_is_checked_against_the_profile_and_the_film() {
        let name = Path::new("v/Film.mp4");
        let source = mkv(vec![video(0, "h264"), audio(1, "aac")]);
        let good = || media(vec![video(0, "h264"), audio(1, "aac")]);
        let with = |change: fn(&mut MediaInfo)| {
            let mut output = good();
            change(&mut output);
            output
        };
        let why = |output: &MediaInfo| match check_export(name, source.duration, output) {
            Err(CoreError::ExportCheckFailed(why)) => why,
            other => panic!("{other:?}"),
        };

        // The verdict's warnings stay: the audio says no language.
        let warnings = check_export(name, source.duration, &good()).unwrap();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("language"), "{warnings:?}");
        assert!(why(&with(
            |output| output.streams[1].codec = Some("ac3".to_owned())
        ))
        .starts_with("The finished file would not play in Media Player: "));
        assert!(why(&with(|output| output.mp4_layout = None)).contains("index"));
        assert!(why(&with(|output| {
            output.mp4_layout = Some(Mp4Layout {
                faststart: false,
                fragmented: false,
            })
        }))
        .contains("index"));
        assert_eq!(
            why(&with(|output| output.duration = Some(3.0))),
            "The finished file is 3.0 s long, but it should be 3600.0 s."
        );
        assert!(why(&with(|output| output.duration = None)).contains("how long"));
        assert!(why(&with(|output| output.duration = Some(0.0))).contains("how long"));
        assert!(why(&with(|output| output.duration = Some(f64::NAN))).contains("how long"));
        // Off by a second for a short film, by a thousandth (at most 5 s) for a long one.
        let lasting = |film: f64, made: f64| {
            let mut output = good();
            output.duration = Some(made);
            check_export(name, Some(film), &output).is_ok()
        };
        assert!(lasting(100.0, 101.0));
        assert!(!lasting(100.0, 101.1));
        assert!(lasting(100.0, 99.0));
        assert!(lasting(3600.0, 3603.5));
        assert!(!lasting(3600.0, 3603.7));
        assert!(lasting(10_000.0, 9_995.0));
        assert!(!lasting(10_000.0, 9_994.9));
        // A cut is checked against its own length, not the source's.
        assert!(lasting(4.0, 4.02));
        match check_export(name, Some(4.0), &with(|output| output.duration = Some(6.0))) {
            Err(CoreError::ExportCheckFailed(why)) => {
                assert!(why.contains("should be 4.0 s"), "{why}")
            }
            other => panic!("{other:?}"),
        }
        // Without a length of the film there is nothing to compare.
        assert!(check_export(name, None, &with(|output| output.duration = None)).is_ok());
        // The name counts: Media Player looks at .mp4 and .m4v only.
        assert!(check_export(Path::new("v/Film.part"), source.duration, &good()).is_err());
    }

    #[test]
    fn the_encoder_decides_the_codec() {
        let film = media(vec![hdr(0, "vp9"), audio(1, "aac")]);
        let choices = Choices {
            encoder: Some(Encoder::Libx264),
            ..Choices::default()
        };

        let plan = plan_with(&film, &choices);

        let encode = video_encode(&plan);
        assert_eq!((encode.codec, encode.ten_bit), (VideoCodec::H264, false));
        assert!(encode.normal_colors);
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let name = |path, number| numbered_name(Path::new(path), number);
        assert_eq!(name("v/Film.mp4", 1), Path::new("v/Film.mp4"));
        assert_eq!(name("v/Film.mp4", 2), Path::new("v/Film (2).mp4"));
        assert_eq!(name("v/Film 1.5.mp4", 10), Path::new("v/Film 1.5 (10).mp4"));
        assert_eq!(name("v/Film", 3), Path::new("v/Film (3)"));
    }

    #[test]
    fn encoders_go_by_ffmpegs_names() {
        for encoder in Encoder::ALL {
            let name = encoder.name();
            assert_eq!(serde_json::to_value(encoder).unwrap(), json!(name));
            assert_eq!(Encoder::from_name(name), Some(encoder));
            let hevc = name.starts_with("hevc") || name == "libx265";
            assert_eq!(encoder.codec() == VideoCodec::Hevc, hevc, "{name}");
            assert_eq!(encoder.is_hardware(), !name.starts_with("lib"), "{name}");
        }
        assert_eq!(Encoder::from_name("-y"), None);
        assert!(serde_json::from_value::<Encoder>(json!("mpeg4")).is_err());
    }

    // ----- what breaks it -----

    #[test]
    fn a_choice_that_keeps_the_result_from_playing_is_named() {
        let copy = |index| choose(&[(index, StreamChoice::Copy)]);

        // What MP4 cannot carry is encoded, since the export would fail.
        let odd = media(vec![video(0, "wmv3"), audio(1, "aac"), audio(2, "wmav2")]);
        assert_eq!(actions(&plan_with(&odd, &copy(0)))[0], "video");
        assert_eq!(actions(&plan_with(&odd, &copy(2)))[2], "audio");

        let film = media(vec![video(0, "mpeg4"), audio(1, "aac")]);
        let plan = plan_with(&film, &copy(0));
        assert_eq!(broken(&plan), [(0, Some(Rule::VideoCodec))]);
        assert!(plan.broken_by[0].message.contains("copied"));

        let ten_bit = video_with(0, "h264", |props| {
            props.pixel_format = Some("yuv420p10le".to_owned());
        });
        let film = media(vec![ten_bit, audio(1, "aac")]);
        assert_eq!(broken(&plan_with(&film, &copy(0))), [(0, None)]);

        let film = media(vec![video(0, "h264"), audio(1, "ac3"), audio(2, "dts")]);
        assert_eq!(
            broken(&plan_with(&film, &copy(1))),
            [(1, Some(Rule::AudioCodec))]
        );
        // Not the main one: the file plays, and the track can just not be picked.
        assert_eq!(broken(&plan_with(&film, &copy(2))), []);
        let moved = Choices {
            default_audio: Some(2),
            ..copy(2)
        };
        assert_eq!(
            broken(&plan_with(&film, &moved)),
            [(2, Some(Rule::AudioCodec))]
        );
    }

    #[test]
    fn the_estimate_grows_with_the_work() {
        let estimate = |media: &MediaInfo| planned(media).estimate;
        let remux = mkv(vec![video(0, "h264"), audio(1, "aac")]);
        let sound = mkv(vec![video(0, "h264"), audio(1, "ac3")]);
        let full = mkv(vec![video(0, "mpeg4"), audio(1, "ac3")]);
        assert!(estimate(&remux) > Some(0));
        assert!(estimate(&remux) < estimate(&sound));
        assert!(estimate(&sound) < estimate(&full));

        let software = plan(
            Path::new("Film.mp4"),
            &full,
            &Choices::default(),
            Capabilities::default(),
        );
        assert!(estimate(&full) < software.unwrap().estimate);

        let mut unknown = remux;
        unknown.duration = None;
        assert_eq!(estimate(&unknown), None);
        let mut odd = full;
        odd.streams[0].video.as_mut().unwrap().frame_rate = Some(Rational { num: 1, den: 0 });
        assert!(estimate(&odd) < Some(u64::MAX));
    }

    // ----- why -----

    /// What Media Player's verdict says about `media`, a file called `Film.mp4`.
    fn verdict_of(media: &MediaInfo) -> media_player::Verdict {
        media_player::verdict(Path::new("Film.mp4"), media)
    }

    #[test]
    fn a_file_that_plays_says_so() {
        let plan = planned(&media(vec![video(0, "h264"), audio(1, "aac")]));

        assert_eq!(plan.class, Class::Nothing);
        assert_eq!(plan.reason, "Media Player plays the file as it is.");
    }

    #[test]
    fn a_remux_for_another_container_gives_the_verdicts_first_reason() {
        let film = mkv(vec![video(0, "h264"), audio(1, "aac")]);

        let plan = planned(&film);

        assert_eq!(plan.class, Class::Remux);
        assert_eq!(plan.reason, verdict_of(&film).reasons[0].message);
    }

    #[test]
    fn a_remux_for_a_missing_faststart_gives_that_warning() {
        let mut film = media(vec![video(0, "h264"), audio(1, "aac")]);
        film.mp4_layout = Some(Mp4Layout {
            faststart: false,
            fragmented: false,
        });
        let verdict = verdict_of(&film);
        assert_eq!(verdict.reasons, [], "the file plays, only slowly");
        assert!(
            verdict
                .warnings
                .iter()
                .any(|warning| warning.kind == WarningKind::NoLanguage),
            "a warning about the language, which is no reason: {verdict:?}"
        );
        let not_faststart = verdict
            .warnings
            .iter()
            .find(|warning| warning.kind == WarningKind::NotFaststart)
            .expect("a warning about faststart");

        let plan = planned(&film);

        assert_eq!(plan.class, Class::Remux);
        assert_eq!(plan.reason, not_faststart.message);
    }

    #[test]
    fn audio_to_convert_gives_the_verdicts_first_reason() {
        let film = media(vec![video(0, "h264"), audio(1, "ac3")]);

        let plan = planned(&film);

        assert_eq!(plan.class, Class::AudioTranscode);
        assert_eq!(plan.reason, verdict_of(&film).reasons[0].message);
    }

    #[test]
    fn video_to_convert_gives_the_verdicts_first_reason() {
        let film = media(vec![video(0, "mpeg4"), audio(1, "aac")]);

        let plan = planned(&film);

        assert_eq!(plan.class, Class::FullTranscode);
        assert_eq!(plan.reason, verdict_of(&film).reasons[0].message);
    }

    #[test]
    fn a_class_that_comes_from_the_users_choices_says_as_chosen() {
        let film = media(vec![video(0, "h264"), audio(1, "aac")]);
        assert_eq!(verdict_of(&film).reasons, [], "the file plays");

        let plan = plan_with(&film, &choose(&[(0, StreamChoice::Encode)]));

        assert_eq!(plan.class, Class::FullTranscode);
        assert_eq!(plan.reason, "The video is converted, as chosen.");

        let language = Choices {
            languages: [(1, "deu".to_owned())].into(),
            ..Choices::default()
        };
        let plan = plan_with(&film, &language);
        assert_eq!(plan.class, Class::Remux);
        assert_eq!(
            plan.reason,
            "The streams are copied into a new file, as chosen."
        );

        let plan = plan_with(&film, &choose(&[(1, StreamChoice::Encode)]));
        assert_eq!(plan.class, Class::AudioTranscode);
        assert_eq!(plan.reason, "The audio is converted, as chosen.");
    }

    // ----- wire -----

    #[test]
    fn a_plan_is_on_the_wire_as_the_ui_reads_it() {
        let plan = plan_with(
            &media(vec![
                video(0, "mpeg4"),
                audio(1, "ac3"),
                subtitle(2, "subrip"),
                subtitle(3, "dvd_subtitle"),
            ]),
            &choose(&[(1, StreamChoice::Copy)]),
        );

        let wire = serde_json::to_value(&plan).unwrap();

        assert_eq!(wire["class"], json!("full_transcode"));
        assert_eq!(wire["addSilence"], json!(false));
        assert_eq!(wire["estimate"], json!(plan.estimate));
        assert_eq!(wire["reason"], json!(plan.reason));
        assert!(!plan.reason.is_empty());
        assert_eq!(
            wire["brokenBy"],
            json!([{
                "stream": 1,
                "rule": "audio_codec",
                "message": "The main audio track is copied, but Media Player plays AAC only."
            }])
        );
        assert_eq!(
            wire["streams"],
            json!([
                {"stream": 0, "isDefault": true, "language": null, "action": {
                    "type": "encode_video", "codec": "h264", "encoder": "h264_videotoolbox", "quality": 65,
                    "tenBit": false, "normalColors": false, "height": null
                }},
                {"stream": 1, "isDefault": true, "language": null, "action": {"type": "copy"}},
                {"stream": 2, "isDefault": false, "language": null,
                 "action": {"type": "encode_subtitle"}},
                {"stream": 3, "isDefault": false, "language": null, "action": {
                    "type": "drop",
                    "reason": "The subtitles are pictures, which cannot be turned into text."
                }}
            ])
        );
        let audio = Action::EncodeAudio {
            kbps: 160,
            channels: 2,
        };
        assert_eq!(
            serde_json::to_value(audio).unwrap(),
            json!({"type": "encode_audio", "kbps": 160, "channels": 2})
        );
    }

    #[test]
    fn choices_are_read_as_the_ui_sends_them() {
        let choices: Choices = serde_json::from_value(json!({
            "streams": {"1": "drop", "2": "encode"},
            "defaultAudio": 2,
            "languages": {"2": "deu"},
            "videoCodec": "hevc",
            "encoder": "libx265",
            "quality": 70,
            "maxHeight": 720,
            "audioKbps": 128
        }))
        .unwrap();

        assert_eq!(
            choices,
            Choices {
                streams: [(1, StreamChoice::Drop), (2, StreamChoice::Encode)].into(),
                default_audio: Some(2),
                languages: [(2, "deu".to_owned())].into(),
                video_codec: Some(VideoCodec::Hevc),
                encoder: Some(Encoder::Libx265),
                quality: Some(70),
                max_height: Some(720),
                audio_kbps: Some(128),
            }
        );
        let empty: Choices = serde_json::from_value(json!({})).unwrap();
        assert_eq!(empty, Choices::default());
    }
}
