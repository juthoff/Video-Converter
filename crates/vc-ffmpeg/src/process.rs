//! Starting a program and reading what it prints: what [`crate::job`] and [`crate::run`] share.

use std::io::{self, Read};
use std::process::{Child, Command};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

/// Starts `command`. Every program of this crate is started here.
// EXTERNAL: macOS cannot make a pipe that no other program inherits: the standard library makes
// it and marks it right after. A program started between the two keeps a copy of the pipe, and
// whoever reads that pipe then waits for a program it has nothing to do with. So on macOS the app
// starts one program at a time; the other systems do both steps in one.
pub(crate) fn spawn(command: &mut Command) -> io::Result<Child> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = cfg!(target_os = "macos")
        .then(|| ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner));
    command.spawn()
}

/// What a program prints into one pipe, read on a thread of its own while the program runs. A
/// program whose pipe nobody reads stops when it is full.
pub(crate) struct Printed {
    bytes: Arc<Mutex<Vec<u8>>>,
    /// Closed by the thread when it ends; nothing is ever sent.
    reading: mpsc::Receiver<()>,
}

impl Printed {
    /// Starts to read `pipe` to its end. The first `limit` bytes are kept.
    pub(crate) fn read<R: Read + Send + 'static>(pipe: Option<R>, limit: usize) -> Self {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let (until_dropped, reading) = mpsc::channel();
        let kept = Arc::clone(&bytes);
        thread::spawn(move || {
            let _until_dropped = until_dropped;
            let Some(mut pipe) = pipe else { return };
            let mut chunk = [0; 8 * 1024];
            loop {
                let read = match pipe.read(&mut chunk) {
                    // An error leaves what arrived so far, the most useful thing to keep.
                    Ok(0) => return,
                    Ok(read) => read,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => return,
                };
                let mut kept = lock(&kept);
                // Past the limit it is read and dropped.
                let room = limit.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..read.min(room)]);
            }
        });
        Self { bytes, reading }
    }

    /// Waits until everything is read, but not longer than `limit`, and says whether it is. The
    /// end of the program is normally the end of its pipe too, but a program that it left behind
    /// keeps the pipe open.
    pub(crate) fn wait(&self, limit: Duration) -> bool {
        self.reading.recv_timeout(limit) == Err(RecvTimeoutError::Disconnected)
    }

    /// What has been read by now.
    pub(crate) fn take(&self) -> Vec<u8> {
        std::mem::take(&mut lock(&self.bytes))
    }
}

/// Bytes are only ever added, so what a panicking thread left is whole.
fn lock(bytes: &Mutex<Vec<u8>>) -> MutexGuard<'_, Vec<u8>> {
    bytes.lock().unwrap_or_else(PoisonError::into_inner)
}
