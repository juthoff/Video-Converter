//! Parsing of `ffmpeg -version` and `ffprobe -version` output, and the oldest version accepted.

use std::fmt;

/// A release version of FFmpeg. The patch level is ignored: it never changes what the app can
/// rely on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// The oldest FFmpeg the app accepts (`docs/architecture.md`, "The FFmpeg the app uses").
pub const MIN_VERSION: Version = Version { major: 6, minor: 0 };

/// What the version token of a build says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildVersion {
    Release(Version),
    /// A build from FFmpeg's development branch (`N-118193-gabc1234`). It carries no release
    /// number and is newer than every release it was built after.
    Development,
}

impl BuildVersion {
    /// Reads the token [`parse_version`] returns.
    ///
    /// Distributions and build services decorate the number: `n7.1`, `7.1.1-1ubuntu1`,
    /// `n9.1-7-gb19b76de55`. Only the leading `major[.minor]` counts.
    pub fn parse(token: &str) -> Option<BuildVersion> {
        // FFmpeg's own build script prints `N-<commits>-g<hash>`; build services print
        // `git-<date>-<hash>` or `<date>-git-<hash>` instead. This is checked before a number is
        // read, or the year of a dated token would count as release 2025.
        if token.starts_with("N-") || token.starts_with("git-") || token.contains("-git-") {
            return Some(BuildVersion::Development);
        }
        let number = token.strip_prefix('n').unwrap_or(token);
        let mut parts = number.split('.');
        let major = leading_number(parts.next()?)?;
        let minor = parts.next().and_then(leading_number).unwrap_or(0);
        Some(BuildVersion::Release(Version { major, minor }))
    }

    /// Whether this build is at least `minimum`. A development build always is.
    pub fn meets(self, minimum: Version) -> bool {
        match self {
            BuildVersion::Release(version) => version >= minimum,
            BuildVersion::Development => true,
        }
    }
}

/// The digits `text` starts with, as a number: `1-1ubuntu1` gives 1, `abc` gives nothing.
fn leading_number(text: &str) -> Option<u32> {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    text[..end].parse().ok()
}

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
    //! Scenarios and the attributes they check:
    //! 1. A release line yields its version token: `parse_version()`.
    //! 2. ffprobe lines and git builds yield their token as is: `parse_version()`.
    //! 3. Output of other programs yields nothing: `parse_version()`.
    //! 4. A release token becomes major.minor, ignoring patch, `n` prefix and distro suffixes;
    //!    a git build `N-…` or `git-…` is a development build; anything else is refused:
    //!    `BuildVersion::parse()`.
    //! 5. A dated gyan.dev git build (`2025-01-01-git-…`) is a development build and meets the
    //!    minimum: `BuildVersion::parse()`, `meets()`.
    //! 6. An empty (`7..1`) or overflowing (`7.99999999999`) minor reads as 7.0:
    //!    `BuildVersion::parse()` (current behaviour).
    //! 7. Only releases below the minimum fail it, compared as numbers; development builds always
    //!    pass: `BuildVersion::meets()`.
    //! 8. Versions order numerically, minor after major: `Ord` of `Version`.
    //! 9. A version displays as major.minor and the minimum is 6.0: `to_string()`, `MIN_VERSION`.

    use super::*;

    const fn v(major: u32, minor: u32) -> Version {
        Version { major, minor }
    }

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

    #[test]
    fn release_tokens_become_major_and_minor_and_git_builds_are_development() {
        for (token, expected) in [
            ("7.1", BuildVersion::Release(v(7, 1))),
            ("6.1.1", BuildVersion::Release(v(6, 1))),
            ("n7.1", BuildVersion::Release(v(7, 1))),
            ("n9.1-7-gb19b76de55", BuildVersion::Release(v(9, 1))),
            ("7.1.1-1ubuntu1", BuildVersion::Release(v(7, 1))),
            ("4.4.2-0ubuntu0.22.04.1", BuildVersion::Release(v(4, 4))),
            ("7", BuildVersion::Release(v(7, 0))),
            ("N-118193-gabc1234", BuildVersion::Development),
            ("git-2025-01-01-abc1234", BuildVersion::Development),
        ] {
            assert_eq!(BuildVersion::parse(token), Some(expected), "{token:?}");
        }
    }

    #[test]
    fn a_dated_git_build_is_a_development_build() {
        // gyan.dev prints `<date>-git-<hash>`. The year must not be read as a major version.
        for token in [
            "2025-01-01-git-abc",
            "2025-01-01-git-abc1234-full_build-www.gyan.dev",
        ] {
            let build = BuildVersion::parse(token);

            assert_eq!(build, Some(BuildVersion::Development), "{token:?}");
            assert!(build.unwrap().meets(MIN_VERSION), "{token:?}");
        }
    }

    #[test]
    fn a_minor_that_is_empty_or_too_large_counts_as_zero() {
        // Current behaviour: an unreadable minor does not refuse the token.
        for token in ["7..1", "7.99999999999"] {
            assert_eq!(
                BuildVersion::parse(token),
                Some(BuildVersion::Release(v(7, 0))),
                "{token:?}"
            );
        }
    }

    #[test]
    fn tokens_without_a_version_are_refused() {
        for token in ["", "abc", "v", "n", ".5", "-1"] {
            assert_eq!(BuildVersion::parse(token), None, "{token:?}");
        }
    }

    #[test]
    fn only_releases_below_the_minimum_fail_it() {
        for (build, expected) in [
            (BuildVersion::Release(v(6, 0)), true),
            (BuildVersion::Release(v(6, 1)), true),
            (BuildVersion::Release(v(9, 1)), true),
            // 10 > 6 as numbers, although "10" < "6" as strings.
            (BuildVersion::Release(v(10, 0)), true),
            (BuildVersion::Release(v(5, 1)), false),
            (BuildVersion::Release(v(4, 4)), false),
            (BuildVersion::Development, true),
        ] {
            assert_eq!(build.meets(MIN_VERSION), expected, "{build:?}");
        }
    }

    #[test]
    fn versions_order_numerically() {
        assert!(v(6, 10) > v(6, 9));
        assert!(v(7, 0) > v(6, 10));
        assert!(v(6, 0) < v(6, 1));
    }

    #[test]
    fn displays_as_major_dot_minor_and_the_minimum_is_6_0() {
        assert_eq!(v(6, 10).to_string(), "6.10");
        assert_eq!(MIN_VERSION, v(6, 0));
        assert_eq!(MIN_VERSION.to_string(), "6.0");
    }
}
