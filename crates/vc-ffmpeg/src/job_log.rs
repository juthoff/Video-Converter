//! Keeps FFmpeg's stderr of each job in its own log file.
//!
//! The app log says that a job failed; this file says why, in FFmpeg's own words.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::error::FfmpegError;

/// Where the stderr of job `job_id` is kept: `<log_dir>/jobs/<job_id>.log`.
///
/// The id becomes a file name, so anything but ASCII letters, digits, `-` and `_` is refused.
/// So are the names Windows reserves for devices (`CON`, `NUL`, `COM1`, …), which would open the
/// device instead of a file even with an extension. That keeps the file inside `jobs/` whatever
/// the caller passes.
pub fn job_log_path(log_dir: &Path, job_id: &str) -> Result<PathBuf, FfmpegError> {
    let is_file_name_safe = !job_id.is_empty()
        && job_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !is_windows_device_name(job_id);
    if !is_file_name_safe {
        return Err(FfmpegError::InvalidJobId(job_id.to_owned()));
    }
    Ok(log_dir.join("jobs").join(format!("{job_id}.log")))
}

/// Whether Windows treats `name` as a device: `CON`, `PRN`, `AUX`, `NUL`, `COM0`-`COM9` and
/// `LPT0`-`LPT9`, in any case. Refused on every platform so that an id is valid everywhere.
fn is_windows_device_name(name: &str) -> bool {
    // INVARIANT: only complete together with the character check in `job_log_path`, which already
    // refuses the other device spellings (`CONIN$`, `COM¹`, `NUL.txt`, a trailing space or dot).
    let name = name.to_ascii_uppercase();
    let is_numbered_port = |prefix: &str| {
        name.strip_prefix(prefix)
            .is_some_and(|rest| matches!(rest.as_bytes(), [b'0'..=b'9']))
    };
    matches!(name.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || is_numbered_port("COM")
        || is_numbered_port("LPT")
}

/// The open stderr log of one job. Write FFmpeg's stderr into it as it arrives.
#[derive(Debug)]
pub struct JobLog {
    path: PathBuf,
    file: File,
}

impl JobLog {
    /// Creates the log of `job_id`, replacing one left by an earlier job with the same id.
    pub fn create(log_dir: &Path, job_id: &str) -> Result<Self, FfmpegError> {
        let path = job_log_path(log_dir, job_id)?;
        let io_error = |source| FfmpegError::Io {
            context: format!("Could not create the job log {}", path.display()),
            source,
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(io_error)?;
        }
        let file = File::create(&path).map_err(io_error)?;
        Ok(Self { path, file })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Write for JobLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. A job's log lives at `<log_dir>/jobs/<job_id>.log`: returned path.
    //! 2. Ids that could escape `jobs/`, are empty or are Windows device names (in any case) are
    //!    rejected: `FfmpegError::InvalidJobId(id)`.
    //! 3. Names that only resemble a device name (`COM10`, `CONSOLE`, …) are valid:
    //!    returned path.
    //! 4. Written bytes reach the file: `JobLog::path()`, file contents after `flush`.
    //! 5. Creating the log again for the same id starts empty: file contents.
    //! 6. An invalid id creates nothing: error variant, entries in `log_dir`.
    //! 7. An unusable log dir is an I/O error: `kind()`, `detail()`.

    use super::*;
    use vc_core::error::ErrorKind;

    const INVALID_IDS: [&str; 16] = [
        "", "../x", "a/b", "a\\b", "a.b", "job 1", "ä", "CON", "PRN", "nul", "Aux", "COM0", "Com1",
        "LPT0", "lpt1", "LPT9",
    ];

    #[test]
    fn job_log_lives_under_jobs_named_after_the_id() {
        let log_dir = Path::new("/logs");
        for id in ["job-1", "A_b", "0", "2026-12-09_export"] {
            assert_eq!(
                job_log_path(log_dir, id).unwrap(),
                log_dir.join("jobs").join(format!("{id}.log")),
                "{id}"
            );
        }
    }

    #[test]
    fn rejects_empty_ids_and_ids_with_other_characters() {
        for id in INVALID_IDS {
            assert!(
                matches!(
                    job_log_path(Path::new("/logs"), id),
                    Err(FfmpegError::InvalidJobId(rejected)) if rejected == id
                ),
                "{id:?}"
            );
        }
    }

    #[test]
    fn names_that_only_resemble_a_device_name_are_valid() {
        // Returned path for each id: only single-digit ports and the exact four names are devices.
        let log_dir = Path::new("/logs");
        for id in [
            "COM10", "lpt10", "CONSOLE", "NULL", "com", "LPT", "AUX1", "CON_1",
        ] {
            assert_eq!(
                job_log_path(log_dir, id).ok(),
                Some(log_dir.join("jobs").join(format!("{id}.log"))),
                "{id}"
            );
        }
    }

    #[test]
    fn written_bytes_reach_the_file() {
        let dir = tempfile::tempdir().unwrap();

        let mut log = JobLog::create(dir.path(), "job-1").unwrap();
        log.write_all(b"frame=  1 fps=0.0\n").unwrap();
        log.flush().unwrap();

        assert_eq!(log.path(), job_log_path(dir.path(), "job-1").unwrap());
        assert_eq!(
            fs::read_to_string(log.path()).unwrap(),
            "frame=  1 fps=0.0\n"
        );
    }

    #[test]
    fn creating_the_log_again_starts_empty() {
        let dir = tempfile::tempdir().unwrap();
        {
            let mut first = JobLog::create(dir.path(), "job-1").unwrap();
            first.write_all(b"first run\n").unwrap();
            first.flush().unwrap();
        }

        let second = JobLog::create(dir.path(), "job-1").unwrap();

        assert_eq!(fs::read_to_string(second.path()).unwrap(), "");
    }

    #[test]
    fn invalid_id_creates_nothing() {
        let dir = tempfile::tempdir().unwrap();
        for id in INVALID_IDS {
            let error = JobLog::create(dir.path(), id).err();
            assert!(
                matches!(error, Some(FfmpegError::InvalidJobId(_))),
                "{id:?}: {error:?}"
            );
        }

        let entries: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
        assert!(entries.is_empty(), "{entries:?}");
    }

    #[test]
    fn unusable_log_dir_is_an_io_error_with_detail() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("not-a-dir");
        fs::write(&file, "").unwrap();

        let error = JobLog::create(&file.join("logs"), "job-1")
            .expect_err("creating a log under a regular file must fail");

        assert_eq!(error.kind(), ErrorKind::Io, "{error:?}");
        assert!(error.detail().is_some(), "{error:?}");
    }
}
