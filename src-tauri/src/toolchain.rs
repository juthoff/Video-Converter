//! The FFmpeg the app found last, kept so that reading a hundred files does not search for and
//! check FFmpeg a hundred times.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use vc_ffmpeg::error::FfmpegError;
use vc_ffmpeg::locate::Toolchain;

/// How long a failed search is remembered. An import of many files without FFmpeg then
/// searches, and writes its warning, once and not once per file; the user who is installing
/// FFmpeg right now waits no longer than this for it to be seen.
pub const FAILURE_MEMORY: Duration = Duration::from_secs(5);

/// What the last search gave.
#[derive(Debug, Default)]
enum Outcome {
    /// Nothing is remembered: the next use searches.
    #[default]
    Unknown,
    Found(Toolchain),
    /// The search failed at the given moment with the given error.
    Failed(Instant, FfmpegError),
}

/// The toolchain found last, if any. The app keeps one as managed state.
///
/// A success is kept until it is cleared. A failure is kept for [`FAILURE_MEMORY`] only.
#[derive(Debug, Default)]
pub struct ToolchainCache(Mutex<Outcome>);

impl ToolchainCache {
    /// The remembered toolchain, or the one `locate` finds now.
    pub fn get_or_locate(
        &self,
        locate: impl FnOnce() -> Result<Toolchain, FfmpegError>,
    ) -> Result<Toolchain, FfmpegError> {
        self.get_or_locate_by(Instant::now, locate)
    }

    /// [`ToolchainCache::get_or_locate`] at the moment `now`.
    #[cfg(test)]
    fn get_or_locate_at(
        &self,
        now: Instant,
        locate: impl FnOnce() -> Result<Toolchain, FfmpegError>,
    ) -> Result<Toolchain, FfmpegError> {
        self.get_or_locate_by(|| now, locate)
    }

    /// [`ToolchainCache::get_or_locate`] with the time taken from `clock`.
    fn get_or_locate_by(
        &self,
        clock: impl Fn() -> Instant,
        locate: impl FnOnce() -> Result<Toolchain, FfmpegError>,
    ) -> Result<Toolchain, FfmpegError> {
        // INVARIANT: the lock is held while `locate` runs. Locating starts three processes;
        // files probed at the same moment wait for the one search instead of each starting
        // their own.
        let mut outcome = self.lock();
        match &*outcome {
            Outcome::Found(toolchain) => return Ok(toolchain.clone()),
            Outcome::Failed(at, error)
                if clock().saturating_duration_since(*at) < FAILURE_MEMORY =>
            {
                if let Some(again) = search_failure(error) {
                    return Err(again);
                }
            }
            Outcome::Failed(..) | Outcome::Unknown => {}
        }
        let found = locate();
        *outcome = match &found {
            Ok(toolchain) => Outcome::Found(toolchain.clone()),
            // The memory starts when the search ends: one that waits for a program that hangs
            // takes longer than `FAILURE_MEMORY` and would be forgotten before it is over.
            Err(error) => search_failure(error)
                .map_or(Outcome::Unknown, |error| Outcome::Failed(clock(), error)),
        };
        found
    }

    /// Forgets the toolchain, or the failed search, so that the next use searches again. For
    /// when the settings that say where FFmpeg is have changed.
    pub fn clear(&self) {
        *self.lock() = Outcome::Unknown;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Outcome> {
        // A panic while locating leaves nothing half-written: the slot is still what it was.
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// A copy of `error` if it is one a search for FFmpeg ends with, and nothing otherwise. Only
/// these are remembered: they say something about the FFmpeg on this machine that holds for
/// the next file too. Copied by hand: `FfmpegError` can hold an `io::Error`, so it is not `Clone`.
fn search_failure(error: &FfmpegError) -> Option<FfmpegError> {
    match error {
        FfmpegError::NotFound {
            settings_dir,
            searched,
        } => Some(FfmpegError::NotFound {
            settings_dir: settings_dir.clone(),
            searched: searched.clone(),
        }),
        FfmpegError::TooOld {
            tool,
            path,
            found,
            minimum,
        } => Some(FfmpegError::TooOld {
            tool,
            path: path.clone(),
            found: found.clone(),
            minimum: *minimum,
        }),
        FfmpegError::MissingEncoders { path, missing } => Some(FfmpegError::MissingEncoders {
            path: path.clone(),
            missing: missing.clone(),
        }),
        FfmpegError::Unusable { path, reason } => Some(FfmpegError::Unusable {
            path: path.clone(),
            reason: reason.clone(),
        }),
        // Listed, not `_`: a new variant must be decided on here when it is added.
        FfmpegError::Io { .. }
        | FfmpegError::InvalidJobId(_)
        | FfmpegError::InvalidPath { .. }
        | FfmpegError::MediaUnreadable { .. }
        | FfmpegError::ProbeTimedOut { .. }
        | FfmpegError::JobFailed { .. }
        | FfmpegError::ExportCheckFailed { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (no real FFmpeg; `locate` is a closure):
    //! 1. The first call locates and returns what was found: the returned `Toolchain`, number of
    //!    `locate` runs.
    //! 2. A found toolchain is remembered: a second call returns it without locating: the
    //!    returned `Toolchain`, number of `locate` runs.
    //! 3. A failed search (not found, too old, missing encoders, unusable) is remembered: a call
    //!    1 ms before `FAILURE_MEMORY` has passed returns an equal error without locating:
    //!    `kind()`, `to_string()` and `detail()` of both errors, number of `locate` runs.
    //! 4. `clear()` forgets: the next call locates again: the returned `Toolchain`, number of
    //!    `locate` runs.
    //! 5. Two threads asking at once locate only once and both get the toolchain: number of
    //!    `locate` runs, both returned values.
    //!
    //! Failed searches over synthetic instants (`get_or_locate_at`; issue #79):
    //! 6. A failure is remembered for 5 seconds: `FAILURE_MEMORY`.
    //! 7. Once `FAILURE_MEMORY` has passed the next call locates again, and what it finds
    //!    replaces the failure and is remembered as before, an hour later too: the returned
    //!    `Toolchain` of each call, number of `locate` runs.
    //! 8. A failure found again once the memory ran out is remembered from then on: number of
    //!    `locate` runs just before and at the end of the second window.
    //! 9. An error that is no search result (`Io`) is not remembered: the returned `Toolchain` of
    //!    the next call, number of `locate` runs.
    //! 10. `clear()` forgets a remembered failure: the next call locates at once: the returned
    //!     `Toolchain`, number of `locate` runs.
    //! 11. A hundred calls within the memory locate once and all fail alike: number of `locate`
    //!     runs, `kind()` of every error.
    //! 12. The memory of a failure starts when the search ends, not when it began: a search that
    //!     takes 10 seconds, longer than `FAILURE_MEMORY`, is remembered 1 ms after its end and
    //!     until `FAILURE_MEMORY` after it: `kind()` of the remembered errors, number of `locate`
    //!     runs, the returned `Toolchain` once it is forgotten.

    use super::*;
    use std::cell::Cell;
    use std::io;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Barrier;
    use std::thread;
    use std::time::{Duration, Instant};
    use vc_core::error::ErrorKind;
    use vc_ffmpeg::error::FfmpegError;
    use vc_ffmpeg::locate::{Source, Tool, Toolchain};
    use vc_ffmpeg::version::MIN_VERSION;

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
            tone_mapping: false,
        }
    }

    fn not_found() -> FfmpegError {
        FfmpegError::NotFound {
            settings_dir: None,
            searched: vec![PathBuf::from("/usr/bin")],
        }
    }

    fn too_old() -> FfmpegError {
        FfmpegError::TooOld {
            tool: "ffprobe",
            path: std::env::temp_dir().join("old").join("ffprobe"),
            found: "5.1".to_owned(),
            minimum: MIN_VERSION,
        }
    }

    fn missing_encoders() -> FfmpegError {
        FfmpegError::MissingEncoders {
            path: std::env::temp_dir().join("lean").join("ffmpeg"),
            missing: vec!["libx264"],
        }
    }

    fn unusable() -> FfmpegError {
        FfmpegError::Unusable {
            path: std::env::temp_dir().join("broken").join("ffmpeg"),
            reason: "exec format error".to_owned(),
        }
    }

    /// The errors a search for FFmpeg ends with, one of each kind. `FfmpegError` is not `Clone`,
    /// so each is made anew.
    const SEARCH_FAILURES: [fn() -> FfmpegError; 4] =
        [not_found, too_old, missing_encoders, unusable];

    /// What the user and the log see of an error.
    fn shown(error: &FfmpegError) -> (ErrorKind, String, Option<String>) {
        (error.kind(), error.to_string(), error.detail())
    }

    /// The last instant at which a failure at `start` is still remembered.
    fn just_before_forgetting(start: Instant) -> Instant {
        start + FAILURE_MEMORY - Duration::from_millis(1)
    }

    /// A `locate` that counts its runs and fails with what `make` makes.
    fn fails(
        make: fn() -> FfmpegError,
        runs: &AtomicUsize,
    ) -> impl FnOnce() -> Result<Toolchain, FfmpegError> + '_ {
        move || {
            runs.fetch_add(1, Ordering::SeqCst);
            Err(make())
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
    fn a_failed_search_is_remembered_until_failure_memory_has_passed() {
        for make in SEARCH_FAILURES {
            let cache = ToolchainCache::default();
            let runs = AtomicUsize::new(0);
            let start = Instant::now();

            let first = cache
                .get_or_locate_at(start, fails(make, &runs))
                .expect_err("nothing found");
            let remembered = cache
                .get_or_locate_at(just_before_forgetting(start), finds(toolchain("a"), &runs))
                .expect_err("the failure is remembered");

            assert_eq!(shown(&first), shown(&make()), "{:?}", make());
            assert_eq!(shown(&remembered), shown(&first), "{:?}", make());
            assert_eq!(runs.load(Ordering::SeqCst), 1, "located again: {first:?}");
        }
    }

    #[test]
    fn clear_forgets_the_toolchain() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);
        cache.get_or_locate(finds(toolchain("old"), &runs)).unwrap();

        cache.clear();
        let found = cache.get_or_locate(finds(toolchain("new"), &runs)).unwrap();

        assert_eq!(found, toolchain("new"));
        assert_eq!(runs.load(Ordering::SeqCst), 2);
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

    // ----- failed searches over synthetic instants (issue #79) -----

    #[test]
    fn a_failure_is_remembered_for_5_seconds() {
        assert_eq!(FAILURE_MEMORY, Duration::from_secs(5));
    }

    #[test]
    fn once_failure_memory_has_passed_the_next_call_locates_and_what_it_finds_is_remembered() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);
        let start = Instant::now();
        cache
            .get_or_locate_at(start, fails(not_found, &runs))
            .expect_err("nothing found");

        let found = cache
            .get_or_locate_at(start + FAILURE_MEMORY, finds(toolchain("a"), &runs))
            .unwrap();
        let an_hour_later = cache
            .get_or_locate_at(
                start + FAILURE_MEMORY + Duration::from_secs(3600),
                finds(toolchain("b"), &runs),
            )
            .unwrap();

        assert_eq!(found, toolchain("a"));
        assert_eq!(an_hour_later, toolchain("a"));
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_failure_found_again_once_the_memory_ran_out_is_remembered_from_then_on() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);
        let start = Instant::now();
        let again = start + FAILURE_MEMORY;
        cache
            .get_or_locate_at(start, fails(not_found, &runs))
            .expect_err("nothing found");
        cache
            .get_or_locate_at(again, fails(not_found, &runs))
            .expect_err("still nothing found");

        cache
            .get_or_locate_at(just_before_forgetting(again), finds(toolchain("a"), &runs))
            .expect_err("the second failure is remembered");
        let runs_within = runs.load(Ordering::SeqCst);
        let found = cache
            .get_or_locate_at(again + FAILURE_MEMORY, finds(toolchain("a"), &runs))
            .unwrap();

        assert_eq!(runs_within, 2, "located within the second window");
        assert_eq!(found, toolchain("a"));
        assert_eq!(runs.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn an_error_that_is_no_search_result_is_not_remembered() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);
        let start = Instant::now();
        let io_error = || FfmpegError::Io {
            context: "The FFmpeg folder could not be read.".to_owned(),
            source: io::Error::other("disk gone"),
        };
        cache
            .get_or_locate_at(start, fails(io_error, &runs))
            .expect_err("could not look");

        let later = cache
            .get_or_locate_at(
                start + Duration::from_millis(1),
                finds(toolchain("a"), &runs),
            )
            .unwrap();

        assert_eq!(later, toolchain("a"));
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn clear_forgets_a_remembered_failure() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);
        let start = Instant::now();
        cache
            .get_or_locate_at(start, fails(not_found, &runs))
            .expect_err("nothing found");

        cache.clear();
        let found = cache
            .get_or_locate_at(
                start + Duration::from_millis(1),
                finds(toolchain("a"), &runs),
            )
            .unwrap();

        assert_eq!(found, toolchain("a"));
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_hundred_calls_within_the_memory_locate_once_and_all_fail_alike() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);
        let start = Instant::now();
        let last = FAILURE_MEMORY - Duration::from_millis(1);

        // Spread from `start` to the last remembered instant, both included.
        let kinds: Vec<ErrorKind> = (0..100u32)
            .map(|n| {
                cache
                    .get_or_locate_at(start + last * n / 99, fails(not_found, &runs))
                    .expect_err("nothing found")
                    .kind()
            })
            .collect();

        assert_eq!(runs.load(Ordering::SeqCst), 1, "located again");
        assert_eq!(kinds, [ErrorKind::FfmpegNotFound; 100]);
    }

    #[test]
    fn the_memory_of_a_failure_starts_when_the_search_ends() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);
        let now = Cell::new(Instant::now());
        let clock = || now.get();
        cache
            .get_or_locate_by(clock, || {
                // The search waits 10 seconds for a program that hangs.
                now.set(now.get() + Duration::from_secs(10));
                fails(not_found, &runs)()
            })
            .expect_err("nothing found");
        let end = now.get();

        now.set(end + Duration::from_millis(1));
        let right_after = cache
            .get_or_locate_by(clock, finds(toolchain("a"), &runs))
            .expect_err("the failure is remembered right after the search");
        now.set(just_before_forgetting(end));
        let at_the_last = cache
            .get_or_locate_by(clock, finds(toolchain("a"), &runs))
            .expect_err("the failure is remembered to the end of its memory");
        let runs_within = runs.load(Ordering::SeqCst);
        now.set(end + FAILURE_MEMORY);
        let found = cache
            .get_or_locate_by(clock, finds(toolchain("a"), &runs))
            .unwrap();

        assert_eq!(right_after.kind(), ErrorKind::FfmpegNotFound);
        assert_eq!(at_the_last.kind(), ErrorKind::FfmpegNotFound);
        assert_eq!(runs_within, 1, "located again within the memory");
        assert_eq!(found, toolchain("a"));
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }
}
