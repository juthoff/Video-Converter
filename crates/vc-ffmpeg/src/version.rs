//! Parsing of `ffmpeg -version` and `ffprobe -version` output.

/// Extracts the version from the first line of `ffmpeg -version` or `ffprobe -version`.
///
/// Release builds print `ffmpeg version 7.1 Copyright ...`; git builds print something like
/// `ffmpeg version N-118193-gabc1234 Copyright ...`. The token after `version` is returned as is.
/// Returns `None` when the output does not start with such a line.
pub fn parse_version(output: &str) -> Option<&str> {
    let mut words = output.lines().next()?.split_whitespace();
    let tool = words.next()?;
    if !matches!(tool, "ffmpeg" | "ffprobe") || words.next()? != "version" {
        return None;
    }
    words.next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_release_version() {
        let output =
            "ffmpeg version 7.1 Copyright (c) 2000-2024 the FFmpeg developers\nbuilt with clang";
        assert_eq!(parse_version(output), Some("7.1"));
    }

    #[test]
    fn reads_ffprobe_and_git_builds() {
        assert_eq!(
            parse_version("ffprobe version N-118193-gabc1234 Copyright (c) 2007-2025"),
            Some("N-118193-gabc1234")
        );
    }

    #[test]
    fn rejects_output_of_other_programs() {
        for output in [
            "",
            "ffmpeg",
            "ffmpeg version",
            "command not found: ffmpeg",
            "x264 version 0.164",
        ] {
            assert_eq!(parse_version(output), None, "{output:?}");
        }
    }
}
