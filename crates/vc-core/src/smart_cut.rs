//! Whether the edges of an exact cut can be encoded so that they join the copied middle without
//! a seam (ADR 0005), and with what.
//!
//! A decoder takes the encoded edge and the copied frames as one stream. So the edge must have
//! the codec, profile, level and pixel format of the source; a stream whose frames do not come
//! at one steady rate, or that is interlaced, cannot be matched safely. Where it cannot, the
//! export encodes the whole film instead and says why.

use crate::export::{Capabilities, Encoder};
use crate::media::Stream;

/// How the edges of a cut are encoded to match the source's video.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmartEncode {
    pub encoder: Encoder,
    /// The encoder's name for the profile, for example `high` or `main10`.
    pub profile: &'static str,
    /// The level as the encoder takes it, for example `4.1`.
    pub level: String,
    /// FFmpeg's pixel format, for example `yuv420p`.
    pub pixel_format: String,
}

/// How to encode the edges of a cut of `video`, the source's main video, with the encoders that
/// `capabilities` says work: only software encoders, which can be told the profile and level.
///
/// Fails with the reason, as a sentence for the user, when the edges cannot be made to match:
/// the export then encodes the whole film.
pub fn smart_encode(video: &Stream, capabilities: &Capabilities) -> Result<SmartEncode, String> {
    let refuse = |why: &str| Err(format!("{why} So the whole film is encoded."));
    let Some(props) = &video.video else {
        return refuse("The film has no video to cut.");
    };
    let (encoder, level_unit) = match video.codec.as_deref() {
        Some("h264") => (Encoder::Libx264, 10),
        Some("hevc") if capabilities.x265 => (Encoder::Libx265, 30),
        Some("hevc") => {
            return refuse("The edges of a cut in HEVC need the x265 encoder, which is missing.")
        }
        other => {
            let codec = other.unwrap_or("unknown");
            return refuse(&format!(
                "Only H.264 and HEVC can be cut at any frame; this video's codec is {codec}."
            ));
        }
    };
    if props.is_hdr() {
        return refuse("HDR video cannot be cut at any frame yet.");
    }
    // A missing field order passes as progressive; vc-ffmpeg's probe also turns ffprobe's
    // `unknown` into none, so an unknown scan is cut as progressive.
    if matches!(props.field_order.as_deref(), Some(order) if order != "progressive") {
        return refuse("Interlaced video cannot be cut at any frame.");
    }
    if props.variable_frame_rate {
        return refuse("The frame rate of this video varies, so its frames cannot be matched.");
    }
    let pixel_format = props.pixel_format.as_deref().unwrap_or("unknown");
    let ten_bit = match pixel_format {
        "yuv420p" => false,
        "yuv420p10le" => true,
        other => {
            return refuse(&format!(
                "The pixel format {other} cannot be matched at the edges of a cut."
            ))
        }
    };
    let profile = match (encoder, video.profile.as_deref(), ten_bit) {
        // x264's `baseline` is Constrained Baseline, which decodes wherever Baseline does.
        (Encoder::Libx264, Some("Baseline" | "Constrained Baseline"), false) => "baseline",
        (Encoder::Libx264, Some("Main"), false) => "main",
        (Encoder::Libx264, Some("High"), false) => "high",
        (Encoder::Libx264, Some("High 10"), true) => "high10",
        (Encoder::Libx265, Some("Main"), false) => "main",
        (Encoder::Libx265, Some("Main 10"), true) => "main10",
        (_, profile, _) => {
            let profile = profile.unwrap_or("unknown");
            return refuse(&format!(
                "The profile {profile} with pixel format {pixel_format} cannot be matched at the \
                 edges of a cut."
            ));
        }
    };
    let Some(level) = props.level else {
        return refuse("The video does not say its level, which the edges of a cut must match.");
    };
    // ffprobe prints level_idc: H.264 counts tenths (41 is 4.1, H.264 Table A-1), HEVC
    // thirtieths (123 is 4.1, H.265 A.4).
    // Not checked against the levels the specs define: H.264's 1b (ffprobe's 9) becomes `0.9`.
    let (major, minor) = (level / level_unit, level % level_unit / (level_unit / 10));
    let level = if minor == 0 && encoder == Encoder::Libx265 {
        major.to_string()
    } else {
        format!("{major}.{minor}")
    };
    Ok(SmartEncode {
        encoder,
        profile,
        level,
        pixel_format: pixel_format.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. Progressive constant-rate H.264 in High, Main, Baseline (also Constrained) or High 10
    //!    is encoded with libx264 at its profile, its level as `major.minor` and its pixel
    //!    format: the whole `SmartEncode`.
    //! 2. Progressive constant-rate HEVC in Main or Main 10 is encoded with libx265 when it is
    //!    there, its level as ffprobe's number divided by 30 (`4`, `4.1`): the whole
    //!    `SmartEncode`.
    //! 3. A video without a field order counts as progressive: `Ok`.
    //! 4. Each case that cannot be matched is refused with a sentence that names why: HEVC
    //!    without x265, an unknown or missing profile, a missing level, a 4:2:2 or 4:4:4 pixel
    //!    format, a profile that does not fit the pixel format, a varying frame rate, interlaced
    //!    video, a codec other than H.264 and HEVC, HDR: `Err` text (a keyword, a full stop).
    //! 5. A stream without video properties is refused, before its codec is looked at: `Err`
    //!    text.
    //! 6. A missing codec, profile or pixel format is named "unknown" in a sentence that ends in
    //!    a full stop and says the whole film is encoded: `Err` text.
    //! 7. A stream with several problems is refused for the first in a fixed order: codec,
    //!    x265, HDR, interlaced, frame rate, pixel format, profile, level. Pinned as the code
    //!    checks today: `Err` text of each step as the problems are removed one by one.

    use super::*;
    use crate::media::{Stream, StreamKind, VideoProps};

    /// Progressive, constant-rate 1080p video of `codec` in `profile` at ffprobe's `level`.
    fn video(codec: &str, profile: Option<&str>, level: Option<i32>, pixel_format: &str) -> Stream {
        Stream {
            index: 0,
            kind: StreamKind::Video,
            codec: Some(codec.to_owned()),
            profile: profile.map(str::to_owned),
            codec_tag: None,
            language: None,
            title: None,
            start_time: None,
            duration: None,
            bit_rate: None,
            dispositions: Vec::new(),
            tags: Vec::new(),
            encrypted: false,
            video: Some(VideoProps {
                width: 1920,
                height: 1080,
                pixel_format: Some(pixel_format.to_owned()),
                frame_rate: None,
                bit_depth: None,
                color_transfer: None,
                color_primaries: None,
                color_space: None,
                cover_art: false,
                level,
                field_order: Some("progressive".to_owned()),
                variable_frame_rate: false,
            }),
            audio: None,
        }
    }

    fn h264(profile: &str, pixel_format: &str) -> Stream {
        video("h264", Some(profile), Some(41), pixel_format)
    }

    fn hevc(profile: &str, level: i32, pixel_format: &str) -> Stream {
        video("hevc", Some(profile), Some(level), pixel_format)
    }

    /// `stream` with its video properties changed by `change`.
    fn with(mut stream: Stream, change: impl FnOnce(&mut VideoProps)) -> Stream {
        change(stream.video.as_mut().expect("a video stream"));
        stream
    }

    fn software_only() -> Capabilities {
        Capabilities::default()
    }

    fn with_x265() -> Capabilities {
        Capabilities {
            x265: true,
            ..Capabilities::default()
        }
    }

    fn expected(
        encoder: Encoder,
        profile: &'static str,
        level: &str,
        pixel_format: &str,
    ) -> SmartEncode {
        SmartEncode {
            encoder,
            profile,
            level: level.to_owned(),
            pixel_format: pixel_format.to_owned(),
        }
    }

    /// Asserts that `video` is refused with a sentence that contains one of `keywords`, in any
    /// letter case.
    fn assert_refused(video: &Stream, capabilities: &Capabilities, keywords: &[&str]) {
        let reason = match smart_encode(video, capabilities) {
            Err(reason) => reason,
            Ok(encode) => panic!("expected a refusal naming {keywords:?}, got {encode:?}"),
        };
        let lower = reason.to_lowercase();
        assert!(
            keywords
                .iter()
                .any(|keyword| lower.contains(&keyword.to_lowercase())),
            "{reason:?} names none of {keywords:?}"
        );
        assert!(reason.ends_with('.'), "not a sentence: {reason:?}");
    }

    #[test]
    fn h264_is_encoded_with_libx264_at_its_profile_level_and_pixel_format() {
        let cases = [
            (h264("High", "yuv420p"), "high", "4.1", "yuv420p"),
            (h264("Main", "yuv420p"), "main", "4.1", "yuv420p"),
            (h264("Baseline", "yuv420p"), "baseline", "4.1", "yuv420p"),
            (
                h264("Constrained Baseline", "yuv420p"),
                "baseline",
                "4.1",
                "yuv420p",
            ),
            (
                h264("High 10", "yuv420p10le"),
                "high10",
                "4.1",
                "yuv420p10le",
            ),
            (
                video("h264", Some("High"), Some(31), "yuv420p"),
                "high",
                "3.1",
                "yuv420p",
            ),
        ];
        for (stream, profile, level, pixel_format) in cases {
            assert_eq!(
                smart_encode(&stream, &software_only()),
                Ok(expected(Encoder::Libx264, profile, level, pixel_format)),
                "{stream:?}"
            );
        }
    }

    #[test]
    fn hevc_is_encoded_with_libx265_when_it_is_there() {
        let cases = [
            (hevc("Main", 120, "yuv420p"), "main", "4", "yuv420p"),
            (hevc("Main", 123, "yuv420p"), "main", "4.1", "yuv420p"),
            (hevc("Main", 150, "yuv420p"), "main", "5", "yuv420p"),
            (
                hevc("Main 10", 120, "yuv420p10le"),
                "main10",
                "4",
                "yuv420p10le",
            ),
        ];
        for (stream, profile, level, pixel_format) in cases {
            assert_eq!(
                smart_encode(&stream, &with_x265()),
                Ok(expected(Encoder::Libx265, profile, level, pixel_format)),
                "{stream:?}"
            );
        }
    }

    #[test]
    fn a_video_without_a_field_order_counts_as_progressive() {
        let unknown = with(h264("High", "yuv420p"), |video| video.field_order = None);

        assert_eq!(
            smart_encode(&unknown, &software_only()),
            Ok(expected(Encoder::Libx264, "high", "4.1", "yuv420p"))
        );
    }

    #[test]
    fn hevc_without_x265_is_refused() {
        assert_refused(
            &hevc("Main", 120, "yuv420p"),
            &software_only(),
            &["x265", "encoder"],
        );
    }

    #[test]
    fn an_unknown_or_missing_profile_is_refused() {
        for profile in [Some("Extended"), Some("High 4:4:4 Predictive"), None] {
            let stream = video("h264", profile, Some(41), "yuv420p");

            assert_refused(&stream, &software_only(), &["profile"]);
        }
        assert_refused(
            &video("hevc", None, Some(120), "yuv420p"),
            &with_x265(),
            &["profile"],
        );
    }

    #[test]
    fn a_missing_level_is_refused() {
        assert_refused(
            &video("h264", Some("High"), None, "yuv420p"),
            &software_only(),
            &["level"],
        );
        assert_refused(
            &video("hevc", Some("Main"), None, "yuv420p"),
            &with_x265(),
            &["level"],
        );
    }

    #[test]
    fn a_4_2_2_or_4_4_4_pixel_format_is_refused() {
        for pixel_format in ["yuv422p", "yuv444p"] {
            assert_refused(
                &h264("High", pixel_format),
                &software_only(),
                &["pixel", pixel_format],
            );
        }
    }

    #[test]
    fn a_profile_that_does_not_fit_the_pixel_format_is_refused() {
        assert_refused(&h264("High", "yuv420p10le"), &software_only(), &["profile"]);
        assert_refused(
            &hevc("Main", 120, "yuv420p10le"),
            &with_x265(),
            &["profile"],
        );
    }

    #[test]
    fn a_varying_frame_rate_is_refused() {
        let varying = with(h264("High", "yuv420p"), |video| {
            video.variable_frame_rate = true;
        });

        assert_refused(&varying, &software_only(), &["frame rate"]);
    }

    #[test]
    fn interlaced_video_is_refused() {
        for order in ["tt", "bb", "tb", "bt"] {
            let interlaced = with(h264("High", "yuv420p"), |video| {
                video.field_order = Some(order.to_owned());
            });

            assert_refused(&interlaced, &software_only(), &["interlaced"]);
        }
    }

    #[test]
    fn a_codec_other_than_h264_and_hevc_is_refused() {
        let mpeg4 = video("mpeg4", Some("Simple Profile"), Some(1), "yuv420p");

        assert_refused(&mpeg4, &with_x265(), &["codec", "mpeg4"]);
    }

    #[test]
    fn hdr_video_is_refused() {
        let hdr = with(hevc("Main 10", 153, "yuv420p10le"), |video| {
            video.color_transfer = Some("smpte2084".to_owned());
        });

        assert_refused(&hdr, &with_x265(), &["HDR"]);
    }

    #[test]
    fn a_stream_without_video_properties_is_refused_before_its_codec() {
        let no_props = Stream {
            video: None,
            ..video("mpeg4", None, None, "yuv422p")
        };

        assert_eq!(
            smart_encode(&no_props, &with_x265()),
            Err("The film has no video to cut. So the whole film is encoded.".to_owned())
        );
    }

    #[test]
    fn a_missing_codec_profile_or_pixel_format_is_named_unknown_in_a_full_sentence() {
        let no_codec = Stream {
            codec: None,
            ..h264("High", "yuv420p")
        };
        let no_profile = video("h264", None, Some(41), "yuv420p");
        let no_pixel_format = with(h264("High", "yuv420p"), |video| video.pixel_format = None);

        for (stream, keyword) in [
            (no_codec, "codec is unknown."),
            (no_profile, "profile unknown"),
            (no_pixel_format, "pixel format unknown"),
        ] {
            let reason = smart_encode(&stream, &with_x265()).expect_err(keyword);

            assert!(reason.contains(keyword), "{reason:?} lacks {keyword:?}");
            assert!(
                reason.ends_with(" So the whole film is encoded."),
                "{reason:?}"
            );
        }
    }

    #[test]
    fn a_stream_with_several_problems_is_refused_for_the_first_in_a_fixed_order() {
        // Every problem at once: a codec other than H.264/HEVC, then, as HEVC, no x265, HDR,
        // interlaced, a varying rate, 4:2:2, a profile that does not fit, no level.
        let all = with(video("mpeg4", Some("Main 10"), None, "yuv422p"), |video| {
            video.color_transfer = Some("smpte2084".to_owned());
            video.field_order = Some("tt".to_owned());
            video.variable_frame_rate = true;
        });
        let as_hevc = Stream {
            codec: Some("hevc".to_owned()),
            ..all.clone()
        };
        let sdr = with(as_hevc.clone(), |video| video.color_transfer = None);
        let progressive = with(sdr.clone(), |video| {
            video.field_order = Some("progressive".to_owned());
        });
        let steady = with(progressive.clone(), |video| {
            video.variable_frame_rate = false;
        });
        let four_two_zero = with(steady.clone(), |video| {
            video.pixel_format = Some("yuv420p".to_owned());
        });
        let main = Stream {
            profile: Some("Main".to_owned()),
            ..four_two_zero.clone()
        };

        let steps = [
            (&all, with_x265(), "codec is mpeg4"),
            (&as_hevc, software_only(), "x265"),
            (&as_hevc, with_x265(), "HDR"),
            (&sdr, with_x265(), "Interlaced"),
            (&progressive, with_x265(), "frame rate"),
            (&steady, with_x265(), "pixel format yuv422p"),
            (&four_two_zero, with_x265(), "profile Main 10"),
            (&main, with_x265(), "level"),
        ];
        for (stream, capabilities, keyword) in steps {
            let reason = smart_encode(stream, &capabilities).expect_err(keyword);

            assert!(reason.contains(keyword), "{reason:?} lacks {keyword:?}");
        }
    }
}
