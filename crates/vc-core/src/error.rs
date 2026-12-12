//! Error kinds shared by every layer, and the errors of the domain logic.
//!
//! Every crate has its own error type; all of them answer `kind()` with an [`ErrorKind`]. The
//! shell turns them into the `{kind, message, detail}` object the UI receives
//! (`docs/architecture.md`, "Errors and logging").

use std::fmt;

use serde::{Deserialize, Serialize};

/// What went wrong, as a name the UI can switch on.
///
/// The wire names are a contract with `ui/src/backend.ts`: add kinds, never rename one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// The caller passed something the app cannot work with.
    InvalidArgument,
    /// Reading or writing a file failed.
    Io,
    /// A bug or an unexpected state; nothing the user can fix.
    Internal,
    /// Neither a bundled copy, the folder from the settings nor `PATH` has ffmpeg and ffprobe.
    FfmpegNotFound,
    /// The FFmpeg that was found is older than the app supports.
    FfmpegTooOld,
    /// The FFmpeg that was found was built without an encoder the app needs.
    FfmpegMissingEncoder,
    /// A file named like FFmpeg was found but does not run as FFmpeg.
    FfmpegUnusable,
    /// The file is not media the app can read.
    MediaUnreadable,
    /// Reading the file took longer than the app waits; it may be a good file.
    MediaTimedOut,
    /// No export makes the file play in Media Player, because it is copy-protected for example.
    CannotConvert,
    /// FFmpeg started on a piece of work and ended with an error.
    FfmpegFailed,
    /// An export finished, but the file it made would not play as planned.
    ExportCheckFailed,
}

impl ErrorKind {
    /// Every kind, for tests and documentation that must cover all of them.
    // Not compiler-checked: a new variant must be added here by hand, and to the `ErrorKind`
    // union in `ui/src/backend.ts`.
    pub const ALL: [ErrorKind; 12] = [
        ErrorKind::InvalidArgument,
        ErrorKind::Io,
        ErrorKind::Internal,
        ErrorKind::FfmpegNotFound,
        ErrorKind::FfmpegTooOld,
        ErrorKind::FfmpegMissingEncoder,
        ErrorKind::FfmpegUnusable,
        ErrorKind::MediaUnreadable,
        ErrorKind::MediaTimedOut,
        ErrorKind::CannotConvert,
        ErrorKind::FfmpegFailed,
        ErrorKind::ExportCheckFailed,
    ];

    /// The name this kind has on the wire and in logs.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::InvalidArgument => "invalid_argument",
            ErrorKind::Io => "io",
            ErrorKind::Internal => "internal",
            ErrorKind::FfmpegNotFound => "ffmpeg_not_found",
            ErrorKind::FfmpegTooOld => "ffmpeg_too_old",
            ErrorKind::FfmpegMissingEncoder => "ffmpeg_missing_encoder",
            ErrorKind::FfmpegUnusable => "ffmpeg_unusable",
            ErrorKind::MediaUnreadable => "media_unreadable",
            ErrorKind::MediaTimedOut => "media_timed_out",
            ErrorKind::CannotConvert => "cannot_convert",
            ErrorKind::FfmpegFailed => "ffmpeg_failed",
            ErrorKind::ExportCheckFailed => "export_check_failed",
        }
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An error of the domain logic. Its `Display` text is written for the user.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoreError {
    /// A value handed to the domain logic is not usable; the text says which and why.
    #[error("{0}")]
    InvalidArgument(String),
    /// A file that cannot be converted for Media Player; the text says why.
    #[error("{0}")]
    CannotConvert(String),
    /// A finished export that would not play as planned; the text says why.
    #[error("{0}")]
    ExportCheckFailed(String),
}

impl CoreError {
    pub fn kind(&self) -> ErrorKind {
        match self {
            CoreError::InvalidArgument(_) => ErrorKind::InvalidArgument,
            CoreError::CannotConvert(_) => ErrorKind::CannotConvert,
            CoreError::ExportCheckFailed(_) => ErrorKind::ExportCheckFailed,
        }
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. Each kind has a fixed wire name: `ErrorKind::as_str()`.
    //! 2. A kind serialises as its wire name and reads back: JSON text, deserialised kind.
    //! 3. Wire names are unique: `as_str()` over `ErrorKind::ALL`.
    //! 4. A kind displays as its wire name: `to_string()`.
    //! 5. An invalid argument and a failed check of an export keep their message:
    //!    `CoreError::kind()`, `to_string()`.
    //! 6. `ALL` lists every kind, the FFmpeg kinds, `media_unreadable` and `ffmpeg_failed`
    //!    included: length and members of `ErrorKind::ALL`.

    use super::*;
    use std::collections::HashSet;

    const WIRE_NAMES: [(ErrorKind, &str); 12] = [
        (ErrorKind::InvalidArgument, "invalid_argument"),
        (ErrorKind::Io, "io"),
        (ErrorKind::Internal, "internal"),
        (ErrorKind::FfmpegNotFound, "ffmpeg_not_found"),
        (ErrorKind::FfmpegTooOld, "ffmpeg_too_old"),
        (ErrorKind::FfmpegMissingEncoder, "ffmpeg_missing_encoder"),
        (ErrorKind::FfmpegUnusable, "ffmpeg_unusable"),
        (ErrorKind::MediaUnreadable, "media_unreadable"),
        (ErrorKind::MediaTimedOut, "media_timed_out"),
        (ErrorKind::CannotConvert, "cannot_convert"),
        (ErrorKind::FfmpegFailed, "ffmpeg_failed"),
        (ErrorKind::ExportCheckFailed, "export_check_failed"),
    ];

    #[test]
    fn each_kind_has_a_fixed_wire_name() {
        for (kind, wire) in WIRE_NAMES {
            assert_eq!(kind.as_str(), wire, "{kind:?}");
        }
    }

    #[test]
    fn all_lists_every_kind() {
        assert_eq!(
            ErrorKind::ALL.len(),
            WIRE_NAMES.len(),
            "{:?}",
            ErrorKind::ALL
        );
        for (kind, _) in WIRE_NAMES {
            assert!(ErrorKind::ALL.contains(&kind), "{kind:?} missing in ALL");
        }
    }

    #[test]
    fn serialises_as_its_wire_name_and_reads_back() {
        for kind in ErrorKind::ALL {
            let json = serde_json::to_string(&kind).unwrap();
            assert_eq!(json, format!("\"{}\"", kind.as_str()), "{kind:?}");
            let back: ErrorKind = serde_json::from_str(&json).unwrap();
            assert_eq!(back, kind, "{json}");
        }
    }

    #[test]
    fn no_two_kinds_share_a_wire_name() {
        let names: HashSet<&str> = ErrorKind::ALL.iter().map(|kind| kind.as_str()).collect();
        assert_eq!(names.len(), ErrorKind::ALL.len(), "{names:?}");
    }

    #[test]
    fn displays_as_its_wire_name() {
        for kind in ErrorKind::ALL {
            assert_eq!(kind.to_string(), kind.as_str(), "{kind:?}");
        }
    }

    #[test]
    fn invalid_argument_is_shown_as_its_message() {
        let error = CoreError::InvalidArgument("The start must be before the end.".to_string());
        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
        assert_eq!(error.to_string(), "The start must be before the end.");
    }

    #[test]
    fn a_failed_check_is_shown_as_its_message() {
        let error = CoreError::ExportCheckFailed("The film is 3 s long, not 90 s.".to_string());
        assert_eq!(error.kind(), ErrorKind::ExportCheckFailed);
        assert_eq!(error.to_string(), "The film is 3 s long, not 90 s.");
    }
}
