import { memo } from "react";
import { cancelExport, type ExportJob, moveExport, removeExport, retryExport, showExport } from "../backend";
import { useReportError } from "../errors";
import { fileName, formatDuration } from "../format";
import { useJobProgress, useJobs } from "../queue/QueueProvider";
import { Placeholder } from "./Placeholder";

/**
 * Where exports are watched. See "Queue" in `docs/design/ui.md`. Each row reads its own job's
 * progress, so a step of one job redraws that row only.
 */
export function Queue() {
  const jobs = useJobs();
  if (jobs.length === 0) {
    return (
      <>
        <Placeholder view="queue" />
        <p>No exports yet. Add one in the Export view.</p>
      </>
    );
  }
  return (
    <ul aria-label="Exports" className="queue">
      {jobs.map((job, index) => (
        <JobRow key={job.id} job={job} index={index} last={index === jobs.length - 1} />
      ))}
    </ul>
  );
}

/** One export. Kept as it is while the list does not change it. */
const JobRow = memo(function JobRow({ job, index, last }: { job: ExportJob; index: number; last: boolean }) {
  const reportError = useReportError();
  const run = (command: () => Promise<void>) => () => {
    command().catch(reportError);
  };
  const name = fileName(job.target);

  return (
    // Named by its file, not labelled over: a screen reader still reads the state and the buttons.
    <li aria-labelledby={`export-${job.id}`} className={`queue-job queue-${job.state}`}>
      <span id={`export-${job.id}`} className="queue-name" title={job.target}>
        {name}
      </span>
      <div className="queue-state">
        {job.state === "running" && <Progress id={job.id} name={name} />}
        {job.state === "waiting" && <span>Waiting</span>}
        {job.state === "done" && (
          <>
            <span>
              <span aria-hidden="true">✓</span> Done: plays in Media Player.
            </span>
            {job.warnings.map((warning) => (
              <span key={warning} className="queue-note">
                {warning}
              </span>
            ))}
            {job.note !== null && <span className="queue-note">{job.note}</span>}
          </>
        )}
        {job.state === "failed" && (
          <>
            <span>
              <span aria-hidden="true">✕</span> Failed: {job.message}
            </span>
            {job.detail !== null && (
              <details>
                <summary>FFmpeg's output</summary>
                <pre>{job.detail}</pre>
              </details>
            )}
          </>
        )}
        {job.state === "cancelled" && <span>Cancelled</span>}
      </div>
      <div className="queue-actions">
        {job.state === "waiting" && (
          <>
            <button type="button" disabled={index === 0} onClick={run(() => moveExport(job.id, index - 1))}>
              Move up
            </button>
            <button type="button" disabled={last} onClick={run(() => moveExport(job.id, index + 1))}>
              Move down
            </button>
          </>
        )}
        {(job.state === "waiting" || job.state === "running") && (
          <button type="button" onClick={run(() => cancelExport(job.id))}>
            Cancel
          </button>
        )}
        {job.state === "done" && (
          <button type="button" onClick={run(() => showExport(job.id))}>
            Show in folder
          </button>
        )}
        {(job.state === "failed" || job.state === "cancelled") && (
          <button type="button" onClick={run(() => retryExport(job.id))}>
            Retry
          </button>
        )}
        {job.state !== "waiting" && job.state !== "running" && (
          <button type="button" onClick={run(() => removeExport(job.id))}>
            Remove
          </button>
        )}
      </div>
    </li>
  );
});

/** How far a running job is: a bar, the percentage, the speed and the time left. */
function Progress({ id, name }: { id: number; name: string }) {
  const progress = useJobProgress(id);
  const fraction = progress?.fraction ?? null;
  return (
    <>
      {/* Without a value the bar says that it runs, without how far. */}
      <progress aria-label={`Progress of ${name}`} max={1} value={fraction ?? undefined} />
      <span>{fraction === null ? "Running" : `${Math.round(fraction * 100)} %`}</span>
      {progress?.speed != null && <span>{progress.speed.toFixed(1)}×</span>}
      {progress?.secondsLeft != null && <span>{formatDuration(progress.secondsLeft)} left</span>}
    </>
  );
}
