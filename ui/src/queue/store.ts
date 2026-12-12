/**
 * The export jobs and their progress, as the backend tells them, for React's
 * `useSyncExternalStore`. Progress comes several times a second for each running job, so it is
 * handed on at most once per frame, and each row reads only its own job's progress: a step of one
 * job re-renders that row and not the list.
 */
import type { ExportEvent, ExportJob, ExportProgress } from "../backend";

/** Runs `run` before the next frame is drawn. */
export type Schedule = (run: () => void) => void;

const nextFrame: Schedule = (run) => {
  requestAnimationFrame(() => run());
};

export class QueueStore {
  private list: ExportJob[] = [];
  /** Whether an event brought a list, which is newer than the one `load` gets. */
  private heard = false;
  private running = new Set<number>();
  private steps = new Map<number, ExportProgress>();
  /** Progress that arrived since the last frame. */
  private pending = new Map<number, ExportProgress>();
  private scheduled = false;
  private listeners = new Set<() => void>();

  constructor(private readonly schedule: Schedule = nextFrame) {}

  /** For `useSyncExternalStore`: `listener` is called after every change. */
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  /** The jobs in their order. The same array until the list changes. */
  jobs = (): ExportJob[] => this.list;

  /** How far job `id` is, while it runs and that is known. The same object until it changes. */
  progress = (id: number): ExportProgress | null => this.steps.get(id) ?? null;

  /** How many jobs wait or run. */
  unfinished = (): number =>
    this.list.filter((job) => job.state === "waiting" || job.state === "running").length;

  /** Takes the list asked for at the start, unless an event has brought a newer one. */
  load(jobs: ExportJob[]): void {
    if (this.heard) return;
    this.take(jobs);
  }

  /** Takes what the backend said. */
  apply = (event: ExportEvent): void => {
    if (event.kind === "changed") {
      this.heard = true;
      this.take(event.jobs);
      return;
    }
    // Late progress of a job that has ended since would show again on a retry.
    if (!this.running.has(event.progress.id)) return;
    this.pending.set(event.progress.id, event.progress);
    if (this.scheduled) return;
    this.scheduled = true;
    this.schedule(() => {
      this.scheduled = false;
      if (this.pending.size === 0) return;
      this.steps = new Map([...this.steps, ...this.pending]);
      this.pending.clear();
      this.tell();
    });
  };

  /** Takes a new list. A job that did not change keeps its object, so its row is not drawn again. */
  private take(jobs: ExportJob[]): void {
    const before = new Map(this.list.map((job) => [job.id, job]));
    this.list = jobs.map((job) => {
      const old = before.get(job.id);
      return old !== undefined && JSON.stringify(old) === JSON.stringify(job) ? old : job;
    });
    this.running = new Set(jobs.filter((job) => job.state === "running").map((job) => job.id));
    for (const id of [...this.steps.keys()]) if (!this.running.has(id)) this.steps.delete(id);
    for (const id of [...this.pending.keys()]) if (!this.running.has(id)) this.pending.delete(id);
    this.tell();
  }

  private tell(): void {
    this.listeners.forEach((listener) => listener());
  }
}
