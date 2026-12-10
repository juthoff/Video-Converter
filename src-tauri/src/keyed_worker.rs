//! One background thread that does queued pieces of work in order, each under a key by which
//! it can be cancelled. Preview work runs on such a worker: it must never take a thread, or a
//! second FFmpeg, away from an export.

use std::collections::{BTreeMap, HashMap};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use vc_ffmpeg::job::CancelToken;

/// How many pieces may wait. An import of as many files as one may hold
/// ([`crate::import::MAX_FILES`]) fits, and it keeps the memory in bounds.
const MAX_WAITING: usize = crate::import::MAX_FILES;

struct State<P> {
    /// The pieces that wait, by when they came: the first is the next.
    waiting: BTreeMap<u64, (String, P)>,
    /// Where in `waiting` each key is, so that nothing has to search through it.
    places: HashMap<String, u64>,
    /// The place of the next piece that comes.
    next_place: u64,
    /// The piece being worked on, with the token that stops it.
    running: Option<(String, CancelToken)>,
    /// The worker was shut down or dropped; the thread ends when it next looks.
    closed: bool,
}

struct Shared<P> {
    state: Mutex<State<P>>,
    /// Signalled when work arrives or the worker closes.
    wake: Condvar,
    /// Signalled when a piece has ended.
    idle: Condvar,
}

impl<P> Shared<P> {
    /// The state, also after a panic elsewhere: nothing that is done under the lock panics, so
    /// it is whole whenever the lock is free.
    fn lock(&self) -> MutexGuard<'_, State<P>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A queue with one thread working through it. Dropping it ends the thread after the piece
/// it is on.
pub struct KeyedWorker<P> {
    shared: Arc<Shared<P>>,
}

impl<P: Send + 'static> KeyedWorker<P> {
    /// Starts the thread, called `name` in debuggers and crash reports. `work` is called for
    /// one piece at a time with its key, its payload and the token that tells it to stop.
    ///
    /// # Panics
    ///
    /// Panics when the system cannot start a thread.
    pub fn start(name: &str, work: impl Fn(&str, P, &CancelToken) + Send + 'static) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                waiting: BTreeMap::new(),
                places: HashMap::new(),
                next_place: 0,
                running: None,
                closed: false,
            }),
            wake: Condvar::new(),
            idle: Condvar::new(),
        });
        let for_thread = Arc::clone(&shared);
        thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || work_through(&for_thread, &work))
            .expect("the system could not start a thread");
        Self { shared }
    }

    /// Queues a piece of work. `false`, and nothing is queued, when `key` is already waiting
    /// or being worked on, when [`MAX_WAITING`] pieces wait, or after a shutdown. A piece that
    /// was cancelled and has not stopped yet does not count: its key can be queued again, and
    /// runs after it.
    pub fn submit(&self, key: String, payload: P) -> bool {
        let mut state = self.shared.lock();
        // Cancelled work gives no result and may take a moment to stop. Were its key still known,
        // a file removed from the Library and added again in that moment would get no previews.
        let known = state
            .running
            .as_ref()
            .is_some_and(|(running, token)| *running == key && !token.is_cancelled())
            || state.places.contains_key(&key);
        if known || state.closed || state.waiting.len() >= MAX_WAITING {
            return false;
        }
        let place = state.next_place;
        state.next_place += 1;
        state.places.insert(key.clone(), place);
        state.waiting.insert(place, (key, payload));
        self.shared.wake.notify_one();
        true
    }

    /// Drops the piece with `key` if it still waits; tells it to stop if it is being worked
    /// on. How fast it stops is up to the work.
    pub fn cancel(&self, key: &str) {
        let mut state = self.shared.lock();
        if let Some(place) = state.places.remove(key) {
            state.waiting.remove(&place);
        }
        if let Some((running, token)) = &state.running {
            if running == key {
                token.cancel();
            }
        }
    }

    /// Ends the work for good, without waiting: drops what waits and tells the running piece to
    /// stop.
    pub fn close(&self) {
        let mut state = self.shared.lock();
        state.closed = true;
        state.waiting.clear();
        state.places.clear();
        if let Some((_, token)) = &state.running {
            token.cancel();
        }
        self.shared.wake.notify_one();
    }

    /// [`close`](Self::close), and waits for the running piece, though no longer than `limit`.
    /// Says whether it has ended.
    ///
    /// For when the app exits: the thread would end with it, but not the FFmpeg it started.
    pub fn shutdown(&self, limit: Duration) -> bool {
        self.close();
        let (state, _) = self
            .shared
            .idle
            .wait_timeout_while(self.shared.lock(), limit, |state| state.running.is_some())
            .unwrap_or_else(|e| e.into_inner());
        state.running.is_none()
    }
}

impl<P> Drop for KeyedWorker<P> {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.wake.notify_one();
    }
}

/// The thread's loop: take the next piece, do it, repeat until the worker is dropped.
fn work_through<P>(shared: &Shared<P>, work: &impl Fn(&str, P, &CancelToken)) {
    loop {
        let (key, payload, token) = {
            let mut state = shared.lock();
            loop {
                if state.closed {
                    return;
                }
                if let Some((_, (key, payload))) = state.waiting.pop_first() {
                    state.places.remove(&key);
                    let token = CancelToken::default();
                    state.running = Some((key.clone(), token.clone()));
                    break (key, payload, token);
                }
                state = shared.wake.wait(state).unwrap_or_else(|e| e.into_inner());
            }
        };
        // A piece that panics must not take the queue down with it: the pieces behind it
        // belong to other files.
        if catch_unwind(AssertUnwindSafe(|| work(&key, payload, &token))).is_err() {
            tracing::error!("A piece of background work stopped unexpectedly");
        }
        shared.lock().running = None;
        shared.idle.notify_all();
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (the work reports to a channel and can be held
    //! at a gate until the test lets it go; every wait for a report is limited to 5 seconds):
    //! 1. Pieces run first in, first out, one at a time, with their payloads: order of the
    //!    reports, payloads, pieces running alongside, no second piece starting while the first
    //!    is held.
    //! 2. A key that is waiting or running is refused, and nothing is queued for it: return
    //!    values of `submit`, pieces that ran and their payloads.
    //! 3. After a piece finished, its key can be submitted again and runs again: return value of
    //!    `submit`, reports.
    //! 4. Cancelling a waiting key drops it: its work never runs, and the key can be submitted
    //!    again: pieces that ran, return value of `submit`.
    //! 5. Cancelling the running key cancels its token: the report of the held piece says it saw
    //!    the cancel.
    //! 6. Cancelling another key, waiting or unknown, leaves the running piece's token alone:
    //!    the running piece's report, pieces that ran.
    //! 7. A new run of a key that was cancelled gets a token that is not cancelled: its report.
    //! 8. A piece that panics does not end the worker: the next piece still runs, and the key
    //!    that panicked can be submitted again: reports, return value of `submit`.
    //! 9. A running key that was cancelled but has not stopped yet can be submitted again; the
    //!    new piece waits and runs once the cancelled one has ended, not alongside it, and a
    //!    third submit while it waits is refused: return values of `submit`, no report while
    //!    the cancelled piece is held, order of the reports, payloads, `alongside`.
    //! 10. A running key that is not cancelled is still refused, also when it is the new run of
    //!     a key that was cancelled: return value of `submit`, pieces that ran.
    //!
    //! Limits (issue #92)
    //! 11. No more than `MAX_WAITING` pieces wait: of a flood the ones past it are refused, the
    //!     running one does not count, and a cancelled one makes room: return values of `submit`.
    //! 12. A whole flood that is submitted, submitted again and cancelled is handled in well
    //!     under the time that comparing every key with every other takes: time, pieces that ran.
    //!
    //! `shutdown` (issue #92)
    //! 13. It cancels the running piece and returns once that has ended; what waited never runs:
    //!     return value, reports already there when it returns, no report after them.
    //! 14. After it nothing is accepted: return value of `submit`, no report.
    //! 15. A piece that does not stop is waited for no longer than the given time: return value,
    //!     time it took.
    //! 16. With nothing to do, and a second time, it returns at once: return values, time.

    use super::*;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{self, Receiver};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};
    use vc_ffmpeg::job::CancelToken;

    /// How long a report is waited for at most.
    const WAIT: Duration = Duration::from_secs(5);

    /// What a piece of work tells the test.
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Report {
        Started {
            key: String,
            payload: u32,
            /// How many other pieces were running when this one started.
            alongside: usize,
        },
        Finished {
            key: String,
            /// Whether its token was cancelled when it ended.
            cancelled: bool,
        },
    }

    fn started(key: &str, payload: u32) -> Report {
        Report::Started {
            key: key.to_owned(),
            payload,
            alongside: 0,
        }
    }

    fn finished(key: &str, cancelled: bool) -> Report {
        Report::Finished {
            key: key.to_owned(),
            cancelled,
        }
    }

    /// Which keys are held at their gate.
    #[derive(Default)]
    struct Held {
        keys: HashSet<String>,
        /// Held keys whose work also ignores a cancel, as slow work does until it next looks.
        past_cancel: HashSet<String>,
    }

    /// Keys whose work waits until the test lets it go, or until its token is cancelled.
    #[derive(Clone, Default)]
    struct Gates(Arc<(Mutex<Held>, Condvar)>);

    impl Gates {
        fn hold(&self, key: &str) {
            self.0 .0.lock().unwrap().keys.insert(key.to_owned());
        }

        /// Holds `key` until it is released, cancelled or not.
        fn hold_past_cancel(&self, key: &str) {
            let mut held = self.0 .0.lock().unwrap();
            held.keys.insert(key.to_owned());
            held.past_cancel.insert(key.to_owned());
        }

        /// Keeps `key` held, but lets a cancelled piece of it through.
        fn let_cancel_through(&self, key: &str) {
            self.0 .0.lock().unwrap().past_cancel.remove(key);
            self.0 .1.notify_all();
        }

        fn release(&self, key: &str) {
            let mut held = self.0 .0.lock().unwrap();
            held.keys.remove(key);
            held.past_cancel.remove(key);
            self.0 .1.notify_all();
        }

        /// Waits while `key` is held and `cancel` is not cancelled (or is, but the key is held
        /// past a cancel). Says whether it is cancelled.
        fn pass(&self, key: &str, cancel: &CancelToken) -> bool {
            let (held, changed) = &*self.0;
            let mut held = held.lock().unwrap();
            while held.keys.contains(key)
                && (!cancel.is_cancelled() || held.past_cancel.contains(key))
            {
                held = changed
                    .wait_timeout(held, Duration::from_millis(5))
                    .unwrap()
                    .0;
            }
            cancel.is_cancelled()
        }
    }

    struct Harness {
        worker: KeyedWorker<u32>,
        reports: Receiver<Report>,
        gates: Gates,
    }

    /// A worker whose work reports its start, waits at its gate, and reports its end.
    fn harness() -> Harness {
        let gates = Gates::default();
        let (sender, reports) = mpsc::channel();
        let running = Arc::new(AtomicUsize::new(0));
        let gate = gates.clone();
        let worker = KeyedWorker::start(
            "keyed-worker-test",
            move |key: &str, payload: u32, cancel: &CancelToken| {
                let alongside = running.fetch_add(1, Ordering::SeqCst);
                let _ = sender.send(Report::Started {
                    key: key.to_owned(),
                    payload,
                    alongside,
                });
                let cancelled = gate.pass(key, cancel);
                running.fetch_sub(1, Ordering::SeqCst);
                let _ = sender.send(Report::Finished {
                    key: key.to_owned(),
                    cancelled,
                });
            },
        );
        Harness {
            worker,
            reports,
            gates,
        }
    }

    impl Harness {
        fn next(&self) -> Report {
            self.reports
                .recv_timeout(WAIT)
                .expect("no report within 5 seconds")
        }

        /// Asserts that no report comes for a short while.
        fn assert_quiet(&self) {
            if let Ok(report) = self.reports.recv_timeout(Duration::from_millis(100)) {
                panic!("unexpected {report:?}");
            }
        }

        /// The reports up to and including the end of `key`.
        fn until_finished(&self, key: &str) -> Vec<Report> {
            let mut seen = Vec::new();
            loop {
                let report = self.next();
                let done = matches!(&report, Report::Finished { key: k, .. } if k == key);
                seen.push(report);
                if done {
                    return seen;
                }
            }
        }

        /// Runs a last piece under the new key `marker` and returns every report up to its
        /// end. Once its start is reported, every piece before it has ended.
        fn drain(&self, marker: &str) -> Vec<Report> {
            assert!(self.worker.submit(marker.to_owned(), 0), "{marker} refused");
            let mut seen = self.until_finished(marker);
            // The marker's own reports are not what the caller asked about.
            seen.truncate(seen.len() - 2);
            seen
        }
    }

    #[test]
    fn pieces_run_first_in_first_out_one_at_a_time_with_their_payloads() {
        let h = harness();
        h.gates.hold("a");

        assert!(h.worker.submit("a".to_owned(), 1));
        assert!(h.worker.submit("b".to_owned(), 2));
        assert!(h.worker.submit("c".to_owned(), 3));

        assert_eq!(h.next(), started("a", 1));
        h.assert_quiet();
        h.gates.release("a");
        assert_eq!(
            h.until_finished("c"),
            [
                finished("a", false),
                started("b", 2),
                finished("b", false),
                started("c", 3),
                finished("c", false),
            ]
        );
    }

    #[test]
    fn a_key_that_is_waiting_or_running_is_refused_and_nothing_is_queued_for_it() {
        let h = harness();
        h.gates.hold("a");
        assert!(h.worker.submit("a".to_owned(), 1));
        assert_eq!(h.next(), started("a", 1));

        let running_again = h.worker.submit("a".to_owned(), 9);
        let waiting = h.worker.submit("b".to_owned(), 2);
        let waiting_again = h.worker.submit("b".to_owned(), 8);
        h.gates.release("a");

        assert!(!running_again, "a running key was accepted");
        assert!(waiting);
        assert!(!waiting_again, "a waiting key was accepted");
        assert_eq!(
            h.drain("end"),
            [finished("a", false), started("b", 2), finished("b", false)]
        );
    }

    #[test]
    fn a_finished_key_can_be_submitted_again() {
        let h = harness();
        assert!(h.worker.submit("a".to_owned(), 1));
        assert_eq!(
            h.drain("first end"),
            [started("a", 1), finished("a", false)]
        );

        let again = h.worker.submit("a".to_owned(), 2);

        assert!(again, "the key of a finished piece was refused");
        assert_eq!(
            h.drain("second end"),
            [started("a", 2), finished("a", false)]
        );
    }

    #[test]
    fn cancelling_a_waiting_key_drops_it() {
        let h = harness();
        h.gates.hold("a");
        assert!(h.worker.submit("a".to_owned(), 1));
        assert!(h.worker.submit("b".to_owned(), 2));
        assert!(h.worker.submit("c".to_owned(), 3));
        assert_eq!(h.next(), started("a", 1));

        h.worker.cancel("b");
        let again = h.worker.submit("b".to_owned(), 4);
        h.gates.release("a");

        assert!(again, "a dropped key was still refused");
        assert_eq!(
            h.drain("end"),
            [
                finished("a", false),
                started("c", 3),
                finished("c", false),
                started("b", 4),
                finished("b", false),
            ]
        );
    }

    #[test]
    fn cancelling_the_running_key_cancels_its_token() {
        let h = harness();
        h.gates.hold("a");
        assert!(h.worker.submit("a".to_owned(), 1));
        assert_eq!(h.next(), started("a", 1));

        h.worker.cancel("a");

        // The gate stays closed: only the cancel can end the piece.
        assert_eq!(h.next(), finished("a", true));
    }

    #[test]
    fn cancelling_another_key_leaves_the_running_piece_alone() {
        let h = harness();
        h.gates.hold("a");
        assert!(h.worker.submit("a".to_owned(), 1));
        assert!(h.worker.submit("b".to_owned(), 2));
        assert_eq!(h.next(), started("a", 1));

        h.worker.cancel("b");
        h.worker.cancel("never submitted");
        h.gates.release("a");

        assert_eq!(h.drain("end"), [finished("a", false)]);
    }

    #[test]
    fn a_new_run_of_a_cancelled_key_gets_a_token_that_is_not_cancelled() {
        let h = harness();
        h.gates.hold("a");
        assert!(h.worker.submit("a".to_owned(), 1));
        assert_eq!(h.next(), started("a", 1));
        h.worker.cancel("a");
        assert_eq!(h.next(), finished("a", true));
        h.gates.release("a");
        assert_eq!(h.drain("between"), Vec::<Report>::new());

        assert!(h.worker.submit("a".to_owned(), 2));

        assert_eq!(h.drain("end"), [started("a", 2), finished("a", false)]);
    }

    #[test]
    fn a_piece_that_panics_does_not_end_the_worker() {
        let (sender, reports) = mpsc::channel();
        let worker = KeyedWorker::start(
            "keyed-worker-panic-test",
            move |key: &str, payload: u32, _cancel: &CancelToken| {
                if key == "boom" {
                    panic!("a piece of work failed (on purpose, in a test)");
                }
                let _ = sender.send((key.to_owned(), payload));
            },
        );

        assert!(worker.submit("boom".to_owned(), 1));
        assert!(worker.submit("after".to_owned(), 2));
        let after = reports.recv_timeout(WAIT);
        let boom_again = worker.submit("boom".to_owned(), 3);
        assert!(worker.submit("last".to_owned(), 4));
        let last = reports.recv_timeout(WAIT);

        assert_eq!(after, Ok(("after".to_owned(), 2)), "the worker ended");
        assert!(boom_again, "the key that panicked is still taken");
        assert_eq!(last, Ok(("last".to_owned(), 4)));
    }

    #[test]
    fn a_cancelled_key_that_still_runs_can_be_submitted_again_and_runs_after_it() {
        let h = harness();
        h.gates.hold_past_cancel("a");
        assert!(h.worker.submit("a".to_owned(), 1));
        assert_eq!(h.next(), started("a", 1));

        h.worker.cancel("a");
        let again = h.worker.submit("a".to_owned(), 2);
        let third = h.worker.submit("a".to_owned(), 3);

        assert!(again, "the key of a cancelled piece was refused");
        assert!(!third, "a waiting key was accepted");
        // The cancelled piece is still held: the new one must not start beside it.
        h.assert_quiet();
        h.gates.release("a");
        assert_eq!(
            h.drain("end"),
            [finished("a", true), started("a", 2), finished("a", false)]
        );
    }

    #[test]
    fn a_running_key_that_is_not_cancelled_is_still_refused() {
        let h = harness();
        h.gates.hold_past_cancel("a");
        assert!(h.worker.submit("a".to_owned(), 1));
        assert_eq!(h.next(), started("a", 1));
        h.worker.cancel("a");
        assert!(h.worker.submit("a".to_owned(), 2));
        // The cancelled piece ends; the new one starts and stays at the gate.
        h.gates.let_cancel_through("a");
        assert_eq!(h.next(), finished("a", true));
        assert_eq!(h.next(), started("a", 2));

        let while_running = h.worker.submit("a".to_owned(), 3);
        h.gates.release("a");

        assert!(!while_running, "a running key was accepted");
        assert_eq!(h.drain("end"), [finished("a", false)]);
    }

    /// Submits `count` pieces called `0`, `1`, … and says how many were accepted.
    fn flood(worker: &KeyedWorker<u32>, count: usize) -> usize {
        (0..count)
            .filter(|number| worker.submit(number.to_string(), 0))
            .count()
    }

    #[test]
    fn only_so_many_pieces_wait() {
        let h = harness();
        h.gates.hold("a");
        assert!(h.worker.submit("a".to_owned(), 1));
        assert_eq!(h.next(), started("a", 1));

        assert_eq!(flood(&h.worker, MAX_WAITING + 5), MAX_WAITING);
        assert!(!h.worker.submit("one more".to_owned(), 1));

        h.worker.cancel("0");
        assert!(h.worker.submit("one more".to_owned(), 1));
        assert!(!h.worker.submit("and another".to_owned(), 1));
        assert!(h.worker.shutdown(WAIT));
    }

    #[test]
    fn a_flood_stays_cheap() {
        let h = harness();
        h.gates.hold("a");
        assert!(h.worker.submit("a".to_owned(), 1));
        assert_eq!(h.next(), started("a", 1));
        let before = Instant::now();

        assert_eq!(flood(&h.worker, MAX_WAITING), MAX_WAITING);
        assert_eq!(flood(&h.worker, MAX_WAITING), 0);
        for number in 0..MAX_WAITING {
            h.worker.cancel(&number.to_string());
        }

        let took = before.elapsed();
        assert!(took < Duration::from_secs(1), "{took:?}");
        h.gates.release("a");
        assert_eq!(h.drain("end"), [finished("a", false)]);
    }

    #[test]
    fn shutdown_cancels_the_running_piece_waits_for_it_and_drops_the_rest() {
        let h = harness();
        h.gates.hold("a");
        assert!(h.worker.submit("a".to_owned(), 1));
        assert!(h.worker.submit("b".to_owned(), 2));
        assert_eq!(h.next(), started("a", 1));

        assert!(h.worker.shutdown(WAIT), "the piece did not end in time");

        assert_eq!(h.reports.try_recv(), Ok(finished("a", true)));
        h.assert_quiet();
    }

    #[test]
    fn nothing_is_accepted_after_a_shutdown() {
        let h = harness();
        assert!(h.worker.shutdown(WAIT));

        assert!(!h.worker.submit("a".to_owned(), 1));
        h.assert_quiet();
    }

    #[test]
    fn a_piece_that_does_not_stop_is_not_waited_for_longer_than_told() {
        let h = harness();
        h.gates.hold_past_cancel("a");
        assert!(h.worker.submit("a".to_owned(), 1));
        assert_eq!(h.next(), started("a", 1));
        let before = Instant::now();

        let ended = h.worker.shutdown(Duration::from_millis(100));

        let took = before.elapsed();
        h.gates.release("a");
        assert!(!ended);
        assert!(took >= Duration::from_millis(100), "{took:?}");
        assert!(took < Duration::from_secs(2), "{took:?}");
    }

    #[test]
    fn a_shutdown_with_nothing_to_do_returns_at_once() {
        let h = harness();
        assert!(h.worker.submit("a".to_owned(), 1));
        assert_eq!(h.drain("end"), [started("a", 1), finished("a", false)]);
        let before = Instant::now();

        assert!(h.worker.shutdown(WAIT));
        assert!(h.worker.shutdown(WAIT));

        let took = before.elapsed();
        assert!(took < Duration::from_secs(1), "{took:?}");
    }
}
