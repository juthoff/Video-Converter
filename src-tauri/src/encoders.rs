//! Remembers which video encoders work with the FFmpeg the app uses, so that they are tested once.
//!
//! The test runs in the background when the app starts. A command that needs the answer before it
//! is there waits for it. Each FFmpeg is tested once, also when the user goes back to one.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use vc_core::export::Encoder;
use vc_ffmpeg::job::CancelToken;

/// Tests the encoders of the FFmpeg at a path, until the token is cancelled.
pub type Test = dyn Fn(&Path, &CancelToken) -> Vec<Encoder> + Send + Sync;

pub struct Encoders {
    /// What works with each FFmpeg that was tested.
    // INVARIANT: held while a test runs, so that one FFmpeg is tested once and others wait. A
    // test is a few FFmpeg runs of at most ten seconds each.
    tested: Mutex<HashMap<PathBuf, Vec<Encoder>>>,
    test: Box<Test>,
    cancel: CancelToken,
}

impl Encoders {
    pub fn new(test: Box<Test>) -> Self {
        Self {
            tested: Mutex::default(),
            test,
            cancel: CancelToken::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<PathBuf, Vec<Encoder>>> {
        self.tested
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// The encoders that work with the FFmpeg at `ffmpeg`, tested now unless they were already.
    pub fn working(&self, ffmpeg: &Path) -> Vec<Encoder> {
        let mut tested = self.lock();
        if let Some(working) = tested.get(ffmpeg) {
            return working.clone();
        }
        let working = (self.test)(ffmpeg, &self.cancel);
        // A test that was stopped says nothing about the encoders.
        if !self.cancel.is_cancelled() {
            tested.insert(ffmpeg.to_owned(), working.clone());
        }
        working
    }

    /// Ends a test that runs, and any later one at once: the app is closing.
    pub fn stop(&self) {
        self.cancel.cancel();
    }

    /// Waits up to `limit` for a test that runs to end, so that its FFmpeg is gone before the
    /// app is. Says whether none runs.
    pub fn wait(&self, limit: Duration) -> bool {
        let until = Instant::now() + limit;
        loop {
            match self.tested.try_lock() {
                Ok(_) | Err(TryLockError::Poisoned(_)) => return true,
                Err(TryLockError::WouldBlock) if Instant::now() >= until => return false,
                // A stopped test kills its FFmpeg within a moment; a condvar is not worth it.
                Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(10)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. An FFmpeg is tested once, another one again: what `working` gives, number of tests.
    //!    Going back to an FFmpeg that was tested tests nothing.
    //! 2. A stopped test is not remembered, and later tests are told to stop: number of tests,
    //!    the state of the token the test gets.
    //! 3. Exit waits for a test that runs, and not for one that does not: return value of `wait`.

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn counting(found: Vec<Encoder>) -> (Encoders, Arc<AtomicUsize>) {
        let tests = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&tests);
        let encoders = Encoders::new(Box::new(move |path, _cancel| {
            counted.fetch_add(1, Ordering::SeqCst);
            let mut found = found.clone();
            if path == Path::new("/other/ffmpeg") {
                found.truncate(1);
            }
            found
        }));
        (encoders, tests)
    }

    #[test]
    fn an_ffmpeg_is_tested_once() {
        let (encoders, tests) = counting(vec![Encoder::Libx264, Encoder::H264VideoToolbox]);
        let ffmpeg = Path::new("/bin/ffmpeg");

        assert_eq!(
            encoders.working(ffmpeg),
            [Encoder::Libx264, Encoder::H264VideoToolbox]
        );
        assert_eq!(
            encoders.working(ffmpeg),
            [Encoder::Libx264, Encoder::H264VideoToolbox]
        );
        assert_eq!(tests.load(Ordering::SeqCst), 1);
        assert_eq!(
            encoders.working(Path::new("/other/ffmpeg")),
            [Encoder::Libx264]
        );
        assert_eq!(tests.load(Ordering::SeqCst), 2);
        // Back to the first: still known.
        encoders.working(ffmpeg);
        assert_eq!(tests.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn exit_waits_for_a_test_that_runs() {
        let (started_tx, started) = std::sync::mpsc::channel();
        let encoders = Arc::new(Encoders::new(Box::new(move |_path, cancel| {
            started_tx.send(()).unwrap();
            while !cancel.is_cancelled() {
                thread::sleep(Duration::from_millis(5));
            }
            thread::sleep(Duration::from_millis(50));
            vec![Encoder::Libx264]
        })));
        let testing = Arc::clone(&encoders);
        let test = thread::spawn(move || testing.working(Path::new("/bin/ffmpeg")));
        started.recv().unwrap();

        assert!(!encoders.wait(Duration::from_millis(20)), "it still runs");
        encoders.stop();
        assert!(encoders.wait(Duration::from_secs(5)));
        test.join().unwrap();
        assert!(encoders.wait(Duration::ZERO), "none runs");
    }

    #[test]
    fn a_stopped_test_is_not_remembered() {
        let told_to_stop = Arc::new(AtomicUsize::new(0));
        let told = Arc::clone(&told_to_stop);
        let encoders = Encoders::new(Box::new(move |_path, cancel| {
            if cancel.is_cancelled() {
                told.fetch_add(1, Ordering::SeqCst);
            }
            vec![Encoder::Libx264]
        }));
        let ffmpeg = Path::new("/bin/ffmpeg");

        encoders.stop();
        encoders.working(ffmpeg);
        encoders.working(ffmpeg);

        assert_eq!(told_to_stop.load(Ordering::SeqCst), 2);
    }
}
