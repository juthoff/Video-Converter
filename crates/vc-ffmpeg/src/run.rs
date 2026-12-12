//! Running a program to completion with a time limit, behind a trait that tests can fake.
//!
//! This is for short questions to FFmpeg (`-version`, `-encoders`), not for media work: a job
//! streams its progress and is cancelled by itself. Questions can only be ended all at once, when
//! the app exits: see [`Questions`].

use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::job::stop;
use crate::process::{spawn, Printed};

/// What a finished program left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// Whether it exited with status 0.
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs a program and waits for it. Code that asks FFmpeg something takes a `&dyn Runner`, so
/// its tests can answer without a process.
pub trait Runner {
    fn run(&self, program: &Path, args: &[&str]) -> io::Result<Output>;
}

/// Runs real processes. One that is still running after `timeout` is killed and reported as
/// [`io::ErrorKind::TimedOut`], and one that `questions` ended as
/// [`io::ErrorKind::Interrupted`].
#[derive(Debug, Clone)]
pub struct SystemRunner {
    pub timeout: Duration,
    /// Shared by all runners that are to be ended together.
    pub questions: Questions,
}

impl Default for SystemRunner {
    /// Ten seconds: FFmpeg answers `-version` in milliseconds, and a first start from a cold
    /// disk or under a virus scanner can take seconds.
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
            questions: Questions::default(),
        }
    }
}

/// The programs that are running for the [`SystemRunner`]s that share this. Their time limits are
/// kept by threads of the app, so a program that stalls would outlive the app.
#[derive(Debug, Clone, Default)]
pub struct Questions(Arc<QuestionsShared>);

#[derive(Debug, Default)]
struct QuestionsShared {
    state: Mutex<QuestionsState>,
    /// Told when the last running program has ended.
    idle: Condvar,
}

#[derive(Debug, Default)]
struct QuestionsState {
    closed: bool,
    running: usize,
}

impl Questions {
    /// Ends the programs that are running, and lets no other start. Does not wait.
    pub fn close(&self) {
        self.lock().closed = true;
    }

    /// Waits until no program is running, but not longer than `limit`, and says whether that is
    /// so. One that has ended by then is gone from the system too.
    pub fn wait(&self, limit: Duration) -> bool {
        let (state, _) = self
            .0
            .idle
            .wait_timeout_while(self.lock(), limit, |state| state.running > 0)
            .unwrap_or_else(PoisonError::into_inner);
        state.running == 0
    }

    /// Counts a program in, until what is returned is dropped.
    fn enter(&self) -> io::Result<Running<'_>> {
        let mut state = self.lock();
        // INVARIANT: looked at under the same lock that counts, so that no program can start
        // after `close` and be missed by `wait`.
        if state.closed {
            return Err(ended());
        }
        state.running += 1;
        Ok(Running(self))
    }

    fn lock(&self) -> MutexGuard<'_, QuestionsState> {
        // A number and a flag: a thread that panicked cannot have left them half-changed.
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A program that counts as running.
struct Running<'a>(&'a Questions);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.running -= 1;
        if state.running == 0 {
            self.0 .0.idle.notify_all();
        }
    }
}

/// The error of a program that [`Questions::close`] ended or kept from starting.
fn ended() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "the app is closing")
}

/// How often a running process is checked for having exited.
const POLL_INTERVAL: Duration = Duration::from_millis(10);

impl Runner for SystemRunner {
    fn run(&self, program: &Path, args: &[&str]) -> io::Result<Output> {
        let running = self.questions.enter()?;
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_console_window(&mut command);
        let mut child = spawn(&mut command)?;

        // Both pipes are read while the process runs. Waiting first would stall as soon as
        // the output is larger than the pipe buffer.
        let stdout = Printed::read(child.stdout.take(), MAX_OUTPUT_BYTES);
        let stderr = Printed::read(child.stderr.take(), MAX_OUTPUT_BYTES);

        let deadline = Instant::now() + self.timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if self.questions.lock().closed => {
                    stop(&mut child);
                    return Err(ended());
                }
                Ok(None) if Instant::now() < deadline => thread::sleep(POLL_INTERVAL),
                Ok(None) => {
                    stop(&mut child);
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!(
                            "{} did not finish within {:?}",
                            program.display(),
                            self.timeout
                        ),
                    ));
                }
                Err(error) => {
                    stop(&mut child);
                    return Err(error);
                }
            }
        };

        // The readers finish when the pipes close, normally at once. A program that left a
        // process of its own behind keeps them open, so the wait for the output is limited too.
        // That program is none of the app's, so the wait does not count as running.
        drop(running);
        let output_deadline = deadline.max(Instant::now() + OUTPUT_GRACE);
        let collect = |pipe: Printed| {
            pipe.wait(output_deadline.saturating_duration_since(Instant::now()));
            String::from_utf8_lossy(&pipe.take()).into_owned()
        };
        Ok(Output {
            success: status.success(),
            stdout: collect(stdout),
            stderr: collect(stderr),
        })
    }
}

/// How long the output of an exited program is waited for at least.
const OUTPUT_GRACE: Duration = Duration::from_millis(500);

/// The most output that is kept from one pipe. FFmpeg's longest answer (`-h full`) is well
/// under a megabyte; whatever prints more is not FFmpeg.
const MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;

/// On Windows a console program started from a windowed app flashes a console window unless
/// told not to.
#[cfg(windows)]
fn hide_console_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console_window(_command: &mut Command) {}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (the real processes are in
    //! `tests/system_ffmpeg.rs`):
    //! 1. A default runner gives a program 10 seconds: `SystemRunner::default().timeout`.
    //!
    //! With real small Unix programs, so Unix only:
    //! 2. What a program printed is kept when a process it left behind keeps its outputs open
    //!    (issue #112): `success`, `stdout`, `stderr`.
    //! 3. `Questions::close` ends the program that is running, of every runner that shares them,
    //!    and `wait` waits for that (issue #126): the result of `wait`, error kind
    //!    `Interrupted`, time taken, the process id no longer exists.
    //! 4. After `close` nothing is started any more: error kind `Interrupted`, the file the
    //!    program would have written does not exist.
    //! 5. With nothing running `wait` is true at once; with a program running it is false when
    //!    the time is up: the result of `wait`.

    use super::*;
    use std::time::Duration;

    #[cfg(unix)]
    mod unix {
        use super::*;
        use std::fs;

        const SH: &str = "/bin/sh";

        #[test]
        fn output_is_kept_when_something_else_keeps_the_pipes_open() {
            let runner = SystemRunner {
                timeout: Duration::from_secs(1),
                ..SystemRunner::default()
            };

            let output = runner
                .run(
                    Path::new(SH),
                    &["-c", "echo out; echo err >&2; /bin/sleep 5 & exit 0"],
                )
                .expect("the shell runs");

            assert!(output.success, "{output:?}");
            assert_eq!((&output.stdout[..], &output.stderr[..]), ("out\n", "err\n"));
        }

        /// Starts a program that runs for a minute on a thread of its own, and returns when it
        /// runs: what it will end with, and its process id.
        fn start_long(
            runner: &SystemRunner,
            dir: &Path,
        ) -> (thread::JoinHandle<io::Result<Output>>, String) {
            let pid_file = dir.join("pid");
            let script = format!(
                "echo $$ > '{0}.new'; mv '{0}.new' '{0}'; exec /bin/sleep 60",
                pid_file.display()
            );
            let runner = runner.clone();
            let running = thread::spawn(move || runner.run(Path::new(SH), &["-c", &script]));
            let until = Instant::now() + Duration::from_secs(5);
            while !pid_file.exists() {
                assert!(Instant::now() < until, "the program did not start");
                thread::sleep(POLL_INTERVAL);
            }
            (
                running,
                fs::read_to_string(pid_file).unwrap().trim().to_owned(),
            )
        }

        #[test]
        fn closing_ends_the_running_program_and_wait_waits_for_it() {
            let dir = tempfile::tempdir().unwrap();
            let questions = Questions::default();
            let runner = SystemRunner {
                timeout: Duration::from_secs(30),
                questions: questions.clone(),
            };
            let (running, pid) = start_long(&runner, dir.path());
            let started = Instant::now();

            questions.close();
            assert!(questions.wait(Duration::from_secs(5)), "still running");

            let took = started.elapsed();
            assert!(took < Duration::from_secs(2), "took {took:?}");
            let alive = Command::new("/bin/kill")
                .args(["-0", &pid])
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(!alive.success(), "the process {pid} still exists");
            let error = running.join().unwrap().expect_err("it was ended");
            assert_eq!(error.kind(), io::ErrorKind::Interrupted, "{error:?}");
        }

        #[test]
        fn nothing_is_started_after_closing() {
            let dir = tempfile::tempdir().unwrap();
            let written = dir.path().join("written");
            let runner = SystemRunner::default();
            runner.questions.close();

            let error = runner
                .run(
                    Path::new(SH),
                    &["-c", &format!("echo > '{}'", written.display())],
                )
                .expect_err("closed");

            assert_eq!(error.kind(), io::ErrorKind::Interrupted, "{error:?}");
            assert!(!written.exists());
        }

        #[test]
        fn wait_says_whether_everything_has_ended() {
            let dir = tempfile::tempdir().unwrap();
            let runner = SystemRunner::default();
            assert!(runner.questions.wait(Duration::ZERO));

            let (running, _) = start_long(&runner, dir.path());
            assert!(!runner.questions.wait(Duration::from_millis(50)));

            runner.questions.close();
            assert!(runner.questions.wait(Duration::from_secs(5)));
            running.join().unwrap().expect_err("it was ended");
        }
    }

    #[test]
    fn default_runner_gives_a_program_ten_seconds() {
        assert_eq!(SystemRunner::default().timeout, Duration::from_secs(10));
    }
}
