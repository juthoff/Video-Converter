//! Stops an FFmpeg that was started through another program (issue #105), with the real `ffmpeg`
//! on PATH. Windows only: there Chocolatey and Scoop put a launcher named `ffmpeg.exe` on PATH,
//! which starts the real program as a process of its own. The command prompt stands in for it.
//!
//! Scenarios and the attributes they check:
//! 1. A token cancelled while FFmpeg writes ends FFmpeg, not only the launcher:
//!    `Ok(JobEnd::Cancelled)`, time from cancel to return, and the file it was writing can be
//!    removed, which Windows refuses while a program has it open.

#![cfg(windows)]

use std::env;
use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use vc_ffmpeg::job::{self, CancelToken, JobEnd, Priority};

#[test]
fn a_cancelled_job_ends_the_ffmpeg_that_a_launcher_started() {
    let folder = tempfile::tempdir().unwrap();
    let out = folder.path().join("film.ts.part");
    let launcher = env::var_os("ComSpec").expect("ComSpec is not set");
    // A minute of film in real time: it is at work when the cancel comes, and still would be if
    // only the launcher ended.
    let args: Vec<String> = [
        "/D",
        "/C",
        "ffmpeg",
        "-v",
        "error",
        "-nostdin",
        "-re",
        "-f",
        "lavfi",
        "-i",
        "testsrc",
        "-t",
        "60",
        "-flush_packets",
        "1",
        "-f",
        "mpegts",
        "-y",
    ]
    .map(str::to_owned)
    .into_iter()
    .chain([out.to_str().unwrap().to_owned()])
    .collect();
    let cancel = CancelToken::default();
    let job = thread::spawn({
        let cancel = cancel.clone();
        move || job::run(Path::new(&launcher), &args, Priority::Low, &cancel)
    });
    let started = Instant::now();
    let is_writing = || fs::metadata(&out).is_ok_and(|file| file.len() > 0);
    while !is_writing() && !job.is_finished() && started.elapsed() < Duration::from_secs(30) {
        thread::sleep(Duration::from_millis(50));
    }
    let was_writing = is_writing();
    // The premise: while FFmpeg has it open, the file cannot be removed.
    let removed_early = was_writing && fs::remove_file(&out).is_ok();

    // Before any check, so that a failing one leaves no job behind.
    let cancelled = Instant::now();
    cancel.cancel();
    let end = job.join().unwrap();

    assert!(was_writing, "FFmpeg did not start writing: {end:?}");
    assert!(
        !removed_early,
        "the file could be removed while FFmpeg wrote it"
    );
    assert_eq!(end.unwrap(), JobEnd::Cancelled);
    let took = cancelled.elapsed();
    assert!(took < Duration::from_secs(10), "the cancel took {took:?}");
    fs::remove_file(&out).expect("the file is still open: FFmpeg was not ended");
}
