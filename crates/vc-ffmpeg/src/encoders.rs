//! Parsing of `ffmpeg -hide_banner -encoders` output, and the encoders the app cannot do without.

use std::collections::BTreeSet;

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

    use super::*;
    use std::collections::BTreeSet;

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
