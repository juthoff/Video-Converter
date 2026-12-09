//! The FFmpeg the app found last, kept so that reading a hundred files does not search for and
//! check FFmpeg a hundred times.

use std::sync::Mutex;

use vc_ffmpeg::error::FfmpegError;
use vc_ffmpeg::locate::Toolchain;

/// The toolchain found last, if any. The app keeps one as managed state.
///
/// Only a success is kept. A failure is asked for again next time, because the user is likely
/// installing FFmpeg or correcting the setting right now.
#[derive(Debug, Default)]
pub struct ToolchainCache(Mutex<Option<Toolchain>>);

impl ToolchainCache {
    /// The remembered toolchain, or the one `locate` finds now.
    pub fn get_or_locate(
        &self,
        locate: impl FnOnce() -> Result<Toolchain, FfmpegError>,
    ) -> Result<Toolchain, FfmpegError> {
        // INVARIANT: the lock is held while `locate` runs. Locating starts three processes;
        // files probed at the same moment wait for the one search instead of each starting
        // their own.
        let mut found = self.lock();
        if let Some(toolchain) = found.as_ref() {
            return Ok(toolchain.clone());
        }
        Ok(found.insert(locate()?).clone())
    }

    /// Stores the outcome of a fresh check; `None` forgets.
    pub fn set(&self, found: Option<Toolchain>) {
        *self.lock() = found;
    }

    /// Forgets the toolchain, so that the next use searches again. For when the settings that
    /// say where FFmpeg is have changed.
    pub fn clear(&self) {
        self.set(None);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Toolchain>> {
        // A panic while locating leaves nothing half-written: the slot is still what it was.
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (no real FFmpeg; `locate` is a closure):
    //! 1. The first call locates and returns what was found: the returned `Toolchain`, number of
    //!    `locate` runs.
    //! 2. A found toolchain is remembered: a second call returns it without locating: the
    //!    returned `Toolchain`, number of `locate` runs.
    //! 3. A failure is returned and not remembered: the next call locates again: error kind,
    //!    the returned `Toolchain`, number of `locate` runs.
    //! 4. `set(Some(..))` stores a toolchain that is then returned without locating: the
    //!    returned `Toolchain`, number of `locate` runs.
    //! 5. `set(None)` and `clear()` forget: the next call locates again: the returned
    //!    `Toolchain`, number of `locate` runs.
    //! 6. Two threads asking at once locate only once and both get the toolchain: number of
    //!    `locate` runs, both returned values.

    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Barrier;
    use std::thread;
    use std::time::Duration;
    use vc_core::error::ErrorKind;
    use vc_ffmpeg::error::FfmpegError;
    use vc_ffmpeg::locate::{Source, Tool, Toolchain};

    fn toolchain(dir: &str) -> Toolchain {
        let base = std::env::temp_dir().join(dir);
        Toolchain {
            source: Source::Path,
            ffmpeg: Tool {
                path: base.join("ffmpeg"),
                version: "9.1".to_owned(),
            },
            ffprobe: Tool {
                path: base.join("ffprobe"),
                version: "9.1".to_owned(),
            },
        }
    }

    fn not_found() -> FfmpegError {
        FfmpegError::NotFound {
            settings_dir: None,
            searched: vec![PathBuf::from("/usr/bin")],
        }
    }

    /// A `locate` that counts its runs and finds `found`.
    fn finds(
        found: Toolchain,
        runs: &AtomicUsize,
    ) -> impl FnOnce() -> Result<Toolchain, FfmpegError> + '_ {
        move || {
            runs.fetch_add(1, Ordering::SeqCst);
            Ok(found)
        }
    }

    #[test]
    fn the_first_call_locates_and_returns_what_was_found() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);

        let found = cache.get_or_locate(finds(toolchain("a"), &runs)).unwrap();

        assert_eq!(found, toolchain("a"));
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_found_toolchain_is_remembered() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);
        cache.get_or_locate(finds(toolchain("a"), &runs)).unwrap();

        let again = cache.get_or_locate(finds(toolchain("b"), &runs)).unwrap();

        assert_eq!(again, toolchain("a"));
        assert_eq!(runs.load(Ordering::SeqCst), 1, "located again");
    }

    #[test]
    fn a_failure_is_returned_and_not_remembered() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);

        let error = cache
            .get_or_locate(|| {
                runs.fetch_add(1, Ordering::SeqCst);
                Err(not_found())
            })
            .expect_err("nothing found");
        let later = cache.get_or_locate(finds(toolchain("a"), &runs)).unwrap();

        assert_eq!(error.kind(), ErrorKind::FfmpegNotFound);
        assert_eq!(later, toolchain("a"));
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_set_toolchain_is_returned_without_locating() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);
        cache.get_or_locate(finds(toolchain("a"), &runs)).unwrap();

        cache.set(Some(toolchain("checked")));
        let found = cache.get_or_locate(finds(toolchain("b"), &runs)).unwrap();

        assert_eq!(found, toolchain("checked"));
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn set_none_and_clear_forget_the_toolchain() {
        for forget in [
            (|cache: &ToolchainCache| cache.set(None)) as fn(&ToolchainCache),
            |cache: &ToolchainCache| cache.clear(),
        ] {
            let cache = ToolchainCache::default();
            let runs = AtomicUsize::new(0);
            cache.get_or_locate(finds(toolchain("old"), &runs)).unwrap();

            forget(&cache);
            let found = cache.get_or_locate(finds(toolchain("new"), &runs)).unwrap();

            assert_eq!(found, toolchain("new"));
            assert_eq!(runs.load(Ordering::SeqCst), 2);
        }
    }

    #[test]
    fn two_threads_asking_at_once_locate_only_once() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);
        let start = Barrier::new(2);

        let results: Vec<Toolchain> = thread::scope(|scope| {
            let ask = || {
                start.wait();
                cache
                    .get_or_locate(|| {
                        runs.fetch_add(1, Ordering::SeqCst);
                        // Long enough for the other thread to ask while this one locates.
                        thread::sleep(Duration::from_millis(100));
                        Ok(toolchain("a"))
                    })
                    .unwrap()
            };
            let first = scope.spawn(ask);
            let second = scope.spawn(ask);
            vec![first.join().unwrap(), second.join().unwrap()]
        });

        assert_eq!(runs.load(Ordering::SeqCst), 1, "locate ran more than once");
        assert_eq!(results, [toolchain("a"), toolchain("a")]);
    }
}
