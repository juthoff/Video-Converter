//! The export queue as plain state: which jobs wait, run and ended, in which order, and which
//! may start. The shell runs them; nothing here waits or starts a process.
//!
//! Jobs run in lanes, so that a film that is encoded for an hour does not hold up a file that is
//! only copied into another container ([`Lane`]).

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::ErrorKind;
use crate::export::{numbered_name, Class};

/// A job's number. Never given twice while the app runs.
pub type JobId = u64;

/// Where a job runs, and how many of its kind run at once. Mirrored in `ui/src/backend.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    /// Video is encoded: work for every core of the machine, one at a time.
    Encode,
    /// Streams are copied, or only sound is encoded: work for the disk.
    Remux,
}

impl Lane {
    pub fn of(class: Class) -> Self {
        match class {
            Class::FullTranscode => Lane::Encode,
            Class::Nothing | Class::Remux | Class::AudioTranscode => Lane::Remux,
        }
    }

    /// How many jobs of the lane run at once.
    pub fn limit(self) -> usize {
        match self {
            Lane::Encode => 1,
            Lane::Remux => 2,
        }
    }
}

/// Where a job is. Mirrored in `ui/src/backend.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum JobState {
    Waiting,
    Running,
    Done {
        /// Where the file is: the target, or a name with a number when that was taken.
        path: String,
        /// Something the user should know about how it went, as a sentence.
        note: Option<String>,
        /// The result of the check of the file, which passed: Media Player plays it. What the
        /// check still warns about, as sentences; empty when nothing.
        warnings: Vec<String>,
    },
    Failed {
        kind: ErrorKind,
        message: String,
        /// What FFmpeg said, for those who want to know.
        detail: Option<String>,
    },
    Cancelled,
}

/// One export. Mirrored in `ui/src/backend.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: JobId,
    pub source: String,
    /// Where the file goes.
    pub target: String,
    /// Whether a file at `target` is replaced; the user said so.
    pub replace: bool,
    pub class: Class,
    pub lane: Lane,
    #[serde(flatten)]
    pub state: JobState,
}

impl Job {
    fn has_ended(&self) -> bool {
        !matches!(self.state, JobState::Waiting | JobState::Running)
    }
}

/// What a cancel did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cancelled {
    /// The job had not started.
    Waiting,
    /// The job runs; it is stopped, and ends as cancelled when its work has stopped.
    Running,
    /// The job had ended, or there is none of that number.
    Nothing,
}

/// The jobs in the order the user sees them, which is the order they start in.
#[derive(Debug, Default)]
pub struct Queue {
    jobs: Vec<Job>,
    last_id: JobId,
}

impl Queue {
    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    pub fn job(&self, id: JobId) -> Option<&Job> {
        self.jobs.iter().find(|job| job.id == id)
    }

    fn job_mut(&mut self, id: JobId) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|job| job.id == id)
    }

    /// Adds a job at the end and returns its number.
    pub fn add(&mut self, source: &Path, target: &Path, replace: bool, class: Class) -> JobId {
        self.last_id += 1;
        self.jobs.push(Job {
            id: self.last_id,
            source: source.to_string_lossy().into_owned(),
            target: target.to_string_lossy().into_owned(),
            replace,
            class,
            lane: Lane::of(class),
            state: JobState::Waiting,
        });
        self.last_id
    }

    /// Whether a job waits or runs: the app has work it should not drop without asking.
    pub fn is_busy(&self) -> bool {
        self.jobs.iter().any(|job| !job.has_ended())
    }

    /// Whether a job that has not ended goes to `path`.
    pub fn is_target(&self, path: &Path) -> bool {
        self.jobs
            .iter()
            .any(|job| !job.has_ended() && Path::new(&job.target) == path)
    }

    /// Whether a job that has not ended exports `path`.
    pub fn is_unfinished_source(&self, path: &Path) -> bool {
        self.jobs
            .iter()
            .any(|job| !job.has_ended() && Path::new(&job.source) == path)
    }

    /// How many jobs wait or run.
    pub fn unfinished(&self) -> usize {
        self.jobs.iter().filter(|job| !job.has_ended()).count()
    }

    /// Sends the job `id`, which has ended, to `target` when it is tried again.
    pub fn retarget(&mut self, id: JobId, target: &Path) {
        if let Some(job) = self.job_mut(id).filter(|job| job.has_ended()) {
            job.target = target.to_string_lossy().into_owned();
        }
    }

    /// The first job that waits and whose lane has room, which is now running.
    pub fn start_next(&mut self) -> Option<JobId> {
        let running = |lane| {
            self.jobs
                .iter()
                .filter(|job| job.lane == lane && job.state == JobState::Running)
                .count()
        };
        let next = self
            .jobs
            .iter()
            .find(|job| job.state == JobState::Waiting && running(job.lane) < job.lane.limit())?
            .id;
        self.job_mut(next)?.state = JobState::Running;
        Some(next)
    }

    /// Ends the running job `id` with `state`. A job that does not run is left as it is.
    pub fn end(&mut self, id: JobId, state: JobState) {
        if let Some(job) = self
            .job_mut(id)
            .filter(|job| job.state == JobState::Running)
        {
            job.state = state;
        }
    }

    pub fn cancel(&mut self, id: JobId) -> Cancelled {
        match self.job_mut(id) {
            Some(job) if job.state == JobState::Waiting => {
                job.state = JobState::Cancelled;
                Cancelled::Waiting
            }
            Some(job) if job.state == JobState::Running => Cancelled::Running,
            _ => Cancelled::Nothing,
        }
    }

    /// Lets a job that failed or was cancelled wait again, at the end. Says whether it did.
    pub fn retry(&mut self, id: JobId) -> bool {
        let Some(at) = self.position(id).filter(|at| {
            matches!(
                self.jobs[*at].state,
                JobState::Failed { .. } | JobState::Cancelled
            )
        }) else {
            return false;
        };
        let mut job = self.jobs.remove(at);
        job.state = JobState::Waiting;
        self.jobs.push(job);
        true
    }

    /// Moves job `id` to place `to` of the list, or to the end. Says whether it did.
    pub fn move_to(&mut self, id: JobId, to: usize) -> bool {
        let Some(at) = self.position(id) else {
            return false;
        };
        let job = self.jobs.remove(at);
        let to = to.min(self.jobs.len());
        self.jobs.insert(to, job);
        true
    }

    /// Takes job `id` off the list, unless it runs. Says whether it did.
    pub fn remove(&mut self, id: JobId) -> bool {
        match self.position(id) {
            Some(at) if self.jobs[at].state != JobState::Running => {
                self.jobs.remove(at);
                true
            }
            _ => false,
        }
    }

    fn position(&self, id: JobId) -> Option<usize> {
        self.jobs.iter().position(|job| job.id == id)
    }
}

/// Where the export of `source` goes unless the user picks a place: `<name>.mp4` in `folder`, or
/// beside the source.
pub fn default_target(source: &Path, folder: Option<&Path>) -> PathBuf {
    // Not `with_extension`: of `Film.part 1` it would keep `Film`.
    let mut name = source.file_stem().unwrap_or_default().to_owned();
    name.push(".mp4");
    let folder = folder
        .or_else(|| source.parent())
        .unwrap_or_else(|| Path::new(""));
    folder.join(name)
}

/// What the notification says once no export waits or runs any more: how `jobs`, those of the
/// batch that just ended, ended. `None` when none was done or failed: the user cancelled them,
/// and knows.
pub fn ended_summary(jobs: &[Job]) -> Option<String> {
    let count =
        |matches: fn(&JobState) -> bool| jobs.iter().filter(|job| matches(&job.state)).count();
    let done = count(|state| matches!(state, JobState::Done { .. }));
    let failed = count(|state| matches!(state, JobState::Failed { .. }));
    let cancelled = count(|state| matches!(state, JobState::Cancelled));
    let exports = |n: usize| {
        if n == 1 {
            "1 export".to_owned()
        } else {
            format!("{n} exports")
        }
    };
    if done + failed == 0 {
        return None;
    }
    // The first part says "export(s)"; the others share it.
    let parts: Vec<String> = [(done, "done"), (failed, "failed"), (cancelled, "cancelled")]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .enumerate()
        .map(|(position, (n, how))| {
            if position == 0 {
                format!("{} {how}", exports(n))
            } else {
                format!("{n} {how}")
            }
        })
        .collect();
    Some(format!("{}.", parts.join(", ")))
}

/// The first of `target`, `target (2)` and so on that is not `taken`.
pub fn free_name(target: &Path, taken: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    // A bound, so that a full folder ends in an error and not in an endless search.
    (1..=10_000)
        .map(|number| numbered_name(target, number))
        .find(|path| !taken(path))
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (pure state, no threads):
    //! 1. Jobs start in their order, as long as their lane has room: one encode and two remuxes
    //!    at a time: ids that `start_next` gives, states.
    //! 2. An ended job makes room for the next of its lane: ids that `start_next` gives.
    //! 3. A waiting job that is cancelled never starts; a running one is told to stop and ends
    //!    when its work says so; an ended one is left alone: `Cancelled`, states.
    //! 4. A job that failed or was cancelled waits again at the end; others do not: return
    //!    value, order, states.
    //! 5. Jobs are moved to a place, or to the end: order.
    //! 6. A job that runs cannot be removed; others can: return value, order.
    //! 7. The queue is busy while a job waits or runs, and targets and sources of such jobs are
    //!    taken: `is_busy`, `is_target`, `is_unfinished_source`, `unfinished`.
    //!    7a. Only a job that has ended gets another target: targets.
    //! 8. `end` changes only a running job: states.
    //! 9. The default target is `<name>.mp4` beside the source or in the chosen folder; a taken
    //!    name gets a number: `default_target`, `free_name`.
    //! 10. The wire form of a job: JSON value.
    //! 11. The summary of an emptied queue counts how its jobs ended, naming only what happened,
    //!     and is nothing when none was done or failed: `ended_summary`.

    use super::*;
    use serde_json::json;

    fn queue(classes: &[Class]) -> Queue {
        let mut queue = Queue::default();
        for (number, class) in classes.iter().enumerate() {
            let source = PathBuf::from(format!("/v/{number}.mkv"));
            queue.add(&source, &source.with_extension("mp4"), false, *class);
        }
        queue
    }

    fn started(queue: &mut Queue) -> Vec<JobId> {
        std::iter::from_fn(|| queue.start_next()).collect()
    }

    fn states(queue: &Queue) -> Vec<&'static str> {
        queue
            .jobs()
            .iter()
            .map(|job| match job.state {
                JobState::Waiting => "waiting",
                JobState::Running => "running",
                JobState::Done { .. } => "done",
                JobState::Failed { .. } => "failed",
                JobState::Cancelled => "cancelled",
            })
            .collect()
    }

    fn order(queue: &Queue) -> Vec<JobId> {
        queue.jobs().iter().map(|job| job.id).collect()
    }

    fn done() -> JobState {
        JobState::Done {
            path: "/v/out.mp4".to_owned(),
            note: None,
            warnings: Vec::new(),
        }
    }

    fn failed() -> JobState {
        JobState::Failed {
            kind: ErrorKind::FfmpegFailed,
            message: "FFmpeg could not finish its work on the file.".to_owned(),
            detail: None,
        }
    }

    use Class::{AudioTranscode, FullTranscode, Remux};

    #[test]
    fn the_summary_of_an_emptied_queue_counts_how_the_jobs_ended() {
        let ended = |states: Vec<JobState>| {
            let mut queue = queue(&vec![Remux; states.len()]);
            for (id, state) in (1..).zip(states) {
                // The lane has room for two: each end lets the next one start.
                started(&mut queue);
                queue.end(id, state);
            }
            ended_summary(queue.jobs())
        };

        assert_eq!(ended(vec![done()]).as_deref(), Some("1 export done."));
        assert_eq!(
            ended(vec![done(), done()]).as_deref(),
            Some("2 exports done.")
        );
        assert_eq!(
            ended(vec![done(), failed(), JobState::Cancelled]).as_deref(),
            Some("1 export done, 1 failed, 1 cancelled.")
        );
        assert_eq!(
            ended(vec![failed(), failed()]).as_deref(),
            Some("2 exports failed.")
        );
        // The user stopped them: nothing to tell.
        assert_eq!(ended(vec![JobState::Cancelled]), None);
        assert_eq!(ended(vec![]), None);
    }

    #[test]
    fn jobs_start_in_order_as_long_as_their_lane_has_room() {
        let mut queue = queue(&[FullTranscode, FullTranscode, Remux, AudioTranscode, Remux]);

        assert_eq!(started(&mut queue), [1, 3, 4]);
        assert_eq!(
            states(&queue),
            ["running", "waiting", "running", "running", "waiting"]
        );
    }

    #[test]
    fn an_ended_job_makes_room_for_the_next_of_its_lane() {
        let mut queue = queue(&[FullTranscode, FullTranscode, Remux, Remux, Remux]);
        started(&mut queue);

        queue.end(3, done());
        assert_eq!(started(&mut queue), [5]);
        queue.end(1, failed());
        assert_eq!(started(&mut queue), [2]);
        assert_eq!(started(&mut queue), Vec::<JobId>::new());
    }

    #[test]
    fn a_cancel_stops_a_job_that_has_not_ended() {
        let mut queue = queue(&[FullTranscode, FullTranscode, Remux]);
        queue.start_next();
        queue.end(1, failed());
        queue.start_next();

        assert_eq!(queue.cancel(3), Cancelled::Waiting);
        assert_eq!(queue.cancel(2), Cancelled::Running);
        assert_eq!(queue.cancel(1), Cancelled::Nothing);
        assert_eq!(queue.cancel(9), Cancelled::Nothing);
        assert_eq!(states(&queue), ["failed", "running", "cancelled"]);
        assert_eq!(started(&mut queue), Vec::<JobId>::new());
        queue.end(2, JobState::Cancelled);
        assert_eq!(states(&queue), ["failed", "cancelled", "cancelled"]);
    }

    #[test]
    fn a_failed_or_cancelled_job_waits_again_at_the_end() {
        let mut queue = queue(&[Remux, Remux, Remux, Remux]);
        queue.start_next();
        queue.start_next();
        queue.end(1, failed());
        queue.cancel(3);

        assert!(queue.retry(1));
        assert!(queue.retry(3));
        assert!(!queue.retry(2), "it runs");
        assert!(!queue.retry(4), "it waits");
        assert_eq!(order(&queue), [2, 4, 1, 3]);
        assert_eq!(states(&queue), ["running", "waiting", "waiting", "waiting"]);
    }

    #[test]
    fn jobs_are_moved_to_a_place() {
        let mut queue = queue(&[Remux, Remux, Remux, Remux]);

        assert!(queue.move_to(4, 0));
        assert_eq!(order(&queue), [4, 1, 2, 3]);
        assert!(queue.move_to(4, 99));
        assert_eq!(order(&queue), [1, 2, 3, 4]);
        assert!(queue.move_to(1, 2));
        assert_eq!(order(&queue), [2, 3, 1, 4]);
        assert!(!queue.move_to(9, 0));
    }

    #[test]
    fn a_running_job_cannot_be_removed() {
        let mut queue = queue(&[FullTranscode, FullTranscode, Remux]);
        queue.start_next();

        assert!(!queue.remove(1));
        assert!(queue.remove(2));
        assert!(!queue.remove(2));
        assert_eq!(order(&queue), [1, 3]);
    }

    #[test]
    fn the_queue_is_busy_while_a_job_has_not_ended() {
        let mut queue = queue(&[Remux]);
        assert!(queue.is_busy());
        assert!(queue.is_target(Path::new("/v/0.mp4")));
        assert!(!queue.is_target(Path::new("/v/1.mp4")));

        assert!(queue.is_unfinished_source(Path::new("/v/0.mkv")));
        assert_eq!(queue.unfinished(), 1);

        queue.start_next();
        assert!(queue.is_busy());
        queue.end(1, done());

        assert!(!queue.is_busy());
        assert!(!queue.is_target(Path::new("/v/0.mp4")));
        assert!(!queue.is_unfinished_source(Path::new("/v/0.mkv")));
        assert_eq!(queue.unfinished(), 0);
    }

    #[test]
    fn only_an_ended_job_gets_another_target() {
        let mut queue = queue(&[Remux, Remux]);
        queue.start_next();
        queue.end(1, failed());

        queue.retarget(1, Path::new("/v/0 (2).mp4"));
        queue.retarget(2, Path::new("/v/elsewhere.mp4"));

        assert_eq!(queue.jobs()[0].target, "/v/0 (2).mp4");
        assert_eq!(queue.jobs()[1].target, "/v/1.mp4");
    }

    #[test]
    fn only_a_running_job_ends() {
        let mut queue = queue(&[Remux]);

        queue.end(1, done());
        assert_eq!(states(&queue), ["waiting"]);
        queue.start_next();
        queue.end(1, done());
        queue.end(1, failed());
        assert_eq!(states(&queue), ["done"]);
    }

    #[test]
    fn the_default_target_is_an_mp4_beside_the_source() {
        let source = Path::new("/v/Film.part 1.mkv");
        assert_eq!(
            default_target(source, None),
            Path::new("/v/Film.part 1.mp4")
        );
        assert_eq!(
            default_target(source, Some(Path::new("/out"))),
            Path::new("/out/Film.part 1.mp4")
        );

        let taken = |path: &Path| path != Path::new("/v/Film (3).mp4");
        let target = Path::new("/v/Film.mp4");
        assert_eq!(
            free_name(target, taken).unwrap(),
            Path::new("/v/Film (3).mp4")
        );
        assert_eq!(free_name(target, |_| false).unwrap(), target);
        assert_eq!(free_name(target, |_| true), None);
    }

    #[test]
    fn the_wire_form_of_a_job() {
        let mut queue = queue(&[FullTranscode]);
        queue.start_next();
        queue.end(1, failed());

        assert_eq!(
            serde_json::to_value(&queue.jobs()[0]).unwrap(),
            json!({
                "id": 1,
                "source": "/v/0.mkv",
                "target": "/v/0.mp4",
                "replace": false,
                "class": "full_transcode",
                "lane": "encode",
                "state": "failed",
                "kind": "ffmpeg_failed",
                "message": "FFmpeg could not finish its work on the file.",
                "detail": null,
            })
        );
    }
}
