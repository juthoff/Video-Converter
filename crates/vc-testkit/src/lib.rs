//! Test support for Video Converter.
//!
//! Integration tests need real media in many shapes, and no media file is committed
//! (`tests/fixtures/README.md`). This crate generates each clip once with FFmpeg's built-in test
//! sources and caches it. It is a dev-dependency only and never part of the app.
//!
//! ```no_run
//! let source = vc_testkit::clip(vc_testkit::Clip::MkvH264Ac3);
//! ```

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

/// How long every clip is. Long enough for a few keyframes, short enough to generate in well
/// under a second.
pub const DURATION_SECONDS: u32 = 2;

/// Part of every file name. Raise it when a recipe in [`Clip::recipe`] changes, so that clips
/// cached from the old recipe are not reused.
const RECIPE_VERSION: u32 = 1;

/// One clip of the catalogue. The comment says what Media Player needs done to it, which is
/// what the M2 and M3 tests are about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Clip {
    /// MP4, H.264 + AAC, faststart: plays as is.
    Mp4H264Aac,
    /// MP4, H.264 + AAC, index at the end: needs a remux.
    Mp4H264AacNoFaststart,
    /// M4V, H.264 + AAC, faststart: plays as is.
    M4vH264Aac,
    /// Matroska, H.264 + AC-3: needs a remux and an audio conversion.
    MkvH264Ac3,
    /// QuickTime, ProRes + PCM: needs a full conversion.
    MovProresPcm,
    /// AVI, MPEG-4 part 2 + MP2: needs a full conversion.
    AviMpeg4Mp2,
    /// M4A, AAC only: no video stream.
    M4aAac,
    /// MP4, H.264 only, faststart: no audio stream.
    Mp4H264NoAudio,
    /// MP4, faststart, with everything a real film file carries: H.264, two AAC tracks
    /// (`eng`, the default, and `deu`), a `mov_text` subtitle (`eng`), the container tags
    /// `title` = "Rich clip" and `artist` = "vc-testkit", the chapters "Opening" (0–1 s) and
    /// "Ending" (1–2 s), and an MJPEG cover picture (disposition `attached_pic`). The chapters
    /// make the MP4 muxer add a chapter text track, which ffprobe lists as a `bin_data` stream.
    Mp4Rich,
    /// MP4, H.264 + AAC, written as fragments (`frag_keyframe+empty_moov+default_base_moof`):
    /// an empty `moov` with `mvex` up front, then `moof`/`mdat` pairs and an `mfra` at the end.
    Mp4Fragmented,
    /// MP4, HEVC marked `hvc1` + AAC, faststart: plays as is.
    Mp4Hvc1Aac,
    /// MP4, HEVC marked `hev1` + AAC, faststart: needs a remux, or Safari shows no picture.
    Mp4Hev1Aac,
    /// MP4, H.264 + AC-3 (the default) and AAC, faststart: needs an audio conversion.
    Mp4Ac3ThenAac,
    /// Matroska, H.264 with 10 bits + AAC: needs a video conversion.
    MkvH264TenBit,
    /// Matroska, H.264 + AC-3 in 5.1: needs an audio conversion that keeps the channels.
    MkvH264Surround,
    /// MP4, faststart, [`GOP_SECONDS`] long, H.264 with a keyframe exactly every second
    /// (25 frames) and no others, AAC, and a `mov_text` subtitle with one cue per second
    /// ("Second 1" … "Second 6"): the clip for cutting.
    Mp4Gop,
}

/// How long [`Clip::Mp4Gop`] is: long enough for cuts between keyframes.
pub const GOP_SECONDS: u32 = 6;

/// The streams [`Clip::Mp4Gop`] has besides its main video and audio.
const GOP_OTHER_STREAMS: [(&str, &str); 1] = [("subtitle", "mov_text")];

/// The subtitles of [`Clip::Mp4Gop`]: one cue per second.
const GOP_SUBTITLES: &str = "1
00:00:00,000 --> 00:00:01,000
Second 1

2
00:00:01,000 --> 00:00:02,000
Second 2

3
00:00:02,000 --> 00:00:03,000
Second 3

4
00:00:03,000 --> 00:00:04,000
Second 4

5
00:00:04,000 --> 00:00:05,000
Second 5

6
00:00:05,000 --> 00:00:06,000
Second 6
";

/// The streams [`Clip::Mp4Rich`] has besides its main video and audio.
const RICH_OTHER_STREAMS: [(&str, &str); 4] = [
    ("video", "mjpeg"),
    ("audio", "aac"),
    ("subtitle", "mov_text"),
    ("data", "bin_data"),
];

/// Container tags and chapters of [`Clip::Mp4Rich`], in FFmpeg's metadata file format.
const RICH_METADATA: &str = ";FFMETADATA1
title=Rich clip
artist=vc-testkit

[CHAPTER]
TIMEBASE=1/1000
START=0
END=1000
title=Opening

[CHAPTER]
TIMEBASE=1/1000
START=1000
END=2000
title=Ending
";

/// The subtitles of [`Clip::Mp4Rich`].
const RICH_SUBTITLES: &str = "1
00:00:00,000 --> 00:00:01,000
Hello

2
00:00:01,000 --> 00:00:02,000
Goodbye
";

/// A text file a recipe reads besides FFmpeg's test sources. [`generate`] writes it next to the
/// clip under a `.part` name and removes it when FFmpeg is done.
#[derive(Debug, Clone, Copy)]
struct SideInput {
    /// The FFmpeg demuxer that reads it; named explicitly because the file ends in `.part`.
    demuxer: &'static str,
    contents: &'static str,
}

/// What a clip contains, in the words `ffprobe` uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipSpec {
    pub extension: &'static str,
    /// Codec name of the video stream, if there is one.
    pub video: Option<&'static str>,
    /// Codec name of the audio stream, if there is one.
    pub audio: Option<&'static str>,
    /// For MP4-family files: whether the index (`moov`) comes before the media data. `None`
    /// for containers where the question does not arise. A fragmented file counts as
    /// faststart: its (empty) `moov` comes before the first `mdat`.
    pub faststart: Option<bool>,
    /// Whether the file is written as fragments: `moof` boxes at the top level and an `mvex`
    /// box in `moov`. Only ever `true` for MP4-family files.
    pub fragmented: bool,
    /// The streams besides the main video and audio, as `(codec_type, codec_name)` in the words
    /// `ffprobe` uses, in no particular order. Empty for most clips.
    pub other_streams: &'static [(&'static str, &'static str)],
}

impl Clip {
    pub const ALL: [Clip; 16] = [
        Clip::Mp4H264Aac,
        Clip::Mp4H264AacNoFaststart,
        Clip::M4vH264Aac,
        Clip::MkvH264Ac3,
        Clip::MovProresPcm,
        Clip::AviMpeg4Mp2,
        Clip::M4aAac,
        Clip::Mp4H264NoAudio,
        Clip::Mp4Rich,
        Clip::Mp4Fragmented,
        Clip::Mp4Hvc1Aac,
        Clip::Mp4Hev1Aac,
        Clip::Mp4Ac3ThenAac,
        Clip::MkvH264TenBit,
        Clip::MkvH264Surround,
        Clip::Mp4Gop,
    ];

    /// How long the clip is, in seconds.
    pub fn seconds(self) -> u32 {
        match self {
            Clip::Mp4Gop => GOP_SECONDS,
            _ => DURATION_SECONDS,
        }
    }

    pub fn spec(self) -> ClipSpec {
        let (extension, video, audio, faststart) = match self {
            Clip::Mp4H264Aac => ("mp4", Some("h264"), Some("aac"), Some(true)),
            Clip::Mp4H264AacNoFaststart => ("mp4", Some("h264"), Some("aac"), Some(false)),
            Clip::M4vH264Aac => ("m4v", Some("h264"), Some("aac"), Some(true)),
            Clip::MkvH264Ac3 => ("mkv", Some("h264"), Some("ac3"), None),
            Clip::MovProresPcm => ("mov", Some("prores"), Some("pcm_s16le"), Some(false)),
            Clip::AviMpeg4Mp2 => ("avi", Some("mpeg4"), Some("mp2"), None),
            Clip::M4aAac => ("m4a", None, Some("aac"), Some(true)),
            Clip::Mp4H264NoAudio => ("mp4", Some("h264"), None, Some(true)),
            Clip::Mp4Rich => ("mp4", Some("h264"), Some("aac"), Some(true)),
            Clip::Mp4Fragmented => ("mp4", Some("h264"), Some("aac"), Some(true)),
            Clip::Mp4Hvc1Aac | Clip::Mp4Hev1Aac => ("mp4", Some("hevc"), Some("aac"), Some(true)),
            Clip::Mp4Ac3ThenAac => ("mp4", Some("h264"), Some("ac3"), Some(true)),
            Clip::MkvH264TenBit => ("mkv", Some("h264"), Some("aac"), None),
            Clip::MkvH264Surround => ("mkv", Some("h264"), Some("ac3"), None),
            Clip::Mp4Gop => ("mp4", Some("h264"), Some("aac"), Some(true)),
        };
        let other_streams: &'static [(&'static str, &'static str)] = match self {
            Clip::Mp4Rich => &RICH_OTHER_STREAMS,
            Clip::Mp4Gop => &GOP_OTHER_STREAMS,
            Clip::Mp4Ac3ThenAac => &[("audio", "aac")],
            _ => &[],
        };
        ClipSpec {
            extension,
            video,
            audio,
            faststart,
            fragmented: self == Clip::Mp4Fragmented,
            other_streams,
        }
    }

    /// The clip's file name, for example `mkv-h264-ac3.v1.mkv`.
    pub fn file_name(self) -> String {
        let name = match self {
            Clip::Mp4H264Aac => "mp4-h264-aac",
            Clip::Mp4H264AacNoFaststart => "mp4-h264-aac-no-faststart",
            Clip::M4vH264Aac => "m4v-h264-aac",
            Clip::MkvH264Ac3 => "mkv-h264-ac3",
            Clip::MovProresPcm => "mov-prores-pcm",
            Clip::AviMpeg4Mp2 => "avi-mpeg4-mp2",
            Clip::M4aAac => "m4a-aac",
            Clip::Mp4H264NoAudio => "mp4-h264-no-audio",
            Clip::Mp4Rich => "mp4-rich",
            Clip::Mp4Fragmented => "mp4-fragmented",
            Clip::Mp4Hvc1Aac => "mp4-hvc1-aac",
            Clip::Mp4Hev1Aac => "mp4-hev1-aac",
            Clip::Mp4Ac3ThenAac => "mp4-ac3-then-aac",
            Clip::MkvH264TenBit => "mkv-h264-ten-bit",
            Clip::MkvH264Surround => "mkv-h264-surround",
            Clip::Mp4Gop => "mp4-h264-gop",
        };
        format!("{name}.v{RECIPE_VERSION}.{}", self.spec().extension)
    }

    /// The text files the recipe reads, in the order [`Clip::recipe`] expects their paths.
    fn side_inputs(self) -> &'static [SideInput] {
        match self {
            Clip::Mp4Rich => &[
                SideInput {
                    demuxer: "ffmetadata",
                    contents: RICH_METADATA,
                },
                SideInput {
                    demuxer: "srt",
                    contents: RICH_SUBTITLES,
                },
            ],
            Clip::Mp4Gop => &[SideInput {
                demuxer: "srt",
                contents: GOP_SUBTITLES,
            }],
            _ => &[],
        }
    }

    /// The FFmpeg arguments that produce this clip, without the output file. `side_inputs`
    /// are the paths of the files [`Clip::side_inputs`] lists, already written.
    ///
    /// Only encoders every GPL build of FFmpeg has are used. The muxer is named explicitly
    /// because the output is first written under a temporary name without the extension.
    fn recipe(self, side_inputs: &[PathBuf]) -> Vec<OsString> {
        if self == Clip::Mp4Rich {
            return rich_recipe(&side_inputs[0], &side_inputs[1]);
        }
        if self == Clip::Mp4Gop {
            return gop_recipe(&side_inputs[0]);
        }
        let spec = self.spec();
        let mut args: Vec<OsString> = Vec::new();
        let mut add = |words: &[&str]| args.extend(words.iter().map(OsString::from));

        if spec.video.is_some() {
            let source = format!("testsrc2=duration={DURATION_SECONDS}:size=320x180:rate=25");
            add(&["-f", "lavfi", "-i", &source]);
        }
        if spec.audio.is_some() {
            let source = format!("sine=frequency=440:duration={DURATION_SECONDS}");
            add(&["-f", "lavfi", "-i", &source]);
        }
        // The spec holds ffprobe codec names. Below they double as encoder names, which holds
        // only where the two match (mpeg4, aac, ac3, mp2, pcm_s16le); any other codec needs its
        // own arm.
        match spec.video {
            Some("h264") => {
                let pixels = if self == Clip::MkvH264TenBit {
                    "yuv420p10le"
                } else {
                    "yuv420p"
                };
                add(&[
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-pix_fmt",
                    pixels,
                ]);
            }
            Some("hevc") => {
                let tag = if self == Clip::Mp4Hev1Aac {
                    "hev1"
                } else {
                    "hvc1"
                };
                add(&[
                    "-c:v",
                    "libx265",
                    "-preset",
                    "ultrafast",
                    "-pix_fmt",
                    "yuv420p",
                ]);
                add(&["-x265-params", "log-level=error", "-tag:v", tag]);
            }
            Some("prores") => add(&[
                "-c:v",
                "prores_ks",
                "-profile:v",
                "proxy",
                "-pix_fmt",
                "yuv422p10le",
            ]),
            Some(codec) => add(&["-c:v", codec]),
            None => {}
        }
        if let Some(codec) = spec.audio {
            add(&["-c:a", codec]);
        }
        match self {
            // The same sound twice: AC-3, the default, and AAC.
            Clip::Mp4Ac3ThenAac => {
                add(&["-map", "0:v", "-map", "1:a", "-map", "1:a", "-c:a:1", "aac"]);
                add(&["-disposition:a:0", "default", "-disposition:a:1", "0"]);
            }
            Clip::MkvH264Surround => add(&["-ac", "6"]),
            _ => {}
        }
        if spec.fragmented {
            add(&["-movflags", "frag_keyframe+empty_moov+default_base_moof"]);
        } else if spec.faststart == Some(true) {
            add(&["-movflags", "+faststart"]);
        }
        let muxer = match spec.extension {
            "mkv" => "matroska",
            "mov" => "mov",
            "avi" => "avi",
            "mp4" => "mp4",
            // What FFmpeg itself picks for these extensions; it writes the M4V/M4A brand that
            // real files of this kind carry.
            "m4v" | "m4a" => "ipod",
            other => unreachable!("no muxer is known for .{other}: add it to Clip::recipe"),
        };
        add(&["-f", muxer]);
        args
    }
}

/// The FFmpeg arguments of [`Clip::Mp4Rich`], reading its tags and chapters from `metadata`
/// and its subtitles from `subtitles`.
fn rich_recipe(metadata: &Path, subtitles: &Path) -> Vec<OsString> {
    let words = |words: &[&str]| words.iter().map(OsString::from).collect::<Vec<_>>();
    let mut args = Vec::new();

    // Inputs 0 to 3: the picture, the English and the German sound, and the cover, which is a
    // single frame.
    let video = format!("testsrc2=duration={DURATION_SECONDS}:size=320x180:rate=25");
    let english = format!("sine=frequency=440:duration={DURATION_SECONDS}");
    let german = format!("sine=frequency=660:duration={DURATION_SECONDS}");
    let cover = "color=c=blue:size=64x64:duration=0.04:rate=25";
    for source in [video.as_str(), &english, &german, cover] {
        args.extend(words(&["-f", "lavfi", "-i", source]));
    }
    // Input 4: tags and chapters. Input 5: the subtitles.
    args.extend(words(&["-f", "ffmetadata", "-i"]));
    args.push(metadata.as_os_str().to_owned());
    args.extend(words(&["-f", "srt", "-i"]));
    args.push(subtitles.as_os_str().to_owned());

    #[rustfmt::skip] // one option and its value per line
    let options = [
        "-map", "0:v",
        "-map", "3:v",
        "-map", "1:a",
        "-map", "2:a",
        "-map", "5:s",
        "-map_metadata", "4",
        "-map_chapters", "4",
        "-c:v:0", "libx264",
        "-preset:v:0", "ultrafast",
        "-pix_fmt:v:0", "yuv420p",
        "-c:v:1", "mjpeg",
        "-disposition:v:1", "attached_pic",
        "-c:a", "aac",
        "-c:s", "mov_text",
        "-metadata:s:a:0", "language=eng",
        "-metadata:s:a:1", "language=deu",
        "-metadata:s:s:0", "language=eng",
        "-disposition:a:0", "default",
        "-disposition:a:1", "0",
        "-movflags", "+faststart",
        "-f", "mp4",
    ];
    args.extend(words(&options));
    args
}

/// The FFmpeg arguments of [`Clip::Mp4Gop`], reading its subtitles from `subtitles`.
fn gop_recipe(subtitles: &Path) -> Vec<OsString> {
    let words = |words: &[&str]| words.iter().map(OsString::from).collect::<Vec<_>>();
    let mut args = Vec::new();
    let video = format!("testsrc2=duration={GOP_SECONDS}:size=320x180:rate=25");
    let sound = format!("sine=frequency=440:duration={GOP_SECONDS}");
    for source in [video.as_str(), &sound] {
        args.extend(words(&["-f", "lavfi", "-i", source]));
    }
    args.extend(words(&["-f", "srt", "-i"]));
    args.push(subtitles.as_os_str().to_owned());

    #[rustfmt::skip] // one option and its value per line
    let options = [
        "-map", "0:v",
        "-map", "1:a",
        "-map", "2:s",
        "-c:v", "libx264",
        "-preset", "ultrafast",
        "-pix_fmt", "yuv420p",
        // A keyframe every 25 frames, one a second, and none in between: no scene cuts, and
        // every keyframe an IDR frame, which a cut may start on.
        "-g", "25",
        "-keyint_min", "25",
        "-sc_threshold", "0",
        "-x264-params", "open-gop=0",
        "-c:a", "aac",
        "-c:s", "mov_text",
        "-movflags", "+faststart",
        "-f", "mp4",
    ];
    args.extend(words(&options));
    args
}

/// Why a clip could not be generated.
#[derive(Debug)]
pub enum ClipError {
    /// The FFmpeg program could not be started.
    FfmpegMissing { program: String, source: io::Error },
    /// FFmpeg ran and failed. `stderr` holds the end of what it printed.
    FfmpegFailed { clip: String, stderr: String },
    /// A file operation failed.
    Io(io::Error),
}

impl fmt::Display for ClipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClipError::FfmpegMissing { program, source } => write!(
                f,
                "FFmpeg is needed to generate test clips, but `{program}` could not be started \
                 ({source}). Install FFmpeg and put it on your PATH."
            ),
            ClipError::FfmpegFailed { clip, stderr } => {
                write!(
                    f,
                    "FFmpeg could not generate the test clip {clip}:\n{stderr}"
                )
            }
            ClipError::Io(source) => write!(f, "Could not write a test clip: {source}"),
        }
    }
}

impl std::error::Error for ClipError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ClipError::FfmpegMissing { source, .. } | ClipError::Io(source) => Some(source),
            ClipError::FfmpegFailed { .. } => None,
        }
    }
}

/// The directory generated clips are cached in: `tests/fixtures` at the repo root.
pub fn fixtures_dir() -> PathBuf {
    // CARGO_MANIFEST_DIR is `<repo>/crates/vc-testkit`; two levels up is the repo root.
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("vc-testkit lives two levels below the repo root");
    repo.join("tests").join("fixtures")
}

/// The path of `clip`, generating it with `ffmpeg` from `PATH` if it is not cached yet.
///
/// # Panics
///
/// Panics with the reason when the clip cannot be generated, which fails the calling test.
pub fn clip(clip: Clip) -> PathBuf {
    generate(&fixtures_dir(), clip, OsStr::new("ffmpeg")).unwrap_or_else(|error| panic!("{error}"))
}

/// Like [`clip`], into `dir` and with the given FFmpeg program.
///
/// A clip that is already there is returned as it is. A new one is written under a temporary
/// name and renamed when complete, so tests running at the same time never see half a file.
/// The text files some recipes read are written next to it under temporary names too, and
/// removed afterwards whatever happened.
pub fn generate(dir: &Path, clip: Clip, ffmpeg: &OsStr) -> Result<PathBuf, ClipError> {
    let file_name = clip.file_name();
    let path = dir.join(&file_name);
    if path.is_file() {
        return Ok(path);
    }

    fs::create_dir_all(dir).map_err(ClipError::Io)?;
    let side_inputs: Vec<PathBuf> = clip
        .side_inputs()
        .iter()
        .map(|input| dir.join(part_file_name(&format!("{file_name}.{}", input.demuxer))))
        .collect();
    let written = side_inputs
        .iter()
        .zip(clip.side_inputs())
        .try_for_each(|(side, input)| fs::write(side, input.contents))
        .map_err(ClipError::Io);
    let generated = written.and_then(|()| run_recipe(dir, clip, ffmpeg, &path, &side_inputs));
    for side in &side_inputs {
        // A side file that was never written is not there to remove; that is fine.
        let _ = fs::remove_file(side);
    }
    generated
}

/// Runs the recipe of `clip` into a temporary file and renames that to `path` when complete.
fn run_recipe(
    dir: &Path,
    clip: Clip,
    ffmpeg: &OsStr,
    path: &Path,
    side_inputs: &[PathBuf],
) -> Result<PathBuf, ClipError> {
    let file_name = clip.file_name();
    let part = dir.join(part_file_name(&file_name));
    let output = Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(clip.recipe(side_inputs))
        .arg(&part)
        .stdin(Stdio::null())
        .output()
        .map_err(|source| ClipError::FfmpegMissing {
            program: ffmpeg.to_string_lossy().into_owned(),
            source,
        })?;

    let finished = if output.status.success() {
        // A link and not a rename: a rename would replace a clip that another test made first
        // and is looking at, and change its time of modification under it.
        fs::hard_link(&part, path)
            .or_else(|error| {
                // The same clip was put in place first; where links cannot be made at all, the
                // rename does, and on Windows fails while that file is open.
                if path.is_file() {
                    Ok(())
                } else if error.kind() == io::ErrorKind::AlreadyExists {
                    Err(error)
                } else {
                    fs::rename(&part, path)
                }
            })
            .or_else(|error| {
                if path.is_file() {
                    Ok(())
                } else {
                    Err(ClipError::Io(error))
                }
            })
    } else {
        Err(ClipError::FfmpegFailed {
            clip: file_name,
            stderr: last_lines(&String::from_utf8_lossy(&output.stderr), 20),
        })
    };
    // After a link the part file goes; after a rename it is gone already, which is fine.
    let _ = fs::remove_file(&part);
    finished.map(|()| path.to_owned())
}

/// A name no other thread or process uses for its unfinished copy of `file_name`.
fn part_file_name(file_name: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let process = std::process::id();
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    // INVARIANT: the name ends in `.part`. .gitignore ignores `/tests/fixtures/*.part`, so the
    // leftover of a killed run is never committed.
    format!("{file_name}.{process}-{n}.part")
}

fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    lines[lines.len().saturating_sub(count)..].join("\n")
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (none of them runs FFmpeg):
    //! 1. Every clip has a unique, plain file name with a recipe version and its extension:
    //!    `file_name()` over `Clip::ALL`.
    //! 2. The catalogue lists every clip once, each with its pinned recipe: entries of
    //!    `Clip::ALL`, `spec()` extension, video, audio and faststart.
    //! 3. The cache is the repo's `tests/fixtures`: `fixtures_dir()` is absolute, its last two
    //!    components, its `README.md`.
    //! 4. A missing FFmpeg says how to fix it and writes nothing: error variant, `program`,
    //!    `to_string()`, entries in the target dir.
    //! 5. A clip that is already there is returned untouched, without starting FFmpeg: returned
    //!    path, file contents.
    //! 6. Only the fragmented clip is fragmented, and only the rich clip, the one with two audio
    //!    tracks and the clip for cutting have streams besides their main video and audio:
    //!    `spec()` fragmented and other_streams over `Clip::ALL`.
    //! 7. A clip whose recipe reads side files leaves none of them behind when FFmpeg is
    //!    missing: error variant, entries in the target dir.

    use super::*;
    use std::collections::HashSet;
    use std::ffi::OsStr;
    use std::fs;
    use std::path::{Path, PathBuf};

    /// A program that cannot be started on any machine.
    const MISSING_FFMPEG: &str = "/nonexistent/ffmpeg-for-test";

    fn entries(dir: &Path) -> Vec<PathBuf> {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort();
        entries
    }

    #[test]
    fn file_names_are_unique_plain_and_carry_version_and_extension() {
        let mut seen = HashSet::new();
        for clip in Clip::ALL {
            let name = clip.file_name();
            let extension = clip.spec().extension;

            assert!(seen.insert(name.clone()), "{clip:?}: {name} is used twice");
            assert!(
                name.chars()
                    .all(|c| matches!(c, 'a'..='z' | '0'..='9' | '.' | '-')),
                "{clip:?}: {name} has characters outside [a-z0-9.-]"
            );
            let is_versioned = name
                .strip_suffix(&format!(".{extension}"))
                .and_then(|stem| stem.rsplit_once(".v"))
                .is_some_and(|(base, version)| {
                    !base.is_empty()
                        && !version.is_empty()
                        && version.bytes().all(|b| b.is_ascii_digit())
                });
            assert!(
                is_versioned,
                "{clip:?}: {name} is not <name>.v<digits>.{extension}"
            );
        }
    }

    #[test]
    fn the_catalogue_lists_every_clip_once_with_its_recipe() {
        #[rustfmt::skip] // one clip per line reads as a table
        let recipes = [
            (Clip::Mp4H264Aac, "mp4", Some("h264"), Some("aac"), Some(true)),
            (Clip::Mp4H264AacNoFaststart, "mp4", Some("h264"), Some("aac"), Some(false)),
            (Clip::M4vH264Aac, "m4v", Some("h264"), Some("aac"), Some(true)),
            (Clip::MkvH264Ac3, "mkv", Some("h264"), Some("ac3"), None),
            (Clip::MovProresPcm, "mov", Some("prores"), Some("pcm_s16le"), Some(false)),
            (Clip::AviMpeg4Mp2, "avi", Some("mpeg4"), Some("mp2"), None),
            (Clip::M4aAac, "m4a", None, Some("aac"), Some(true)),
            (Clip::Mp4H264NoAudio, "mp4", Some("h264"), None, Some(true)),
            (Clip::Mp4Rich, "mp4", Some("h264"), Some("aac"), Some(true)),
            (Clip::Mp4Fragmented, "mp4", Some("h264"), Some("aac"), Some(true)),
            (Clip::Mp4Hvc1Aac, "mp4", Some("hevc"), Some("aac"), Some(true)),
            (Clip::Mp4Hev1Aac, "mp4", Some("hevc"), Some("aac"), Some(true)),
            (Clip::Mp4Ac3ThenAac, "mp4", Some("h264"), Some("ac3"), Some(true)),
            (Clip::MkvH264TenBit, "mkv", Some("h264"), Some("aac"), None),
            (Clip::MkvH264Surround, "mkv", Some("h264"), Some("ac3"), None),
            (Clip::Mp4Gop, "mp4", Some("h264"), Some("aac"), Some(true)),
        ];
        for (clip, extension, video, audio, faststart) in recipes {
            let spec = clip.spec();
            assert_eq!(
                (spec.extension, spec.video, spec.audio, spec.faststart),
                (extension, video, audio, faststart),
                "{clip:?}: (extension, video, audio, faststart)"
            );
        }

        let listed: HashSet<Clip> = Clip::ALL.into_iter().collect();
        assert_eq!(
            listed.len(),
            Clip::ALL.len(),
            "duplicates in {:?}",
            Clip::ALL
        );
        let pinned: HashSet<Clip> = recipes.iter().map(|recipe| recipe.0).collect();
        assert_eq!(listed, pinned);
    }

    #[test]
    fn fixtures_dir_is_the_repos_tests_fixtures() {
        let dir = fixtures_dir();

        assert!(dir.is_absolute(), "{dir:?}");
        assert!(
            dir.ends_with(Path::new("tests").join("fixtures")),
            "{dir:?}"
        );
        assert!(dir.join("README.md").is_file(), "{dir:?} has no README.md");
    }

    #[test]
    fn missing_ffmpeg_says_how_to_fix_it_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();

        let error = generate(dir.path(), Clip::Mp4H264Aac, OsStr::new(MISSING_FFMPEG))
            .expect_err("a program that does not exist cannot generate a clip");

        assert!(
            matches!(&error, ClipError::FfmpegMissing { program, .. } if program == MISSING_FFMPEG),
            "{error:?}"
        );
        let message = error.to_string();
        for needle in ["FFmpeg", MISSING_FFMPEG, "PATH"] {
            assert!(message.contains(needle), "{needle:?} not in {message:?}");
        }
        assert!(
            message.to_lowercase().contains("install"),
            "\"install\" not in {message:?}"
        );
        assert_eq!(entries(dir.path()), Vec::<PathBuf>::new());
    }

    #[test]
    fn existing_clip_is_returned_untouched_without_starting_ffmpeg() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join(Clip::MkvH264Ac3.file_name());
        fs::write(&existing, "generated earlier").unwrap();

        let path = generate(dir.path(), Clip::MkvH264Ac3, OsStr::new(MISSING_FFMPEG))
            .expect("an existing clip needs no FFmpeg");

        assert_eq!(path, existing);
        assert_eq!(fs::read_to_string(&path).unwrap(), "generated earlier");
        assert_eq!(entries(dir.path()), vec![existing]);
    }

    #[test]
    fn only_the_fragmented_clip_is_fragmented_and_three_clips_have_other_streams() {
        for clip in Clip::ALL {
            let spec = clip.spec();

            assert_eq!(spec.fragmented, clip == Clip::Mp4Fragmented, "{clip:?}");
            let expected: &[(&str, &str)] = match clip {
                Clip::Mp4Rich => &[
                    ("video", "mjpeg"),
                    ("audio", "aac"),
                    ("subtitle", "mov_text"),
                    ("data", "bin_data"),
                ],
                Clip::Mp4Ac3ThenAac => &[("audio", "aac")],
                Clip::Mp4Gop => &[("subtitle", "mov_text")],
                _ => &[],
            };
            assert_eq!(spec.other_streams, expected, "{clip:?}");
        }
    }

    #[test]
    fn a_clip_with_side_files_leaves_none_behind_when_ffmpeg_is_missing() {
        let dir = tempfile::tempdir().unwrap();

        let error = generate(dir.path(), Clip::Mp4Rich, OsStr::new(MISSING_FFMPEG))
            .expect_err("a program that does not exist cannot generate a clip");

        assert!(
            matches!(&error, ClipError::FfmpegMissing { .. }),
            "{error:?}"
        );
        assert_eq!(entries(dir.path()), Vec::<PathBuf>::new());
    }
}
