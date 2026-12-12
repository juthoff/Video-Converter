//! The queue of proxies to make, in which every opening of a preview gets a ticket.
//!
//! A preview that is left cancels its proxy, and that cancel may come late: after the same file
//! was opened again. The newer opening waits for the same proxy, so only the newest ticket of a
//! file can cancel it.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::exports::{Background, Exports, Piece};

#[derive(Default)]
struct Tickets {
    /// The ticket that was given last.
    last: u64,
    /// The newest ticket of each file whose proxy was asked for and not cancelled.
    newest: HashMap<String, u64>,
}

/// The [`Background::Proxies`] lane of the export queue, whose pieces are cancelled by ticket.
/// Its keys are the paths of files.
pub struct ProxyQueue {
    exports: Exports,
    tickets: Mutex<Tickets>,
}

impl ProxyQueue {
    pub fn new(exports: Exports) -> Self {
        Self {
            exports,
            tickets: Mutex::default(),
        }
    }

    /// Queues `piece`, the making of the proxy of `path`, and gives the ticket that cancels it.
    /// When that proxy is already waiting or in work, the one ticket takes the place of the
    /// other, and `piece` is dropped.
    pub fn request(&self, path: &str, piece: Piece) -> u64 {
        // INVARIANT: held until the piece is queued. Else a cancel with the ticket before this
        // one could come in between, and stop the piece this one counts on.
        let mut tickets = self.lock();
        tickets.last += 1;
        let ticket = tickets.last;
        tickets.newest.insert(path.to_owned(), ticket);
        // Refused when the proxy is already waiting or in work: the events of that build answer
        // this opening too.
        self.exports.submit(Background::Proxies, path, piece);
        ticket
    }

    /// Cancels the proxy of `path` if `ticket` is the newest that was given for it.
    pub fn cancel(&self, path: &str, ticket: u64) {
        let mut tickets = self.lock();
        if tickets.newest.get(path) == Some(&ticket) {
            tickets.newest.remove(path);
            self.exports.cancel_key(Background::Proxies, path);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Tickets> {
        self.tickets.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (the work says that it started, and then runs
    //! until it is cancelled or the test lets it go; every wait is limited to 5 seconds):
    //! 1. The ticket of the only opening cancels the running proxy: how the piece ended.
    //! 2. After a second opening of the same file the first ticket cancels nothing, and the
    //!    proxy is finished (issue #99); the second ticket still cancels it (two tests): how the
    //!    piece ended.
    //! 3. A ticket of another file cancels nothing, also with the right number for a path that
    //!    has none: how the piece ended.
    //! 4. A file that was cancelled and opened again has its proxy made, and the old ticket,
    //!    sent again, does not stop it: tickets, how the pieces ended.
    //! 5. Every opening gets a ticket of its own: tickets.

    use super::*;
    use crate::exports::{Notify, Run};
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::Arc;
    use std::thread;
    use std::time::{Duration, Instant};
    use vc_ffmpeg::job::CancelToken;

    const WAIT: Duration = Duration::from_secs(5);
    const FILM: &str = "/videos/film.mkv";
    const HOLIDAY: &str = "/videos/holiday.mkv";

    #[derive(Debug, PartialEq, Eq)]
    enum Report {
        Started(String),
        Finished(String),
        Cancelled(String),
    }

    struct Setup {
        exports: Exports,
        queue: ProxyQueue,
        report: Sender<Report>,
        reports: Receiver<Report>,
        /// Lets one piece finish.
        go: Sender<()>,
        gate: Arc<Mutex<Receiver<()>>>,
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            self.exports.shutdown(WAIT);
        }
    }

    fn setup() -> Setup {
        let (report, reports) = channel();
        let (go, gate) = channel::<()>();
        // No exports are added here.
        let run: Box<Run> = Box::new(|_, _, _, _| Ok(None));
        let notify: Box<Notify> = Box::new(|_| {});
        let exports = Exports::new(run, notify);
        Setup {
            queue: ProxyQueue::new(exports.clone()),
            exports,
            report,
            reports,
            go,
            gate: Arc::new(Mutex::new(gate)),
        }
    }

    /// Asks for the proxy of `path`, made by a piece that reports.
    fn request(setup: &Setup, path: &str) -> u64 {
        let report = setup.report.clone();
        let gate = Arc::clone(&setup.gate);
        let key = path;
        let path = path.to_owned();
        let piece: Piece = Box::new(move |cancel: &CancelToken| {
            report.send(Report::Started(path.clone())).unwrap();
            let until = Instant::now() + WAIT;
            while Instant::now() < until {
                if cancel.is_cancelled() {
                    report.send(Report::Cancelled(path)).unwrap();
                    return;
                }
                if gate.lock().unwrap().try_recv().is_ok() {
                    report.send(Report::Finished(path)).unwrap();
                    return;
                }
                thread::sleep(Duration::from_millis(2));
            }
        });
        setup.queue.request(key, piece)
    }

    fn next(setup: &Setup) -> Report {
        setup.reports.recv_timeout(WAIT).expect("a report")
    }

    /// Opens FILM and waits until its proxy is in work.
    fn opened(setup: &Setup) -> u64 {
        let ticket = request(setup, FILM);
        assert_eq!(next(setup), Report::Started(FILM.to_owned()));
        ticket
    }

    /// Lets one piece finish, after time for one that was cancelled to notice.
    fn let_go(setup: &Setup) {
        thread::sleep(Duration::from_millis(50));
        setup.go.send(()).unwrap();
    }

    #[test]
    fn the_only_ticket_cancels() {
        let setup = setup();
        let ticket = opened(&setup);

        setup.queue.cancel(FILM, ticket);

        assert_eq!(next(&setup), Report::Cancelled(FILM.to_owned()));
    }

    #[test]
    fn an_older_ticket_does_not_cancel_what_a_newer_opening_waits_for() {
        let setup = setup();
        let left = opened(&setup);
        request(&setup, FILM);

        setup.queue.cancel(FILM, left);
        let_go(&setup);

        assert_eq!(next(&setup), Report::Finished(FILM.to_owned()));
    }

    #[test]
    fn the_newer_ticket_cancels_the_proxy_both_waited_for() {
        let setup = setup();
        opened(&setup);
        let newer = request(&setup, FILM);

        setup.queue.cancel(FILM, newer);

        assert_eq!(next(&setup), Report::Cancelled(FILM.to_owned()));
    }

    #[test]
    fn a_ticket_of_another_file_cancels_nothing() {
        let setup = setup();
        let ticket = opened(&setup);
        let other = request(&setup, HOLIDAY);

        setup.queue.cancel(FILM, other);
        setup.queue.cancel("/videos/unknown.mkv", ticket);
        let_go(&setup);

        assert_eq!(next(&setup), Report::Finished(FILM.to_owned()));
        assert_eq!(next(&setup), Report::Started(HOLIDAY.to_owned()));
    }

    #[test]
    fn a_file_opened_again_after_its_cancel_is_not_stopped_by_the_old_ticket() {
        let setup = setup();
        let old = opened(&setup);
        setup.queue.cancel(FILM, old);
        assert_eq!(next(&setup), Report::Cancelled(FILM.to_owned()));
        let new = opened(&setup);

        setup.queue.cancel(FILM, old);
        let_go(&setup);

        assert_ne!(new, old);
        assert_eq!(next(&setup), Report::Finished(FILM.to_owned()));
    }

    #[test]
    fn every_opening_gets_a_ticket_of_its_own() {
        let setup = setup();

        let tickets = [FILM, FILM, HOLIDAY, FILM].map(|path| request(&setup, path));

        assert_eq!(tickets, [1, 2, 3, 4]);
    }
}
