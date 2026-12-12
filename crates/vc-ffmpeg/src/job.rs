//! Runs FFmpeg for work that takes a while and that the user may no longer want: it can be
//! cancelled, and it can run at low priority so that it never competes with an export.
//!
//! [`crate::run`] is for questions FFmpeg answers at once; this is for work.

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use crate::error::FfmpegError;
use crate::process::{spawn, Printed};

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
const MAX_STDERR_BYTES: usize = 256 * 1024;

/// Where Unix systems keep `nice`. It is not looked up in `PATH`, where a folder anybody can
/// write to may come first.
const NICE: [&str; 2] = ["/usr/bin/nice", "/bin/nice"];

/// The program that starts a job at `priority`, when one is needed: the first of `places` that
/// exists.
///
/// On Unix a low-priority job is started through `nice`, which lowers the priority and then
/// becomes the program: same process, so cancelling still reaches it. On a system that keeps it
/// elsewhere the job runs at normal priority, which beats not running. Windows has no such
/// program; there the priority is set on the process when it is created.
fn nice_for(priority: Priority, places: &[&'static str]) -> Option<&'static Path> {
    if !cfg!(unix) || priority == Priority::Normal {
        return None;
    }
    places
        .iter()
        .map(|place| Path::new(*place))
        .find(|place| place.is_file())
}

/// The program and arguments that start `program`, through `nice` if there is one.
fn command_line(program: &Path, args: &[String], nice: Option<&Path>) -> (OsString, Vec<OsString>) {
    let args = args.iter().map(OsString::from);
    let Some(nice) = nice else {
        return (program.as_os_str().to_owned(), args.collect());
    };
    let wrapped = ["-n", "10"]
        .map(OsString::from)
        .into_iter()
        .chain([program.as_os_str().to_owned()])
        .chain(args)
        .collect();
    (nice.as_os_str().to_owned(), wrapped)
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
    run_until(program, args, priority, cancel, None, Stdout::Dropped)
}

/// [`run`] for a job that says how far it is: every line it prints to its standard output
/// reaches `on_line` while it runs, in order and without the line ending. What it prints as
/// errors is still the reason when it fails.
pub fn run_with_output(
    program: &Path,
    args: &[String],
    priority: Priority,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(&str),
) -> Result<JobEnd, FfmpegError> {
    run_until(
        program,
        args,
        priority,
        cancel,
        None,
        Stdout::Lines(on_line),
    )
}

/// The most a job may print to its standard output where that is kept: far more than any small
/// picture.
const MAX_PRINTED_BYTES: usize = 8 * 1024 * 1024;

/// [`run`] for work with a known size, whose result is what it prints to its standard output.
///
/// A job still running after `limit` is killed and collected like a cancelled one, and reported
/// as [`JobEnd::TimedOut`]. What a finished one printed replaces what is in `printed`; one that
/// printed more than [`MAX_PRINTED_BYTES`] has failed.
pub fn run_within(
    program: &Path,
    args: &[String],
    priority: Priority,
    cancel: &CancelToken,
    limit: Duration,
    printed: &mut Vec<u8>,
) -> Result<JobEnd, FfmpegError> {
    run_until(
        program,
        args,
        priority,
        cancel,
        Some(Instant::now() + limit),
        Stdout::Kept(printed),
    )
}

/// What becomes of what a job prints to its standard output.
enum Stdout<'a> {
    Dropped,
    /// Handed over line by line while the job runs.
    Lines(&'a mut dyn FnMut(&str)),
    /// Put here as it is when the job has finished.
    Kept(&'a mut Vec<u8>),
}

fn run_until(
    program: &Path,
    args: &[String],
    priority: Priority,
    cancel: &CancelToken,
    deadline: Option<Instant>,
    stdout: Stdout<'_>,
) -> Result<JobEnd, FfmpegError> {
    if cancel.is_cancelled() {
        return Ok(JobEnd::Cancelled);
    }
    let (starter, starter_args) = command_line(program, args, nice_for(priority, &NICE));
    let mut command = Command::new(starter);
    command
        .args(starter_args)
        .stdin(Stdio::null())
        .stdout(match stdout {
            Stdout::Dropped => Stdio::null(),
            Stdout::Lines(_) | Stdout::Kept(_) => Stdio::piped(),
        })
        .stderr(Stdio::piped());
    configure_process(&mut command, priority);
    let failed = |source: io::Error| FfmpegError::Io {
        context: format!("Could not run {}", program.display()),
        source,
    };
    let mut child = spawn(&mut command).map_err(failed)?;

    // Read while the job runs: one that fills the pipe would otherwise wait for ever.
    let stderr = Printed::read(child.stderr.take(), MAX_STDERR_BYTES);
    let (mut lines, printed) = match stdout {
        Stdout::Dropped => (None, None),
        Stdout::Lines(on_line) => (
            Some((lines_in_background(child.stdout.take()), on_line)),
            None,
        ),
        Stdout::Kept(kept) => {
            // One more than allowed, which shows that there was more.
            let printed = Printed::read(child.stdout.take(), MAX_PRINTED_BYTES + 1);
            (None, Some((printed, kept)))
        }
    };
    let end = |child: &mut Child| {
        stop(child);
        // An FFmpeg that a launcher started is told to end but cannot be waited for. It has
        // ended when its pipe closes, and Windows lets nobody remove its file before.
        if cfg!(windows) {
            stderr.wait(OUTPUT_GRACE);
        }
    };
    let status = loop {
        if let Some((lines, on_line)) = &mut lines {
            // Only what is there already, and not more than the channel holds: the checks below
            // must come round even when the job prints faster than `on_line` takes lines.
            for line in lines.try_iter().take(WAITING_LINES) {
                on_line(&line);
            }
        }
        // INVARIANT: the cancel is looked at before the time limit and before the exit: a job
        // that is cancelled and also over time, or has just ended, counts as cancelled.
        if cancel.is_cancelled() {
            end(&mut child);
            return Ok(JobEnd::Cancelled);
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            end(&mut child);
            return Ok(JobEnd::TimedOut);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(POLL_INTERVAL),
            Err(error) => {
                end(&mut child);
                return Err(failed(error));
            }
        }
    };
    if let Some((lines, on_line)) = &mut lines {
        // What the job printed last, up to the closing of its pipe. Like the error output
        // below, a pipe kept open by a process the job left behind is not waited for long:
        // one grace in total, however many lines such a process keeps printing.
        let until = Instant::now() + OUTPUT_GRACE;
        loop {
            // INVARIANT: the end of the grace is checked here and not left to `recv_timeout`,
            // which still hands over a waiting line when given no time: a process that prints
            // faster than `on_line` takes lines would otherwise keep the drain going.
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match lines.recv_timeout(left) {
                Ok(line) => on_line(&line),
                Err(_) => break,
            }
        }
    }
    if status.success() {
        if let Some((printed, kept)) = printed {
            if !printed.wait(OUTPUT_GRACE) {
                return Err(FfmpegError::JobFailed {
                    reason: "What it printed could not be read to the end.".to_owned(),
                });
            }
            *kept = printed.take();
            if kept.len() > MAX_PRINTED_BYTES {
                return Err(FfmpegError::JobFailed {
                    reason: "It printed more than is kept.".to_owned(),
                });
            }
        }
        return Ok(JobEnd::Finished);
    }
    // The exit of the job normally closed the pipe. A process that it left behind keeps it open,
    // and then what has arrived by now is all there is to say.
    stderr.wait(OUTPUT_GRACE);
    let complaints = stderr.take();
    let complaints = String::from_utf8_lossy(&complaints);
    Err(FfmpegError::JobFailed {
        reason: tail(complaints.trim(), MAX_REASON_CHARS).to_owned(),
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

/// Ends a process that is no longer wanted and collects it, so that it does not linger.
pub(crate) fn stop(child: &mut Child) {
    // INVARIANT: before the process itself, which what it started can only be found through.
    end_tree(child.id());
    let _ = child.kill();
    let _ = child.wait();
}

/// On Windows: ends the process `id` with all that it started. The `ffmpeg.exe` of Chocolatey
/// and Scoop is a launcher, and the FFmpeg it starts does not end with it. One whose launcher
/// has already ended is not found.
#[cfg(windows)]
fn end_tree(id: u32) {
    /// Well under what the app waits for its background work when it exits.
    const LIMIT: Duration = Duration::from_secs(1);
    // By its full path: not from the current folder or `PATH`.
    let Some(windows) = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .filter(|folder| folder.is_absolute())
    else {
        return;
    };
    let mut command = Command::new(windows.join(r"System32\taskkill.exe"));
    command
        .args(["/T", "/F", "/PID", &id.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure_process(&mut command, Priority::Normal);
    let Ok(mut taskkill) = spawn(&mut command) else {
        return;
    };
    // Not waited for longer: whoever cancels must get on, and end the process itself.
    let until = Instant::now() + LIMIT;
    while matches!(taskkill.try_wait(), Ok(None)) {
        if Instant::now() >= until {
            let _ = taskkill.kill();
            return;
        }
        thread::sleep(POLL_INTERVAL);
    }
}

/// Elsewhere FFmpeg is started directly, or through a program that becomes it.
#[cfg(not(windows))]
fn end_tree(_id: u32) {}

/// How many printed lines may wait to be handed over. A job that prints faster than its lines
/// are taken waits on its pipe, which bounds the memory.
const WAITING_LINES: usize = 1024;

/// The most of one printed line that is handed over, in bytes. A longer line is cut there and
/// the rest of it dropped, so that output without line endings cannot fill the memory;
/// FFmpeg's `-progress` lines are far shorter.
const MAX_LINE_BYTES: u64 = 64 * 1024;

/// Reads `pipe` line by line on a thread of its own. The thread ends with the pipe, or when
/// nobody takes the lines any more.
fn lines_in_background<R: Read + Send + 'static>(pipe: Option<R>) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::sync_channel(WAITING_LINES);
    thread::spawn(move || {
        let Some(pipe) = pipe else { return };
        let mut reader = BufReader::new(pipe);
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            // By reference: `take` consumes what it is given, and the reader's buffer already
            // holds the start of the lines that follow.
            match (&mut reader)
                .take(MAX_LINE_BYTES)
                .read_until(b'\n', &mut bytes)
            {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            // Cut at the limit: the rest of the line is read past. At the end of the pipe
            // there is nothing left to skip.
            if !bytes.ends_with(b"\n") && reader.skip_until(b'\n').is_err() {
                return;
            }
            let text = String::from_utf8_lossy(&bytes);
            let line = text.trim_end_matches(['\n', '\r']).to_owned();
            if sender.send(line).is_err() {
                return;
            }
        }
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
    //! `command_line` and `nice_for` (issue #90)
    //! 3. Without a `nice` the program runs with the arguments as they are: returned program and
    //!    arguments.
    //! 4. With one the program runs under its `-n 10`: returned program and arguments.
    //! 5. Low priority on Unix finds a `nice` by its full path, normal priority wants none: the
    //!    returned path, that it is absolute and a file.
    //! 33. Of several places for `nice` the first that is a file is used, and none when none is
    //!    (Unix): the returned path.
    //! 34. Low priority on Windows needs no `nice` (the priority class is set on the process):
    //!    the returned path.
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
    //! 39. The reason of a failed job is kept when a process it left behind keeps its error
    //!     output open (issue #112): `reason`, time from start to return under 3 seconds.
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
    //! 35. What a finished program printed to stdout is kept as it is, bytes that are no text
    //!     included, and replaces what was there; what it printed as errors is not in it:
    //!     `printed`.
    //! 36. Of what a program printed that failed, was cancelled or timed out nothing is kept:
    //!     `printed` stays as it was.
    //! 37. A program that prints exactly `MAX_PRINTED_BYTES` has finished, one that prints a byte
    //!     more has failed, and neither is blocked: result within 10 seconds, length of
    //!     `printed`.
    //! 38. A program that ends well while a process it left behind keeps its output open has
    //!     failed, since nobody knows whether that was all: error variant, `printed` stays as it
    //!     was, time from start to return under 3 seconds.
    //!
    //! `run_with_output`
    //! 20. Every line the program writes to stdout reaches `on_line` in order and without its
    //!     line ending, empty lines included, at either priority: lines received, result.
    //! 21. A line reaches `on_line` while the job still runs: time of the first callback against
    //!     the time the call returned, for a script that prints, sleeps a second and prints again.
    //! 22. Lines printed just before the exit are not lost, the last one without a line ending
    //!     too, also a thousand of them: lines received.
    //! 23. What the program writes to stderr does not reach `on_line`: lines received.
    //! 24. A hundred thousand lines on stdout do not block the job: result within 10 seconds,
    //!     number of lines received.
    //! 25. A failing job is a failed job with the trimmed stderr as reason, not stdout, and its
    //!     stdout lines still arrive: error variant, `reason`, lines received.
    //! 26. A token cancelled while the program runs (from `on_line` itself) kills and reaps it
    //!     within about a second: `Ok(JobEnd::Cancelled)`, time from cancel to return, the
    //!     process id no longer exists.
    //! 27. A token cancelled before the call starts nothing and calls `on_line` never:
    //!     `Ok(JobEnd::Cancelled)`, lines received, the file the program would have written does
    //!     not exist.
    //! 28. A line longer than `MAX_LINE_BYTES` (64 KiB) reaches `on_line` cut to that length, and
    //!     the line after it still arrives whole; so does such a line that ends the output
    //!     without a line ending: lines received, length and contents of the long one.
    //! 29. A line of exactly `MAX_LINE_BYTES` and one a byte shorter arrive whole, with no empty
    //!     line made of the line ending after them: lines received, their lengths.
    //! 30. A job that prints faster than a slow `on_line` takes lines is still killed and reaped
    //!     promptly when cancelled (from `on_line`): at most the rest of one batch of
    //!     `WAITING_LINES` reaches `on_line` after the cancel: `Ok(JobEnd::Cancelled)`, time from
    //!     cancel to return, lines received after the cancel, the process id no longer exists.
    //! 31. A job that exits but leaves behind a process that keeps printing to its stdout (a
    //!     line every 100 ms for about 3 s) is waited for at most `OUTPUT_GRACE` in total, not
    //!     a fresh `OUTPUT_GRACE` after every line (issue #96): `Ok(JobEnd::Finished)`, "first"
    //!     among the lines received, time from start to return under 2 seconds.
    //! 32. The same for a process left behind that prints as fast as it can (`yes`) while a slow
    //!     `on_line` takes lines, so that a line is always waiting when the grace runs out (issue
    //!     #96): `Ok(JobEnd::Finished)`, "first" as the first line received, more than 100 lines
    //!     of the process left behind received, time from start to return under 2 seconds.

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

        let (command, arguments) = command_line(program, &args, None);

        assert_eq!(command, OsString::from("/usr/local/bin/ffmpeg"));
        assert_eq!(arguments, os_strings(&["-i", "file:/videos/a b.mp4", "-y"]));
    }

    #[test]
    fn nice_starts_the_program_at_niceness_10() {
        let program = Path::new("/usr/local/bin/ffmpeg");
        let args = strings(&["-i", "file:/videos/a b.mp4", "-y"]);

        let (command, arguments) = command_line(program, &args, Some(Path::new("/usr/bin/nice")));

        assert_eq!(command, OsString::from("/usr/bin/nice"));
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

    #[cfg(unix)]
    #[test]
    fn low_priority_finds_a_nice_by_its_full_path_on_unix() {
        let nice = nice_for(Priority::Low, &NICE).expect("no nice on this system");

        assert!(nice.is_absolute(), "{}", nice.display());
        assert!(nice.is_file(), "{}", nice.display());
        assert_eq!(nice_for(Priority::Normal, &NICE), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_first_nice_that_exists_is_used_and_none_when_there_is_none() {
        assert_eq!(
            nice_for(Priority::Low, &["/no such/nice", "/bin/sh", "/bin/ls"]),
            Some(Path::new("/bin/sh"))
        );
        // A folder is no program.
        assert_eq!(nice_for(Priority::Low, &["/no such/nice", "/bin"]), None);
    }

    #[cfg(windows)]
    #[test]
    fn low_priority_needs_no_nice_on_windows() {
        let here = std::env::current_exe().unwrap();
        let here: &'static str = here.to_str().unwrap().to_owned().leak();

        assert_eq!(nice_for(Priority::Low, &[here]), None);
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
        fn the_reason_is_kept_when_something_else_keeps_the_error_output_open() {
            let started = Instant::now();

            let result = sh(
                "echo oops >&2; /bin/sleep 5 & exit 1",
                Priority::Normal,
                &CancelToken::default(),
            );

            assert_eq!(reason_of(result), "oops");
            let took = started.elapsed();
            assert!(took < Duration::from_secs(3), "took {took:?}");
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
                &mut Vec::new(),
            )
        }

        /// Runs `script` as [`sh_limited`] does, given `limit`, and returns what was kept of its
        /// output too; "before" was there before.
        fn sh_printed(
            script: &str,
            cancel: &CancelToken,
            limit: Duration,
        ) -> (Result<JobEnd, FfmpegError>, Vec<u8>) {
            let mut printed = b"before".to_vec();
            let result = run_within(
                Path::new("/bin/sh"),
                &strings(&["-c", script]),
                Priority::Low,
                cancel,
                limit,
                &mut printed,
            );
            (result, printed)
        }

        #[test]
        fn what_a_finished_program_printed_is_kept_as_it_is() {
            let (result, printed) = sh_printed(
                r"printf '\377\330\000\r\n\000end'; echo complaint >&2",
                &CancelToken::default(),
                Duration::from_secs(10),
            );

            assert!(matches!(result, Ok(JobEnd::Finished)), "{result:?}");
            assert_eq!(printed, b"\xFF\xD8\x00\r\n\x00end");
        }

        #[test]
        fn output_that_does_not_end_with_the_program_is_a_failure() {
            let started = Instant::now();

            let (result, printed) = sh_printed(
                "echo half; /bin/sleep 5 & exit 0",
                &CancelToken::default(),
                Duration::from_secs(10),
            );

            assert!(
                matches!(result, Err(FfmpegError::JobFailed { .. })),
                "{result:?}"
            );
            assert_eq!(printed, b"before");
            let took = started.elapsed();
            assert!(took < Duration::from_secs(3), "took {took:?}");
        }

        #[test]
        fn nothing_is_kept_of_a_program_that_did_not_finish() {
            let never = CancelToken::default();
            let limit = Duration::from_millis(300);

            let (failed, of_failed) =
                sh_printed("echo half; exit 1", &never, Duration::from_secs(10));
            let (late, of_late) = sh_printed("echo half; exec /bin/sleep 30", &never, limit);
            let cancel = CancelToken::default();
            thread::spawn({
                let cancel = cancel.clone();
                move || {
                    thread::sleep(Duration::from_millis(300));
                    cancel.cancel();
                }
            });
            let (cancelled, of_cancelled) = sh_printed(
                "echo half; exec /bin/sleep 30",
                &cancel,
                Duration::from_secs(10),
            );

            assert!(failed.is_err(), "{failed:?}");
            assert!(matches!(late, Ok(JobEnd::TimedOut)), "{late:?}");
            assert!(matches!(cancelled, Ok(JobEnd::Cancelled)), "{cancelled:?}");
            assert_eq!([of_failed, of_late, of_cancelled], [b"before"; 3]);
        }

        #[test]
        fn a_program_that_prints_more_than_is_kept_has_failed() {
            for (bytes, fits) in [(MAX_PRINTED_BYTES, true), (MAX_PRINTED_BYTES + 1, false)] {
                let (result, printed) = sh_printed(
                    &format!("head -c {bytes} /dev/zero"),
                    &CancelToken::default(),
                    Duration::from_secs(10),
                );

                match result {
                    Ok(JobEnd::Finished) if fits => assert_eq!(printed.len(), bytes),
                    Err(FfmpegError::JobFailed { .. }) if !fits => {}
                    other => panic!("{bytes}: {other:?}"),
                }
            }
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

        // ----- run_with_output -----

        type Outcome = (Result<JobEnd, FfmpegError>, Vec<String>);

        /// Runs `script` with `/bin/sh -c` through `run_with_output` and collects the lines.
        fn sh_output(script: &str, priority: Priority, cancel: &CancelToken) -> Outcome {
            let mut lines = Vec::new();
            let result = run_with_output(
                Path::new("/bin/sh"),
                &strings(&["-c", script]),
                priority,
                cancel,
                &mut |line: &str| lines.push(line.to_owned()),
            );
            (result, lines)
        }

        /// [`sh_output`] on a thread of its own, waiting at most `limit` for it, so that a job
        /// that blocks fails the test instead of hanging it.
        fn sh_output_within(script: &str, limit: Duration) -> Outcome {
            let cancel = CancelToken::default();
            let (sender, receiver) = mpsc::channel();
            let token = cancel.clone();
            let script = script.to_owned();
            thread::spawn(move || {
                let _ = sender.send(sh_output(&script, Priority::Normal, &token));
            });
            receiver.recv_timeout(limit).unwrap_or_else(|_| {
                cancel.cancel();
                panic!("the job did not end within {limit:?}")
            })
        }

        #[test]
        fn every_stdout_line_reaches_on_line_in_order_without_its_line_ending() {
            for priority in PRIORITIES {
                let (result, lines) = sh_output(
                    "printf 'frame=1\\nout_time_us=40000\\n\\nprogress=end\\n'",
                    priority,
                    &CancelToken::default(),
                );

                assert!(
                    matches!(result, Ok(JobEnd::Finished)),
                    "{priority:?}: {result:?}"
                );
                assert_eq!(
                    lines,
                    ["frame=1", "out_time_us=40000", "", "progress=end"],
                    "{priority:?}"
                );
            }
        }

        #[test]
        fn a_line_reaches_on_line_while_the_job_still_runs() {
            let started = Instant::now();
            let mut arrivals: Vec<(String, Duration)> = Vec::new();

            let result = run_with_output(
                Path::new("/bin/sh"),
                &strings(&["-c", "echo first; sleep 1; echo second"]),
                Priority::Normal,
                &CancelToken::default(),
                &mut |line: &str| arrivals.push((line.to_owned(), started.elapsed())),
            );
            let returned = started.elapsed();

            assert!(matches!(result, Ok(JobEnd::Finished)), "{result:?}");
            let lines: Vec<&str> = arrivals.iter().map(|(line, _)| line.as_str()).collect();
            assert_eq!(lines, ["first", "second"]);
            let first = arrivals[0].1;
            assert!(
                first + Duration::from_millis(500) < returned,
                "the first line arrived after {first:?}, the call returned after {returned:?}"
            );
        }

        #[test]
        fn lines_printed_just_before_the_exit_are_not_lost() {
            let (result, lines) = sh_output(
                "echo one; printf 'two\\nthree'; exit 0",
                Priority::Normal,
                &CancelToken::default(),
            );

            assert!(matches!(result, Ok(JobEnd::Finished)), "{result:?}");
            assert_eq!(lines, ["one", "two", "three"]);

            let (result, lines) = sh_output(
                "i=0; while [ $i -lt 1000 ]; do echo \"line $i\"; i=$((i+1)); done; exit 0",
                Priority::Normal,
                &CancelToken::default(),
            );

            assert!(matches!(result, Ok(JobEnd::Finished)), "{result:?}");
            let expected: Vec<String> = (0..1000).map(|i| format!("line {i}")).collect();
            assert_eq!(lines, expected);
        }

        #[test]
        fn stderr_does_not_reach_on_line() {
            let (result, lines) = sh_output(
                "echo out; echo err >&2; echo more",
                Priority::Normal,
                &CancelToken::default(),
            );

            assert!(matches!(result, Ok(JobEnd::Finished)), "{result:?}");
            assert_eq!(lines, ["out", "more"]);
        }

        #[test]
        fn a_hundred_thousand_lines_on_stdout_do_not_block_the_job() {
            let (result, lines) = sh_output_within(
                "yes progress=continue | head -n 100000",
                Duration::from_secs(10),
            );

            assert!(matches!(result, Ok(JobEnd::Finished)), "{result:?}");
            assert_eq!(lines.len(), 100_000);
        }

        #[test]
        fn a_failing_job_has_stderr_as_its_reason_and_its_stdout_lines_still_arrive() {
            let (result, lines) = sh_output(
                "echo 'out_time_us=40000'; echo '  oops  ' >&2; echo 'progress=end'; exit 1",
                Priority::Normal,
                &CancelToken::default(),
            );

            assert_eq!(reason_of(result), "oops");
            assert_eq!(lines, ["out_time_us=40000", "progress=end"]);
        }

        #[test]
        fn a_token_cancelled_from_on_line_kills_and_reaps_the_job_within_a_second() {
            let dir = tempfile::tempdir().unwrap();
            let pid_file = dir.path().join("pid");
            // `exec`: the process that sleeps is the one that was started.
            let script = format!(
                "echo $$ > '{}'; echo started; exec /bin/sleep 30",
                pid_file.display()
            );
            let (sender, receiver) = mpsc::channel();
            thread::spawn(move || {
                let cancel = CancelToken::default();
                let mut cancelled_at: Option<Instant> = None;
                let mut lines = Vec::new();
                let result = run_with_output(
                    Path::new("/bin/sh"),
                    &strings(&["-c", &script]),
                    Priority::Normal,
                    &cancel,
                    &mut |line: &str| {
                        lines.push(line.to_owned());
                        cancelled_at.get_or_insert_with(Instant::now);
                        cancel.cancel();
                    },
                );
                let took = cancelled_at.map(|at| at.elapsed());
                let _ = sender.send((result, lines, took));
            });
            let pid = wait_for_line(&pid_file);

            let (result, lines, took) = receiver
                .recv_timeout(Duration::from_secs(10))
                .expect("run_with_output did not return after cancel");

            assert!(matches!(result, Ok(JobEnd::Cancelled)), "{result:?}");
            assert_eq!(lines, ["started"]);
            let took = took.expect("on_line was never called");
            assert!(took < Duration::from_secs(2), "took {took:?}");
            assert!(!process_exists(&pid), "process {pid} is left over");
        }

        #[test]
        fn a_token_cancelled_before_the_call_starts_nothing_and_calls_on_line_never() {
            let dir = tempfile::tempdir().unwrap();
            let marker = dir.path().join("started");
            let cancel = CancelToken::default();
            cancel.cancel();

            let (result, lines) = sh_output(
                &format!("touch '{}'; echo started", marker.display()),
                Priority::Normal,
                &cancel,
            );

            assert!(matches!(result, Ok(JobEnd::Cancelled)), "{result:?}");
            assert_eq!(lines, Vec::<String>::new());
            // Long enough for a program that was started anyway to have written the file.
            thread::sleep(Duration::from_millis(200));
            assert!(!marker.exists(), "the program was started");
        }

        /// The length of `MAX_LINE_BYTES` as the length of a `String`.
        fn max_line() -> usize {
            usize::try_from(MAX_LINE_BYTES).unwrap()
        }

        #[test]
        fn a_line_longer_than_the_limit_is_cut_there_and_the_next_line_arrives_whole() {
            let (result, lines) = sh_output_within(
                "head -c 200000 /dev/zero | tr '\\0' a; echo; echo next",
                Duration::from_secs(10),
            );

            assert!(matches!(result, Ok(JobEnd::Finished)), "{result:?}");
            assert_eq!(lines.len(), 2, "{} lines", lines.len());
            assert_eq!(lines[0].len(), max_line());
            assert!(lines[0].bytes().all(|byte| byte == b'a'), "only the start");
            assert_eq!(lines[1], "next");

            let (result, lines) = sh_output_within(
                "echo first; head -c 200000 /dev/zero | tr '\\0' b",
                Duration::from_secs(10),
            );

            assert!(matches!(result, Ok(JobEnd::Finished)), "{result:?}");
            let lengths: Vec<usize> = lines.iter().map(String::len).collect();
            assert_eq!(lengths, [5, max_line()], "without a line ending at the end");
            assert_eq!(lines[0], "first");
        }

        #[test]
        fn lines_of_exactly_the_limit_and_one_byte_less_arrive_whole() {
            let script = format!(
                "head -c {at} /dev/zero | tr '\\0' a; echo; \
                 head -c {below} /dev/zero | tr '\\0' b; echo; echo next",
                at = MAX_LINE_BYTES,
                below = MAX_LINE_BYTES - 1,
            );

            let (result, lines) = sh_output_within(&script, Duration::from_secs(10));

            assert!(matches!(result, Ok(JobEnd::Finished)), "{result:?}");
            let lengths: Vec<usize> = lines.iter().map(String::len).collect();
            assert_eq!(lengths, [max_line(), max_line() - 1, 4]);
            assert!(lines[0].bytes().all(|byte| byte == b'a'));
            assert!(lines[1].bytes().all(|byte| byte == b'b'));
            assert_eq!(lines[2], "next");
        }

        #[test]
        fn a_job_printing_faster_than_on_line_takes_lines_is_still_cancelled_promptly() {
            /// Lines taken before the cancel: well past the first batch.
            const BEFORE_CANCEL: usize = 3 * WAITING_LINES;
            let dir = tempfile::tempdir().unwrap();
            let pid_file = dir.path().join("pid");
            // `exec`: the process that prints is the one that was started. `yes` never stops.
            let script = format!(
                "echo $$ > '{}'; exec yes progress=continue",
                pid_file.display()
            );
            let (sender, receiver) = mpsc::channel();
            thread::spawn(move || {
                let cancel = CancelToken::default();
                let mut taken = 0_usize;
                let mut cancelled_at: Option<Instant> = None;
                let result = run_with_output(
                    Path::new("/bin/sh"),
                    &strings(&["-c", &script]),
                    Priority::Normal,
                    &cancel,
                    &mut |_line: &str| {
                        // Slow: `yes` prints many lines in this time.
                        thread::sleep(Duration::from_micros(100));
                        taken += 1;
                        if taken == BEFORE_CANCEL {
                            cancelled_at = Some(Instant::now());
                            cancel.cancel();
                        }
                    },
                );
                let took = cancelled_at.map(|at| at.elapsed());
                let _ = sender.send((result, taken, took));
            });
            let pid = wait_for_line(&pid_file);

            let (result, taken, took) = receiver
                .recv_timeout(Duration::from_secs(20))
                .expect("run_with_output did not return after cancel");

            assert!(matches!(result, Ok(JobEnd::Cancelled)), "{result:?}");
            let took = took.expect("never cancelled");
            assert!(took < Duration::from_secs(3), "took {took:?}");
            let after = taken - BEFORE_CANCEL;
            assert!(after < WAITING_LINES, "{after} lines after the cancel");
            assert!(!process_exists(&pid), "process {pid} is left over");
        }

        /// Kills the process whose id is in the file when dropped, so that a process a test
        /// left behind ends on every path, failed assertions included.
        struct KillOnDrop(std::path::PathBuf);

        impl Drop for KillOnDrop {
            fn drop(&mut self) {
                if let Ok(pid) = fs::read_to_string(&self.0) {
                    let _ = Command::new("kill")
                        .arg(pid.trim())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
            }
        }

        #[test]
        fn a_process_left_behind_that_keeps_printing_is_waited_for_one_grace_in_total() {
            let dir = tempfile::tempdir().unwrap();
            let pid_file = dir.path().join("left-behind");
            let _left_behind = KillOnDrop(pid_file.clone());
            // The loop inherits stdout and prints every 100 ms, far more often than
            // `OUTPUT_GRACE`; it ends on its own after about 3 s, should the kill miss it. A
            // fresh grace per line would return only then, past the bound below.
            let script = format!(
                "(i=0; while [ $i -lt 30 ]; do echo tick; sleep 0.1; i=$((i+1)); done) & \
                 echo $! > '{}'; echo first; exit 0",
                pid_file.display()
            );
            let (sender, receiver) = mpsc::channel();
            let started = Instant::now();
            thread::spawn(move || {
                let _ = sender.send(sh_output(
                    &script,
                    Priority::Normal,
                    &CancelToken::default(),
                ));
            });

            let (result, lines) = receiver
                .recv_timeout(Duration::from_secs(30))
                .expect("run_with_output did not return");
            let took = started.elapsed();

            assert!(matches!(result, Ok(JobEnd::Finished)), "{result:?}");
            assert!(lines.iter().any(|line| line == "first"), "{lines:?}");
            assert!(
                took < Duration::from_secs(2),
                "returned after {took:?}, having handed over {} lines",
                lines.len()
            );
        }

        #[test]
        fn a_process_left_behind_printing_faster_than_on_line_is_waited_for_one_grace_in_total() {
            let dir = tempfile::tempdir().unwrap();
            let pid_file = dir.path().join("left-behind");
            let _left_behind = KillOnDrop(pid_file.clone());
            // `yes` inherits stdout and never stops on its own: it ends when the pipe closes or
            // the kill reaches it. "first" is printed before it starts, so that none of its
            // writes can split that line.
            let script = format!(
                "echo first; yes tick & echo $! > '{}'; exit 0",
                pid_file.display()
            );
            let (sender, receiver) = mpsc::channel();
            let started = Instant::now();
            thread::spawn(move || {
                let mut lines = Vec::new();
                let mut handling = Duration::ZERO;
                let result = run_with_output(
                    Path::new("/bin/sh"),
                    &strings(&["-c", &script]),
                    Priority::Normal,
                    &CancelToken::default(),
                    &mut |line: &str| {
                        // Slow: `yes` prints many lines in this time, so one is always waiting.
                        let start = Instant::now();
                        thread::sleep(Duration::from_micros(200));
                        lines.push(line.to_owned());
                        handling += start.elapsed();
                    },
                );
                let _ = sender.send((result, lines, handling));
            });

            let (result, lines, handling) = receiver
                .recv_timeout(Duration::from_secs(10))
                .expect("run_with_output did not return");
            // The time `on_line` took is the caller's: a slow machine sleeps far longer than
            // asked (1268 lines took 2.4 s on a CI Mac). What is bounded is the waiting.
            let took = started.elapsed().saturating_sub(handling);

            assert!(matches!(result, Ok(JobEnd::Finished)), "{result:?}");
            assert_eq!(lines.first().map(String::as_str), Some("first"));
            let ticks = lines.iter().filter(|line| *line == "tick").count();
            assert!(ticks > 100, "premise: only {ticks} lines of `yes`");
            assert!(
                took < Duration::from_secs(2),
                "returned after {took:?}, having handed over {} lines",
                lines.len()
            );
        }
    }
}
