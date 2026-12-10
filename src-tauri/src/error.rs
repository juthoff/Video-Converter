//! The error every Tauri command returns to the UI.
//!
//! A failing command rejects with `{kind, message, detail}`; `ui/src/backend.ts` mirrors it as
//! `BackendError`. See `docs/architecture.md`, "Errors and logging".

use serde::Serialize;
use vc_core::error::{CoreError, ErrorKind};
use vc_ffmpeg::error::FfmpegError;

/// What the UI gets when a command fails.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandError {
    /// What went wrong, as a stable name the UI can switch on.
    pub kind: ErrorKind,
    /// One or two sentences for the user.
    pub message: String,
    /// Technical text for diagnosis, such as an OS error or FFmpeg's output. Always present on
    /// the wire, `null` when there is none.
    pub detail: Option<String>,
}

impl CommandError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            detail: None,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Internal, message)
    }
}

impl From<CoreError> for CommandError {
    fn from(error: CoreError) -> Self {
        Self::new(error.kind(), error.to_string())
    }
}

impl From<FfmpegError> for CommandError {
    fn from(error: FfmpegError) -> Self {
        Self {
            kind: error.kind(),
            message: error.to_string(),
            detail: error.detail(),
        }
    }
}

impl From<std::io::Error> for CommandError {
    fn from(error: std::io::Error) -> Self {
        Self::new(ErrorKind::Io, "A file operation failed.").with_detail(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. Serialises to exactly `kind`, `message` and `detail` (null when absent): JSON value.
    //! 2. Serialises a detail as a string: JSON value.
    //! 3. `internal` builds an internal error without detail: `kind`, `message`, `detail`.
    //! 4. A domain error keeps its kind and message: `kind`, `message`, `detail`.
    //! 5. An FFmpeg I/O error shows its context and keeps the cause: `kind`, `message`, `detail`.
    //! 6. An invalid job id becomes an invalid argument: `kind`, `message`, `detail`.
    //! 7. A bare I/O error gets a generic message and keeps the cause: `kind`, `message`, `detail`.
    //! 8. FFmpeg not found reaches the UI as `ffmpeg_not_found` with its message and the
    //!    searched folders as detail: JSON value.
    //! 9. A failed FFmpeg job reaches the UI as `ffmpeg_failed` with FFmpeg's output as detail:
    //!    JSON value.

    use super::*;
    use serde_json::json;
    use std::io;
    use std::path::PathBuf;

    #[test]
    fn serialises_to_kind_message_and_null_detail() {
        let error = CommandError::new(
            ErrorKind::InvalidArgument,
            "The start must be before the end.",
        );
        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            json!({
                "kind": "invalid_argument",
                "message": "The start must be before the end.",
                "detail": null,
            })
        );
    }

    #[test]
    fn serialises_a_detail_as_a_string() {
        let error = CommandError::new(ErrorKind::Io, "Could not read the project.")
            .with_detail("No such file or directory (os error 2)");
        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            json!({
                "kind": "io",
                "message": "Could not read the project.",
                "detail": "No such file or directory (os error 2)",
            })
        );
    }

    #[test]
    fn internal_builds_an_internal_error_without_detail() {
        let error = CommandError::internal("Something went wrong.");
        assert_eq!(
            error,
            CommandError {
                kind: ErrorKind::Internal,
                message: "Something went wrong.".to_string(),
                detail: None,
            }
        );
    }

    #[test]
    fn domain_error_keeps_its_kind_and_message() {
        let error = CommandError::from(CoreError::InvalidArgument(
            "The start must be before the end.".to_string(),
        ));
        assert_eq!(
            error,
            CommandError {
                kind: ErrorKind::InvalidArgument,
                message: "The start must be before the end.".to_string(),
                detail: None,
            }
        );
    }

    #[test]
    fn ffmpeg_io_error_shows_its_context_and_keeps_the_cause() {
        let error = CommandError::from(FfmpegError::Io {
            context: "Could not create the job log /x/y.log".to_string(),
            source: io::Error::new(io::ErrorKind::PermissionDenied, "permission denied"),
        });
        assert_eq!(
            error,
            CommandError {
                kind: ErrorKind::Io,
                message: "Could not create the job log /x/y.log".to_string(),
                detail: Some("permission denied".to_string()),
            }
        );
    }

    #[test]
    fn invalid_job_id_becomes_an_invalid_argument() {
        let ffmpeg_error = FfmpegError::InvalidJobId("../x".to_string());
        let message = ffmpeg_error.to_string();

        let error = CommandError::from(ffmpeg_error);

        assert_eq!(
            error,
            CommandError {
                kind: ErrorKind::InvalidArgument,
                message,
                detail: None,
            }
        );
    }

    #[test]
    fn bare_io_error_gets_a_generic_message_and_keeps_the_cause() {
        let error = CommandError::from(io::Error::new(io::ErrorKind::NotFound, "disk gone"));
        assert_eq!(
            error,
            CommandError {
                kind: ErrorKind::Io,
                message: "A file operation failed.".to_string(),
                detail: Some("disk gone".to_string()),
            }
        );
    }

    #[test]
    fn ffmpeg_not_found_reaches_the_ui_as_ffmpeg_not_found() {
        let ffmpeg_error = FfmpegError::NotFound {
            settings_dir: None,
            searched: vec![PathBuf::from("/usr/bin")],
        };
        let message = ffmpeg_error.to_string();
        let detail = ffmpeg_error.detail();

        let error = CommandError::from(ffmpeg_error);

        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            json!({
                "kind": "ffmpeg_not_found",
                "message": message,
                "detail": detail,
            })
        );
    }

    #[test]
    fn a_failed_ffmpeg_job_reaches_the_ui_as_ffmpeg_failed() {
        let ffmpeg_error = FfmpegError::JobFailed {
            reason: "Stream map '0:V:0' matches no streams.".to_string(),
        };
        let message = ffmpeg_error.to_string();

        let error = CommandError::from(ffmpeg_error);

        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            json!({
                "kind": "ffmpeg_failed",
                "message": message,
                "detail": "Stream map '0:V:0' matches no streams.",
            })
        );
    }
}
