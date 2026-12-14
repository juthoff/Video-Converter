//! Makes the preview proxy: a small H.264/AAC MP4 of a file the webview cannot play itself.
//!
//! The proxy is only ever looked at. Exports are made from the source, which is only read here.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use vc_core::media::{MediaInfo, VideoProps};
use vc_core::preview::{proxy_height, proxy_max_bytes, proxy_max_duration};

use crate::cache;
use crate::error::FfmpegError;
use crate::input::{file_argument, input_arguments};
use crate::job::{self, CancelToken, JobEnd, Priority};
use crate::locate::Toolchain;
use crate::progress;
use crate::run::Questions;

/// The most memory, in bytes, that FFmpeg may ask for at once. The picture of an 8K video fits.
const MAX_ALLOC: u32 = 256 * 1024 * 1024;

/// Four times [`PROXY_MAX_HEIGHT`](vc_core::preview::PROXY_MAX_HEIGHT): no film is that wide.
const PROXY_MAX_WIDTH: u32 = 2160;

/// The filters that turn HDR or wide-gamut video into normal video (BT.709), if it needs any:
/// 8 bits hold neither, and not every webview shows them right.
pub(crate) fn to_normal_colors(video: Option<&VideoProps>, tone_mapping: bool) -> Option<String> {
    let video = video?;
    let rgb = is_rgb(video);
    let bt709 = video.color_space.as_deref() == Some("bt709");
    match video.color_transfer.as_deref() {
        // `tonemap` works on light and not on its encoded form, hence a step before it and one
        // after. `zscale` is told what it gets, since it fails for a file that says only a part.
        // The matrix is the source's own (#130); any it does not name, or that `zscale` cannot
        // read with PQ or HLG (`bt2020c`, ICtCp), is taken for the usual `bt2020nc`.
        Some(transfer) if video.is_hdr() && tone_mapping => {
            let matrix = if rgb {
                "gbr"
            } else if bt709 {
                "bt709"
            } else {
                "bt2020nc"
            };
            Some(format!(
                "zscale=tin={transfer}:pin=bt2020:min={matrix}:t=linear:npl=100,format=gbrpf32le,\
                 zscale=p=bt709,tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv"
            ))
        }
        // `colorspace` takes YUV only; FFmpeg's own conversion of RGB in front of it gets the
        // colours wrong, so RGB is left as it is.
        _ if rgb => None,
        // The colours are right, but HDR stays flat: that takes `zscale`, which not every FFmpeg
        // has. `colorspace` reads no constant luminance either.
        _ if video.is_hdr() || video.has_wide_gamut() => {
            let matrix = if bt709 { "bt709" } else { "bt2020ncl" };
            Some(format!(
                "colorspace=all=bt709:ispace={matrix}:iprimaries=bt2020:itrc=bt2020-10"
            ))
        }
        _ => None,
    }
}

/// The filter that must come before any scaling, if the source needs one: `scale` cannot read
/// constant luminance (`bt2020c`), so such a source is said to be `bt2020nc`, the nearest matrix
/// FFmpeg's filters know. Its colours are then a little off, but it gets a preview (#130).
pub(crate) fn before_scaling(video: Option<&VideoProps>) -> Option<&'static str> {
    let video = video?;
    (video.color_space.as_deref() == Some("bt2020c")).then_some("setparams=colorspace=bt2020nc")
}

/// Whether the picture is stored as RGB rather than YUV, as its pixel format or matrix says.
fn is_rgb(video: &VideoProps) -> bool {
    video.color_space.as_deref() == Some("gbr")
        || video
            .pixel_format
            .as_deref()
            .is_some_and(|format| format.starts_with("gbr"))
}

/// How long after FFmpeg's zero the main video starts, in seconds, if it does. The player counts
/// from the first picture, so the proxy has to as well.
fn video_lead(media: &MediaInfo) -> Option<f64> {
    let video = media.main_video()?.start_time?;
    // EXTERNAL: FFmpeg counts from the start of the file. In transport and program streams, whose
    // times may jump, it counts from the first of the streams that it was asked for.
    let jumps = |name| matches!(name, "mpegts" | "mpeg");
    let zero = if media.container.split(',').any(jumps) {
        let audio = media.main_audio().and_then(|audio| audio.start_time);
        audio.map_or(video, |audio| audio.min(video))
    } else {
        media.start_time?
    };
    Some(video - zero).filter(|lead| *lead > 0.0)
}

/// The arguments that write the proxy of `source` to `out`.
///
/// Only the main video and the main audio are taken; subtitles, further tracks, cover art,
/// tags and chapters stay behind, since the proxy is for looking, not for keeping.
///
/// `tone_mapping` says whether this FFmpeg can turn HDR video into normal video.
pub fn proxy_args(
    source: &Path,
    media: &MediaInfo,
    out: &Path,
    tone_mapping: bool,
) -> Result<Vec<String>, FfmpegError> {
    let source = input_arguments(source)?;
    let out = file_argument(out)?;
    let video = media.main_video();
    let audio = media.main_audio();
    // INVARIANT: picture and sound are moved by the same time, or they come apart.
    let lead = video_lead(media).map(|seconds| format!("{seconds:.6}"));

    // `-y`: `build` has created the file already, which FFmpeg writes over without a question.
    let mut args: Vec<String> = ["-hide_banner", "-nostdin", "-v", "error", "-y"]
        .map(str::to_owned)
        .into();
    // `aresample` below makes the silence for a whole gap at once, which takes gigabytes for an
    // hour. With this much it fills about ten minutes of one, and the sound then comes too early.
    args.extend(["-max_alloc".to_owned(), MAX_ALLOC.to_string()]);
    args.extend(source);
    for stream in [video, audio].into_iter().flatten() {
        args.extend(["-map".to_owned(), format!("0:{}", stream.index)]);
    }
    let mut add = |words: &[&str]| args.extend(words.iter().map(|word| (*word).to_owned()));
    add(&["-sn", "-dn", "-map_metadata", "-1", "-map_chapters", "-1"]);
    // INVARIANT: the proxy must itself pass `vc_core::preview::playback` (H.264, `yuv420p`,
    // AAC, MP4), or the webview cannot play it either. Change the two together (ADR 0009).
    match video {
        Some(video) => {
            let height = proxy_height(video.video.as_ref().map_or(0, |props| props.height));
            // The width follows the height, as an even number, which 4:2:0 needs. It has a limit of
            // its own, since every frame may have another shape.
            let scale = format!(
                "scale=w={PROXY_MAX_WIDTH}:h={height}:\
                 force_original_aspect_ratio=decrease:force_divisible_by=2"
            );
            let filters: Vec<String> = lead
                .as_ref()
                .map(|lead| format!("setpts=PTS-round({lead}/TB)"))
                .into_iter()
                .chain(before_scaling(video.video.as_ref()).map(str::to_owned))
                .chain([scale])
                // After the scaling: fewer pixels to convert.
                .chain(to_normal_colors(video.video.as_ref(), tone_mapping))
                .collect();
            add(&["-c:v", "libx264", "-preset", "veryfast", "-crf", "28"]);
            // Until the first sound comes, FFmpeg keeps the encoded picture in memory, where
            // `-fs` does not count it. This bounds how much that is per second.
            add(&["-maxrate", "4M", "-bufsize", "8M"]);
            add(&["-vf", &filters.join(","), "-pix_fmt", "yuv420p"]);
            // INVARIANT: `-g 12` and `-fps_mode passthrough` are what make the timecode true.
            // Passthrough keeps every frame of the source with its own time, so frame N of the
            // proxy is frame N of the source; the short distance between keyframes lets the
            // webview land on the exact frame it is sent to without decoding seconds of video.
            // `-fps_mode` exists from FFmpeg 5.1 on (`-vsync` before); `MIN_VERSION` is above it.
            add(&["-g", "12", "-fps_mode", "passthrough"]);
        }
        None => add(&["-vn"]),
    }
    match audio {
        Some(_) => {
            // Where the source has no sound for a while, silence is put in: not every player
            // would wait, and then the sound would come too early from there on.
            let filters = match &lead {
                Some(lead) => {
                    format!("atrim=start={lead},asetpts=PTS-round({lead}/TB),aresample=async=1")
                }
                None => "aresample=async=1".to_owned(),
            };
            add(&["-af", &filters, "-c:a", "aac", "-ac", "2", "-b:a", "128k"]);
        }
        None => add(&["-an"]),
    }
    // `+faststart` puts the index first, so the webview can seek without reading to the end.
    // `-progress pipe:1` prints the lines `build` reads with `progress::out_time` on stdout;
    // `-nostats` and `-v error` keep stderr for the reason of a failure alone.
    add(&["-movflags", "+faststart", "-progress", "pipe:1", "-nostats"]);
    // FFmpeg ends well when it reaches this length or size; `build` takes it for the failure it is.
    // INVARIANT: more than the length at which `build` gives up, or a proxy that was cut off here
    // would pass for a whole one. `build` cannot do without: FFmpeg says nothing about its
    // progress until the first sound comes.
    let max_duration = format!("{:.3}", proxy_max_duration(media.duration) + 1.0);
    add(&["-t", &max_duration]);
    let max_bytes = proxy_max_bytes(media.duration).to_string();
    // The format is named because the part file's name does not end in `.mp4`.
    add(&["-fs", &max_bytes, "-f", "mp4"]);
    args.push(out);
    Ok(args)
}

/// The FFmpeg that makes a proxy or an export.
#[derive(Debug, Clone, Copy)]
pub struct Ffmpeg<'a> {
    pub path: &'a Path,
    /// See [`crate::locate::Toolchain::tone_mapping`].
    pub tone_mapping: bool,
    /// The ffprobe that checks a finished export. `None` checks nothing: only for tests whose
    /// FFmpeg writes no real film. Taken from the [`Toolchain`], it is always there.
    pub ffprobe: Option<&'a Path>,
    /// Where the app keeps the short questions it asks, so that they end when it exits. `None`:
    /// a list of their own.
    pub questions: Option<&'a Questions>,
}

impl<'a> From<&'a Toolchain> for Ffmpeg<'a> {
    fn from(toolchain: &'a Toolchain) -> Self {
        Self {
            path: &toolchain.ffmpeg.path,
            tone_mapping: toolchain.tone_mapping,
            ffprobe: Some(&toolchain.ffprobe.path),
            questions: None,
        }
    }
}

/// The file that says which source the proxy `out` was made from. It is put there last, so it
/// also says that the proxy is whole.
fn mark_file(out: &Path) -> PathBuf {
    out.with_added_extension("source")
}

/// Whether `out` is a proxy that an earlier [`build`] made from the file that `stamp` says.
pub fn is_cached(out: &Path, stamp: &str) -> bool {
    out.parent().is_some_and(cache::is_folder)
        && cache::is_file(out)
        && cache::read_text(&mark_file(out)).as_deref() == Some(stamp)
}

/// Makes the proxy of `source` at `out` and returns `out`, or `None` when `cancel` was set.
///
/// `stamp` is one line that says which file `source` is ([`vc_core::preview::source_stamp`]),
/// for [`is_cached`]. `on_progress` hears how far the work is, from 0 to 1, as long as the length
/// of the file is known. The proxy is written beside `out` and renamed when it is whole;
/// whatever happens, no part file is left behind.
///
/// A file that turns out to hold far more than it says is a [`FfmpegError::JobFailed`]. The
/// build ends itself then, through `cancel`.
pub fn build(
    ffmpeg: Ffmpeg,
    source: &Path,
    media: &MediaInfo,
    out: &Path,
    stamp: &str,
    cancel: &CancelToken,
    on_progress: &mut dyn FnMut(f64),
) -> Result<Option<PathBuf>, FfmpegError> {
    if cancel.is_cancelled() {
        return Ok(None);
    }
    let io_error = |context: String| move |source: io::Error| FfmpegError::Io { context, source };
    // INVARIANT: one build per `out` at a time, since two would write the same part file. The
    // shell's lane of proxies runs one piece after the other, which is what keeps this true.
    let part = out.with_added_extension("part");
    let args = proxy_args(source, media, &part, ffmpeg.tone_mapping)?;
    if let Some(folder) = out.parent() {
        // Its own: this folder, and the app's cache folder it lies in.
        cache::create_folder(folder, 2)
            .map_err(io_error(format!("Could not create {}", folder.display())))?;
    }
    // FFmpeg has to open the file by itself: an MP4 is not written from start to end. It gets
    // one that is already there, so that it does not follow a link planted in its place.
    cache::new_file(&part).map_err(io_error(format!("Could not create {}", part.display())))?;
    let max_duration = proxy_max_duration(media.duration);
    let mut too_long = false;
    let mut last = None;
    let mut on_line = |line: &str| {
        let Some(time) = progress::out_time(line) else {
            return;
        };
        if time > max_duration {
            too_long = true;
            cancel.cancel();
            return;
        }
        let Some(fraction) = progress::fraction(time, media.duration) else {
            return;
        };
        // FFmpeg prints the time under two keys in every block; one report is enough.
        if last != Some(fraction) {
            last = Some(fraction);
            on_progress(fraction);
        }
    };
    let end = job::run_with_output(ffmpeg.path, &args, Priority::Low, cancel, &mut on_line);
    let written = fs::metadata(&part).map_or(0, |file| file.len());
    let failed = |reason: &str| {
        Err(FfmpegError::JobFailed {
            reason: reason.to_owned(),
        })
    };
    let result = match end {
        Ok(_) if too_long => failed("The video is longer than its file says."),
        Ok(JobEnd::Finished) if written >= proxy_max_bytes(media.duration) => {
            failed("The preview became larger than the length of the video allows.")
        }
        Ok(JobEnd::Finished) if written == 0 => failed("FFmpeg ended without writing the preview."),
        // The old mark goes first: it says nothing about the new proxy.
        Ok(JobEnd::Finished) => cache::remove(&mark_file(out))
            .and_then(|()| fs::rename(&part, out))
            .map_err(io_error(format!("Could not write {}", out.display())))
            .and_then(|()| cache::store(&mark_file(out), stamp.as_bytes()))
            .map(|()| Some(out.to_owned())),
        // `run_with_output` sets no time limit, so only a cancel ends a job early.
        Ok(JobEnd::Cancelled | JobEnd::TimedOut) => Ok(None),
        Err(error) => Err(error),
    };
    // After a rename there is nothing to remove, and that is fine.
    let _ = fs::remove_file(&part);
    result
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (no real FFmpeg: `build` runs a fake ffmpeg, a
    //! shell script that logs its arguments and writes, or does not write, its output and some
    //! `-progress` lines, so those scenarios are Unix only; `tests/proxy.rs` runs the real one):
    //!
    //! `proxy_args`
    //! 1. A 1080p source with video at index 0 and audio at index 1 becomes a 540p H.264/AAC MP4
    //!    with faststart that reports its progress on stdout: the whole list.
    //! 2. The maps name the main video and the main audio by their stream index, so cover art,
    //!    a second audio track and subtitles are left out: the `-map` values, in order.
    //! 3. Without audio there is no audio map, and `-an` stands where the audio options were:
    //!    the whole list.
    //! 4. Without video there is no video map, and `-vn` stands where the video options were:
    //!    the whole list.
    //! 5. The scale height is `proxy_height` of the source height: the value after `-vf` for
    //!    2160, 1080, 361 and 180.
    //! 6. A source or output whose name looks like an option is still read and written through
    //!    `file:`: the argument after `-i`, the last argument.
    //! 7. A relative or empty source or output is refused naming it: error variant, `path`.
    //! 8. A source or output that is not UTF-8 is refused (Unix only): error variant, `path`.
    //! 25. A video that starts after FFmpeg's zero is moved there, and the sound by as much; which
    //!     zero that is depends on the container: the values after `-vf` and `-af`.
    //! 26. A video that starts first, or of which that is not known, is not moved: the values
    //!     after `-vf` and `-af`.
    //! 27. PQ and HLG video is tone-mapped by an FFmpeg that can, and else gets normal colours
    //!     only: the value after `-vf`.
    //! 28. BT.2020 video that is not HDR gets normal colours; any other video is left as it is,
    //!     whatever the FFmpeg can do: the value after `-vf`.
    //! 29. Tone mapping reads the source with the matrix it says (`min=`): `bt709` and
    //!     `bt2020nc` as themselves, anything else and none as `bt2020nc` (issue #130): the
    //!     value after `-vf`. (`bt2020c` is covered by the setparams test.)
    //! 30. Tone mapping reads a source stored as RGB as RGB (`min=gbr`), whether its pixel format
    //!     (`gbr…`) or its matrix (`gbr`) says so: the value after `-vf`.
    //! 31. Without tone mapping, `colorspace` reads the source as `bt709` when it says so and as
    //!     `bt2020ncl` otherwise, also for `bt2020c`, which it has no input for: the value after
    //!     `-vf`.
    //! 32. A source stored as RGB gets no `colorspace` filter, which takes only YUV, by its pixel
    //!     format or its matrix: the value after `-vf`.
    //!
    //! `build` (fake ffmpeg)
    //! 9. FFmpeg is run once with `proxy_args` for `<out>.part`, into a folder that is created;
    //!    the part file is renamed to `out`, which is returned: arguments of every run, returned
    //!    value, contents of `out`, `.part` file left.
    //! 10. The `out_time_us` lines FFmpeg prints reach `on_progress` as fractions of the
    //!     duration, in order; other lines and `N/A` do not: fractions received.
    //! 11. With an unknown duration nothing reaches `on_progress`, and the proxy is still made:
    //!     fractions received, returned value.
    //! 12. A failing FFmpeg is a failed job with its complaint, and leaves neither `out` nor the
    //!     part file: error variant, `reason`, files left.
    //! 13. An FFmpeg that exits 0 without writing, or with an empty file, is a failed job and
    //!     leaves nothing: error variant, files left.
    //! 14. A token cancelled while FFmpeg runs gives `Ok(None)` within seconds and leaves
    //!     nothing: result, time from cancel to return, files left.
    //! 15. A token cancelled before the start runs nothing and leaves nothing: `Ok(None)`, runs,
    //!     files left.
    //! 16. An existing `out` is kept when the build fails and replaced when it succeeds:
    //!     contents of `out`.
    //! 17. A fraction repeated in consecutive progress lines is reported once: the same time
    //!     under `out_time_us` and `out_time_ms`, the same time in the next block, and two times
    //!     past the end that both clamp to 1; other lines between them change nothing: fractions
    //!     received.
    //! 23. An FFmpeg that goes on past the length of the file and some more is stopped and has
    //!     failed, and leaves nothing: error variant, time to return, files left, fractions.
    //! 24. A proxy that reached its size limit is not whole: the build has failed and leaves
    //!     nothing: error variant, files left.
    //! 18. A link in the place of the proxy, of its part file or of its mark is replaced, and
    //!     what it leads to is left alone: contents of that file, kinds of the entries.
    //! 19. A folder for proxies that is a link is refused before FFmpeg starts, and so is the
    //!     folder around it: error variant, runs, what is in the linked folder.
    //!
    //! `is_cached` (fake ffmpeg)
    //! 20. A proxy is there for the file it was made from, and for no other one, not before it
    //!     was made, and not once its mark is gone: returned value.
    //! 21. A proxy whose mark, file or folder is a link is not there: returned value.
    //! 22. A build that fails over an older proxy leaves that one there: returned value.

    use super::*;
    use crate::error::FfmpegError;
    // Only the scenarios with a fake ffmpeg use these two, and those are Unix only.
    #[cfg(unix)]
    use crate::job::CancelToken;
    #[cfg(unix)]
    use std::fs;
    use std::path::{Path, PathBuf};
    use vc_core::media::{AudioProps, MediaInfo, Rational, Stream, StreamKind, VideoProps};
    use vc_core::preview::proxy_height;

    /// `path` as an absolute path on this platform: as is, or on drive `C:` on Windows.
    fn absolute(path: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!("C:{}", path.replace('/', "\\")))
        } else {
            PathBuf::from(path)
        }
    }

    /// How the picture of a source of 540 lines or more is scaled.
    const SCALED: &str =
        "scale=w=2160:h=540:force_original_aspect_ratio=decrease:force_divisible_by=2";

    fn file_arg(path: &Path) -> String {
        format!("file:{}", path.to_str().unwrap())
    }

    fn bare(index: u32, kind: StreamKind, codec: &str) -> Stream {
        Stream {
            index,
            kind,
            codec: Some(codec.to_owned()),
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

    fn video(index: u32, height: u32) -> Stream {
        Stream {
            video: Some(VideoProps {
                width: height * 16 / 9,
                height,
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
            ..bare(index, StreamKind::Video, "h264")
        }
    }

    fn cover(index: u32) -> Stream {
        Stream {
            dispositions: vec!["attached_pic".to_owned()],
            video: Some(VideoProps {
                width: 600,
                height: 600,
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
            ..bare(index, StreamKind::Video, "mjpeg")
        }
    }

    fn audio(index: u32, codec: &str) -> Stream {
        Stream {
            audio: Some(AudioProps {
                channels: Some(6),
                channel_layout: Some("5.1(side)".to_owned()),
                sample_rate: Some(48_000),
            }),
            ..bare(index, StreamKind::Audio, codec)
        }
    }

    fn marked_default(mut stream: Stream) -> Stream {
        stream.dispositions.insert(0, "default".to_owned());
        stream
    }

    fn info(streams: Vec<Stream>) -> MediaInfo {
        MediaInfo {
            container: "matroska,webm".to_owned(),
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

    /// A 1080p H.264 film with AC-3 sound, video at index 0 and audio at index 1.
    fn film_1080p() -> MediaInfo {
        info(vec![video(0, 1080), audio(1, "ac3")])
    }

    fn args_for(media: &MediaInfo) -> Vec<String> {
        args_with(media, false)
    }

    /// The arguments for an FFmpeg that can do tone mapping, or one that cannot.
    fn args_with(media: &MediaInfo, tone_mapping: bool) -> Vec<String> {
        proxy_args(
            &absolute("/videos/film.mkv"),
            media,
            &absolute("/cache/proxies/0123456789abcdef.mp4.part"),
            tone_mapping,
        )
        .unwrap_or_else(|error| panic!("{error}"))
    }

    fn position(args: &[String], word: &str) -> usize {
        args.iter()
            .position(|arg| arg == word)
            .unwrap_or_else(|| panic!("{word} missing in {args:?}"))
    }

    fn value_after(args: &[String], word: &str) -> String {
        args[position(args, word) + 1].clone()
    }

    fn maps(args: &[String]) -> Vec<String> {
        args.windows(2)
            .filter(|pair| pair[0] == "-map")
            .map(|pair| pair[1].clone())
            .collect()
    }

    // ----- proxy_args -----

    #[test]
    fn a_1080p_source_becomes_a_540p_h264_aac_mp4_that_reports_its_progress() {
        let source = absolute("/videos/film.mkv");
        let out = absolute("/cache/proxies/0123456789abcdef.mp4.part");

        let args = proxy_args(&source, &film_1080p(), &out, false).unwrap();

        let input = file_arg(&source);
        let output = file_arg(&out);
        #[rustfmt::skip] // one option and its value per line
        let expected = [
            "-hide_banner",
            "-nostdin",
            "-v", "error",
            "-y",
            "-max_alloc", "268435456",
            "-protocol_whitelist", "file",
            "-i", &input,
            "-map", "0:0",
            "-map", "0:1",
            "-sn",
            "-dn",
            "-map_metadata", "-1",
            "-map_chapters", "-1",
            "-c:v", "libx264",
            "-preset", "veryfast",
            "-crf", "28",
            "-maxrate", "4M",
            "-bufsize", "8M",
            "-vf", SCALED,
            "-pix_fmt", "yuv420p",
            "-g", "12",
            "-fps_mode", "passthrough",
            "-af", "aresample=async=1",
            "-c:a", "aac",
            "-ac", "2",
            "-b:a", "128k",
            "-movflags", "+faststart",
            "-progress", "pipe:1",
            "-nostats",
            "-t", "8.200",
            "-fs", "67108864",
            "-f", "mp4",
            &output,
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn the_maps_name_the_main_video_and_the_main_audio_by_their_index() {
        let mut subtitle = bare(5, StreamKind::Subtitle, "subrip");
        subtitle.dispositions = vec!["default".to_owned()];
        let media = info(vec![
            marked_default(cover(0)),
            audio(1, "aac"),
            marked_default(audio(2, "ac3")),
            video(3, 1080),
            video(4, 720),
            subtitle,
        ]);

        let args = args_for(&media);

        assert_eq!(maps(&args), ["0:3", "0:2"]);
    }

    #[test]
    fn without_audio_there_is_no_audio_map_and_an_replaces_the_audio_options() {
        let source = absolute("/videos/silent.mp4");
        let out = absolute("/cache/proxies/0123456789abcdef.mp4.part");
        let media = info(vec![video(0, 1080)]);

        let args = proxy_args(&source, &media, &out, false).unwrap();

        let input = file_arg(&source);
        let output = file_arg(&out);
        #[rustfmt::skip] // one option and its value per line
        let expected = [
            "-hide_banner",
            "-nostdin",
            "-v", "error",
            "-y",
            "-max_alloc", "268435456",
            "-protocol_whitelist", "file",
            "-i", &input,
            "-map", "0:0",
            "-sn",
            "-dn",
            "-map_metadata", "-1",
            "-map_chapters", "-1",
            "-c:v", "libx264",
            "-preset", "veryfast",
            "-crf", "28",
            "-maxrate", "4M",
            "-bufsize", "8M",
            "-vf", SCALED,
            "-pix_fmt", "yuv420p",
            "-g", "12",
            "-fps_mode", "passthrough",
            "-an",
            "-movflags", "+faststart",
            "-progress", "pipe:1",
            "-nostats",
            "-t", "8.200",
            "-fs", "67108864",
            "-f", "mp4",
            &output,
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn without_video_there_is_no_video_map_and_vn_replaces_the_video_options() {
        let source = absolute("/music/song.mka");
        let out = absolute("/cache/proxies/0123456789abcdef.mp4.part");
        // Cover art is no video: the song has none to convert.
        let media = info(vec![audio(0, "ac3"), cover(1)]);

        let args = proxy_args(&source, &media, &out, false).unwrap();

        let input = file_arg(&source);
        let output = file_arg(&out);
        #[rustfmt::skip] // one option and its value per line
        let expected = [
            "-hide_banner",
            "-nostdin",
            "-v", "error",
            "-y",
            "-max_alloc", "268435456",
            "-protocol_whitelist", "file",
            "-i", &input,
            "-map", "0:0",
            "-sn",
            "-dn",
            "-map_metadata", "-1",
            "-map_chapters", "-1",
            "-vn",
            "-af", "aresample=async=1",
            "-c:a", "aac",
            "-ac", "2",
            "-b:a", "128k",
            "-movflags", "+faststart",
            "-progress", "pipe:1",
            "-nostats",
            "-t", "8.200",
            "-fs", "67108864",
            "-f", "mp4",
            &output,
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn the_scale_height_is_the_proxy_height_of_the_source() {
        for height in [2160, 1080, 361, 180] {
            let media = info(vec![video(0, height), audio(1, "ac3")]);

            let args = args_for(&media);

            assert_eq!(
                value_after(&args, "-vf"),
                SCALED.replace("540", &proxy_height(height).to_string()),
                "{height}"
            );
        }
        // The premise: the heights above are not all the same.
        assert_eq!(proxy_height(361), 360);
        assert_eq!(proxy_height(2160), 540);
    }

    /// A film in `container` whose streams start at these times, in seconds: the file, the video,
    /// the audio.
    fn starting(container: &str, file: f64, video: f64, audio: f64) -> MediaInfo {
        let mut film = film_1080p();
        film.container = container.to_owned();
        film.start_time = Some(file);
        film.streams[0].start_time = Some(video);
        film.streams[1].start_time = Some(audio);
        film
    }

    #[test]
    fn a_video_that_starts_after_the_sound_is_moved_to_zero_with_it() {
        for (film, lead) in [
            (starting("matroska,webm", 0.0, 0.52, 0.0), "0.520000"),
            (starting("mpegts", 11.4, 11.4232, 11.4), "0.023200"),
            // FFmpeg counts from the start of the file, whatever stream that is of.
            (starting("matroska,webm", 1.0, 1.5, 1.5), "0.500000"),
            // FFmpeg counts from the first stream that is taken.
            (starting("mpegts", 10.4, 11.5, 11.4), "0.100000"),
            (starting("mpeg", 0.1, 0.54, 0.5), "0.040000"),
            (starting("matroska,webm", -0.007, 0.0, -0.007), "0.007000"),
        ] {
            let args = args_for(&film);

            assert_eq!(
                value_after(&args, "-vf"),
                format!("setpts=PTS-round({lead}/TB),{SCALED}")
            );
            assert_eq!(
                value_after(&args, "-af"),
                format!("atrim=start={lead},asetpts=PTS-round({lead}/TB),aresample=async=1")
            );
        }
    }

    #[test]
    fn a_video_that_starts_first_or_at_a_time_nobody_knows_stays_where_it_is() {
        let mut unknown_video = starting("matroska,webm", 0.0, 0.5, 0.0);
        unknown_video.streams[0].start_time = None;
        let mut unknown_file = starting("matroska,webm", 0.0, 0.5, 0.0);
        unknown_file.start_time = None;
        let mut unknown_audio = starting("mpegts", 0.0, 0.5, 0.0);
        unknown_audio.streams[1].start_time = None;
        for film in [
            film_1080p(),
            starting("matroska,webm", 3.0, 3.0, 3.5),
            starting("mpegts", 1.0, 3.0, 3.5),
            unknown_video,
            unknown_file,
            unknown_audio,
        ] {
            let args = args_for(&film);

            assert_eq!(value_after(&args, "-vf"), SCALED, "{film:?}");
            assert_eq!(value_after(&args, "-af"), "aresample=async=1", "{film:?}");
        }
    }

    /// A film whose video says this about its colours: transfer and primaries.
    fn colored(transfer: Option<&str>, primaries: Option<&str>) -> MediaInfo {
        let mut film = film_1080p();
        let video = film.streams[0].video.as_mut().unwrap();
        video.color_transfer = transfer.map(str::to_owned);
        video.color_primaries = primaries.map(str::to_owned);
        film
    }

    /// The value after `-vf` for wide-gamut video, and for HDR without tone mapping.
    fn pale_but_right() -> String {
        format!("{SCALED},colorspace=all=bt709:ispace=bt2020ncl:iprimaries=bt2020:itrc=bt2020-10")
    }

    #[test]
    fn hdr_is_tone_mapped_by_an_ffmpeg_that_can() {
        for transfer in ["smpte2084", "arib-std-b67"] {
            for primaries in [Some("bt2020"), None] {
                let film = colored(Some(transfer), primaries);

                assert_eq!(
                    value_after(&args_with(&film, true), "-vf"),
                    format!(
                        "{SCALED},zscale=tin={transfer}:pin=bt2020:min=bt2020nc:t=linear:\
                         npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=hable:desat=0,\
                         zscale=t=bt709:m=bt709:r=tv"
                    )
                );
                assert_eq!(
                    value_after(&args_with(&film, false), "-vf"),
                    pale_but_right()
                );
            }
        }
    }

    #[test]
    fn wide_gamut_becomes_normal_and_normal_stays_as_it_is() {
        for tone_mapping in [true, false] {
            for transfer in [Some("bt2020-10"), Some("bt709"), None] {
                let film = colored(transfer, Some("bt2020"));
                let args = args_with(&film, tone_mapping);
                assert_eq!(value_after(&args, "-vf"), pale_but_right(), "{transfer:?}");
            }
            for film in [
                colored(None, None),
                colored(Some("bt709"), Some("bt709")),
                colored(Some("smpte170m"), Some("smpte170m")),
            ] {
                let args = args_with(&film, tone_mapping);
                assert_eq!(value_after(&args, "-vf"), SCALED, "{film:?}");
            }
        }
    }

    /// `film` with its video stored in the pixel format `pixel_format`.
    fn stored_as(mut film: MediaInfo, pixel_format: &str) -> MediaInfo {
        let video = film.streams[0].video.as_mut().unwrap();
        video.pixel_format = Some(pixel_format.to_owned());
        film
    }

    /// The value after `-vf` when `zscale` reads the source with the matrix `matrix`.
    fn tone_mapped(transfer: &str, matrix: &str) -> String {
        format!(
            "{SCALED},zscale=tin={transfer}:pin=bt2020:min={matrix}:t=linear:npl=100,\
             format=gbrpf32le,zscale=p=bt709,tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv"
        )
    }

    #[test]
    fn hdr_stored_as_rgb_is_tone_mapped_as_rgb() {
        for transfer in ["smpte2084", "arib-std-b67"] {
            for pixel_format in ["gbrp10le", "gbrp", "gbrpf32le"] {
                let film = stored_as(colored(Some(transfer), Some("bt2020")), pixel_format);

                let filters = value_after(&args_with(&film, true), "-vf");

                assert_eq!(filters, tone_mapped(transfer, "gbr"), "{pixel_format}");
            }
        }
    }

    #[test]
    fn rgb_gets_no_colorspace_filter_since_that_takes_only_yuv() {
        for pixel_format in ["gbrp10le", "gbrp"] {
            let hdr = stored_as(colored(Some("smpte2084"), Some("bt2020")), pixel_format);
            let wide = stored_as(colored(Some("bt2020-10"), Some("bt2020")), pixel_format);
            for (film, tone_mapping) in [(hdr, false), (wide.clone(), false), (wide, true)] {
                let filters = value_after(&args_with(&film, tone_mapping), "-vf");

                assert_eq!(filters, SCALED, "{pixel_format}, {tone_mapping}: {film:?}");
            }
        }
    }

    /// `film` with its video saying it is stored with the matrix `matrix`, by ffprobe's name.
    fn in_matrix(mut film: MediaInfo, matrix: Option<&str>) -> MediaInfo {
        let video = film.streams[0].video.as_mut().unwrap();
        video.color_space = matrix.map(str::to_owned);
        film
    }

    /// The value after `-vf` when `colorspace` reads the source with the matrix `ispace`.
    fn normal_colors_from(ispace: &str) -> String {
        format!("{SCALED},colorspace=all=bt709:ispace={ispace}:iprimaries=bt2020:itrc=bt2020-10")
    }

    #[test]
    fn hdr_is_tone_mapped_from_the_matrix_its_source_says() {
        for transfer in ["smpte2084", "arib-std-b67"] {
            for (said, read) in [
                (Some("bt709"), "bt709"),
                (Some("bt2020nc"), "bt2020nc"),
                (Some("unknown"), "bt2020nc"),
                (Some("ictcp"), "bt2020nc"),
                (Some("smpte170m"), "bt2020nc"),
                (None, "bt2020nc"),
            ] {
                let film = in_matrix(colored(Some(transfer), Some("bt2020")), said);

                let filters = value_after(&args_with(&film, true), "-vf");

                assert_eq!(filters, tone_mapped(transfer, read), "{said:?}");
            }
        }
    }

    #[test]
    fn hdr_that_says_it_is_rgb_is_tone_mapped_as_rgb() {
        for transfer in ["smpte2084", "arib-std-b67"] {
            // The matrix says so, or the pixel format does, whatever the matrix says.
            for (pixel_format, said) in [
                ("yuv420p10le", Some("gbr")),
                ("gbrp10le", Some("gbr")),
                ("gbrp10le", Some("bt2020nc")),
                ("gbrp10le", Some("unknown")),
            ] {
                let film = colored(Some(transfer), Some("bt2020"));
                let film = in_matrix(stored_as(film, pixel_format), said);

                let filters = value_after(&args_with(&film, true), "-vf");

                assert_eq!(
                    filters,
                    tone_mapped(transfer, "gbr"),
                    "{pixel_format}, {said:?}"
                );
            }
        }
    }

    /// Neither `scale` nor `colorspace` reads constant luminance, and `zscale` refuses it with PQ
    /// and HLG: a `bt2020c` source is said to be `bt2020nc` before the scaling and read as such.
    #[test]
    fn constant_luminance_is_read_as_the_nearest_matrix_ffmpeg_knows() {
        let constant =
            |transfer| in_matrix(colored(Some(transfer), Some("bt2020")), Some("bt2020c"));
        let before = "setparams=colorspace=bt2020nc";
        for (film, tone_mapping, after) in [
            (
                constant("smpte2084"),
                true,
                tone_mapped("smpte2084", "bt2020nc"),
            ),
            (
                constant("arib-std-b67"),
                true,
                tone_mapped("arib-std-b67", "bt2020nc"),
            ),
            (
                constant("smpte2084"),
                false,
                normal_colors_from("bt2020ncl"),
            ),
            (constant("bt2020-10"), true, normal_colors_from("bt2020ncl")),
        ] {
            let filters = value_after(&args_with(&film, tone_mapping), "-vf");

            assert_eq!(
                filters,
                format!("{before},{after}"),
                "{tone_mapping}: {film:?}"
            );
        }
    }

    #[test]
    fn without_tone_mapping_the_matrix_is_bt709_when_the_source_says_so_and_else_bt2020() {
        let hdr = |matrix| in_matrix(colored(Some("smpte2084"), Some("bt2020")), matrix);
        let wide = |matrix| in_matrix(colored(Some("bt2020-10"), Some("bt2020")), matrix);
        for (said, read) in [
            (Some("bt709"), "bt709"),
            (Some("bt2020nc"), "bt2020ncl"),
            (Some("unknown"), "bt2020ncl"),
            (Some("ictcp"), "bt2020ncl"),
            (None, "bt2020ncl"),
        ] {
            for (film, tone_mapping) in
                [(hdr(said), false), (wide(said), false), (wide(said), true)]
            {
                let filters = value_after(&args_with(&film, tone_mapping), "-vf");

                assert_eq!(
                    filters,
                    normal_colors_from(read),
                    "{said:?}, {tone_mapping}"
                );
            }
        }
    }

    #[test]
    fn a_source_that_says_it_is_rgb_gets_no_colorspace_filter() {
        let hdr = in_matrix(colored(Some("smpte2084"), Some("bt2020")), Some("gbr"));
        let wide = in_matrix(colored(Some("bt2020-10"), Some("bt2020")), Some("gbr"));
        for (film, tone_mapping) in [(hdr, false), (wide.clone(), false), (wide, true)] {
            let filters = value_after(&args_with(&film, tone_mapping), "-vf");

            assert_eq!(filters, SCALED, "{tone_mapping}: {film:?}");
        }
    }

    #[test]
    fn names_that_look_like_options_are_still_files() {
        let source = absolute("/videos/-version.mkv");
        let out = absolute("/cache/-y.mp4.part");

        let args = proxy_args(&source, &film_1080p(), &out, false).unwrap();

        assert_eq!(value_after(&args, "-i"), file_arg(&source));
        assert_eq!(args.last(), Some(&file_arg(&out)));
    }

    #[test]
    fn a_relative_or_empty_path_is_refused_naming_it() {
        let good = absolute("/videos/film.mkv");
        for name in ["film.mkv", "-version", ""] {
            let relative = Path::new(name);

            let as_source =
                proxy_args(relative, &film_1080p(), &good, false).expect_err("relative source");
            let as_output =
                proxy_args(&good, &film_1080p(), relative, false).expect_err("relative output");

            for error in [as_source, as_output] {
                assert!(
                    matches!(&error, FfmpegError::InvalidPath { path } if path == relative),
                    "{name:?}: {error:?}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_utf8_is_refused() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let bad = Path::new(OsStr::from_bytes(b"/videos/\xFFfilm.mkv"));
        let good = Path::new("/cache/proxies/0123456789abcdef.mp4.part");

        let as_source = proxy_args(bad, &film_1080p(), good, false).expect_err("non-UTF-8 source");
        let as_output = proxy_args(good, &film_1080p(), bad, false).expect_err("non-UTF-8 output");

        for error in [as_source, as_output] {
            assert!(
                matches!(&error, FfmpegError::InvalidPath { path } if path == bad),
                "{error:?}"
            );
        }
    }

    // ----- build, with a fake ffmpeg -----

    #[cfg(unix)]
    mod build_with_a_fake_ffmpeg {
        use super::*;
        use std::os::unix::fs::{symlink, PermissionsExt};
        use std::sync::mpsc;
        use std::thread;
        use std::time::{Duration, Instant};
        use tempfile::TempDir;

        /// What the fake writes as the proxy when it writes one.
        const FAKE_MP4: &[u8] = b"fake mp4";

        /// What says which file the proxies are made from.
        const STAMP: &str = "12 34 \"/videos/film.mkv\"";

        /// What a finished build leaves in its folder.
        const FINISHED: [&str; 2] = ["0123456789abcdef.mp4", "0123456789abcdef.mp4.source"];

        /// What the fake does.
        #[derive(Debug, Clone, Copy)]
        enum Act {
            /// Prints `-progress` lines for 0.5, 1 and 1.5 seconds among others, then writes
            /// [`FAKE_MP4`] and exits with 0.
            Write,
            /// Writes part of a file, complains on stderr and exits with 1.
            Fail,
            /// Writes an empty file and exits with 0.
            Empty,
            /// Writes nothing and exits with 0.
            NoFile,
            /// Writes part of a file, prints one progress line and sleeps for 30 seconds.
            Hang,
            /// Prints every time twice, under `out_time_us` and `out_time_ms`, as FFmpeg does,
            /// for 0.5 s (in two blocks), 1 s, 2.5 s and 3 s, then writes [`FAKE_MP4`] and exits
            /// with 0.
            Repeat,
            /// Prints 7 seconds and then 8, writes part of a file and sleeps for 30 seconds.
            Overrun,
            /// Writes 64 MiB, all that the proxy of a film of 2 seconds may take, and exits
            /// with 0.
            Full,
        }

        struct Fake {
            /// Holds everything below; removed when the test ends.
            _dir: TempDir,
            program: PathBuf,
            log: PathBuf,
            source: PathBuf,
            /// Where the proxy goes; its folder does not exist yet.
            out: PathBuf,
        }

        impl Fake {
            fn part(&self) -> PathBuf {
                PathBuf::from(format!("{}.part", self.out.display()))
            }

            /// The names of the files in the proxy folder; none when there is no folder.
            fn files(&self) -> Vec<String> {
                let Ok(entries) = fs::read_dir(self.out.parent().unwrap()) else {
                    return Vec::new();
                };
                let mut names: Vec<String> = entries
                    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                    .collect();
                names.sort();
                names
            }
        }

        fn fake(act: Act) -> Fake {
            let dir = tempfile::tempdir().unwrap();
            let program = dir.path().join("fake-ffmpeg");
            let log = dir.path().join("runs.log");
            let source = dir.path().join("film.mkv");
            fs::write(&source, b"not really a film").unwrap();
            let out = dir
                .path()
                .join("cache")
                .join("proxies")
                .join("0123456789abcdef.mp4");

            let action = match act {
                Act::Write => {
                    "echo frame=12; echo out_time_us=500000; echo progress=continue; \
                     echo out_time_us=1000000; echo out_time_us=N/A; echo out_time=00:00:01.0; \
                     echo out_time_us=1500000; echo progress=end; \
                     printf 'fake mp4' > \"$out\"; exit 0"
                }
                Act::Fail => "printf partial > \"$out\"; echo 'Conversion failed!' >&2; exit 1",
                Act::Empty => ": > \"$out\"; exit 0",
                Act::NoFile => "exit 0",
                Act::Hang => {
                    "printf partial > \"$out\"; echo out_time_us=100000; exec /bin/sleep 30"
                }
                Act::Overrun => {
                    "printf partial > \"$out\"; echo out_time_us=7000000; \
                     echo out_time_us=8000000; exec /bin/sleep 30"
                }
                // A file with a hole, which takes no space.
                Act::Full => "dd if=/dev/null of=\"$out\" bs=1048576 seek=64 2>&1; exit 0",
                Act::Repeat => {
                    "echo frame=12; echo out_time_us=500000; echo out_time_ms=500000; \
                     echo out_time=00:00:00.500000; echo progress=continue; \
                     echo frame=12; echo out_time_us=500000; echo out_time_ms=500000; \
                     echo progress=continue; \
                     echo out_time_us=1000000; echo out_time_ms=1000000; echo progress=continue; \
                     echo out_time_us=2500000; echo out_time_ms=2500000; echo progress=continue; \
                     echo out_time_us=3000000; echo out_time_ms=3000000; echo progress=end; \
                     printf 'fake mp4' > \"$out\"; exit 0"
                }
            };
            let script = format!(
                r#"#!/bin/sh
# A fake ffmpeg: logs its arguments, then acts as the test says.
log='{log}'
for arg in "$@"; do out="$arg"; done
out="${{out#file:}}"
for arg in "$@"; do printf '%s\n' "$arg" >> "$log"; done
echo '--end--' >> "$log"
{action}
"#,
                log = log.display(),
            );
            fs::write(&program, script).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            Fake {
                _dir: dir,
                program,
                log,
                source,
                out,
            }
        }

        fn ffmpeg(program: &Path) -> Ffmpeg<'_> {
            Ffmpeg {
                path: program,
                tone_mapping: false,
                ffprobe: None,
                questions: None,
            }
        }

        /// The arguments of every run the fake logged, in order.
        fn runs(fake: &Fake) -> Vec<Vec<String>> {
            let Ok(text) = fs::read_to_string(&fake.log) else {
                return Vec::new();
            };
            let mut runs = Vec::new();
            let mut current = Vec::new();
            for line in text.lines() {
                if line == "--end--" {
                    runs.push(std::mem::take(&mut current));
                } else {
                    current.push(line.to_owned());
                }
            }
            runs
        }

        type Built = Result<Option<PathBuf>, FfmpegError>;

        /// `build` with the fake, a token nobody cancels, and the fractions it reported.
        fn built(fake: &Fake, media: &MediaInfo) -> (Built, Vec<f64>) {
            let mut fractions = Vec::new();
            let result = build(
                ffmpeg(&fake.program),
                &fake.source,
                media,
                &fake.out,
                STAMP,
                &CancelToken::default(),
                &mut |fraction| fractions.push(fraction),
            );
            (result, fractions)
        }

        fn failure_reason(result: Built) -> String {
            match result {
                Err(FfmpegError::JobFailed { reason }) => reason,
                other => panic!("expected a failed job, got {other:?}"),
            }
        }

        #[test]
        fn ffmpeg_writes_the_part_file_into_a_new_folder_and_it_is_renamed_to_out() {
            let fake = fake(Act::Write);
            assert!(!fake.out.parent().unwrap().exists(), "premise: no folder");
            let media = film_1080p();

            let (result, _) = built(&fake, &media);

            let found = result.unwrap_or_else(|error| panic!("{error}: {:?}", error.detail()));
            assert_eq!(found, Some(fake.out.clone()));
            let expected = proxy_args(&fake.source, &media, &fake.part(), false).unwrap();
            assert_eq!(runs(&fake), vec![expected]);
            assert_eq!(fs::read(&fake.out).unwrap(), FAKE_MP4);
            assert_eq!(fake.files(), FINISHED);
        }

        #[test]
        fn out_time_lines_reach_on_progress_as_fractions_of_the_duration() {
            let fake = fake(Act::Write);

            let (result, fractions) = built(&fake, &film_1080p());

            assert!(matches!(result, Ok(Some(_))), "{result:?}");
            assert_eq!(fractions, [0.25, 0.5, 0.75]);
        }

        #[test]
        fn with_an_unknown_duration_no_progress_is_reported_and_the_proxy_is_made() {
            let fake = fake(Act::Write);
            let media = MediaInfo {
                duration: None,
                ..film_1080p()
            };

            let (result, fractions) = built(&fake, &media);

            assert_eq!(fractions, Vec::<f64>::new());
            assert!(
                matches!(&result, Ok(Some(path)) if *path == fake.out),
                "{result:?}"
            );
        }

        #[test]
        fn a_failing_ffmpeg_is_a_failed_job_and_leaves_nothing() {
            let fake = fake(Act::Fail);

            let (result, _) = built(&fake, &film_1080p());

            assert_eq!(failure_reason(result), "Conversion failed!");
            assert_eq!(fake.files(), Vec::<String>::new());
        }

        #[test]
        fn an_ffmpeg_that_writes_nothing_or_an_empty_file_is_a_failed_job_and_leaves_nothing() {
            for act in [Act::NoFile, Act::Empty] {
                let fake = fake(act);

                let (result, _) = built(&fake, &film_1080p());

                assert!(
                    matches!(result, Err(FfmpegError::JobFailed { .. })),
                    "{act:?}: {result:?}"
                );
                assert_eq!(fake.files(), Vec::<String>::new(), "{act:?}");
            }
        }

        #[test]
        fn a_token_cancelled_while_ffmpeg_runs_gives_nothing_within_seconds_and_leaves_nothing() {
            let fake = fake(Act::Hang);
            let cancel = CancelToken::default();
            let (sender, receiver) = mpsc::channel();
            let (program, source, out, token) = (
                fake.program.clone(),
                fake.source.clone(),
                fake.out.clone(),
                cancel.clone(),
            );
            thread::spawn(move || {
                let media = film_1080p();
                let ffmpeg = ffmpeg(&program);
                let result = build(ffmpeg, &source, &media, &out, STAMP, &token, &mut |_| {});
                let _ = sender.send(result);
            });
            let deadline = Instant::now() + Duration::from_secs(10);
            // The file itself is there before FFmpeg starts.
            while !fs::metadata(fake.part()).is_ok_and(|file| file.len() > 0) {
                assert!(Instant::now() < deadline, "ffmpeg never started writing");
                thread::sleep(Duration::from_millis(10));
            }

            let cancelled_at = Instant::now();
            cancel.cancel();
            let result = receiver
                .recv_timeout(Duration::from_secs(10))
                .expect("build did not return after cancel");

            assert!(matches!(result, Ok(None)), "{result:?}");
            let took = cancelled_at.elapsed();
            assert!(took < Duration::from_secs(3), "took {took:?}");
            assert_eq!(fake.files(), Vec::<String>::new());
        }

        #[test]
        fn a_token_cancelled_before_the_start_runs_nothing_and_leaves_nothing() {
            let fake = fake(Act::Write);
            let cancel = CancelToken::default();
            cancel.cancel();

            let result = build(
                ffmpeg(&fake.program),
                &fake.source,
                &film_1080p(),
                &fake.out,
                STAMP,
                &cancel,
                &mut |_| {},
            );

            assert!(matches!(result, Ok(None)), "{result:?}");
            assert_eq!(runs(&fake), Vec::<Vec<String>>::new(), "ffmpeg ran");
            assert_eq!(fake.files(), Vec::<String>::new());
        }

        #[test]
        fn an_existing_out_is_kept_when_the_build_fails_and_replaced_when_it_succeeds() {
            for (act, expected, files) in [
                (Act::Fail, &b"an older proxy"[..], &FINISHED[..1]),
                (Act::NoFile, &b"an older proxy"[..], &FINISHED[..1]),
                (Act::Write, FAKE_MP4, &FINISHED[..]),
            ] {
                let fake = fake(act);
                fs::create_dir_all(fake.out.parent().unwrap()).unwrap();
                fs::write(&fake.out, b"an older proxy").unwrap();

                let _ = built(&fake, &film_1080p());

                assert_eq!(fs::read(&fake.out).unwrap(), expected, "{act:?}");
                assert_eq!(fake.files(), files, "{act:?}");
            }
        }

        // ----- limits -----

        #[test]
        fn an_ffmpeg_that_goes_on_past_the_end_is_stopped_and_has_failed() {
            let fake = fake(Act::Overrun);
            let started = Instant::now();

            // The film is 2 seconds long: 7.2 seconds are allowed.
            let (result, fractions) = built(&fake, &film_1080p());

            let reason = failure_reason(result);
            assert!(reason.contains("longer"), "{reason}");
            let took = started.elapsed();
            assert!(took < Duration::from_secs(10), "took {took:?}");
            assert_eq!(fractions, [1.0]);
            assert_eq!(fake.files(), Vec::<String>::new());
        }

        #[test]
        fn a_proxy_that_reached_its_size_limit_has_failed() {
            let fake = fake(Act::Full);

            let (result, _) = built(&fake, &film_1080p());

            let reason = failure_reason(result);
            assert!(reason.contains("larger"), "{reason}");
            assert_eq!(fake.files(), Vec::<String>::new());
        }

        // ----- links and marks -----

        /// `path` with `ending` added to its name.
        fn with(path: &Path, ending: &str) -> PathBuf {
            PathBuf::from(format!("{}{ending}", path.display()))
        }

        #[test]
        fn a_planted_link_is_replaced_and_not_written_through() {
            for ending in ["", ".part", ".source", ".source.part"] {
                let fake = fake(Act::Write);
                let precious = fake.source.with_file_name("precious.txt");
                fs::write(&precious, "precious").unwrap();
                fs::create_dir_all(fake.out.parent().unwrap()).unwrap();
                symlink(&precious, with(&fake.out, ending)).unwrap();

                let (result, _) = built(&fake, &film_1080p());

                assert!(matches!(result, Ok(Some(_))), "{ending:?}: {result:?}");
                assert_eq!(fs::read_to_string(&precious).unwrap(), "precious");
                assert_eq!(fake.files(), FINISHED, "{ending:?}");
                for name in FINISHED {
                    let entry = fake.out.with_file_name(name);
                    let kind = fs::symlink_metadata(&entry).unwrap().file_type();
                    assert!(kind.is_file(), "{ending:?}: {name}");
                }
                assert!(is_cached(&fake.out, STAMP), "{ending:?}");
            }
        }

        #[test]
        fn nothing_is_made_where_the_folder_or_the_cache_is_a_link() {
            for depth in 1..3 {
                let fake = fake(Act::Write);
                let elsewhere = fake.source.with_file_name("elsewhere");
                fs::create_dir(&elsewhere).unwrap();
                let link = fake.out.ancestors().nth(depth).unwrap();
                fs::create_dir_all(link.parent().unwrap()).unwrap();
                symlink(&elsewhere, link).unwrap();

                let (result, _) = built(&fake, &film_1080p());

                assert!(
                    matches!(result, Err(FfmpegError::Io { .. })),
                    "{link:?}: {result:?}"
                );
                assert_eq!(runs(&fake), Vec::<Vec<String>>::new(), "{link:?}");
                assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0, "{link:?}");
            }
        }

        #[test]
        fn a_proxy_is_there_for_the_file_it_was_made_from_only() {
            let fake = fake(Act::Write);
            assert!(!is_cached(&fake.out, STAMP), "before it was made");

            let (result, _) = built(&fake, &film_1080p());

            assert!(matches!(result, Ok(Some(_))), "{result:?}");
            assert!(is_cached(&fake.out, STAMP));
            assert!(!is_cached(&fake.out, "12 34 \"/videos/other.mkv\""));
            fs::remove_file(with(&fake.out, ".source")).unwrap();
            assert!(!is_cached(&fake.out, STAMP), "without its mark");
        }

        #[test]
        fn a_proxy_that_is_reached_through_a_link_is_not_there() {
            for linked in ["folder", "", ".source"] {
                let fake = fake(Act::Write);
                let (result, _) = built(&fake, &film_1080p());
                assert!(matches!(result, Ok(Some(_))), "premise: {result:?}");
                let at = match linked {
                    "folder" => fake.out.parent().unwrap().to_owned(),
                    ending => with(&fake.out, ending),
                };
                let moved = fake.source.with_file_name("moved");
                fs::rename(&at, &moved).unwrap();
                symlink(&moved, &at).unwrap();

                assert!(!is_cached(&fake.out, STAMP), "{linked:?}");
            }
        }

        #[test]
        fn a_build_that_fails_leaves_an_older_proxy_there() {
            let fake = fake(Act::Fail);
            fs::create_dir_all(fake.out.parent().unwrap()).unwrap();
            fs::write(&fake.out, b"an older proxy").unwrap();
            fs::write(with(&fake.out, ".source"), STAMP).unwrap();

            let (result, _) = built(&fake, &film_1080p());

            assert!(result.is_err(), "premise: {result:?}");
            assert!(is_cached(&fake.out, STAMP));
        }

        #[test]
        fn a_fraction_repeated_in_consecutive_lines_is_reported_once() {
            let fake = fake(Act::Repeat);

            // The film is 2 seconds long: 2.5 s and 3 s are both the end.
            let (result, fractions) = built(&fake, &film_1080p());

            assert!(matches!(result, Ok(Some(_))), "{result:?}");
            assert_eq!(fractions, [0.25, 0.5, 1.0]);
        }
    }
}
