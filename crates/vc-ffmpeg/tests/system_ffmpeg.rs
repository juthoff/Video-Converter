//! Runs and locates the real `ffmpeg` and `ffprobe` on PATH.
//!
//! Scenarios and the attributes they check:
//! 1. `ffmpeg -version` succeeds and its stdout is captured: `success`, start of `stdout`.
//! 2. A program that does not exist cannot be started: error kind `NotFound`.
//! 3. A failing invocation is a result, not an error: `success`, `stderr` is not empty.
//! 4. A process that runs past the timeout is killed: error kind `TimedOut`, time taken.
//! 5. A large output is read completely without stalling the process: `success`, length of
//!    `stdout`.
//! 6. Output beyond 4 MiB on one pipe is dropped, and the process still finishes: `success`,
//!    length of `stdout`.
//! 7. `locate` finds the tools on this machine's PATH: `source`, ffmpeg and ffprobe `version`
//!    parse, both `path`s are files.

use std::io;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use vc_ffmpeg::locate::{locate, SearchEnv, Source};
use vc_ffmpeg::run::{Runner, SystemRunner};
use vc_ffmpeg::version::BuildVersion;

const FFMPEG: &str = "ffmpeg";

#[test]
fn ffmpeg_version_succeeds_and_its_stdout_is_captured() {
    let output = SystemRunner::default()
        .run(Path::new(FFMPEG), &["-version"])
        .expect("ffmpeg must be on PATH");

    assert!(output.success, "{output:?}");
    assert!(output.stdout.starts_with("ffmpeg version"), "{output:?}");
}

#[test]
fn a_program_that_does_not_exist_cannot_be_started() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("no-such-program");

    let error = SystemRunner::default()
        .run(&missing, &["-version"])
        .expect_err("a program that does not exist cannot run");

    assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error:?}");
}

#[test]
fn a_failing_invocation_is_a_result_with_stderr() {
    let output = SystemRunner::default()
        .run(Path::new(FFMPEG), &["-this-option-does-not-exist"])
        .expect("ffmpeg starts, then fails");

    assert!(!output.success, "{output:?}");
    assert!(!output.stderr.trim().is_empty(), "{output:?}");
}

#[test]
fn a_process_running_past_the_timeout_is_killed() {
    // testsrc2 without a duration never ends; only the timeout stops it.
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let runner = SystemRunner {
            timeout: Duration::from_millis(300),
            ..SystemRunner::default()
        };
        let started = Instant::now();
        let args = [
            "-hide_banner",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc2",
            "-f",
            "null",
            "-",
        ];
        let result = runner.run(Path::new(FFMPEG), &args);
        let _ = sender.send((result, started.elapsed()));
    });

    let (result, elapsed) = receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("the runner must return within 5 s of a 300 ms timeout");

    let error = result.expect_err("an endless process must time out");
    assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error:?}");
    assert!(elapsed < Duration::from_secs(5), "took {elapsed:?}");
}

#[test]
fn a_large_output_is_read_completely_without_stalling() {
    // `-h full` prints far more than a pipe buffer holds (64 KiB on Linux and macOS). A runner
    // that waits for the exit before reading would stall until the timeout.
    let output = SystemRunner::default()
        .run(Path::new(FFMPEG), &["-hide_banner", "-h", "full"])
        .expect("ffmpeg prints its full help");

    assert!(output.success, "stderr: {}", output.stderr);
    assert!(
        output.stdout.len() > 64 * 1024,
        "only {} bytes of stdout",
        output.stdout.len()
    );
}

#[test]
fn output_beyond_4_mib_per_pipe_is_cut_off_without_stalling_the_process() {
    // Five black 1024x1024 frames in 8-bit gray are 5 MiB of bytes below 0x80, which stay one
    // byte each as text, so the length of `stdout` is the number of bytes the runner kept.
    let args = [
        "-hide_banner",
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        "color=c=black:s=1024x1024",
        "-frames:v",
        "5",
        "-pix_fmt",
        "gray",
        "-f",
        "rawvideo",
        "-",
    ];

    let output = SystemRunner::default()
        .run(Path::new(FFMPEG), &args)
        .expect("ffmpeg writes 5 MiB of raw video and exits");

    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(output.stdout.len(), 4 * 1024 * 1024);
}

#[test]
fn locate_finds_the_tools_on_path() {
    let env = SearchEnv {
        path_dirs: SearchEnv::path_dirs_from(
            std::env::var_os("PATH").as_deref(),
            cfg!(target_os = "macos"),
        ),
        ..SearchEnv::default()
    };

    let toolchain = locate(&env, &SystemRunner::default())
        .unwrap_or_else(|error| panic!("{error}: {:?}", error.detail()));

    assert_eq!(toolchain.source, Source::Path);
    for tool in [&toolchain.ffmpeg, &toolchain.ffprobe] {
        assert!(BuildVersion::parse(&tool.version).is_some(), "{tool:?}");
        assert!(tool.path.is_file(), "{tool:?}");
    }
}
