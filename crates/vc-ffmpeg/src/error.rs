//! Errors of the FFmpeg layer.

use std::path::{Path, PathBuf};

use vc_core::error::ErrorKind;

use crate::version::{Version, MIN_VERSION};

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
    /// ffmpeg and ffprobe were not found. `settings_dir` is set when the folder from the
    /// settings was the place that should have had them, and `searched` then holds only that
    /// folder; otherwise it lists every folder looked at.
    #[error("{}", not_found_message(.settings_dir.as_deref()))]
    NotFound {
        settings_dir: Option<PathBuf>,
        searched: Vec<PathBuf>,
    },
    /// `tool` (`ffmpeg` or `ffprobe`) at `path` reports the version `found`, below `minimum`.
    #[error(
        "{tool} {found} at {} is too old. Video Converter needs FFmpeg {minimum} or newer: \
         update FFmpeg.",
        .path.display()
    )]
    TooOld {
        tool: &'static str,
        path: PathBuf,
        found: String,
        minimum: Version,
    },
    /// The ffmpeg at `path` lacks encoders the app cannot do without.
    #[error(
        "The FFmpeg at {} was built without {}. Install a complete build of FFmpeg; the GPL \
         builds include libx264.",
        .path.display(),
        .missing.join(" and ")
    )]
    MissingEncoders {
        path: PathBuf,
        missing: Vec<&'static str>,
    },
    /// The file at `path` did not answer `-version` or `-encoders` as FFmpeg does. `reason` is
    /// technical: why it did not start, or what it printed instead.
    #[error("{} could not be run as FFmpeg. Reinstall FFmpeg.", .path.display())]
    Unusable { path: PathBuf, reason: String },
    /// A path to a media file that FFmpeg cannot be given safely: not absolute, or not text.
    #[error(
        "The path \"{}\" cannot be used: a full (absolute) path made of readable text is needed.",
        .path.display()
    )]
    InvalidPath { path: PathBuf },
    /// ffprobe could not make sense of the file at `path`. `reason` is technical: what ffprobe
    /// printed.
    #[error(
        "{} is not a video or audio file that Video Converter can read.",
        .path.display()
    )]
    MediaUnreadable { path: PathBuf, reason: String },
    /// ffprobe did not say in time what the file at `path` holds. That says nothing about the
    /// file: it may lie on a sleeping disk or a slow network share.
    #[error("Reading {} took too long. Add it again to try once more.", .path.display())]
    ProbeTimedOut { path: PathBuf },
    /// FFmpeg started on a piece of work and ended with an error. `reason` is technical: the
    /// end of what it printed.
    #[error("FFmpeg could not finish its work on the file.")]
    JobFailed { reason: String },
    /// An export finished, but its file failed the check (`vc_core::export::check_export`).
    /// `reason` is written for the user.
    #[error("{reason}")]
    ExportCheckFailed { reason: String },
}

fn not_found_message(settings_dir: Option<&Path>) -> String {
    match settings_dir {
        Some(dir) => format!(
            "The FFmpeg folder from the settings, {}, does not contain ffmpeg and ffprobe. \
             Correct the folder or clear the setting.",
            dir.display()
        ),
        None => format!(
            "FFmpeg was not found. Install FFmpeg {MIN_VERSION} or newer, make sure ffmpeg and \
             ffprobe are on your PATH, and check again. If you had to change PATH, start Video \
             Converter again: a running app keeps the PATH it was started with."
        ),
    }
}

impl FfmpegError {
    pub fn kind(&self) -> ErrorKind {
        match self {
            FfmpegError::Io { .. } => ErrorKind::Io,
            FfmpegError::InvalidJobId(_) => ErrorKind::InvalidArgument,
            FfmpegError::NotFound { .. } => ErrorKind::FfmpegNotFound,
            FfmpegError::TooOld { .. } => ErrorKind::FfmpegTooOld,
            FfmpegError::MissingEncoders { .. } => ErrorKind::FfmpegMissingEncoder,
            FfmpegError::Unusable { .. } => ErrorKind::FfmpegUnusable,
            FfmpegError::InvalidPath { .. } => ErrorKind::InvalidArgument,
            FfmpegError::MediaUnreadable { .. } => ErrorKind::MediaUnreadable,
            FfmpegError::ProbeTimedOut { .. } => ErrorKind::MediaTimedOut,
            FfmpegError::JobFailed { .. } => ErrorKind::FfmpegFailed,
            FfmpegError::ExportCheckFailed { .. } => ErrorKind::ExportCheckFailed,
        }
    }

    /// Technical text for diagnosis, shown to the user only on request.
    pub fn detail(&self) -> Option<String> {
        match self {
            FfmpegError::Io { source, .. } => Some(source.to_string()),
            FfmpegError::NotFound { searched, .. } if !searched.is_empty() => {
                let folders: Vec<String> = searched
                    .iter()
                    .map(|dir| dir.display().to_string())
                    .collect();
                Some(folders.join("\n"))
            }
            FfmpegError::Unusable { reason, .. } => Some(reason.clone()),
            FfmpegError::MediaUnreadable { reason, .. } | FfmpegError::JobFailed { reason }
                if !reason.is_empty() =>
            {
                Some(reason.clone())
            }
            FfmpegError::InvalidJobId(_)
            | FfmpegError::JobFailed { .. }
            | FfmpegError::InvalidPath { .. }
            | FfmpegError::MediaUnreadable { .. }
            | FfmpegError::ProbeTimedOut { .. }
            | FfmpegError::NotFound { .. }
            | FfmpegError::TooOld { .. }
            | FfmpegError::MissingEncoders { .. }
            // The message says it all.
            | FfmpegError::ExportCheckFailed { .. } => None,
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
    //! 4. FFmpeg not found says what to install and where: `kind()`, `to_string()`.
    //! 5. FFmpeg not found lists the searched folders as detail, one per line, and none when
    //!    nothing was searched: `detail()`.
    //! 6. FFmpeg not found in the settings folder names that folder and the settings:
    //!    `kind()`, `to_string()`.
    //! 7. A too-old tool names the tool, version, path and minimum and says to update:
    //!    `kind()`, `to_string()`, `detail()`.
    //! 8. Missing encoders are named with the path: `kind()`, `to_string()`, `detail()`.
    //! 9. An unusable tool names its path and keeps the raw reason out of the message, in
    //!    detail: `kind()`, `to_string()`, `detail()`.
    //! 10. An invalid path names the path and asks for a full path: `kind()`, `to_string()`,
    //!     `detail()`.
    //! 11. Unreadable media names the file, says it is no video or audio file the app can read,
    //!     and keeps ffprobe's reason out of the message, in detail: `kind()`, `to_string()`,
    //!     `detail()`.
    //! 12. Unreadable media without a reason has no detail: `detail()`.
    //! 13. A failed job says in plain words that FFmpeg could not finish the work, and keeps
    //!     FFmpeg's output out of the message, in detail: `kind()`, `to_string()`, `detail()`.
    //! 14. A failed job without output has no detail: `detail()`.
    //! 15. A file that took too long to read is named, with what took long and what to do, and is
    //!     not called unreadable: `kind()`, `to_string()`, `detail()`.
    //! 16. A failed check of an export says why in its message and has no detail: `kind()`,
    //!     `to_string()`, `detail()`.

    use super::*;
    use crate::version::{Version, MIN_VERSION};
    use std::error::Error as _;
    use std::io;
    use std::path::PathBuf;

    fn assert_mentions(message: &str, parts: &[&str]) {
        for part in parts {
            assert!(message.contains(part), "{part:?} missing in {message:?}");
        }
    }

    fn assert_mentions_ignoring_case(message: &str, parts: &[&str]) {
        let lower = message.to_lowercase();
        for part in parts {
            assert!(
                lower.contains(&part.to_lowercase()),
                "{part:?} missing in {message:?}"
            );
        }
    }

    #[test]
    fn a_file_that_took_too_long_to_read_is_named_with_what_to_do() {
        let error = FfmpegError::ProbeTimedOut {
            path: PathBuf::from("/nas/Film.mkv"),
        };
        let message = error.to_string();

        assert_eq!(error.kind(), ErrorKind::MediaTimedOut);
        assert_mentions(&message, &["/nas/Film.mkv", "took too long", "again"]);
        assert!(!message.contains("not a video"), "{message:?}");
        assert_eq!(error.detail(), None);
    }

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

    #[test]
    fn ffmpeg_not_found_says_what_to_install_and_where() {
        let error = FfmpegError::NotFound {
            settings_dir: None,
            searched: vec![PathBuf::from("/usr/bin")],
        };
        let message = error.to_string();

        assert_eq!(error.kind(), ErrorKind::FfmpegNotFound);
        assert_mentions(&message, &["FFmpeg", "6.0", "PATH"]);
        assert_mentions_ignoring_case(&message, &["install"]);
    }

    #[test]
    fn ffmpeg_not_found_lists_the_searched_folders_as_detail() {
        let searched = vec![
            PathBuf::from("/usr/bin"),
            PathBuf::from("/opt/homebrew/bin"),
        ];
        let error = FfmpegError::NotFound {
            settings_dir: None,
            searched: searched.clone(),
        };

        let detail = error.detail().expect("the searched folders are the detail");

        let expected: Vec<String> = searched
            .iter()
            .map(|dir| dir.display().to_string())
            .collect();
        assert_eq!(detail.lines().collect::<Vec<_>>(), expected, "{detail:?}");
        let nothing_searched = FfmpegError::NotFound {
            settings_dir: None,
            searched: Vec::new(),
        };
        assert_eq!(nothing_searched.detail(), None);
    }

    #[test]
    fn ffmpeg_not_found_in_the_settings_folder_names_that_folder() {
        let folder = PathBuf::from("/Users/me/Tools/ffmpeg");
        let error = FfmpegError::NotFound {
            settings_dir: Some(folder.clone()),
            searched: vec![folder.clone()],
        };
        let message = error.to_string();

        assert_eq!(error.kind(), ErrorKind::FfmpegNotFound);
        assert_mentions(&message, &[&folder.display().to_string()]);
        assert_mentions_ignoring_case(&message, &["settings"]);
    }

    #[test]
    fn too_old_names_tool_version_path_and_minimum_and_says_to_update() {
        let path = PathBuf::from("/usr/local/bin/ffprobe");
        let error = FfmpegError::TooOld {
            tool: "ffprobe",
            path: path.clone(),
            found: "5.1.4".to_string(),
            minimum: MIN_VERSION,
        };
        let message = error.to_string();

        assert_eq!(error.kind(), ErrorKind::FfmpegTooOld);
        assert_eq!(error.detail(), None);
        assert_mentions(
            &message,
            &["ffprobe", "5.1.4", &path.display().to_string(), "6.0"],
        );
        assert_mentions_ignoring_case(&message, &["update"]);
    }

    #[test]
    fn too_old_shows_the_minimum_it_was_given() {
        // `to_string()`: the minimum comes from the field, not from a hard-coded text.
        let error = FfmpegError::TooOld {
            tool: "ffmpeg",
            path: PathBuf::from("/usr/bin/ffmpeg"),
            found: "6.1".to_string(),
            minimum: Version { major: 7, minor: 1 },
        };

        assert_mentions(&error.to_string(), &["7.1"]);
    }

    #[test]
    fn missing_encoders_are_named_with_the_path() {
        let path = PathBuf::from("/usr/bin/ffmpeg");
        let error = FfmpegError::MissingEncoders {
            path: path.clone(),
            missing: vec!["aac", "libx264"],
        };
        let message = error.to_string();

        assert_eq!(error.kind(), ErrorKind::FfmpegMissingEncoder);
        assert_eq!(error.detail(), None);
        assert_mentions(&message, &["aac", "libx264", &path.display().to_string()]);
    }

    #[test]
    fn unusable_names_the_path_and_keeps_the_reason_in_detail() {
        let path = PathBuf::from("/opt/homebrew/bin/ffmpeg");
        let reason = "dyld: Library not loaded: /opt/homebrew/opt/x264/lib/libx264.164.dylib";
        let error = FfmpegError::Unusable {
            path: path.clone(),
            reason: reason.to_string(),
        };
        let message = error.to_string();

        assert_eq!(error.kind(), ErrorKind::FfmpegUnusable);
        assert_eq!(error.detail(), Some(reason.to_string()));
        assert_mentions(&message, &[&path.display().to_string()]);
        assert!(!message.contains(reason), "raw output in {message:?}");
    }

    #[test]
    fn invalid_path_names_the_path_and_asks_for_a_full_path() {
        let path = PathBuf::from("Videos/film.mp4");
        let error = FfmpegError::InvalidPath { path: path.clone() };
        let message = error.to_string();

        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
        assert_eq!(error.detail(), None);
        assert_mentions(&message, &[&path.display().to_string()]);
        let lower = message.to_lowercase();
        assert!(
            lower.contains("full") || lower.contains("absolute"),
            "no word for a full path in {message:?}"
        );
    }

    #[test]
    fn unreadable_media_names_the_file_and_keeps_the_reason_in_detail() {
        let path = PathBuf::from("/Users/me/Movies/notes.mp4");
        let reason = "[mov,mp4,m4a,3gp,3g2,mj2 @ 0x74cc44000] moov atom not found\n\
                      file:/Users/me/Movies/notes.mp4: Invalid data found when processing input";
        let error = FfmpegError::MediaUnreadable {
            path: path.clone(),
            reason: reason.to_string(),
        };
        let message = error.to_string();

        assert_eq!(error.kind(), ErrorKind::MediaUnreadable);
        assert_eq!(error.detail(), Some(reason.to_string()));
        assert_mentions(&message, &[&path.display().to_string()]);
        assert_mentions_ignoring_case(&message, &["video", "audio", "not"]);
        assert!(!message.contains("moov atom"), "raw output in {message:?}");
    }

    #[test]
    fn unreadable_media_without_a_reason_has_no_detail() {
        let error = FfmpegError::MediaUnreadable {
            path: PathBuf::from("/Users/me/Movies/notes.mp4"),
            reason: String::new(),
        };

        assert_eq!(error.detail(), None);
    }

    #[test]
    fn a_failed_job_says_ffmpeg_could_not_finish_and_keeps_its_output_in_detail() {
        let reason = "Stream map '0:V:0' matches no streams.\n\
                      To ignore this, add a trailing '?' to the map.";
        let error = FfmpegError::JobFailed {
            reason: reason.to_string(),
        };
        let message = error.to_string();

        assert_eq!(error.kind(), ErrorKind::FfmpegFailed);
        assert_eq!(error.detail(), Some(reason.to_string()));
        assert_mentions(&message, &["FFmpeg"]);
        assert!(
            !message.contains("matches no streams"),
            "raw output in {message:?}"
        );
    }

    #[test]
    fn a_failed_job_without_output_has_no_detail() {
        let error = FfmpegError::JobFailed {
            reason: String::new(),
        };

        assert_eq!(error.detail(), None);
    }

    #[test]
    fn a_failed_check_says_why_in_its_message() {
        let error = FfmpegError::ExportCheckFailed {
            reason: "The finished file is 3.0 s long, but the film is 90.0 s.".to_owned(),
        };

        assert_eq!(error.kind(), ErrorKind::ExportCheckFailed);
        assert_eq!(
            error.to_string(),
            "The finished file is 3.0 s long, but the film is 90.0 s."
        );
        assert_eq!(error.detail(), None);
    }
}
