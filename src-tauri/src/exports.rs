//! The export jobs: [`vc_core::queue::Queue`] run on threads of their own, with progress for the
//! UI.
//!
//! A job runs on a thread of its own as soon as its lane has room. Every change of the list is
//! told as a whole, and the progress of every running job at least once a second, also while
//! FFmpeg says nothing because it moves the index to the front.

use std::collections::HashMap;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use serde::Serialize;
use vc_core::error::ErrorKind;
use vc_core::export::ExportPlan;
use vc_core::media::MediaInfo;
use vc_core::queue::{free_name, Cancelled, Job, JobId, JobState, Queue};
use vc_ffmpeg::job::CancelToken;
use vc_ffmpeg::progress;

use crate::error::CommandError;

/// The whole list, after every change.
pub const CHANGED_EVENT: &str = "export://changed";
/// How far a running job is.
pub const PROGRESS_EVENT: &str = "export://progress";

/// How often the progress of a running job is told when nothing else tells it.
const HEARTBEAT: Duration = Duration::from_secs(1);

/// How far a running job is. Mirrored in `ui/src/backend.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProgress {
    pub id: JobId,
    /// From 0 to 1; `None` while it is not known.
    pub fraction: Option<f64>,
    /// How many times as fast as the film plays.
    pub speed: Option<f64>,
    pub seconds_left: Option<f64>,
}

/// What the UI is told.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Changed(Vec<Job>),
    Progress(ExportProgress),
}

/// What a job needs to run: what the file holds and what to do with it.
#[derive(Debug, Clone)]
pub struct Work {
    pub media: MediaInfo,
    pub plan: ExportPlan,
}

/// A job that has done its work.
pub struct Finished {
    pub path: PathBuf,
    /// See [`JobState::Done`].
    pub note: Option<String>,
    /// What the check of the file still warns about. See [`JobState::Done`].
    pub warnings: Vec<String>,
}

/// Runs one job: `on_line` hears what FFmpeg prints with `-progress`. Gives what it made, or
/// `None` when `cancel` was set.
pub type Run = dyn Fn(&Job, &Work, &CancelToken, &mut dyn FnMut(&str)) -> Result<Option<Finished>, CommandError>
    + Send
    + Sync;

/// Tells the UI.
// INVARIANT: called with the queue's lock held, so that the events keep the order of the changes.
// It must not call back into `Exports`. Tauri's `emit` only queues the event, so it does not wait.
pub type Notify = dyn Fn(Event) + Send + Sync;

/// The most exports that may wait or run at once. More are refused: a taken-over page could
/// otherwise fill the disk with copies.
pub const MAX_UNFINISHED: usize = 100;

/// The export queue of the app.
pub struct Exports {
    shared: Arc<Shared>,
}

struct Shared {
    state: Mutex<State>,
    /// Told when a job ends, and when the queue closes. The heartbeat waits on it too, so the end
    /// of a job also tells the progress of the others early.
    changed: Condvar,
    run: Box<Run>,
    notify: Box<Notify>,
}

#[derive(Default)]
struct State {
    queue: Queue,
    /// Of every job that may still run: waiting, running, or to be tried again.
    work: HashMap<JobId, Arc<Work>>,
    running: HashMap<JobId, Running>,
    closed: bool,
}

struct Running {
    cancel: CancelToken,
    progress: ExportProgress,
    /// The time of the output of the block that FFmpeg prints now.
    out_time: Option<f64>,
}

impl Exports {
    /// Starts the queue, which is empty, and the heartbeat of its progress.
    pub fn new(run: Box<Run>, notify: Box<Notify>) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            changed: Condvar::new(),
            run,
            notify,
        });
        let heartbeat = Arc::clone(&shared);
        let started = thread::Builder::new()
            .name("export heartbeat".to_owned())
            .spawn(move || heartbeat.beat());
        if started.is_err() {
            // Progress then comes as FFmpeg prints it, which is twice a second while it works.
            tracing::warn!("The heartbeat of the exports could not be started");
        }
        Self { shared }
    }

    /// Adds the export of `source` to `target` and returns the job.
    ///
    /// Unless `replace` is set, a target that is taken, by a file or by a job that has not ended,
    /// gets a number behind its name.
    pub fn enqueue(
        &self,
        source: &Path,
        target: &Path,
        replace: bool,
        work: Work,
    ) -> Result<Job, CommandError> {
        let mut state = self.shared.lock();
        if state.closed {
            return Err(CommandError::internal("The app is closing."));
        }
        if state.queue.unfinished() >= MAX_UNFINISHED {
            return Err(CommandError::new(
                ErrorKind::InvalidArgument,
                format!("{MAX_UNFINISHED} exports wait already. Add more when some are done."),
            ));
        }
        if state.queue.is_unfinished_source(source) {
            return Err(CommandError::new(
                ErrorKind::InvalidArgument,
                "This file is being exported already.",
            ));
        }
        let target = if replace {
            if state.queue.is_target(target) {
                return Err(CommandError::new(
                    ErrorKind::InvalidArgument,
                    "Another export goes to that file already.",
                ));
            }
            target.to_owned()
        } else {
            free_target(&state.queue, target)?
        };
        let id = state.queue.add(source, &target, replace, work.plan.class);
        state.work.insert(id, Arc::new(work));
        let job = state.queue.job(id).cloned();
        self.shared.start_ready(&mut state);
        job.ok_or_else(|| CommandError::internal("The export was lost."))
    }

    pub fn list(&self) -> Vec<Job> {
        self.shared.lock().queue.jobs().to_vec()
    }

    pub fn is_busy(&self) -> bool {
        self.shared.lock().queue.is_busy()
    }

    /// Stops job `id`. A running one ends as cancelled when FFmpeg has stopped.
    pub fn cancel(&self, id: JobId) {
        let mut state = self.shared.lock();
        match state.queue.cancel(id) {
            Cancelled::Waiting => self.shared.tell_changed(&state),
            Cancelled::Running => {
                if let Some(running) = state.running.get(&id) {
                    running.cancel.cancel();
                }
            }
            Cancelled::Nothing => {}
        }
    }

    /// Lets a job that failed or was cancelled wait again, at the end. Its name is chosen again,
    /// since another job may have taken it since.
    pub fn retry(&self, id: JobId) {
        let mut state = self.shared.lock();
        let Some(job) = state.queue.job(id) else {
            return;
        };
        let wanted = PathBuf::from(&job.target);
        if job.replace {
            if state.queue.is_target(&wanted) {
                return;
            }
        } else {
            let Ok(target) = free_target(&state.queue, &wanted) else {
                return;
            };
            state.queue.retarget(id, &target);
        }
        if state.queue.retry(id) {
            self.shared.start_ready(&mut state);
        }
    }

    /// Moves job `id` to place `to`.
    pub fn move_to(&self, id: JobId, to: usize) {
        let mut state = self.shared.lock();
        // Every lane with room is in use already, so no job can start because of the move.
        if state.queue.move_to(id, to) {
            self.shared.tell_changed(&state);
        }
    }

    /// Takes job `id` off the list, unless it runs.
    pub fn remove(&self, id: JobId) {
        let mut state = self.shared.lock();
        if state.queue.remove(id) {
            state.work.remove(&id);
            self.shared.tell_changed(&state);
        }
    }

    /// Stops every job and starts none, and waits up to `limit` for them to end. Says whether
    /// they did.
    pub fn shutdown(&self, limit: Duration) -> bool {
        let mut state = self.shared.lock();
        state.closed = true;
        for running in state.running.values() {
            running.cancel.cancel();
        }
        self.shared.changed.notify_all();
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(state, limit, |state| !state.running.is_empty())
            .unwrap_or_else(|error| error.into_inner());
        state.running.is_empty()
    }
}

/// The first of `target`, `target (2)` and so on that neither a file nor a job that has not
/// ended takes.
// INVARIANT: called under the queue's lock, so that two jobs added at once get two names.
fn free_target(queue: &Queue, target: &Path) -> Result<PathBuf, CommandError> {
    free_name(target, |path| {
        queue.is_target(path) || path.symlink_metadata().is_ok()
    })
    .ok_or_else(|| CommandError::new(ErrorKind::Io, "Every name for the file is taken."))
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic of a job is caught where it runs; a poisoned lock still holds a whole queue.
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn tell_changed(&self, state: &State) {
        (self.notify)(Event::Changed(state.queue.jobs().to_vec()));
    }

    /// Starts every job whose lane has room, and tells the UI of the list.
    fn start_ready(self: &Arc<Self>, state: &mut State) {
        while !state.closed {
            let Some(id) = state.queue.start_next() else {
                break;
            };
            let could_not_start = |detail: Option<String>| JobState::Failed {
                kind: ErrorKind::Internal,
                message: "The export could not be started.".to_owned(),
                detail,
            };
            // INVARIANT: every job that may run has its work; `remove` drops both together.
            let (Some(job), Some(work)) = (state.queue.job(id).cloned(), state.work.get(&id))
            else {
                state.queue.end(id, could_not_start(None));
                continue;
            };
            let work = Arc::clone(work);
            let cancel = CancelToken::default();
            state.running.insert(
                id,
                Running {
                    cancel: cancel.clone(),
                    progress: ExportProgress {
                        id,
                        fraction: None,
                        speed: None,
                        seconds_left: None,
                    },
                    out_time: None,
                },
            );
            let shared = Arc::clone(self);
            let started = thread::Builder::new()
                .name(format!("export {id}"))
                .spawn(move || shared.run_job(&job, &work, &cancel));
            if let Err(error) = started {
                state.running.remove(&id);
                state
                    .queue
                    .end(id, could_not_start(Some(error.to_string())));
            }
        }
        self.tell_changed(state);
    }

    fn run_job(self: &Arc<Self>, job: &Job, work: &Work, cancel: &CancelToken) {
        let mut on_line = |line: &str| self.heard(job.id, work, line);
        // A bug in one export must not leave its job running for ever.
        let ran = panic::catch_unwind(AssertUnwindSafe(|| {
            (self.run)(job, work, cancel, &mut on_line)
        }));
        let state = match ran {
            Ok(Ok(Some(finished))) => JobState::Done {
                path: finished.path.to_string_lossy().into_owned(),
                note: finished.note,
                warnings: finished.warnings,
            },
            Ok(Ok(None)) => JobState::Cancelled,
            Ok(Err(error)) => JobState::Failed {
                kind: error.kind,
                message: error.message,
                detail: error.detail,
            },
            Err(_) => JobState::Failed {
                kind: ErrorKind::Internal,
                message: "The export stopped unexpectedly.".to_owned(),
                detail: None,
            },
        };
        let mut locked = self.lock();
        locked.running.remove(&job.id);
        if matches!(state, JobState::Done { .. }) {
            locked.work.remove(&job.id);
        }
        locked.queue.end(job.id, state);
        self.start_ready(&mut locked);
        self.changed.notify_all();
    }

    /// Takes in a line that FFmpeg printed about job `id`, and tells the UI at the end of each
    /// block.
    fn heard(&self, id: JobId, work: &Work, line: &str) {
        let mut state = self.lock();
        let Some(running) = state.running.get_mut(&id) else {
            return;
        };
        if let Some(time) = progress::out_time(line) {
            running.out_time = Some(time);
        } else if let Some(speed) = progress::speed(line) {
            running.progress.speed = Some(speed);
        } else if line.trim().starts_with("progress=") {
            // EXTERNAL: every block ends with `progress=continue` or `progress=end`, and the
            // speed comes after the time in it; so both are known only here.
            let duration = work.media.duration;
            if let Some(time) = running.out_time {
                running.progress.fraction = progress::fraction(time, duration);
                running.progress.seconds_left =
                    progress::seconds_left(time, duration, running.progress.speed);
            }
            (self.notify)(Event::Progress(running.progress.clone()));
        }
    }

    /// Tells the progress of every running job once a second, until the queue closes.
    fn beat(&self) {
        let mut state = self.lock();
        while !state.closed {
            state = self
                .changed
                .wait_timeout(state, HEARTBEAT)
                .unwrap_or_else(|error| error.into_inner())
                .0;
            for running in state.running.values() {
                (self.notify)(Event::Progress(running.progress.clone()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (no FFmpeg: the runs are closures that wait for
    //! the test, print lines or fail):
    //! 1. An added job runs, ends as done with its path, the note and the check's warnings of its
    //!    run, and the UI hears the list after each change: returned job, `Changed` events,
    //!    states.
    //! 2. A job that fails, and one that panics, end as failed with the kind and message: states.
    //! 3. Only one encode runs at a time, and the next starts when it ends: runs that started.
    //! 4. A cancelled running job is stopped through its token and ends as cancelled within a
    //!    second; a cancelled waiting job never runs: states, time, runs that started.
    //! 5. A taken target, by a file or by another job, gets a number; with `replace` it is kept,
    //!    but not when another job goes there: targets, error kind.
    //! 6. Progress is told at the end of each block with fraction, speed and time left (from
    //!    the speed of the same block), and once a second while nothing comes: `Progress` events.
    //! 7. A failed job is tried again, at the end; a removed one is gone: order, states, runs.
    //!    7a. A job tried again gets a new name when another job took its own: targets.
    //!    7b. Moving, removing and cancelling a waiting job each tell the list once: events.
    //! 8. Shutting down stops the running jobs, starts no others, waits for them, and refuses new
    //!    ones: return value, runs, error.
    //!    8a. It says so when a job did not stop in time: return value.
    //! 9. More than `MAX_UNFINISHED` exports, and a second export of a file that has one, are
    //!    refused: error kind and message.

    use super::*;
    use std::sync::mpsc;
    use std::time::Instant;
    use vc_core::export::{plan, Capabilities, Choices, Class};
    use vc_core::media::{AudioProps, Stream, StreamKind, VideoProps};

    /// How long a test waits for something that should come at once.
    const SOON: Duration = Duration::from_secs(5);

    fn stream(index: u32, kind: StreamKind, codec: &str) -> Stream {
        Stream {
            index,
            kind,
            codec: Some(codec.to_owned()),
            profile: None,
            codec_tag: None,
            language: None,
            title: None,
            start_time: None,
            duration: None,
            bit_rate: None,
            dispositions: Vec::new(),
            tags: Vec::new(),
            encrypted: false,
            video: (kind == StreamKind::Video).then(|| VideoProps {
                width: 640,
                height: 360,
                pixel_format: Some("yuv420p".to_owned()),
                frame_rate: None,
                bit_depth: Some(8),
                color_transfer: None,
                color_primaries: None,
                cover_art: false,
            }),
            audio: (kind == StreamKind::Audio).then_some(AudioProps {
                channels: Some(2),
                channel_layout: None,
                sample_rate: None,
            }),
        }
    }

    /// Work of the class: an MPEG-4 film is encoded, an H.264 one in Matroska copied.
    fn work(class: Class) -> Work {
        let video = match class {
            Class::FullTranscode => "mpeg4",
            _ => "h264",
        };
        let media = MediaInfo {
            container: "matroska,webm".to_owned(),
            container_name: None,
            start_time: None,
            duration: Some(100.0),
            size: None,
            bit_rate: None,
            streams: vec![
                stream(0, StreamKind::Video, video),
                stream(1, StreamKind::Audio, "aac"),
            ],
            tags: Vec::new(),
            chapters: Vec::new(),
            mp4_layout: None,
            left_out: None,
        };
        let plan = plan(
            Path::new("/v/film.mkv"),
            &media,
            &Choices::default(),
            Capabilities::default(),
        )
        .unwrap();
        assert_eq!(plan.class, class);
        Work { media, plan }
    }

    /// What a run of the test does.
    #[derive(Clone)]
    enum Act {
        /// Finishes when the test says so, through the channel of its job.
        Wait,
        /// Prints these lines, then finishes.
        Print(Vec<&'static str>),
        /// Like `Wait`, but does not hear the cancel.
        Stubborn,
        Fail,
        Panic,
    }

    struct Harness {
        exports: Exports,
        events: Arc<Mutex<Vec<Event>>>,
        /// The jobs that started, in order.
        started: mpsc::Receiver<JobId>,
        /// Ends a waiting run: `true` finishes it.
        go: Arc<Mutex<HashMap<JobId, mpsc::Sender<()>>>>,
    }

    fn harness(acts: HashMap<JobId, Act>) -> Harness {
        let events = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&events);
        let (started_tx, started) = mpsc::channel();
        let started_tx = Mutex::new(started_tx);
        let go: Arc<Mutex<HashMap<JobId, mpsc::Sender<()>>>> = Arc::default();
        let gates = Arc::clone(&go);
        let run: Box<Run> = Box::new(move |job, _work, cancel, on_line| {
            let act = acts.get(&job.id).cloned().unwrap_or(Act::Print(Vec::new()));
            let (tx, rx) = mpsc::channel();
            gates.lock().unwrap().insert(job.id, tx);
            started_tx.lock().unwrap().send(job.id).unwrap();
            match act {
                Act::Wait => loop {
                    if cancel.is_cancelled() {
                        return Ok(None);
                    }
                    if rx.recv_timeout(Duration::from_millis(10)).is_ok() {
                        break;
                    }
                },
                Act::Stubborn => rx.recv().unwrap(),
                Act::Print(lines) => lines.into_iter().for_each(on_line),
                Act::Fail => {
                    return Err(CommandError::new(ErrorKind::FfmpegFailed, "It failed.")
                        .with_detail("Conversion failed!"))
                }
                Act::Panic => panic!("a bug"),
            }
            Ok(Some(Finished {
                path: PathBuf::from(&job.target),
                note: Some("A note.".to_owned()),
                warnings: vec!["A warning.".to_owned()],
            }))
        });
        let notify: Box<Notify> = Box::new(move |event| heard.lock().unwrap().push(event));
        Harness {
            exports: Exports::new(run, notify),
            events,
            started,
            go,
        }
    }

    impl Harness {
        fn add(&self, name: &str, class: Class) -> Job {
            let source = PathBuf::from(format!("/nowhere/{name}.mkv"));
            let target = PathBuf::from(format!("/nowhere/{name}.mp4"));
            self.exports
                .enqueue(&source, &target, false, work(class))
                .unwrap()
        }

        fn next_start(&self) -> JobId {
            self.started.recv_timeout(SOON).expect("a job starts")
        }

        fn no_start(&self) {
            assert_eq!(
                self.started.recv_timeout(Duration::from_millis(200)).ok(),
                None
            );
        }

        fn finish(&self, id: JobId) {
            self.go.lock().unwrap()[&id].send(()).unwrap();
        }

        /// Waits until job `id` has ended, and gives its state.
        fn ended(&self, id: JobId) -> JobState {
            let until = Instant::now() + SOON;
            while Instant::now() < until {
                let job = self.exports.list().into_iter().find(|job| job.id == id);
                if let Some(job) =
                    job.filter(|job| !matches!(job.state, JobState::Waiting | JobState::Running))
                {
                    return job.state;
                }
                thread::sleep(Duration::from_millis(5));
            }
            panic!("job {id} did not end");
        }

        fn states(&self) -> Vec<String> {
            self.exports
                .list()
                .iter()
                .map(|job| format!("{}: {}", job.id, state_name(&job.state)))
                .collect()
        }

        fn progress(&self) -> Vec<ExportProgress> {
            self.events
                .lock()
                .unwrap()
                .iter()
                .filter_map(|event| match event {
                    Event::Progress(progress) => Some(progress.clone()),
                    Event::Changed(_) => None,
                })
                .collect()
        }

        fn changes(&self) -> Vec<Vec<String>> {
            self.events
                .lock()
                .unwrap()
                .iter()
                .filter_map(|event| match event {
                    Event::Changed(jobs) => Some(
                        jobs.iter()
                            .map(|job| format!("{}: {}", job.id, state_name(&job.state)))
                            .collect(),
                    ),
                    Event::Progress(_) => None,
                })
                .collect()
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            self.exports.shutdown(SOON);
        }
    }

    fn state_name(state: &JobState) -> &'static str {
        match state {
            JobState::Waiting => "waiting",
            JobState::Running => "running",
            JobState::Done { .. } => "done",
            JobState::Failed { .. } => "failed",
            JobState::Cancelled => "cancelled",
        }
    }

    fn acts(list: &[(JobId, Act)]) -> HashMap<JobId, Act> {
        list.iter().cloned().collect()
    }

    #[test]
    fn an_added_job_runs_and_ends_as_done() {
        let harness = harness(acts(&[(1, Act::Wait)]));

        let job = harness.add("film", Class::Remux);

        assert_eq!((job.id, job.target.as_str()), (1, "/nowhere/film.mp4"));
        assert_eq!(harness.next_start(), 1);
        harness.finish(1);
        assert_eq!(
            harness.ended(1),
            JobState::Done {
                path: "/nowhere/film.mp4".to_owned(),
                note: Some("A note.".to_owned()),
                warnings: vec!["A warning.".to_owned()],
            }
        );
        assert_eq!(harness.changes(), [vec!["1: running"], vec!["1: done"]]);
    }

    #[test]
    fn a_job_that_fails_or_panics_ends_as_failed() {
        let harness = harness(acts(&[(1, Act::Fail), (2, Act::Panic)]));

        harness.add("one", Class::Remux);
        harness.add("two", Class::Remux);

        assert_eq!(
            harness.ended(1),
            JobState::Failed {
                kind: ErrorKind::FfmpegFailed,
                message: "It failed.".to_owned(),
                detail: Some("Conversion failed!".to_owned()),
            }
        );
        match harness.ended(2) {
            JobState::Failed { kind, .. } => assert_eq!(kind, ErrorKind::Internal),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn one_encode_runs_at_a_time() {
        let harness = harness(acts(&[(1, Act::Wait), (2, Act::Wait), (3, Act::Wait)]));

        harness.add("one", Class::FullTranscode);
        harness.add("two", Class::FullTranscode);
        harness.add("three", Class::Remux);

        let mut first = [harness.next_start(), harness.next_start()];
        first.sort_unstable();
        assert_eq!(first, [1, 3]);
        harness.no_start();
        harness.finish(1);
        assert_eq!(harness.next_start(), 2);
    }

    #[test]
    fn a_cancel_stops_the_job() {
        let harness = harness(acts(&[(1, Act::Wait), (2, Act::Wait)]));
        harness.add("one", Class::FullTranscode);
        harness.add("two", Class::FullTranscode);
        assert_eq!(harness.next_start(), 1);

        harness.exports.cancel(2);
        let asked = Instant::now();
        harness.exports.cancel(1);

        assert_eq!(harness.ended(1), JobState::Cancelled);
        assert!(asked.elapsed() < Duration::from_secs(1));
        assert_eq!(harness.ended(2), JobState::Cancelled);
        harness.no_start();
        assert_eq!(harness.states(), ["1: cancelled", "2: cancelled"]);
    }

    #[test]
    fn a_taken_target_gets_a_number() {
        let harness = harness(acts(&[(1, Act::Wait)]));
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("film.mkv");
        let target = dir.path().join("film.mp4");
        std::fs::write(&target, "there").unwrap();

        let first = harness
            .exports
            .enqueue(&source, &target, false, work(Class::Remux))
            .unwrap();
        let second = harness
            .exports
            .enqueue(
                &source.with_extension("avi"),
                &target,
                false,
                work(Class::Remux),
            )
            .unwrap();
        let replacing = harness
            .exports
            .enqueue(
                &source.with_extension("mov"),
                &target,
                true,
                work(Class::Remux),
            )
            .unwrap();
        let error = harness
            .exports
            .enqueue(
                &source.with_extension("wmv"),
                &dir.path().join("film (2).mp4"),
                true,
                work(Class::Remux),
            )
            .unwrap_err();

        let name = |job: &Job| Path::new(&job.target).file_name().unwrap().to_owned();
        assert_eq!(name(&first), "film (2).mp4");
        assert_eq!(name(&second), "film (3).mp4");
        assert_eq!(name(&replacing), "film.mp4");
        assert_eq!(error.kind, ErrorKind::InvalidArgument);
    }

    #[test]
    fn progress_is_told_with_fraction_speed_and_time_left() {
        let lines = vec![
            "out_time_us=50000000",
            "speed=2.0x",
            "progress=continue",
            "out_time_us=60000000",
            "progress=continue",
        ];
        let harness = harness(acts(&[(1, Act::Print(lines)), (2, Act::Wait)]));

        harness.add("one", Class::Remux);
        harness.ended(1);

        let told = harness.progress();
        assert_eq!(
            told[..2],
            [
                ExportProgress {
                    id: 1,
                    fraction: Some(0.5),
                    speed: Some(2.0),
                    // The speed came after the time, in the same block.
                    seconds_left: Some(25.0),
                },
                ExportProgress {
                    id: 1,
                    fraction: Some(0.6),
                    speed: Some(2.0),
                    seconds_left: Some(20.0),
                },
            ]
        );

        harness.add("two", Class::Remux);
        harness.next_start();
        thread::sleep(Duration::from_millis(2500));
        let quiet = harness
            .progress()
            .into_iter()
            .filter(|progress| progress.id == 2)
            .count();
        assert!(quiet >= 2, "{quiet} beats in 2.5 s");
    }

    #[test]
    fn a_failed_job_is_tried_again_and_a_removed_one_is_gone() {
        let harness = harness(acts(&[(1, Act::Fail), (2, Act::Wait), (3, Act::Wait)]));
        harness.add("one", Class::Remux);
        harness.ended(1);
        harness.add("two", Class::FullTranscode);
        harness.add("three", Class::FullTranscode);
        harness.next_start();
        assert_eq!(harness.next_start(), 2);

        harness.exports.remove(3);
        harness.exports.retry(1);

        assert_eq!(harness.next_start(), 1);
        harness.ended(1);
        assert_eq!(harness.states(), ["2: running", "1: failed"]);
    }

    #[test]
    fn a_job_tried_again_gets_a_new_name_when_its_own_was_taken() {
        let harness = harness(acts(&[(1, Act::Fail), (2, Act::Wait)]));
        let target = Path::new("/nowhere/film.mp4");
        harness
            .exports
            .enqueue(
                Path::new("/nowhere/a.mkv"),
                target,
                false,
                work(Class::Remux),
            )
            .unwrap();
        harness.ended(1);
        harness
            .exports
            .enqueue(
                Path::new("/nowhere/b.mkv"),
                target,
                false,
                work(Class::Remux),
            )
            .unwrap();

        harness.exports.retry(1);

        let targets: Vec<String> = harness
            .exports
            .list()
            .into_iter()
            .map(|job| job.target)
            .collect();
        // Built as the code builds it: Windows joins with `\`.
        let second = target.with_file_name("film (2).mp4");
        assert_eq!(
            targets,
            [target.display().to_string(), second.display().to_string()]
        );
    }

    #[test]
    fn moving_removing_and_cancelling_a_waiting_job_tell_the_list() {
        let harness = harness(acts(&[(1, Act::Wait)]));
        harness.add("one", Class::FullTranscode);
        harness.add("two", Class::FullTranscode);
        harness.add("three", Class::FullTranscode);
        harness.next_start();
        let before = harness.changes().len();

        harness.exports.move_to(3, 1);
        harness.exports.cancel(2);
        harness.exports.remove(2);

        assert_eq!(
            harness.changes()[before..],
            [
                vec!["1: running", "3: waiting", "2: waiting"],
                vec!["1: running", "3: waiting", "2: cancelled"],
                vec!["1: running", "3: waiting"],
            ]
        );
    }

    #[test]
    fn too_many_exports_and_a_second_of_the_same_file_are_refused() {
        let harness = harness(acts(&[(1, Act::Wait)]));
        harness.add("0", Class::FullTranscode);
        let same = harness
            .exports
            .enqueue(
                Path::new("/nowhere/0.mkv"),
                Path::new("/nowhere/other.mp4"),
                false,
                work(Class::Remux),
            )
            .unwrap_err();
        for number in 1..MAX_UNFINISHED {
            harness.add(&number.to_string(), Class::FullTranscode);
        }

        let too_many = harness
            .exports
            .enqueue(
                Path::new("/nowhere/more.mkv"),
                Path::new("/nowhere/more.mp4"),
                false,
                work(Class::Remux),
            )
            .unwrap_err();

        assert_eq!(too_many.kind, ErrorKind::InvalidArgument);
        assert!(
            too_many.message.starts_with("100 exports wait"),
            "{}",
            too_many.message
        );
        assert_eq!(same.message, "This file is being exported already.");
    }

    #[test]
    fn shutting_down_says_when_a_job_did_not_stop_in_time() {
        let harness = harness(acts(&[(1, Act::Stubborn)]));
        harness.add("one", Class::Remux);
        harness.next_start();

        assert!(!harness.exports.shutdown(Duration::from_millis(50)));

        harness.finish(1);
        harness.ended(1);
    }

    #[test]
    fn shutting_down_stops_everything() {
        let harness = harness(acts(&[(1, Act::Wait), (2, Act::Wait)]));
        harness.add("one", Class::FullTranscode);
        harness.add("two", Class::FullTranscode);
        harness.next_start();

        assert!(harness.exports.shutdown(SOON));

        harness.no_start();
        assert_eq!(harness.states(), ["1: cancelled", "2: waiting"]);
        let error = harness
            .exports
            .enqueue(
                Path::new("/nowhere/three.mkv"),
                Path::new("/nowhere/three.mp4"),
                false,
                work(Class::Remux),
            )
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Internal);
    }
}
