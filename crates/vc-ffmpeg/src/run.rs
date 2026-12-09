//! Running a program to completion with a time limit, behind a trait that tests can fake.
//!
//! This is for short questions to FFmpeg (`-version`, `-encoders`), not for media work: a job
//! streams its progress and is cancellable, which this is not.

use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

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
/// [`io::ErrorKind::TimedOut`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemRunner {
    pub timeout: Duration,
}

impl Default for SystemRunner {
    /// Ten seconds: FFmpeg answers `-version` in milliseconds, and a first start from a cold
    /// disk or under a virus scanner can take seconds.
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
        }
    }
}

/// How often a running process is checked for having exited.
const POLL_INTERVAL: Duration = Duration::from_millis(10);

impl Runner for SystemRunner {
    fn run(&self, program: &Path, args: &[&str]) -> io::Result<Output> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_console_window(&mut command);
        let mut child = command.spawn()?;

        // Both pipes are read while the process runs. Waiting first would stall as soon as
        // the output is larger than the pipe buffer.
        let stdout = read_in_background(child.stdout.take());
        let stderr = read_in_background(child.stderr.take());

        let deadline = Instant::now() + self.timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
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
        // process of its own behind keeps them open, so the wait for the output is limited too;
        // output that has not arrived by then counts as empty.
        let output_deadline = deadline.max(Instant::now() + OUTPUT_GRACE);
        let collect = |pipe: mpsc::Receiver<String>| {
            pipe.recv_timeout(output_deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_default()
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
const MAX_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;

/// Ends a process that is no longer wanted and collects it, so that it does not linger.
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
            let mut limited = pipe.take(MAX_OUTPUT_BYTES);
            // A read error leaves what arrived so far, which is the most useful thing to keep.
            let _ = limited.read_to_end(&mut bytes);
            // Past the limit the rest is read and dropped, so the program is not left blocked
            // on a full pipe.
            let _ = io::copy(&mut limited.into_inner(), &mut io::sink());
        }
        // Nobody is listening any more after a timeout; that is fine.
        let _ = sender.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    receiver
}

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

    use super::*;
    use std::time::Duration;

    #[test]
    fn default_runner_gives_a_program_ten_seconds() {
        assert_eq!(SystemRunner::default().timeout, Duration::from_secs(10));
    }
}
