//! Parsing of `ffmpeg -hide_banner -encoders` output, the encoders the app cannot do without,
//! the options each video encoder takes, and which hardware encoders really work here.
//!
//! FFmpeg lists the hardware encoders it was built with, also on a computer that lacks the
//! hardware or its driver. Only a test encode tells (issue #16).

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use vc_core::export::{Encoder, VideoCodec, MAX_QUALITY};

use crate::job::{self, CancelToken, JobEnd, Priority};

/// What the Media Player profile is encoded with (`docs/media-player-compatibility.md`): AAC
/// audio, and H.264 video whenever no hardware encoder is used.
pub const REQUIRED_ENCODERS: [&str; 2] = ["aac", "libx264"];

/// The names of the encoders FFmpeg lists.
///
/// The output is a legend, a line of dashes and then one row per encoder: six flag characters,
/// the name, the description. Only rows after the dashes count, so that the legend
/// (` V..... = Video`) is not read as an encoder.
pub fn parse_encoders(output: &str) -> BTreeSet<String> {
    output
        .lines()
        .skip_while(|line| !line.trim_start().starts_with("---"))
        .skip(1)
        .filter_map(|row| row.split_whitespace().nth(1))
        .map(str::to_owned)
        .collect()
}

/// The required encoders that `output` does not list, in the order of [`REQUIRED_ENCODERS`].
pub fn missing_encoders(output: &str) -> Vec<&'static str> {
    let available = parse_encoders(output);
    REQUIRED_ENCODERS
        .into_iter()
        .filter(|name| !available.contains(*name))
        .collect()
}

/// The hardware encoders worth a test on the system `os` (`std::env::consts::OS`), best first.
pub fn candidates(os: &str) -> &'static [Encoder] {
    use Encoder::*;
    match os {
        "macos" => &[H264VideoToolbox, HevcVideoToolbox],
        "windows" => &[H264Nvenc, HevcNvenc, H264Qsv, HevcQsv, H264Amf, HevcAmf],
        "linux" => &[H264Nvenc, HevcNvenc, H264Qsv, HevcQsv, H264Vaapi, HevcVaapi],
        _ => &[],
    }
}

/// Where Linux has the first graphics chip for VAAPI.
const VAAPI_DEVICE: &str = "/dev/dri/renderD128";

/// How one video encoder is told to encode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncoderSetup {
    /// Options before the input, for the whole run.
    pub global: Vec<String>,
    /// A filter that comes last: some hardware takes pictures only in its own memory.
    pub filter: Option<String>,
    /// Option names without their dash and stream, with their values: `("crf", "22")`.
    pub options: Vec<(&'static str, String)>,
}

/// How `encoder` encodes `codec` at `quality` (0 to 100), in 10 bits or 8.
///
/// Every encoder gets one number for the quality: the rate factor of x264 and x265, or what comes
/// closest to it in the encoder's own rate control.
pub fn setup(encoder: Encoder, codec: VideoCodec, quality: u8, ten_bit: bool) -> EncoderSetup {
    use Encoder::*;
    let factor = rate_factor(codec, quality).to_string();
    let mut global = Vec::new();
    let mut filter = None;
    let mut options: Vec<(&'static str, String)> = Vec::new();
    let mut option = |name: &'static str, value: &str| options.push((name, value.to_owned()));
    // The pixel format of 4:2:0 each encoder takes, in 8 and in 10 bits.
    let pixels = match encoder {
        Libx264 | Libx265 => Some(("yuv420p", "yuv420p10le")),
        H264VideoToolbox | HevcVideoToolbox | H264Nvenc | HevcNvenc => Some(("yuv420p", "p010le")),
        H264Qsv | HevcQsv | H264Amf | HevcAmf => Some(("nv12", "p010le")),
        // The pictures are uploaded to the chip in its format by the filter.
        H264Vaapi | HevcVaapi => None,
    };
    match encoder {
        Libx264 | Libx265 => {
            option("preset", "medium");
            option("crf", &factor);
            if encoder == Libx265 {
                // It prints to stderr by itself, whatever `-v` says.
                option("x265-params", "log-level=error");
            }
        }
        H264VideoToolbox | HevcVideoToolbox => {
            // EXTERNAL: VideoToolbox's own scale, 1 to 100, higher is better.
            option("q", &quality.clamp(1, MAX_QUALITY).to_string());
        }
        H264Nvenc | HevcNvenc => {
            option("preset", "p5");
            option("rc", "vbr");
            option("cq", &factor);
            // EXTERNAL: without it NVENC caps the bit rate at a default.
            option("b", "0");
        }
        H264Qsv | HevcQsv => {
            option("preset", "medium");
            option("global_quality", &factor);
        }
        H264Amf | HevcAmf => {
            option("quality", "balanced");
            option("rc", "cqp");
            option("qp_i", &factor);
            option("qp_p", &factor);
        }
        H264Vaapi | HevcVaapi => {
            global.extend(["-vaapi_device".to_owned(), VAAPI_DEVICE.to_owned()]);
            let format = if ten_bit { "p010" } else { "nv12" };
            filter = Some(format!("format={format},hwupload"));
            option("rc_mode", "CQP");
            option("qp", &factor);
        }
    }
    if let Some((eight, ten)) = pixels {
        option("pix_fmt", if ten_bit { ten } else { eight });
    }
    if ten_bit && codec == VideoCodec::Hevc && encoder.is_hardware() {
        // Some chips pick 8 bits otherwise, whatever the pictures have.
        option("profile", "main10");
    }
    EncoderSetup {
        global,
        filter,
        options,
    }
}

/// The constant rate factor of x264 and x265 for a quality from 0 to 100: smaller is better.
/// x265 gives the same picture with a factor that is about four higher.
fn rate_factor(codec: VideoCodec, quality: u8) -> u8 {
    // 0 to 100 become 35 to 15.
    let x264 = 35 - quality.min(MAX_QUALITY) / 5;
    match codec {
        VideoCodec::H264 => x264,
        VideoCodec::Hevc => x264 + 4,
    }
}

/// How long the test of one encoder may take. A driver that hangs must not hold up the others.
pub const TEST_LIMIT: Duration = Duration::from_secs(10);

/// The arguments that encode one black picture with `encoder`, in 10 bits or 8, to nowhere.
pub fn test_args(encoder: Encoder, ten_bit: bool) -> Vec<String> {
    let codec = encoder.codec();
    let setup = setup(encoder, codec, vc_core::export::DEFAULT_QUALITY, ten_bit);
    let mut args: Vec<String> = ["-hide_banner", "-nostdin", "-v", "error"]
        .map(str::to_owned)
        .into();
    args.extend(setup.global);
    // Small, but of a size every chip takes: a multiple of 16 each way.
    args.extend(
        [
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=256x144:r=25:d=0.04",
            "-frames:v",
            "1",
        ]
        .map(str::to_owned),
    );
    if let Some(filter) = setup.filter {
        args.extend(["-vf".to_owned(), filter]);
    }
    args.extend(["-c:v".to_owned(), encoder.name().to_owned()]);
    for (name, value) in setup.options {
        args.extend([format!("-{name}:v"), value]);
    }
    args.extend(["-f", "null", "-"].map(str::to_owned));
    args
}

/// The video encoders that work with the FFmpeg at `ffmpeg`: the software ones it lists, and
/// those of `candidates` it lists that encode a picture. An HEVC encoder has to do so in 8 and
/// in 10 bits.
///
/// Each test runs at most [`TEST_LIMIT`]; `cancel` ends them all.
pub fn working(ffmpeg: &Path, candidates: &[Encoder], cancel: &CancelToken) -> Vec<Encoder> {
    let mut printed = Vec::new();
    let listed = match job::run_within(
        ffmpeg,
        &["-hide_banner".to_owned(), "-encoders".to_owned()],
        Priority::Normal,
        cancel,
        TEST_LIMIT,
        &mut printed,
    ) {
        Ok(JobEnd::Finished) => parse_encoders(&String::from_utf8_lossy(&printed)),
        _ => BTreeSet::new(),
    };
    let passes = |encoder: Encoder| {
        let depths: &[bool] = match encoder.codec() {
            VideoCodec::H264 => &[false],
            VideoCodec::Hevc => &[false, true],
        };
        depths.iter().all(|ten_bit| {
            let mut ignored = Vec::new();
            matches!(
                job::run_within(
                    ffmpeg,
                    &test_args(encoder, *ten_bit),
                    Priority::Normal,
                    cancel,
                    TEST_LIMIT,
                    &mut ignored,
                ),
                Ok(JobEnd::Finished)
            )
        })
    };
    // INVARIANT: libx264 is there; `locate` refuses an FFmpeg without it.
    let mut working = vec![Encoder::Libx264];
    if listed.contains(Encoder::Libx265.name()) {
        working.push(Encoder::Libx265);
    }
    working.extend(
        candidates
            .iter()
            .copied()
            .filter(|encoder| listed.contains(encoder.name()))
            .filter(|encoder| passes(*encoder)),
    );
    working
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. Encoder names are read from the table rows, never from the header or the legend:
    //!    the set `parse_encoders()` returns.
    //! 2. A description that mentions a required name does not count as that encoder:
    //!    `missing_encoders()`.
    //! 3. A build with every required encoder misses none: `missing_encoders()`.
    //! 4. A build without libx264 misses exactly it: `missing_encoders()`.
    //! 5. Empty output misses every required encoder, in `REQUIRED_ENCODERS` order:
    //!    `missing_encoders()`.
    //! 6. Windows line endings (CRLF) parse the same: `parse_encoders()`, `missing_encoders()`.
    //! 7. Each system has its hardware candidates, and an unknown one none: `candidates()`.
    //! 8. Each encoder family gets its own rate control from the one quality, its pixel format
    //!    in 8 and 10 bits, and `main10` for 10-bit HEVC in hardware; VAAPI also a device and an
    //!    upload filter: the whole `EncoderSetup`.
    //! 9. The test encodes one small black picture to nowhere with the same options as an
    //!    export: the whole argument list.
    //! 10. Software encoders FFmpeg lists work; a hardware one only when FFmpeg lists it and its
    //!     test encodes pass, for HEVC in 8 and 10 bits; a test that hangs ends: `working()`
    //!     (Unix: fake FFmpeg).

    use super::*;
    use std::collections::BTreeSet;
    use vc_core::export::Encoder::*;
    use vc_core::export::VideoCodec::{Hevc, H264};

    fn options(setup: &EncoderSetup) -> Vec<String> {
        setup
            .options
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect()
    }

    #[test]
    fn each_system_has_its_candidates() {
        assert_eq!(candidates("macos"), [H264VideoToolbox, HevcVideoToolbox]);
        assert!(candidates("windows").contains(&H264Amf));
        assert!(!candidates("windows").contains(&H264Vaapi));
        assert!(candidates("linux").contains(&HevcVaapi));
        assert!(!candidates("linux").contains(&H264Amf));
        assert_eq!(candidates("freebsd"), []);
        for os in ["macos", "windows", "linux"] {
            assert!(
                candidates(os).iter().all(|encoder| encoder.is_hardware()),
                "{os}"
            );
        }
    }

    #[test]
    #[rustfmt::skip]
    fn each_encoder_family_gets_its_own_options() {
        let cases: [(Encoder, VideoCodec, bool, &[&str]); 8] = [
            (Libx264, H264, false, &["preset=medium", "crf=22", "pix_fmt=yuv420p"]),
            (Libx265, Hevc, true, &["preset=medium", "crf=26", "x265-params=log-level=error", "pix_fmt=yuv420p10le"]),
            (H264VideoToolbox, H264, false, &["q=65", "pix_fmt=yuv420p"]),
            (HevcVideoToolbox, Hevc, true, &["q=65", "pix_fmt=p010le", "profile=main10"]),
            (H264Nvenc, H264, false, &["preset=p5", "rc=vbr", "cq=22", "b=0", "pix_fmt=yuv420p"]),
            (HevcQsv, Hevc, true, &["preset=medium", "global_quality=26", "pix_fmt=p010le", "profile=main10"]),
            (H264Amf, H264, false, &["quality=balanced", "rc=cqp", "qp_i=22", "qp_p=22", "pix_fmt=nv12"]),
            (HevcVaapi, Hevc, true, &["rc_mode=CQP", "qp=26", "profile=main10"]),
        ];
        for (encoder, codec, ten_bit, expected) in cases {
            let setup = setup(encoder, codec, 65, ten_bit);
            assert_eq!(options(&setup), expected, "{encoder:?}");
            let vaapi = encoder == HevcVaapi;
            assert_eq!(setup.filter.is_some(), vaapi, "{encoder:?}");
            assert_eq!(setup.global.is_empty(), !vaapi, "{encoder:?}");
        }
        let vaapi = setup(H264Vaapi, H264, 65, false);
        assert_eq!(vaapi.global, ["-vaapi_device", "/dev/dri/renderD128"]);
        assert_eq!(vaapi.filter.as_deref(), Some("format=nv12,hwupload"));
        assert_eq!(setup(HevcVaapi, Hevc, 65, true).filter.as_deref(), Some("format=p010,hwupload"));
        // VideoToolbox's scale starts at 1.
        assert_eq!(options(&setup(H264VideoToolbox, H264, 0, false))[0], "q=1");
    }

    #[test]
    fn the_quality_becomes_a_rate_factor() {
        for (quality, h264, hevc) in [(0, 35, 39), (65, 22, 26), (100, 15, 19), (255, 15, 19)] {
            assert_eq!(rate_factor(H264, quality), h264, "{quality}");
            assert_eq!(rate_factor(Hevc, quality), hevc, "{quality}");
        }
    }

    #[test]
    #[rustfmt::skip]
    fn the_test_encodes_one_picture_to_nowhere() {
        assert_eq!(
            test_args(H264VideoToolbox, false),
            [
                "-hide_banner", "-nostdin", "-v", "error",
                "-f", "lavfi", "-i", "color=c=black:s=256x144:r=25:d=0.04", "-frames:v", "1",
                "-c:v", "h264_videotoolbox", "-q:v", "65", "-pix_fmt:v", "yuv420p",
                "-f", "null", "-",
            ]
        );
        assert_eq!(
            test_args(HevcVaapi, true),
            [
                "-hide_banner", "-nostdin", "-v", "error",
                "-vaapi_device", "/dev/dri/renderD128",
                "-f", "lavfi", "-i", "color=c=black:s=256x144:r=25:d=0.04", "-frames:v", "1",
                "-vf", "format=p010,hwupload",
                "-c:v", "hevc_vaapi", "-rc_mode:v", "CQP", "-qp:v", "26", "-profile:v", "main10",
                "-f", "null", "-",
            ]
        );
    }

    #[cfg(unix)]
    mod working {
        use super::*;
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        use std::time::Instant;

        /// An FFmpeg that lists `listed` and whose test encodes run `act`, with `$args` holding
        /// all arguments.
        fn fake(dir: &Path, listed: &[&str], act: &str) -> std::path::PathBuf {
            let rows: String = listed
                .iter()
                .map(|name| format!(" V....D {name}  An encoder\\n"))
                .collect();
            let program = dir.join("fake-ffmpeg");
            let script = format!(
                "#!/bin/sh\nargs=\"$*\"\n\
                 case \"$args\" in *-encoders*) printf 'Encoders:\\n ------\\n{rows}'; exit 0;; esac\n\
                 {act}\n"
            );
            fs::write(&program, script).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            program
        }

        #[test]
        fn only_hardware_that_encodes_works() {
            let dir = tempfile::tempdir().unwrap();
            // h264_nvenc fails, hevc_nvenc fails in 10 bits only, h264_qsv is not listed.
            let act = "case \"$args\" in *h264_nvenc*) exit 1;; *hevc_nvenc*p010le*) exit 1;; esac";
            let listed = [
                "libx264",
                "libx265",
                "h264_nvenc",
                "hevc_nvenc",
                "hevc_qsv",
                "h264_vaapi",
            ];
            let ffmpeg = fake(dir.path(), &listed, act);

            let found = working(&ffmpeg, candidates("linux"), &CancelToken::default());

            assert_eq!(found, [Libx264, Libx265, HevcQsv, H264Vaapi]);
        }

        #[test]
        fn without_libx265_or_an_answer_only_libx264_works() {
            let dir = tempfile::tempdir().unwrap();
            let ffmpeg = fake(dir.path(), &["libx264"], "exit 0");
            assert_eq!(
                working(&ffmpeg, candidates("macos"), &CancelToken::default()),
                [Libx264]
            );

            let missing = dir.path().join("nothing");
            assert_eq!(
                working(&missing, candidates("macos"), &CancelToken::default()),
                [Libx264]
            );
        }

        #[test]
        fn a_cancelled_test_ends_at_once() {
            let dir = tempfile::tempdir().unwrap();
            let ffmpeg = fake(
                dir.path(),
                &["libx264", "h264_videotoolbox"],
                "exec /bin/sleep 30",
            );
            let cancel = CancelToken::default();
            cancel.cancel();

            let started = Instant::now();
            let found = working(&ffmpeg, candidates("macos"), &cancel);

            assert_eq!(found, [Libx264]);
            assert!(started.elapsed() < Duration::from_secs(5));
        }
    }

    /// The legend `ffmpeg -hide_banner -encoders` prints before the table.
    const HEADER: &str = "Encoders:
 V..... = Video
 A..... = Audio
 S..... = Subtitle
 .F.... = Frame-level multithreading
 ..S... = Slice-level multithreading
 ...X.. = Codec is experimental
 ....B. = Supports draw_horiz_band
 .....D = Supports direct rendering method 1
 ------
";

    /// Rows of a typical macOS build that has everything the app needs.
    const ROWS: &str =
        " V....D a64multi             Multicolor charset for Commodore 64 (codec a64_multi)
 V....D libx264              libx264 H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10 (codec h264)
 V....D h264_videotoolbox    VideoToolbox H.264 Encoder (codec h264)
 A....D aac                  AAC (Advanced Audio Coding)
 A....D aac_at               aac (AudioToolbox) (codec aac)
 A....D ac3                  ATSC A/52A (AC-3)
 S..... mov_text             3GPP Timed Text subtitle
";

    fn full_output() -> String {
        format!("{HEADER}{ROWS}")
    }

    /// `full_output()` without the rows whose encoder name is in `names`.
    fn output_without(names: &[&str]) -> String {
        let mut output = HEADER.to_owned();
        for row in ROWS.lines() {
            let name = row.split_whitespace().nth(1).unwrap();
            if !names.contains(&name) {
                output.push_str(row);
                output.push('\n');
            }
        }
        output
    }

    fn set_of(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn reads_encoder_names_from_the_rows_only() {
        // The legend lines (`V..... = Video`) must not yield an encoder named "=" or "Video".
        assert_eq!(
            parse_encoders(&full_output()),
            set_of(&[
                "a64multi",
                "libx264",
                "h264_videotoolbox",
                "aac",
                "aac_at",
                "ac3",
                "mov_text",
            ])
        );
    }

    #[test]
    fn a_description_mentioning_aac_is_not_the_aac_encoder() {
        // Only `aac_at` remains, whose description reads "aac (AudioToolbox) (codec aac)".
        let output = output_without(&["aac"]);

        assert_eq!(missing_encoders(&output), vec!["aac"], "{output}");
    }

    #[test]
    fn a_complete_build_misses_nothing() {
        assert_eq!(missing_encoders(&full_output()), Vec::<&str>::new());
    }

    #[test]
    fn a_build_without_libx264_misses_it() {
        let output = output_without(&["libx264"]);

        assert_eq!(missing_encoders(&output), vec!["libx264"], "{output}");
    }

    #[test]
    fn empty_output_misses_every_required_encoder_in_order() {
        assert_eq!(missing_encoders(""), vec!["aac", "libx264"]);
        assert_eq!(missing_encoders(""), REQUIRED_ENCODERS.to_vec());
    }

    #[test]
    fn crlf_line_endings_parse_the_same() {
        let output = full_output().replace('\n', "\r\n");

        assert_eq!(parse_encoders(&output), parse_encoders(&full_output()));
        assert_eq!(missing_encoders(&output), Vec::<&str>::new());
    }
}
