//! Runs FFmpeg for work that takes a while and that the user may no longer want: it can be
//! cancelled, and it can run at low priority so that it never competes with an export.
//!
//! [`crate::run`] is for questions FFmpeg answers at once; this is for work.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use crate::error::FfmpegError;

/// Tells a running job to stop. Clones share the state, so one can stay with whoever may
/// cancel while the other goes with the job.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// How much of the machine a job may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    /// As any program.
    Normal,
    /// Behind everything else: for previews, which must never slow an export or the window.
    Low,
}

/// How a job ended when it did not fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobEnd {
    Finished,
    /// Stopped because its [`CancelToken`] said so. Whatever it was writing is incomplete.
    Cancelled,
    /// Stopped because it ran longer than it was given. Only [`run_within`] ends a job so.
    TimedOut,
}

/// How often a running job is checked for having ended or been cancelled.
// A cancel, a time limit and the end of every job are noticed up to this much late. A thumbnail
// strip is 21 short runs one after the other, so the delay adds up; keep it small.
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// The most of FFmpeg's complaints that is kept for the error, counted from the end: the last
/// lines say what went wrong.
const MAX_REASON_CHARS: usize = 2000;

/// The most of stderr that is held in memory while a job runs. A job that prints more keeps
/// its beginning; with `-v error` FFmpeg stays far below this.
// The reason of such a job is then the end of that beginning, not the end of all it printed.
const MAX_STDERR_BYTES: u64 = 256 * 1024;

/// The program and arguments that start `program` at `priority`.
///
/// On Unix a low-priority job is started through `nice`, which lowers the priority and then
/// becomes the program: same process, so cancelling still reaches it. Windows has no such
/// program; there the priority is set on the process when it is created.
pub fn command_line(
    program: &Path,
    args: &[String],
    priority: Priority,
) -> (OsString, Vec<OsString>) {
    let args = args.iter().map(OsString::from);
    if cfg!(unix) && priority == Priority::Low {
        let wrapped = ["-n", "10"]
            .map(OsString::from)
            .into_iter()
            .chain([program.as_os_str().to_owned()])
            .chain(args)
            .collect();
        return (OsString::from("nice"), wrapped);
    }
    (program.as_os_str().to_owned(), args.collect())
}

/// Runs `program` and waits until it ends or `cancel` is set, whichever comes first.
///
/// A cancelled job is killed and collected before this returns. A job that ends with an error
/// is a [`FfmpegError::JobFailed`] with the end of what it printed.
pub fn run(
    program: &Path,
    args: &[String],
    priority: Priority,
    cancel: &CancelToken,
) -> Result<JobEnd, FfmpegError> {
    run_until(program, args, priority, cancel, None)
}

/// [`run`] for work with a known size: a job still running after `limit` is killed and
/// collected like a cancelled one, and reported as [`JobEnd::TimedOut`].
pub fn run_within(
    program: &Path,
    args: &[String],
    priority: Priority,
    cancel: &CancelToken,
    limit: Duration,
) -> Result<JobEnd, FfmpegError> {
    run_until(
        program,
        args,
        priority,
        cancel,
        Some(Instant::now() + limit),
    )
}

fn run_until(
    program: &Path,
    args: &[String],
    priority: Priority,
    cancel: &CancelToken,
    deadline: Option<Instant>,
) -> Result<JobEnd, FfmpegError> {
    if cancel.is_cancelled() {
        return Ok(JobEnd::Cancelled);
    }
    let (starter, starter_args) = command_line(program, args, priority);
    let mut command = Command::new(starter);
    command
        .args(starter_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    configure_process(&mut command, priority);
    let failed = |source: io::Error| FfmpegError::Io {
        context: format!("Could not run {}", program.display()),
        source,
    };
    let mut child = command.spawn().map_err(failed)?;

    // Read while the job runs: one that fills the pipe would otherwise wait for ever.
    let stderr = read_in_background(child.stderr.take());
    let status = loop {
        // INVARIANT: the cancel is looked at before the time limit and before the exit: a job
        // that is cancelled and also over time, or has just ended, counts as cancelled.
        if cancel.is_cancelled() {
            stop(&mut child);
            return Ok(JobEnd::Cancelled);
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            stop(&mut child);
            return Ok(JobEnd::TimedOut);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(POLL_INTERVAL),
            Err(error) => {
                stop(&mut child);
                return Err(failed(error));
            }
        }
    };
    if status.success() {
        return Ok(JobEnd::Finished);
    }
    // The reader ends when the pipe closes, which the exit of the job did. A job that left a
    // process of its own behind keeps the pipe open, so the wait is limited.
    let printed = stderr.recv_timeout(OUTPUT_GRACE).unwrap_or_default();
    Err(FfmpegError::JobFailed {
        reason: tail(printed.trim(), MAX_REASON_CHARS).to_owned(),
    })
}

/// How long the output of an ended job is waited for.
const OUTPUT_GRACE: Duration = Duration::from_millis(500);

/// The last `max` characters of `text`.
fn tail(text: &str, max: usize) -> &str {
    let skip = text.chars().count().saturating_sub(max);
    text.char_indices()
        .nth(skip)
        .map_or("", |(at, _)| &text[at..])
}

/// Ends a job that is no longer wanted and collects it, so that it does not linger.
fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Reads `pipe` to its end on a thread of its own and hands over the text when done.
fn read_in_background<R: Read + Send + 'static>(pipe: Option<R>) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(pipe) = pipe {
            let mut limited = pipe.take(MAX_STDERR_BYTES);
            let _ = limited.read_to_end(&mut bytes);
            // Past the limit the rest is read and dropped, so the job is not left blocked on
            // a full pipe.
            let _ = io::copy(&mut limited.into_inner(), &mut io::sink());
        }
        // Nobody listens any more after a cancel; that is fine.
        let _ = sender.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    receiver
}

/// On Windows: no console window flashing up, and the priority class for [`Priority::Low`].
#[cfg(windows)]
fn configure_process(command: &mut Command, priority: Priority) {
    use std::os::windows::process::CommandExt;
    // Process creation flags of the Win32 `CreateProcess`; `std` does not name them.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
    let low = match priority {
        Priority::Low => BELOW_NORMAL_PRIORITY_CLASS,
        Priority::Normal => 0,
    };
    command.creation_flags(CREATE_NO_WINDOW | low);
}

#[cfg(not(windows))]
fn configure_process(_command: &mut Command, _priority: Priority) {}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (`run` with real small Unix programs, `/bin/sh`
    //! and `/bin/sleep`, so those scenarios are Unix only):
    //!
    //! `CancelToken`
    //! 1. A new token is not cancelled; `cancel` cancels it, also twice: `is_cancelled()`.
    //! 2. Clones share the state, also across threads, and separate tokens do not:
    //!    `is_cancelled()` of the original, the clone and another token.
    //!
    //! `command_line`
    //! 3. Normal priority runs the program with the arguments as they are: returned program and
    //!    arguments.
    //! 4. Low priority on Unix runs the program under `nice -n 10`: returned program and
    //!    arguments.
    //! 5. Low priority on Windows runs the program as it is (the priority class is set on the
    //!    process): returned program and arguments.
    //!
    //! `run`
    //! 6. A program that exits with 0 has finished, at either priority: `Ok(JobEnd::Finished)`.
    //! 7. A non-zero exit is a failed job whose reason is the trimmed stderr, at either priority:
    //!    error variant, `kind()`, `reason`.
    //! 8. A non-zero exit without output is a failed job with an empty reason and no detail:
    //!    `reason`, `detail()`.
    //! 9. The reason is the last 2000 characters of stderr, counted in characters: number of
    //!    characters, its end, the start left out.
    //! 10. A megabyte on stderr does not block the job, and its reason is still cut to 2000
    //!     characters: result within 10 seconds, number of characters of `reason`.
    //! 11. A megabyte on stdout does not block the job (stdout is discarded): result within 10
    //!     seconds.
    //! 12. stdin is empty: a program that reads a line gets none: `Ok(JobEnd::Finished)` from a
    //!     script that exits 5 when it can read one.
    //! 13. A token cancelled before the call starts nothing: `Ok(JobEnd::Cancelled)`, the file
    //!     the program would have written does not exist.
    //! 14. A token cancelled while the program runs kills it within about a second and reaps it,
    //!     at either priority: `Ok(JobEnd::Cancelled)`, time from cancel to return, the process
    //!     id no longer exists (not even as a zombie).
    //! 15. A program that cannot be started is an I/O error: error variant, `kind()`.
    //!
    //! `run_within`
    //! 16. A program still running at the limit is killed and reaped, at either priority:
    //!     `Ok(JobEnd::TimedOut)`, time from start to return (not before the limit, within two
    //!     seconds after it), the process id no longer exists (not even as a zombie).
    //! 17. A program that ends within the limit is not affected by it: `Ok(JobEnd::Finished)`
    //!     for exit 0, a failed job with the trimmed stderr as `reason` for exit 1.
    //! 18. A token cancelled while the program runs wins over a limit far ahead: the program is
    //!     killed and reaped within about a second: `Ok(JobEnd::Cancelled)`, time from cancel to
    //!     return, the process id no longer exists.
    //! 19. A token cancelled before the call wins over a limit that is already over, and
    //!     nothing is started: `Ok(JobEnd::Cancelled)`, the file the program would have written
    //!     does not exist.

    use super::*;
    use crate::error::FfmpegError;
    use std::ffi::OsString;
    use std::path::Path;
    use std::thread;
    use vc_core::error::ErrorKind;

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    fn os_strings(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    // ----- CancelToken -----

    #[test]
    fn a_new_token_is_not_cancelled_and_cancel_cancels_it() {
        let token = CancelToken::default();
        assert!(!token.is_cancelled());

        token.cancel();
        assert!(token.is_cancelled());

        token.cancel();
        assert!(token.is_cancelled());
    }

    #[test]
    fn clones_of_a_token_share_its_state_and_other_tokens_do_not() {
        let original = CancelToken::default();
        let clone = original.clone();
        let other = CancelToken::default();

        clone.cancel();

        assert!(original.is_cancelled());
        assert!(!other.is_cancelled());

        let token = CancelToken::default();
        let remote = token.clone();
        thread::spawn(move || remote.cancel()).join().unwrap();
        assert!(token.is_cancelled(), "cancelled on another thread");
    }

    // ----- command_line -----

    #[test]
    fn normal_priority_runs_the_program_as_it_is() {
        let program = Path::new("/usr/local/bin/ffmpeg");
        let args = strings(&["-i", "file:/videos/a b.mp4", "-y"]);

        let (command, arguments) = command_line(program, &args, Priority::Normal);

        assert_eq!(command, OsString::from("/usr/local/bin/ffmpeg"));
        assert_eq!(arguments, os_strings(&["-i", "file:/videos/a b.mp4", "-y"]));
    }

    #[cfg(unix)]
    #[test]
    fn low_priority_runs_the_program_under_nice_10_on_unix() {
        let program = Path::new("/usr/local/bin/ffmpeg");
        let args = strings(&["-i", "file:/videos/a b.mp4", "-y"]);

        let (command, arguments) = command_line(program, &args, Priority::Low);

        assert_eq!(command, OsString::from("nice"));
        assert_eq!(
            arguments,
            os_strings(&[
                "-n",
                "10",
                "/usr/local/bin/ffmpeg",
                "-i",
                "file:/videos/a b.mp4",
                "-y"
            ])
        );
    }

    #[cfg(windows)]
    #[test]
    fn low_priority_runs_the_program_as_it_is_on_windows() {
        let program = Path::new("C:\\ffmpeg\\bin\\ffmpeg.exe");
        let args = strings(&["-i", "file:C:\\videos\\a b.mp4", "-y"]);

        let (command, arguments) = command_line(program, &args, Priority::Low);

        assert_eq!(command, OsString::from("C:\\ffmpeg\\bin\\ffmpeg.exe"));
        assert_eq!(
            arguments,
            os_strings(&["-i", "file:C:\\videos\\a b.mp4", "-y"])
        );
    }

    // ----- run -----

    #[test]
    fn a_program_that_cannot_be_started_is_an_io_error() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("no-such-ffmpeg");

        let result = run(&missing, &[], Priority::Normal, &CancelToken::default());

        match result {
            Err(error @ FfmpegError::Io { .. }) => assert_eq!(error.kind(), ErrorKind::Io),
            other => panic!("expected an I/O error, got {other:?}"),
        }
    }

    #[cfg(unix)]
    mod unix {
        use super::*;
        use std::fs;
        use std::path::Path;
        use std::process::{Command, Stdio};
        use std::sync::mpsc;
        use std::thread;
        use std::time::{Duration, Instant};

        const PRIORITIES: [Priority; 2] = [Priority::Normal, Priority::Low];

        /// Runs `script` with `/bin/sh -c`.
        fn sh(
            script: &str,
            priority: Priority,
            cancel: &CancelToken,
        ) -> Result<JobEnd, FfmpegError> {
            run(
                Path::new("/bin/sh"),
                &strings(&["-c", script]),
                priority,
                cancel,
            )
        }

        /// Runs `script` on a thread of its own and waits at most `limit` for the result, so
        /// that a job that blocks fails the test instead of hanging it. The token is cancelled
        /// when the time is up, to end the program.
        fn sh_within(script: &str, limit: Duration) -> Result<JobEnd, FfmpegError> {
            let cancel = CancelToken::default();
            let (sender, receiver) = mpsc::channel();
            let token = cancel.clone();
            let script = script.to_owned();
            thread::spawn(move || {
                let _ = sender.send(sh(&script, Priority::Normal, &token));
            });
            receiver.recv_timeout(limit).unwrap_or_else(|_| {
                cancel.cancel();
                panic!("the job did not end within {limit:?}")
            })
        }

        fn reason_of(result: Result<JobEnd, FfmpegError>) -> String {
            match result {
                Err(FfmpegError::JobFailed { reason }) => reason,
                other => panic!("expected a failed job, got {other:?}"),
            }
        }

        /// Waits until `path` holds a line of text, and returns it.
        fn wait_for_line(path: &Path) -> String {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Ok(text) = fs::read_to_string(path) {
                    if text.ends_with('\n') {
                        return text.trim().to_owned();
                    }
                }
                assert!(Instant::now() < deadline, "{path:?} was never written");
                thread::sleep(Duration::from_millis(10));
            }
        }

        /// Whether a process with this id exists, zombies included.
        fn process_exists(pid: &str) -> bool {
            Command::new("kill")
                .args(["-0", pid])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .expect("kill could not be started")
                .success()
        }

        #[test]
        fn a_program_that_exits_with_0_has_finished() {
            for priority in PRIORITIES {
                let result = sh("exit 0", priority, &CancelToken::default());

                assert!(
                    matches!(result, Ok(JobEnd::Finished)),
                    "{priority:?}: {result:?}"
                );
            }
        }

        #[test]
        fn a_non_zero_exit_is_a_failed_job_with_the_trimmed_stderr_as_reason() {
            for priority in PRIORITIES {
                let result = sh(
                    "echo '  oops  ' >&2; echo >&2; exit 1",
                    priority,
                    &CancelToken::default(),
                );

                if let Err(error) = &result {
                    assert_eq!(error.kind(), ErrorKind::FfmpegFailed, "{priority:?}");
                }
                assert_eq!(reason_of(result), "oops", "{priority:?}");
            }
        }

        #[test]
        fn a_non_zero_exit_without_output_has_an_empty_reason_and_no_detail() {
            let result = sh("exit 3", Priority::Normal, &CancelToken::default());

            match result {
                Err(error @ FfmpegError::JobFailed { .. }) => {
                    assert!(
                        matches!(&error, FfmpegError::JobFailed { reason } if reason.is_empty()),
                        "{error:?}"
                    );
                    assert_eq!(error.detail(), None);
                }
                other => panic!("expected a failed job, got {other:?}"),
            }
        }

        #[test]
        fn the_reason_is_the_last_2000_characters_of_stderr() {
            // 2500 two-byte characters between a start and an end that have none.
            let script = "printf START >&2; i=0; \
                          while [ $i -lt 2500 ]; do printf 'é' >&2; i=$((i+1)); done; \
                          printf END >&2; exit 1";

            let reason = reason_of(sh(script, Priority::Normal, &CancelToken::default()));

            assert_eq!(reason.chars().count(), 2000, "{} bytes", reason.len());
            assert!(
                reason.ends_with("END"),
                "ends with {:?}",
                reason.chars().rev().take(10).collect::<String>()
            );
            assert!(!reason.contains("START"));
            assert!(
                reason.trim_end_matches("END").chars().all(|c| c == 'é'),
                "only the end of stderr is kept"
            );
        }

        #[test]
        fn a_megabyte_on_stderr_does_not_block_the_job() {
            let script = "head -c 1000000 /dev/zero | tr '\\0' x >&2; exit 1";

            let reason = reason_of(sh_within(script, Duration::from_secs(10)));

            assert_eq!(reason.chars().count(), 2000);
        }

        #[test]
        fn a_megabyte_on_stdout_does_not_block_the_job() {
            let script = "head -c 1000000 /dev/zero; exit 0";

            let result = sh_within(script, Duration::from_secs(10));

            assert!(matches!(result, Ok(JobEnd::Finished)), "{result:?}");
        }

        #[test]
        fn stdin_is_empty() {
            let script = "if read line; then exit 5; fi; exit 0";

            let result = sh_within(script, Duration::from_secs(5));

            assert!(matches!(result, Ok(JobEnd::Finished)), "{result:?}");
        }

        #[test]
        fn a_token_cancelled_before_the_call_starts_nothing() {
            let dir = tempfile::tempdir().unwrap();
            let marker = dir.path().join("started");
            let cancel = CancelToken::default();
            cancel.cancel();

            let result = sh(
                &format!("touch '{}'", marker.display()),
                Priority::Normal,
                &cancel,
            );

            assert!(matches!(result, Ok(JobEnd::Cancelled)), "{result:?}");
            // Long enough for a program that was started anyway to have written the file.
            thread::sleep(Duration::from_millis(200));
            assert!(!marker.exists(), "the program was started");
        }

        #[test]
        fn a_running_job_is_killed_and_reaped_within_a_second_of_cancel() {
            for priority in PRIORITIES {
                let dir = tempfile::tempdir().unwrap();
                let pid_file = dir.path().join("pid");
                // `exec`: the process that sleeps is the one that was started (nice execs too).
                let script = format!("echo $$ > '{}'; exec /bin/sleep 30", pid_file.display());
                let cancel = CancelToken::default();
                let (sender, receiver) = mpsc::channel();
                let token = cancel.clone();
                thread::spawn(move || {
                    let _ = sender.send(sh(&script, priority, &token));
                });
                let pid = wait_for_line(&pid_file);
                assert!(process_exists(&pid), "{priority:?}: premise: {pid} runs");

                let cancelled_at = Instant::now();
                cancel.cancel();
                let result = receiver
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap_or_else(|_| panic!("{priority:?}: run did not return after cancel"));

                assert!(
                    matches!(result, Ok(JobEnd::Cancelled)),
                    "{priority:?}: {result:?}"
                );
                let took = cancelled_at.elapsed();
                assert!(took < Duration::from_secs(2), "{priority:?}: took {took:?}");
                assert!(
                    !process_exists(&pid),
                    "{priority:?}: process {pid} is left over"
                );
            }
        }

        // ----- run_within -----

        /// Runs `script` with `/bin/sh -c`, given `limit`.
        fn sh_limited(
            script: &str,
            priority: Priority,
            cancel: &CancelToken,
            limit: Duration,
        ) -> Result<JobEnd, FfmpegError> {
            run_within(
                Path::new("/bin/sh"),
                &strings(&["-c", script]),
                priority,
                cancel,
                limit,
            )
        }

        #[test]
        fn a_program_still_running_at_the_limit_is_killed_reaped_and_timed_out() {
            let limit = Duration::from_secs(1);
            for priority in PRIORITIES {
                let dir = tempfile::tempdir().unwrap();
                let pid_file = dir.path().join("pid");
                // `exec`: the process that sleeps is the one that was started (nice execs too).
                let script = format!("echo $$ > '{}'; exec /bin/sleep 30", pid_file.display());
                let (sender, receiver) = mpsc::channel();
                let started = Instant::now();
                thread::spawn(move || {
                    let _ = sender.send(sh_limited(
                        &script,
                        priority,
                        &CancelToken::default(),
                        limit,
                    ));
                });
                let pid = wait_for_line(&pid_file);

                let result = receiver
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap_or_else(|_| panic!("{priority:?}: run_within did not return"));
                let took = started.elapsed();

                assert!(
                    matches!(result, Ok(JobEnd::TimedOut)),
                    "{priority:?}: {result:?}"
                );
                assert!(
                    took >= limit,
                    "{priority:?}: returned early, after {took:?}"
                );
                assert!(
                    took < limit + Duration::from_secs(2),
                    "{priority:?}: took {took:?}"
                );
                assert!(
                    !process_exists(&pid),
                    "{priority:?}: process {pid} is left over"
                );
            }
        }

        #[test]
        fn a_program_that_ends_within_the_limit_is_not_affected_by_it() {
            let limit = Duration::from_secs(10);

            let finished = sh_limited("exit 0", Priority::Normal, &CancelToken::default(), limit);
            let failed = sh_limited(
                "echo '  oops  ' >&2; exit 1",
                Priority::Normal,
                &CancelToken::default(),
                limit,
            );

            assert!(matches!(finished, Ok(JobEnd::Finished)), "{finished:?}");
            assert_eq!(reason_of(failed), "oops");
        }

        #[test]
        fn a_cancel_while_the_program_runs_wins_over_a_limit_far_ahead() {
            let dir = tempfile::tempdir().unwrap();
            let pid_file = dir.path().join("pid");
            let script = format!("echo $$ > '{}'; exec /bin/sleep 30", pid_file.display());
            let cancel = CancelToken::default();
            let (sender, receiver) = mpsc::channel();
            let token = cancel.clone();
            thread::spawn(move || {
                let _ = sender.send(sh_limited(
                    &script,
                    Priority::Normal,
                    &token,
                    Duration::from_secs(60),
                ));
            });
            let pid = wait_for_line(&pid_file);
            assert!(process_exists(&pid), "premise: {pid} runs");

            let cancelled_at = Instant::now();
            cancel.cancel();
            let result = receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("run_within did not return after cancel");

            assert!(matches!(result, Ok(JobEnd::Cancelled)), "{result:?}");
            let took = cancelled_at.elapsed();
            assert!(took < Duration::from_secs(2), "took {took:?}");
            assert!(!process_exists(&pid), "process {pid} is left over");
        }

        #[test]
        fn a_token_cancelled_before_the_call_wins_over_a_limit_that_is_over() {
            let dir = tempfile::tempdir().unwrap();
            let marker = dir.path().join("started");
            let cancel = CancelToken::default();
            cancel.cancel();

            let result = sh_limited(
                &format!("touch '{}'", marker.display()),
                Priority::Normal,
                &cancel,
                Duration::ZERO,
            );

            assert!(matches!(result, Ok(JobEnd::Cancelled)), "{result:?}");
            // Long enough for a program that was started anyway to have written the file.
            thread::sleep(Duration::from_millis(200));
            assert!(!marker.exists(), "the program was started");
        }
    }
}
