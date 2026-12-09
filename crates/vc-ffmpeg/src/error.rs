//! Errors of the FFmpeg layer.

use vc_core::error::ErrorKind;

/// An error of the FFmpeg layer. Its `Display` text is written for the user; the technical
/// cause is in [`FfmpegError::detail`].
#[derive(Debug, thiserror::Error)]
pub enum FfmpegError {
    /// A file operation failed. `context` says what the app was doing.
    #[error("{context}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },
    /// A job id that cannot be used as a file name.
    #[error(
        "The job id \"{0}\" is not valid: only letters, digits, - and _ are allowed, and it must \
         not be a device name such as CON or NUL."
    )]
    InvalidJobId(String),
}

impl FfmpegError {
    pub fn kind(&self) -> ErrorKind {
        match self {
            FfmpegError::Io { .. } => ErrorKind::Io,
            FfmpegError::InvalidJobId(_) => ErrorKind::InvalidArgument,
        }
    }

    /// Technical text for diagnosis, shown to the user only on request.
    pub fn detail(&self) -> Option<String> {
        match self {
            FfmpegError::Io { source, .. } => Some(source.to_string()),
            FfmpegError::InvalidJobId(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. A failed file operation shows its context and keeps the cause: `kind()`, `to_string()`,
    //!    `detail()`, `source()`.
    //! 2. An invalid job id names the id and the allowed characters: `kind()`, `to_string()`,
    //!    `detail()`.
    //! 3. An invalid job id message says device names are refused too: `to_string()`.

    use super::*;
    use std::error::Error as _;
    use std::io;

    #[test]
    fn io_error_shows_its_context_and_keeps_the_cause_as_detail() {
        let error = FfmpegError::Io {
            context: "Could not create the job log /x/y.log".to_string(),
            source: io::Error::new(io::ErrorKind::PermissionDenied, "permission denied"),
        };

        assert_eq!(error.kind(), ErrorKind::Io);
        assert_eq!(error.to_string(), "Could not create the job log /x/y.log");
        assert_eq!(error.detail(), Some("permission denied".to_string()));
        assert_eq!(
            error.source().map(|cause| cause.to_string()),
            Some("permission denied".to_string())
        );
    }

    #[test]
    fn invalid_job_id_names_the_id_and_the_allowed_characters() {
        let error = FfmpegError::InvalidJobId("../x".to_string());
        let message = error.to_string();

        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
        assert_eq!(error.detail(), None);
        for part in ["../x", "letters", "digits", "-", "_"] {
            assert!(message.contains(part), "{part:?} missing in {message:?}");
        }
    }

    #[test]
    fn invalid_job_id_says_device_names_are_refused() {
        // `to_string()`: a user who typed `CON` learns why it was refused.
        let message = FfmpegError::InvalidJobId("CON".to_string()).to_string();

        for part in ["device name", "CON", "NUL"] {
            assert!(message.contains(part), "{part:?} missing in {message:?}");
        }
    }
}
