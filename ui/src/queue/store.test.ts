/**
 * Scenarios and the attributes they check (the frame is a function the test runs by hand):
 * 1. A list from the backend replaces the jobs and tells the listeners at once: `jobs()`,
 *    listener calls.
 * 2. Progress waits for the next frame, and many events in one frame tell the listeners once,
 *    with the latest value per job: `progress()`, listener calls, frames asked for.
 * 1a. A job that did not change keeps its object, and one that did gets the new one: identity
 *    of the entries of `jobs()`.
 * 3. Progress of a job that no longer runs is dropped when the list says so, and progress that
 *    comes after that is ignored: `progress()`.
 * 4. The first list (`load`) is ignored once an event has brought a newer one: `jobs()`.
 * 5. Unfinished jobs are counted: those that wait or run: `unfinished()`.
 * 6. A listener that unsubscribed is not told any more: listener calls.
 */
import { describe, expect, it, vi } from "vitest";
import type { ExportJob, ExportProgress } from "../backend";
import { QueueStore } from "./store";

function job(id: number, state: "waiting" | "running" | "cancelled"): ExportJob {
  return { id, source: `/v/${id}.mkv`, target: `/v/${id}.mp4`, replace: false, class: "remux", lane: "remux", state };
}

function progress(id: number, fraction: number): ExportProgress {
  return { id, fraction, speed: 2, secondsLeft: 10 };
}

/** A store whose frames run when the test says. */
function store() {
  const frames: (() => void)[] = [];
  const queue = new QueueStore((run) => frames.push(run));
  const listener = vi.fn();
  queue.subscribe(listener);
  const nextFrame = () => frames.splice(0).forEach((run) => run());
  return { queue, listener, frames, nextFrame };
}

describe("QueueStore", () => {
  it("takes a list from the backend at once", () => {
    const { queue, listener } = store();
    const jobs = [job(1, "running"), job(2, "waiting")];

    queue.apply({ kind: "changed", jobs });

    expect(queue.jobs()).toEqual(jobs);
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it("keeps the object of a job that did not change, so its row is not drawn again", () => {
    const { queue } = store();
    queue.apply({ kind: "changed", jobs: [job(1, "running"), job(2, "waiting")] });
    const [first, second] = queue.jobs();

    queue.apply({ kind: "changed", jobs: [job(1, "running"), job(2, "cancelled")] });

    expect(queue.jobs()[0]).toBe(first);
    expect(queue.jobs()[1]).not.toBe(second);
    expect(queue.jobs()[1]?.state).toBe("cancelled");
  });

  it("ignores progress that comes after its job stopped running", () => {
    const { queue, nextFrame } = store();
    queue.apply({ kind: "changed", jobs: [job(1, "cancelled")] });

    queue.apply({ kind: "progress", progress: progress(1, 0.9) });
    nextFrame();

    expect(queue.progress(1)).toBeNull();
  });

  it("tells progress once per frame, with the latest value of each job", () => {
    const { queue, listener, frames, nextFrame } = store();
    queue.apply({ kind: "changed", jobs: [job(1, "running"), job(2, "running")] });
    listener.mockClear();

    queue.apply({ kind: "progress", progress: progress(1, 0.1) });
    queue.apply({ kind: "progress", progress: progress(1, 0.2) });
    queue.apply({ kind: "progress", progress: progress(2, 0.5) });

    expect(listener).not.toHaveBeenCalled();
    expect(queue.progress(1)).toBeNull();
    expect(frames).toHaveLength(1);
    nextFrame();
    expect(listener).toHaveBeenCalledTimes(1);
    expect(queue.progress(1)).toEqual(progress(1, 0.2));
    expect(queue.progress(2)).toEqual(progress(2, 0.5));
  });

  it("drops the progress of a job that no longer runs", () => {
    const { queue, nextFrame } = store();
    queue.apply({ kind: "changed", jobs: [job(1, "running")] });
    queue.apply({ kind: "progress", progress: progress(1, 0.5) });
    nextFrame();

    queue.apply({ kind: "changed", jobs: [job(1, "cancelled")] });

    expect(queue.progress(1)).toBeNull();
  });

  it("ignores the first list once an event brought a newer one", () => {
    const { queue } = store();
    const newer = [job(2, "waiting")];

    queue.apply({ kind: "changed", jobs: newer });
    queue.load([job(1, "waiting")]);

    expect(queue.jobs()).toEqual(newer);
    const fresh = new QueueStore(() => undefined);
    const first = [job(1, "waiting")];
    fresh.load(first);
    expect(fresh.jobs()).toEqual(first);
  });

  it("counts the jobs that wait or run", () => {
    const { queue } = store();

    queue.apply({ kind: "changed", jobs: [job(1, "running"), job(2, "waiting"), job(3, "cancelled")] });

    expect(queue.unfinished()).toBe(2);
  });

  it("does not tell a listener that unsubscribed", () => {
    const queue = new QueueStore(() => undefined);
    const listener = vi.fn();
    const unsubscribe = queue.subscribe(listener);

    unsubscribe();
    queue.apply({ kind: "changed", jobs: [] });

    expect(listener).not.toHaveBeenCalled();
  });
});
