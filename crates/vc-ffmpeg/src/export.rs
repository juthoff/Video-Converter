//! Makes an export: turns a plan of [`vc_core::export`] into FFmpeg's arguments, and runs it.
//!
//! The source is only ever read, and no file that is there is replaced unless the user said so
//! (ADR 0006).

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU32, Ordering};

use vc_core::export::{
    check_export, numbered_name, Action, Encoder, ExportPlan, StreamPlan, VideoCodec,
};
use vc_core::media::{MediaInfo, Stream, StreamKind};

use crate::encoders;
use crate::error::FfmpegError;
use crate::input::{file_argument, input_arguments};
use crate::job::{self, CancelToken, JobEnd, Priority};
use crate::probe::{probe, PROBE_TIMEOUT};
use crate::progress;
use crate::proxy::{to_normal_colors, Ffmpeg};
use crate::run::{Questions, SystemRunner};

/// The most memory, in bytes, that FFmpeg may ask for at once. A picture in 8K fits several
/// times, and so does the silence for half an hour without sound.
const MAX_ALLOC: u32 = 1024 * 1024 * 1024;

/// The dispositions an export keeps, besides `default`, which the plan decides.
const KEPT_DISPOSITIONS: [&str; 9] = [
    "dub",
    "original",
    "comment",
    "forced",
    "hearing_impaired",
    "visual_impaired",
    "captions",
    "descriptions",
    "lyrics",
];

/// The arguments that export `source`, which holds `media`, to `out` as `plan` says.
///
/// `tone_mapping` says whether this FFmpeg can turn HDR video into normal video.
pub fn export_args(
    source: &Path,
    media: &MediaInfo,
    plan: &ExportPlan,
    out: &Path,
    tone_mapping: bool,
) -> Result<Vec<String>, FfmpegError> {
    let source = input_arguments(source)?;
    let out = file_argument(out)?;
    let kept = |wanted: StreamKind| -> Vec<(&Stream, &StreamPlan)> {
        media
            .streams
            .iter()
            .filter(|stream| stream.kind == wanted)
            .filter_map(|stream| Some((stream, plan.stream(stream.index)?)))
            .filter(|(_, plan)| plan.action.keeps())
            .collect()
    };
    let mut videos = kept(StreamKind::Video);
    // The film first and covers after it: some players take the first video they find.
    videos.sort_by_key(|(_, plan)| !plan.is_default);
    let audios = kept(StreamKind::Audio);
    let subtitles = kept(StreamKind::Subtitle);

    // `-y`: the output is a file that `export` has created, which FFmpeg writes over.
    let mut args = Args::default();
    args.add(&["-hide_banner", "-nostdin", "-v", "error", "-y"]);
    args.option("-max_alloc", &MAX_ALLOC.to_string());
    // Packets of an AVI and the like do not say when they are shown, which MP4 wants to know.
    args.option("-fflags", "+genpts");
    // VAAPI's device is named for the whole run, so before the input.
    for setup in videos.iter().filter_map(|(_, plan)| encoder_setup(plan)) {
        args.0.extend(setup.global);
    }
    args.0.extend(source);
    let duration = known_duration(media);
    if plan.add_silence {
        // As long as the film. Where that is not known, `-shortest` below ends it. That is not
        // used where the length is known: it ends the file with its shortest subtitles.
        if let Some(duration) = duration {
            args.option("-t", &format!("{duration:.3}"));
        }
        // Stereo AAC at 64 kbit/s: the least that every player takes.
        args.option("-f", "lavfi");
        args.option("-i", "anullsrc=channel_layout=stereo:sample_rate=48000");
    }
    for (stream, _) in videos.iter().chain(&audios).chain(&subtitles) {
        args.option("-map", &format!("0:{}", stream.index));
    }
    if plan.add_silence {
        args.option("-map", "1:a");
        if duration.is_none() {
            args.add(&["-shortest"]);
        }
    }
    args.option("-map_metadata", "0");
    args.option("-map_chapters", "0");

    for (position, (stream, plan)) in videos.iter().enumerate() {
        video_options(&mut args, position, stream, plan, tone_mapping);
    }
    for (position, (stream, plan)) in audios.iter().enumerate() {
        audio_options(&mut args, position, stream, plan);
    }
    if plan.add_silence {
        // INVARIANT: silence is added only where no sound is kept (`vc_core::export::plan`), so
        // it is the first audio stream.
        args.add(&["-c:a:0", "aac", "-b:a:0", "64k"]);
        args.option("-disposition:a:0", "default");
    }
    for (position, (stream, plan)) in subtitles.iter().enumerate() {
        subtitle_options(&mut args, position, stream, plan);
    }

    // A late first packet of one stream makes the others wait in memory; more of them may.
    args.option("-max_muxing_queue_size", "4096");
    // Otherwise a time code in the tags becomes a data stream.
    args.option("-write_tmcd", "0");
    args.option("-movflags", "+faststart");
    // `-progress pipe:1` prints how far the work is on stdout; `-nostats` and `-v error` keep
    // stderr for what goes wrong. The format is named since the part file's name does not say.
    args.add(&["-progress", "pipe:1", "-nostats", "-f", "mp4"]);
    args.0.push(out);
    Ok(args.0)
}

/// How long the film is, in seconds, if the file says so in a way that can be used.
fn known_duration(media: &MediaInfo) -> Option<f64> {
    media
        .duration
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
}

#[derive(Default)]
struct Args(Vec<String>);

impl Args {
    fn add(&mut self, words: &[&str]) {
        self.0.extend(words.iter().map(|word| (*word).to_owned()));
    }

    fn option(&mut self, name: &str, value: &str) {
        self.add(&[name, value]);
    }
}

/// The options of the video stream that is the `position`th video of the output.
fn video_options(
    args: &mut Args,
    position: usize,
    stream: &Stream,
    plan: &StreamPlan,
    tone_mapping: bool,
) {
    let option = |name: &str| format!("-{name}:v:{position}");
    // INVARIANT: the plan keeps no video besides the film but covers, so this one is a cover.
    if !plan.is_default {
        args.option(&option("c"), "copy");
        args.option(&option("disposition"), "attached_pic");
        return;
    }
    let is_hevc = if let Action::EncodeVideo(encode) = &plan.action {
        let props = stream.video.as_ref();
        // The size first: fewer pixels to convert.
        let scale = match encode.height {
            Some(height) => Some(format!("scale=-2:{height}")),
            // 4:2:0 takes an even number of columns and rows.
            None if props.is_some_and(|props| props.width % 2 + props.height % 2 > 0) => {
                Some("scale=trunc(iw/2)*2:trunc(ih/2)*2".to_owned())
            }
            None => None,
        };
        let colors = if encode.normal_colors {
            to_normal_colors(props, tone_mapping)
        } else {
            None
        };
        let setup = encoders::setup(encode.encoder, encode.codec, encode.quality, encode.ten_bit);
        // The upload to the chip last: the other filters work on pictures in memory.
        let filters: Vec<String> = scale
            .into_iter()
            .chain(colors)
            .chain(setup.filter)
            .collect();
        if !filters.is_empty() {
            args.option(&option("filter"), &filters.join(","));
        }
        args.option(&option("c"), encode.encoder.name());
        for (name, value) in &setup.options {
            args.option(&option(name), value);
        }
        encode.codec == VideoCodec::Hevc
    } else {
        args.option(&option("c"), "copy");
        // A copied `hev1` gets the tag too: the planner's remux for it counts on that.
        stream.codec.as_deref() == Some("hevc")
    };
    if is_hevc {
        // INVARIANT: Safari plays HEVC as `hvc1` and not as `hev1`
        // (`docs/media-player-compatibility.md`).
        args.option(&option("tag"), "hvc1");
    }
    args.option(&option("disposition"), "default");
}

/// How the encoder of the film is set up, when it is encoded. Covers are copied.
fn encoder_setup(plan: &StreamPlan) -> Option<encoders::EncoderSetup> {
    match &plan.action {
        Action::EncodeVideo(encode) if plan.is_default => Some(encoders::setup(
            encode.encoder,
            encode.codec,
            encode.quality,
            encode.ten_bit,
        )),
        _ => None,
    }
}

/// The options of the audio stream that is the `position`th of the output.
fn audio_options(args: &mut Args, position: usize, stream: &Stream, plan: &StreamPlan) {
    let option = |name: &str| format!("-{name}:a:{position}");
    if let Action::EncodeAudio { kbps, channels } = plan.action {
        // The speakers are put into an order that AAC has a number for; others are written in
        // a way that not every device reads. And where there is no sound for a while, silence
        // is put in, since not every player waits.
        let layout = match channels {
            1 => "mono",
            2 => "stereo",
            3 => "3.0",
            4 => "4.0",
            5 => "5.0",
            // The plan keeps six at most.
            _ => "5.1",
        };
        args.option(
            &option("filter"),
            &format!("aresample=async=1,aformat=channel_layouts={layout}"),
        );
        args.option(&option("c"), "aac");
        args.option(&option("b"), &format!("{kbps}k"));
    } else {
        args.option(&option("c"), "copy");
    }
    args.option(
        &option("disposition"),
        &dispositions(stream, plan.is_default),
    );
    language(args, "a", position, plan);
}

/// The options of the subtitle stream that is the `position`th of the output.
fn subtitle_options(args: &mut Args, position: usize, stream: &Stream, plan: &StreamPlan) {
    let codec = match plan.action {
        Action::Copy => "copy",
        _ => "mov_text",
    };
    args.option(&format!("-c:s:{position}"), codec);
    // The plan names no default subtitle; the source may.
    let default = stream.has_disposition("default");
    args.option(
        &format!("-disposition:s:{position}"),
        &dispositions(stream, default),
    );
    language(args, "s", position, plan);
}

/// The value for `-disposition`: what is set of `stream` and kept ([`KEPT_DISPOSITIONS`]; the
/// others say nothing to a player), and whether it is the `default`.
fn dispositions(stream: &Stream, default: bool) -> String {
    let others = KEPT_DISPOSITIONS
        .into_iter()
        .filter(|name| stream.has_disposition(name));
    let set: Vec<&str> = default
        .then_some("default")
        .into_iter()
        .chain(others)
        .collect();
    if set.is_empty() {
        // EXTERNAL: `0` clears them all; without the option the source's `default` is copied.
        "0".to_owned()
    } else {
        set.join("+")
    }
}

fn language(args: &mut Args, kind: &str, position: usize, plan: &StreamPlan) {
    if let Some(code) = &plan.language {
        args.option(
            &format!("-metadata:s:{kind}:{position}"),
            &format!("language={code}"),
        );
    }
}

/// Where an export goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub path: PathBuf,
    /// Whether a file that is there is replaced: the user was asked. Otherwise the export gets
    /// a number behind its name.
    pub replace: bool,
}

/// A finished export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exported {
    /// Where the file is.
    pub path: PathBuf,
    /// The hardware encoder that failed, after which the software one did the work.
    pub instead_of: Option<Encoder>,
    /// What the check of the file still warns about, as sentences. It plays.
    pub warnings: Vec<String>,
}

impl Exported {
    /// What the user should know about how it went, as a sentence.
    pub fn note(&self) -> Option<String> {
        self.instead_of.map(|encoder| {
            format!(
                "The hardware encoder {} failed on this film, so the processor encoded it, \
                 which took longer.",
                encoder.name()
            )
        })
    }
}

/// Exports `source`, which holds `media`, as `plan` says, and returns where the file is, or
/// `None` when `cancel` was set. `on_line` hears every line of `-progress` that FFmpeg prints.
///
/// The file is written in a folder of its own beside the target, and gets its name when it is
/// whole. Whatever happens, no part of it is left behind.
///
/// When FFmpeg fails with a hardware encoder, the export starts again with the software encoder
/// of the codec: a driver can fail on a film where it passed its test.
///
/// A file that turns out to hold far more than it says is a [`FfmpegError::JobFailed`]. The
/// export ends itself then, through `cancel`.
pub fn export(
    ffmpeg: Ffmpeg,
    source: &Path,
    media: &MediaInfo,
    plan: &ExportPlan,
    target: &Target,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(&str),
) -> Result<Option<Exported>, FfmpegError> {
    if cancel.is_cancelled() {
        return Ok(None);
    }
    let io_error = |source: io::Error| FfmpegError::Io {
        context: format!("Could not write {}", target.path.display()),
        source,
    };
    check_not_source(source, target).map_err(io_error)?;
    let folder = target
        .path
        .parent()
        .ok_or_else(|| FfmpegError::InvalidPath {
            path: target.path.clone(),
        })?;
    let work = new_work_folder(folder).map_err(io_error)?;
    let part = work.join("export.part");
    let result = File::create_new(&part).map_err(io_error).and_then(|_| {
        let mut instead_of = None;
        let mut ran = encode(ffmpeg, source, media, plan, &part, cancel, on_line);
        if let (Err(FfmpegError::JobFailed { .. }), Some(software)) = (&ran, in_software(plan)) {
            // INVARIANT: a film longer than it says sets `cancel` too, and is not tried again:
            // software would fail on it the same way, only slower.
            if !cancel.is_cancelled() {
                let again = encode(ffmpeg, source, media, &software, &part, cancel, on_line);
                // When software fails too, the first error says more: the film is the trouble,
                // or the software encoder is not there.
                if again.is_ok() {
                    instead_of = hardware_encoder(plan);
                    ran = again;
                }
            }
        }
        if !ran? {
            return Ok(None);
        }
        if fs::metadata(&part).map_err(io_error)?.len() == 0 {
            return Err(failed("FFmpeg ended without writing the file."));
        }
        // Before it gets its name: a file that fails leaves nothing, as a failed export does.
        let warnings = match ffmpeg.ffprobe {
            Some(ffprobe) => check(ffprobe, ffmpeg.questions, &part, &target.path, media)?,
            None => Vec::new(),
        };
        // A cancel that came while the file was checked still wins: nothing is kept.
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let path = put_in_place(&part, source, target).map_err(io_error)?;
        Ok(Some(Exported {
            path,
            instead_of,
            warnings,
        }))
    });
    // After the rename the part file is gone, and that is fine.
    let _ = fs::remove_file(&part);
    let _ = fs::remove_dir(&work);
    result
}

/// Reads the finished `part` with `ffprobe` and checks it as the file `name` against the film
/// `source` ([`vc_core::export::check_export`]). Gives the warnings that remain.
fn check(
    ffprobe: &Path,
    questions: Option<&Questions>,
    part: &Path,
    name: &Path,
    source: &MediaInfo,
) -> Result<Vec<String>, FfmpegError> {
    let runner = SystemRunner {
        timeout: PROBE_TIMEOUT,
        questions: questions.cloned().unwrap_or_default(),
    };
    let failed = |reason: &str| FfmpegError::ExportCheckFailed {
        reason: reason.to_owned(),
    };
    let output = match probe(ffprobe, &runner, part) {
        Ok(output) => output,
        // The file FFmpeg just wrote is the trouble, not the source; and its name is ours.
        Err(FfmpegError::MediaUnreadable { .. }) => {
            return Err(failed("The finished file cannot be read."))
        }
        Err(FfmpegError::ProbeTimedOut { .. }) => {
            return Err(failed("Reading the finished file took too long."))
        }
        Err(other) => return Err(other),
    };
    check_export(name, source, &output).map_err(|error| failed(&error.to_string()))
}

/// Runs FFmpeg once, writing `part`. Says whether it finished; `false` when it was cancelled.
fn encode(
    ffmpeg: Ffmpeg,
    source: &Path,
    media: &MediaInfo,
    plan: &ExportPlan,
    part: &Path,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(&str),
) -> Result<bool, FfmpegError> {
    let args = export_args(source, media, plan, part, ffmpeg.tone_mapping)?;
    let limit = known_duration(media).map(|seconds| seconds * 1.1 + 60.0);
    let mut too_long = false;
    let mut on_line = |line: &str| {
        let time = progress::out_time(line);
        if let (Some(time), Some(limit)) = (time, limit) {
            if time > limit && !too_long {
                too_long = true;
                cancel.cancel();
            }
        }
        on_line(line);
    };
    let end = job::run_with_output(ffmpeg.path, &args, Priority::Normal, cancel, &mut on_line);
    match end {
        // Not a failure of the encoder: the file lies about its length.
        _ if too_long => Err(failed("The film is longer than its file says.")),
        Ok(JobEnd::Finished) => Ok(true),
        Ok(JobEnd::Cancelled) => Ok(false),
        // `run_with_output` sets no time limit.
        Ok(JobEnd::TimedOut) => Err(failed("FFmpeg took too long.")),
        // The user stopped it as it failed: what they asked for counts.
        Err(_) if cancel.is_cancelled() => Ok(false),
        Err(error) => Err(error),
    }
}

/// The hardware encoder of the film in `plan`, if it has one.
fn hardware_encoder(plan: &ExportPlan) -> Option<Encoder> {
    plan.streams.iter().find_map(|stream| match &stream.action {
        Action::EncodeVideo(encode) if encode.encoder.is_hardware() => Some(encode.encoder),
        _ => None,
    })
}

/// `plan` with the software encoder in place of a hardware one; `None` when it has none.
fn in_software(plan: &ExportPlan) -> Option<ExportPlan> {
    hardware_encoder(plan)?;
    let mut software = plan.clone();
    for stream in &mut software.streams {
        if let Action::EncodeVideo(encode) = &mut stream.action {
            encode.encoder = Encoder::software(encode.codec);
        }
    }
    Some(software)
}

fn failed(reason: &str) -> FfmpegError {
    FfmpegError::JobFailed {
        reason: reason.to_owned(),
    }
}

/// Refuses a target that would replace the source.
// INVARIANT: a source is never written to or replaced (ADR 0006), also not under another name
// that leads to it: a link, another letter case on a file system that ignores case, or a hard
// link, whose entry the user would not expect to lose either.
fn check_not_source(source: &Path, target: &Target) -> io::Result<()> {
    let same = same_file(source, &target.path);
    if target.replace && same {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the source cannot be replaced by its export",
        ));
    }
    Ok(())
}

/// Whether `one` and `other` are the same file. One that is not there is not the other.
#[cfg(unix)]
fn same_file(one: &Path, other: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(one), fs::metadata(other)) {
        (Ok(one), Ok(other)) => (one.dev(), one.ino()) == (other.dev(), other.ino()),
        _ => false,
    }
}

/// Whether `one` and `other` are the same file. One that is not there is not the other.
// EXTERNAL: Windows' canonical form is the name on disk (GetFinalPathNameByHandle), in its own
// letter case; a hard link there keeps its own name and is not caught.
#[cfg(not(unix))]
fn same_file(one: &Path, other: &Path) -> bool {
    match (fs::canonicalize(one), fs::canonicalize(other)) {
        (Ok(one), Ok(other)) => one == other,
        _ => false,
    }
}

/// How many names are tried before giving up.
const MAX_TRIES: u32 = 10_000;

/// Creates the first of `paths` that is free with `create`, and returns it.
fn claim_first_free(
    paths: impl Iterator<Item = PathBuf>,
    create: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    for path in paths.take(MAX_TRIES as usize) {
        match create(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "every name is taken",
    ))
}

/// Creates a folder in `folder` that nothing else uses and that only this user may enter.
// INVARIANT: FFmpeg opens the part file again by its name. In a folder that others can write
// to, a link to another file could be put in its place in between; in this one it cannot.
fn new_work_folder(folder: &Path) -> io::Result<PathBuf> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    // Short, since the name of the target may be as long as a name can be.
    let names = std::iter::repeat_with(|| {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        folder.join(format!(".video-converter-{}-{number}", process::id()))
    });
    claim_first_free(names, |path| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(path)
        }
        // Windows: the folder takes the rights of the folder it is in.
        #[cfg(not(unix))]
        {
            fs::create_dir(path)
        }
    })
}

/// Gives the finished `part` file the name of the target, or the next one that is free, and
/// returns it.
fn put_in_place(part: &Path, source: &Path, target: &Target) -> io::Result<PathBuf> {
    if target.replace {
        // Again: hours may have passed since the start.
        check_not_source(source, target)?;
        fs::rename(part, &target.path)?;
        return Ok(target.path.clone());
    }
    // INVARIANT: a rename replaces what is there, so the name is taken first, with an empty
    // file, which fails where there is one. Hours may have passed since the name was free.
    let names = (1..).map(|number| numbered_name(&target.path, number));
    let path = claim_first_free(names, |path| File::create_new(path).map(drop))?;
    fs::rename(part, &path).inspect_err(|_| {
        // The empty file that took the name.
        let _ = fs::remove_file(&path);
    })?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (no real FFmpeg: `export` runs a fake one, a
    //! shell script, so those scenarios are Unix only; `tests/export.rs` runs the real one):
    //!
    //! `export_args`
    //! 1. A file that only needs another container is copied, with its tags and chapters, and
    //!    the index first: the whole list.
    //! 2. A film that needs everything encoded: the whole list.
    //! 3. The film comes before covers, then sound, then subtitles, and what the plan drops is
    //!    left out: the `-map` values, in order; the options of the cover.
    //! 4. HEVC is marked `hvc1`, copied or encoded, and nothing else is: the value of
    //!    `-tag:v:0`.
    //! 5. The quality becomes a rate factor, about four higher for x265, which is told to keep
    //!    quiet: the values of `-crf:v:0`, `-c:v:0` and `-x265-params:v:0`.
    //!    A hardware encoder of the plan gets its own options; VAAPI its device before the input
    //!    and its upload as the last filter: values, positions.
    //! 6. A smaller height, odd sizes and special colours each take a filter, and 10 bits a pixel
    //!    format: the values of `-filter:v:0` and `-pix_fmt:v:0`.
    //! 7. A film without sound gets silence as long as it is; where that is not known (also a
    //!    length of 0 or none at all), the silence ends with the film: the arguments for it.
    //! 8. The sound is put into an order of speakers that AAC has: the value of `-filter:a:0`.
    //! 9. Which track is the default is the plan's, and what else is said about a track is kept;
    //!    languages are the plan's; subtitles keep their own default: the values of
    //!    `-disposition` and `-metadata`.
    //! 10. A relative source or output is refused: error variant.
    //!
    //! `export` (fake FFmpeg)
    //! 11. The finished file gets the name of the target, and nothing else is left; FFmpeg wrote
    //!     it in a folder only this user may enter: returned path, files, lines heard, the name
    //!     that FFmpeg wrote to, the rights of its folder.
    //! 12. A file with that name is kept, and the export gets a number: returned path, contents.
    //! 13. It is replaced when the user said so: returned path, contents.
    //! 14. A failing FFmpeg, one that writes nothing, and a cancelled one leave nothing, and what
    //!     was there stays: result, files.
    //! 15. A source is never replaced, also not through a link to it, nor under another letter
    //!     case or a hard link: error variant, contents.
    //! 16. A cancelled token runs nothing: result, files.
    //! 17. Four exports to the same name at once all get one of their own: files.
    //! 18. An FFmpeg that goes on well past the length of the film is stopped and has failed,
    //!     and leaves nothing: error variant, `reason`, files.
    //! 19. A relative source runs nothing and leaves nothing; a folder that is not there is an
    //!     I/O error: error variants, files.
    //! 20. When FFmpeg fails with a hardware encoder, the export runs again with the software one
    //!     and says so; software that fails is not tried again: `Exported`, the arguments of the
    //!     second run, error variant, files.

    use super::*;
    use vc_core::export::{plan, Capabilities, Choices, StreamChoice};
    use vc_core::media::{AudioProps, VideoProps};

    fn absolute(path: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!("C:{}", path.replace('/', "\\")))
        } else {
            PathBuf::from(path)
        }
    }

    fn file_arg(path: &str) -> String {
        format!("file:{}", absolute(path).to_str().unwrap())
    }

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

    fn props() -> VideoProps {
        VideoProps {
            width: 1920,
            height: 1080,
            pixel_format: Some("yuv420p".to_owned()),
            frame_rate: None,
            bit_depth: Some(8),
            color_transfer: None,
            color_primaries: None,
            color_space: None,
            cover_art: false,
        }
    }

    fn video(index: u32, codec: &str) -> Stream {
        Stream {
            video: Some(props()),
            ..stream(index, StreamKind::Video, codec)
        }
    }

    fn cover(index: u32) -> Stream {
        Stream {
            dispositions: vec!["attached_pic".to_owned()],
            video: Some(VideoProps {
                cover_art: true,
                ..props()
            }),
            ..stream(index, StreamKind::Video, "mjpeg")
        }
    }

    fn audio(index: u32, codec: &str, channels: u32) -> Stream {
        Stream {
            audio: Some(AudioProps {
                channels: Some(channels),
                channel_layout: None,
                sample_rate: Some(48_000),
            }),
            ..stream(index, StreamKind::Audio, codec)
        }
    }

    fn media(streams: Vec<Stream>) -> MediaInfo {
        MediaInfo {
            container: "matroska,webm".to_owned(),
            container_name: None,
            start_time: None,
            duration: Some(90.5),
            size: None,
            bit_rate: None,
            streams,
            tags: Vec::new(),
            chapters: Vec::new(),
            mp4_layout: None,
            left_out: None,
        }
    }

    /// Software only, as on a computer without hardware that passed its test.
    const SOFTWARE: Capabilities = Capabilities {
        x265: true,
        hardware_h264: None,
        hardware_hevc: None,
        preferred: None,
    };

    fn planned(media: &MediaInfo, choices: &Choices) -> ExportPlan {
        plan(Path::new("film.mkv"), media, choices, SOFTWARE).unwrap()
    }

    fn args_for(media: &MediaInfo, choices: &Choices) -> Vec<String> {
        export_args(
            &absolute("/videos/film.mkv"),
            media,
            &planned(media, choices),
            &absolute("/videos/film.part"),
            false,
        )
        .unwrap()
    }

    fn args_of(streams: Vec<Stream>) -> Vec<String> {
        args_for(&media(streams), &Choices::default())
    }

    /// The values of every option `name`, in order.
    fn values<'a>(args: &'a [String], name: &str) -> Vec<&'a str> {
        args.windows(2)
            .filter(|pair| pair[0] == name)
            .map(|pair| pair[1].as_str())
            .collect()
    }

    #[test]
    fn a_file_that_needs_another_container_is_copied() {
        let args = args_of(vec![video(0, "h264"), audio(1, "aac", 2)]);

        let (source, out) = (file_arg("/videos/film.mkv"), file_arg("/videos/film.part"));
        #[rustfmt::skip] // one option and its value per line
        let expected = [
            "-hide_banner", "-nostdin", "-v", "error", "-y",
            "-max_alloc", "1073741824",
            "-fflags", "+genpts",
            "-protocol_whitelist", "file",
            "-i", &source,
            "-map", "0:0",
            "-map", "0:1",
            "-map_metadata", "0",
            "-map_chapters", "0",
            "-c:v:0", "copy",
            "-disposition:v:0", "default",
            "-c:a:0", "copy",
            "-disposition:a:0", "default",
            "-max_muxing_queue_size", "4096",
            "-write_tmcd", "0",
            "-movflags", "+faststart",
            "-progress", "pipe:1", "-nostats",
            "-f", "mp4",
            &out,
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn a_film_that_needs_everything_is_encoded() {
        let mut sound = audio(1, "ac3", 6);
        sound.language = Some("deu".to_owned());
        let mut text = stream(2, StreamKind::Subtitle, "subrip");
        text.dispositions = vec!["forced".to_owned()];

        let args = args_of(vec![video(0, "mpeg4"), sound, text]);

        let (source, out) = (file_arg("/videos/film.mkv"), file_arg("/videos/film.part"));
        #[rustfmt::skip] // one option and its value per line
        let expected = [
            "-hide_banner", "-nostdin", "-v", "error", "-y",
            "-max_alloc", "1073741824",
            "-fflags", "+genpts",
            "-protocol_whitelist", "file",
            "-i", &source,
            "-map", "0:0",
            "-map", "0:1",
            "-map", "0:2",
            "-map_metadata", "0",
            "-map_chapters", "0",
            "-c:v:0", "libx264",
            "-preset:v:0", "medium",
            "-crf:v:0", "22",
            "-pix_fmt:v:0", "yuv420p",
            "-disposition:v:0", "default",
            "-filter:a:0", "aresample=async=1,aformat=channel_layouts=5.1",
            "-c:a:0", "aac",
            "-b:a:0", "416k",
            "-disposition:a:0", "default",
            "-metadata:s:a:0", "language=deu",
            "-c:s:0", "mov_text",
            "-disposition:s:0", "forced",
            "-max_muxing_queue_size", "4096",
            "-write_tmcd", "0",
            "-movflags", "+faststart",
            "-progress", "pipe:1", "-nostats",
            "-f", "mp4",
            &out,
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn the_film_comes_first_and_dropped_streams_are_left_out() {
        let args = args_of(vec![
            cover(0),
            stream(1, StreamKind::Subtitle, "mov_text"),
            audio(2, "aac", 2),
            stream(3, StreamKind::Subtitle, "hdmv_pgs_subtitle"),
            stream(4, StreamKind::Data, "bin_data"),
            video(5, "h264"),
        ]);

        assert_eq!(values(&args, "-map"), ["0:5", "0:0", "0:2", "0:1"]);
        assert_eq!(values(&args, "-c:v:1"), ["copy"]);
        assert_eq!(values(&args, "-disposition:v:1"), ["attached_pic"]);
        assert_eq!(values(&args, "-c:s:0"), ["copy"]);
    }

    #[test]
    fn hevc_is_marked_hvc1() {
        let to_hevc = Choices {
            streams: [(0, StreamChoice::Encode)].into(),
            video_codec: Some(VideoCodec::Hevc),
            ..Choices::default()
        };
        for (codec, choices, marked) in [
            ("hevc", Choices::default(), true),
            ("h264", to_hevc, true),
            ("h264", Choices::default(), false),
            ("mpeg4", Choices::default(), false),
        ] {
            let film = media(vec![video(0, codec), audio(1, "aac", 2)]);
            let args = args_for(&film, &choices);
            let expected: &[&str] = if marked { &["hvc1"] } else { &[] };
            assert_eq!(values(&args, "-tag:v:0"), expected, "{codec}");
        }
    }

    #[test]
    fn the_quality_becomes_a_rate_factor() {
        for (quality, encoder, expected) in [
            (0, Encoder::Libx264, "35"),
            (65, Encoder::Libx264, "22"),
            (100, Encoder::Libx264, "15"),
            (0, Encoder::Libx265, "39"),
            (65, Encoder::Libx265, "26"),
        ] {
            let choices = Choices {
                encoder: Some(encoder),
                quality: Some(quality),
                ..Choices::default()
            };
            let film = media(vec![video(0, "mpeg4"), audio(1, "aac", 2)]);
            let args = args_for(&film, &choices);
            assert_eq!(values(&args, "-crf:v:0"), [expected], "{quality}");
            assert_eq!(values(&args, "-c:v:0"), [encoder.name()]);
            let quiet: &[&str] = if encoder == Encoder::Libx265 {
                &["log-level=error"]
            } else {
                &[]
            };
            assert_eq!(values(&args, "-x265-params:v:0"), quiet);
        }
    }

    #[test]
    fn a_hardware_encoder_gets_its_own_options() {
        let film = media(vec![video(0, "mpeg4"), audio(1, "aac", 2)]);
        let with = |hardware_h264| {
            let capabilities = Capabilities {
                hardware_h264: Some(hardware_h264),
                ..SOFTWARE
            };
            let plan = plan(
                Path::new("film.mkv"),
                &film,
                &Choices::default(),
                capabilities,
            )
            .unwrap();
            let out = absolute("/videos/film.part");
            export_args(&absolute("/videos/film.mkv"), &film, &plan, &out, false).unwrap()
        };

        let toolbox = with(Encoder::H264VideoToolbox);
        assert_eq!(values(&toolbox, "-c:v:0"), ["h264_videotoolbox"]);
        assert_eq!(values(&toolbox, "-q:v:0"), ["65"]);
        assert_eq!(values(&toolbox, "-crf:v:0"), Vec::<&str>::new());
        let vaapi = with(Encoder::H264Vaapi);
        // The device is named before the input, and the pictures are uploaded last.
        let device = vaapi.iter().position(|arg| arg == "-vaapi_device").unwrap();
        let input = vaapi.iter().position(|arg| arg == "-i").unwrap();
        assert!(device < input, "{vaapi:?}");
        assert_eq!(values(&vaapi, "-filter:v:0"), ["format=nv12,hwupload"]);
        assert_eq!(values(&vaapi, "-qp:v:0"), ["22"]);
    }

    #[test]
    fn size_and_colours_take_filters() {
        let film = |change: fn(&mut VideoProps)| {
            let mut stream = video(0, "vp9");
            change(stream.video.as_mut().unwrap());
            media(vec![stream, audio(1, "aac", 2)])
        };
        let plain = film(|_| {});
        let odd = film(|props| props.width = 1919);
        let hdr = film(|props| {
            props.color_transfer = Some("smpte2084".to_owned());
            props.color_primaries = Some("bt2020".to_owned());
            props.bit_depth = Some(10);
        });
        let default = Choices::default();
        let small_h264 = Choices {
            encoder: Some(Encoder::Libx264),
            max_height: Some(720),
            ..Choices::default()
        };
        let filter =
            |media: &MediaInfo, choices| values(&args_for(media, choices), "-filter:v:0").join(" ");
        let pixels = |media: &MediaInfo, choices| {
            values(&args_for(media, choices), "-pix_fmt:v:0").join(" ")
        };

        assert_eq!(filter(&plain, &default), "");
        assert_eq!(filter(&plain, &small_h264), "scale=-2:720");
        assert_eq!(filter(&odd, &default), "scale=trunc(iw/2)*2:trunc(ih/2)*2");
        let colors = "colorspace=all=bt709:ispace=bt2020ncl:iprimaries=bt2020:itrc=bt2020-10";
        assert_eq!(filter(&hdr, &small_h264), format!("scale=-2:720,{colors}"));
        assert_eq!(pixels(&hdr, &small_h264), "yuv420p");
        // HEVC keeps the colours.
        assert_eq!(filter(&hdr, &default), "");
        assert_eq!(pixels(&hdr, &default), "yuv420p10le");
    }

    #[test]
    fn a_film_without_sound_gets_silence() {
        let mut silent = media(vec![video(0, "h264")]);
        let args = args_for(&silent, &Choices::default());
        assert_eq!(values(&args, "-t"), ["90.500"]);
        assert_eq!(
            values(&args, "-i")[1],
            "anullsrc=channel_layout=stereo:sample_rate=48000"
        );
        assert_eq!(values(&args, "-map"), ["0:0", "1:a"]);
        assert_eq!(values(&args, "-c:a:0"), ["aac"]);
        assert_eq!(values(&args, "-disposition:a:0"), ["default"]);
        assert!(!args.contains(&"-shortest".to_owned()));

        for unknown in [None, Some(0.0), Some(f64::NAN)] {
            silent.duration = unknown;
            let args = args_for(&silent, &Choices::default());
            assert!(values(&args, "-t").is_empty(), "{unknown:?}");
            assert!(args.contains(&"-shortest".to_owned()), "{unknown:?}");
        }
    }

    #[test]
    fn sound_gets_an_order_of_speakers_that_aac_has() {
        for (channels, layout) in [
            (1, "mono"),
            (2, "stereo"),
            (3, "3.0"),
            (4, "4.0"),
            (5, "5.0"),
            (6, "5.1"),
            (8, "5.1"),
        ] {
            let args = args_of(vec![video(0, "h264"), audio(1, "ac3", channels)]);
            assert_eq!(
                values(&args, "-filter:a:0"),
                [format!(
                    "aresample=async=1,aformat=channel_layouts={layout}"
                )]
            );
        }
    }

    #[test]
    fn the_plan_says_the_default_and_the_languages() {
        let mut comment = audio(1, "aac", 2);
        comment.dispositions = vec!["default".to_owned(), "comment".to_owned()];
        let film = media(vec![video(0, "h264"), comment, audio(2, "aac", 2)]);
        let choices = Choices {
            default_audio: Some(2),
            languages: [(2, "eng".to_owned())].into(),
            ..Choices::default()
        };

        let args = args_for(&film, &choices);

        assert_eq!(values(&args, "-disposition:a:0"), ["comment"]);
        assert_eq!(values(&args, "-disposition:a:1"), ["default"]);
        assert!(values(&args, "-metadata:s:a:0").is_empty());
        assert_eq!(values(&args, "-metadata:s:a:1"), ["language=eng"]);

        // Neither the default nor anything else.
        let args = args_of(vec![
            video(0, "h264"),
            audio(1, "aac", 2),
            audio(2, "aac", 2),
        ]);
        assert_eq!(values(&args, "-disposition:a:1"), ["0"]);

        let mut text = stream(2, StreamKind::Subtitle, "mov_text");
        text.dispositions = vec!["default".to_owned(), "hearing_impaired".to_owned()];
        text.language = Some("fra".to_owned());
        let args = args_of(vec![video(0, "h264"), audio(1, "aac", 2), text]);
        assert_eq!(
            values(&args, "-disposition:s:0"),
            ["default+hearing_impaired"]
        );
        assert_eq!(values(&args, "-metadata:s:s:0"), ["language=fra"]);
    }

    #[test]
    fn relative_paths_are_refused() {
        let film = media(vec![video(0, "h264"), audio(1, "aac", 2)]);
        let plan = planned(&film, &Choices::default());
        let full = absolute("/videos/film.mkv");
        let relative = Path::new("film.mkv");

        for (source, out) in [(relative, full.as_path()), (full.as_path(), relative)] {
            let error = export_args(source, &film, &plan, out, false).unwrap_err();
            assert!(
                matches!(error, FfmpegError::InvalidPath { .. }),
                "{error:?}"
            );
        }
    }

    #[cfg(unix)]
    mod export_with_a_fake_ffmpeg {
        use super::*;
        use std::os::unix::fs::{symlink, PermissionsExt};
        use std::thread;
        use std::time::{Duration, Instant};
        use tempfile::TempDir;

        /// Notes, beside the folder for exports, where it wrote and who may enter there.
        const WRITES: &str = "echo \"$out\" > \"$dir/../../wrote\"; \
                              ls -ld \"$dir\" | cut -c1-10 > \"$dir/../../rights\"; \
                              echo out_time_us=500000; echo progress=end; printf new > \"$out\"";
        /// Goes on past the 90.5 s of the film and more.
        const OVERRUNS: &str = "printf partial > \"$out\"; echo out_time_us=200000000; \
                                exec /bin/sleep 30";
        const FAILS: &str = "printf partial > \"$out\"; echo 'Conversion failed!' >&2; exit 1";
        const WRITES_NOTHING: &str = "exit 0";
        const HANGS: &str = "printf partial > \"$out\"; echo progress=continue; exec /bin/sleep 30";

        struct Fake {
            dir: TempDir,
            program: PathBuf,
        }

        impl Fake {
            fn new(act: &str) -> Self {
                let dir = tempfile::tempdir().unwrap();
                let program = dir.path().join("fake-ffmpeg");
                let script = format!(
                    "#!/bin/sh\nfor arg in \"$@\"; do out=\"$arg\"; done\n\
                     out=\"${{out#file:}}\"\ndir=\"${{out%/*}}\"\n{act}\n"
                );
                fs::write(&program, script).unwrap();
                fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
                fs::create_dir(dir.path().join("out")).unwrap();
                fs::write(dir.path().join("film.mkv"), "source").unwrap();
                Self { dir, program }
            }

            fn source(&self) -> PathBuf {
                self.dir.path().join("film.mkv")
            }

            fn out(&self, name: &str) -> PathBuf {
                self.dir.path().join("out").join(name)
            }

            /// Puts a file where the export goes.
            fn with_old_file(self) -> Self {
                fs::write(self.out("film.mp4"), "old").unwrap();
                self
            }

            /// The files in the folder for exports: their names and what they hold.
            fn files(&self) -> Vec<String> {
                let mut files: Vec<String> = fs::read_dir(self.dir.path().join("out"))
                    .unwrap()
                    .map(|entry| entry.unwrap().path())
                    .map(|path| {
                        let name = path.file_name().unwrap().to_string_lossy().into_owned();
                        format!("{name}: {}", fs::read_to_string(&path).unwrap())
                    })
                    .collect();
                files.sort();
                files
            }

            fn export(
                &self,
                replace: bool,
                cancel: &CancelToken,
                on_line: &mut dyn FnMut(&str),
            ) -> Result<Option<PathBuf>, FfmpegError> {
                let target = Target {
                    path: self.out("film.mp4"),
                    replace,
                };
                self.export_from(&self.source(), &target, cancel, on_line)
            }

            fn export_from(
                &self,
                source: &Path,
                target: &Target,
                cancel: &CancelToken,
                on_line: &mut dyn FnMut(&str),
            ) -> Result<Option<PathBuf>, FfmpegError> {
                let film = media(vec![video(0, "h264"), audio(1, "aac", 2)]);
                let plan = planned(&film, &Choices::default());
                self.export_plan(&film, &plan, source, target, cancel, on_line)
                    .map(|done| done.map(|done| done.path))
            }

            fn export_plan(
                &self,
                film: &MediaInfo,
                plan: &ExportPlan,
                source: &Path,
                target: &Target,
                cancel: &CancelToken,
                on_line: &mut dyn FnMut(&str),
            ) -> Result<Option<Exported>, FfmpegError> {
                // The fake writes no film, which a check would refuse.
                let ffmpeg = Ffmpeg {
                    path: &self.program,
                    tone_mapping: false,
                    ffprobe: None,
                    questions: None,
                };
                export(ffmpeg, source, film, plan, target, cancel, on_line)
            }

            /// Exports a film that is encoded with `encoder`.
            fn encode_with(&self, encoder: Encoder) -> Result<Option<Exported>, FfmpegError> {
                let film = media(vec![video(0, "mpeg4"), audio(1, "aac", 2)]);
                let choices = Choices {
                    encoder: Some(encoder),
                    ..Choices::default()
                };
                let capabilities = Capabilities {
                    hardware_h264: Some(Encoder::H264VideoToolbox),
                    ..SOFTWARE
                };
                let plan = plan(Path::new("film.mkv"), &film, &choices, capabilities).unwrap();
                let target = Target {
                    path: self.out("film.mp4"),
                    replace: false,
                };
                let cancel = CancelToken::default();
                self.export_plan(&film, &plan, &self.source(), &target, &cancel, &mut |_| {})
            }

            fn run(&self, replace: bool) -> Result<Option<PathBuf>, FfmpegError> {
                self.export(replace, &CancelToken::default(), &mut |_| {})
            }
        }

        #[test]
        fn the_finished_file_gets_its_name() {
            let fake = Fake::new(WRITES);
            let mut lines = Vec::new();

            let path = fake
                .export(false, &CancelToken::default(), &mut |line| {
                    lines.push(line.to_owned());
                })
                .unwrap();

            assert_eq!(path, Some(fake.out("film.mp4")));
            assert_eq!(fake.files(), ["film.mp4: new"]);
            assert_eq!(lines, ["out_time_us=500000", "progress=end"]);
            let wrote = fs::read_to_string(fake.dir.path().join("wrote")).unwrap();
            assert!(wrote.trim().ends_with(".part"), "{wrote}");
            let rights = fs::read_to_string(fake.dir.path().join("rights")).unwrap();
            assert_eq!(rights.trim(), "drwx------");
        }

        #[test]
        fn a_failing_hardware_encoder_is_replaced_by_software() {
            // Fails with VideoToolbox, and writes with any other encoder.
            let act = format!(
                "case \"$*\" in *videotoolbox*) echo 'No device' >&2; exit 1;; esac; \
                 echo \"$*\" > \"$dir/../../args\"; {WRITES}"
            );
            let fake = Fake::new(&act);

            let done = fake
                .encode_with(Encoder::H264VideoToolbox)
                .unwrap()
                .unwrap();

            assert_eq!(
                done,
                Exported {
                    path: fake.out("film.mp4"),
                    instead_of: Some(Encoder::H264VideoToolbox),
                    warnings: Vec::new(),
                }
            );
            assert!(done.note().unwrap().contains("h264_videotoolbox failed"));
            let args = fs::read_to_string(fake.dir.path().join("args")).unwrap();
            assert!(args.contains("-c:v:0 libx264 -preset:v:0 medium"), "{args}");
            assert_eq!(fake.files(), ["film.mp4: new"]);
        }

        #[test]
        fn software_that_fails_is_not_tried_again() {
            // Each run notes its encoder, then fails with what it was.
            let act = "for arg in \"$@\"; do case \"$arg\" in lib*|*_videotoolbox) used=\"$arg\";; esac; done; \
                       echo \"$used\" >> \"$dir/../../runs\"; \
                       echo \"$used failed\" >&2; exit 1";
            let runs = |fake: &Fake| {
                fs::read_to_string(fake.dir.path().join("runs"))
                    .unwrap()
                    .lines()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            };
            let software = Fake::new(act);
            let hardware = Fake::new(act);

            let error = software.encode_with(Encoder::Libx264).unwrap_err();
            let first = hardware.encode_with(Encoder::H264VideoToolbox).unwrap_err();

            assert!(matches!(error, FfmpegError::JobFailed { .. }), "{error:?}");
            assert_eq!(runs(&software), ["libx264"]);
            assert_eq!(runs(&hardware), ["h264_videotoolbox", "libx264"]);
            // The error of the hardware run, which says more than that of software.
            assert!(
                first
                    .detail()
                    .unwrap_or_default()
                    .contains("h264_videotoolbox failed"),
                "{first:?}"
            );
            assert_eq!(hardware.files(), Vec::<String>::new());
        }

        #[test]
        fn an_export_that_goes_on_too_long_is_stopped() {
            let fake = Fake::new(OVERRUNS);
            let start = Instant::now();

            let error = fake.run(false).unwrap_err();

            match error {
                FfmpegError::JobFailed { reason } => assert!(reason.contains("longer"), "{reason}"),
                other => panic!("{other:?}"),
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            assert!(fake.files().is_empty());
        }

        #[test]
        fn a_relative_source_or_a_missing_folder_runs_nothing() {
            let fake = Fake::new(WRITES);
            let cancel = CancelToken::default();
            let target = Target {
                path: fake.out("film.mp4"),
                replace: false,
            };

            let error = fake
                .export_from(Path::new("film.mkv"), &target, &cancel, &mut |_| {})
                .unwrap_err();
            assert!(
                matches!(error, FfmpegError::InvalidPath { .. }),
                "{error:?}"
            );

            let nowhere = Target {
                path: fake.out("missing").join("film.mp4"),
                replace: false,
            };
            let error = fake
                .export_from(&fake.source(), &nowhere, &cancel, &mut |_| {})
                .unwrap_err();
            assert!(matches!(error, FfmpegError::Io { .. }), "{error:?}");

            assert!(fake.files().is_empty());
            assert!(!fake.dir.path().join("wrote").exists());
        }

        #[test]
        fn a_file_with_that_name_is_kept() {
            let fake = Fake::new(WRITES).with_old_file();

            let path = fake.run(false).unwrap();

            assert_eq!(path, Some(fake.out("film (2).mp4")));
            assert_eq!(fake.files(), ["film (2).mp4: new", "film.mp4: old"]);
        }

        #[test]
        fn a_file_is_replaced_when_the_user_said_so() {
            let fake = Fake::new(WRITES).with_old_file();

            let path = fake.run(true).unwrap();

            assert_eq!(path, Some(fake.out("film.mp4")));
            assert_eq!(fake.files(), ["film.mp4: new"]);
        }

        #[test]
        fn a_failed_export_leaves_what_was_there() {
            for act in [FAILS, WRITES_NOTHING] {
                let fake = Fake::new(act).with_old_file();

                let error = fake.run(true).unwrap_err();

                assert!(matches!(error, FfmpegError::JobFailed { .. }), "{error:?}");
                assert_eq!(fake.files(), ["film.mp4: old"], "{act}");
            }
        }

        #[test]
        fn a_cancelled_export_leaves_what_was_there() {
            let fake = Fake::new(HANGS).with_old_file();
            let cancel = CancelToken::default();
            let mut cancelled = None;

            let result = fake.export(true, &cancel, &mut |_| {
                cancel.cancel();
                cancelled = Some(Instant::now());
            });

            assert!(matches!(result, Ok(None)), "{result:?}");
            let cancelled = cancelled.expect("FFmpeg said something");
            assert!(cancelled.elapsed() < Duration::from_secs(10));
            assert_eq!(fake.files(), ["film.mp4: old"]);
        }

        #[test]
        fn exports_at_the_same_time_do_not_meet() {
            let fake = Fake::new(WRITES);

            thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| fake.run(false).unwrap());
                }
            });

            let expected = [
                "film (2).mp4: new",
                "film (3).mp4: new",
                "film (4).mp4: new",
                "film.mp4: new",
            ];
            assert_eq!(fake.files(), expected);
        }

        #[test]
        fn a_source_is_never_replaced() {
            let fake = Fake::new(WRITES);
            symlink(fake.source(), fake.out("film.mp4")).unwrap();

            let error = fake.run(true).unwrap_err();

            assert!(matches!(error, FfmpegError::Io { .. }), "{error:?}");
            assert_eq!(fs::read_to_string(fake.source()).unwrap(), "source");
            assert_eq!(fake.files(), ["film.mp4: source"]);
        }

        #[test]
        fn a_source_is_never_replaced_under_another_spelling_or_name() {
            let fake = Fake::new(WRITES);
            let source = fake.out("Film.mp4");
            fs::write(&source, "source").unwrap();
            let alias = fake.out("film.MP4");
            // A folder that tells letter cases apart has no second spelling: a hard link stands
            // in for one (also a name that leads to the source).
            if !alias.exists() {
                fs::hard_link(&source, &alias).unwrap();
            }
            let target = Target {
                path: alias,
                replace: true,
            };

            let error = fake
                .export_from(&source, &target, &CancelToken::default(), &mut |_| {})
                .unwrap_err();

            assert!(matches!(error, FfmpegError::Io { .. }), "{error:?}");
            assert_eq!(fs::read_to_string(&source).unwrap(), "source");
        }

        #[test]
        fn a_cancelled_export_does_not_start() {
            let fake = Fake::new(WRITES);
            let cancel = CancelToken::default();
            cancel.cancel();

            let result = fake.export(false, &cancel, &mut |_| {});

            assert!(matches!(result, Ok(None)), "{result:?}");
            assert!(fake.files().is_empty());
        }
    }
}
