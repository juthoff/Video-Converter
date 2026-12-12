/**
 * Scenarios and the attributes they check (the Queue view inside ErrorProvider and a
 * QueueProvider whose store the test fills; `invoke` is faked; frames run when the test says):
 * 1. With no jobs the view says how to add one: text.
 * 2. A running job shows its progress, speed and time left, which follow the backend's steps:
 *    the progress bar's value, the row's text; "Cancel" sends its id: arguments of
 *    `cancel_export`.
 * 3. A waiting job says so and can be moved up and down by buttons, which the keyboard reaches;
 *    the first cannot move up and the last cannot move down: arguments of `move_export`,
 *    disabled buttons.
 * 4. A done job says it plays in Media Player, with the check's warnings and the note of its run,
 *    and "Show in folder" sends its id: row text, arguments of `show_export`; "Remove" too.
 * 5. A failed job shows its message and keeps FFmpeg's output behind a disclosure; "Retry" sends
 *    its id: row text, the disclosure's text, arguments of `retry_export`.
 * 6. A cancelled job says so and can be retried or removed: row text, arguments of
 *    `retry_export` and `remove_export`.
 * 7. A command that fails goes to the error banner: banner text.
 * 8. With ten running jobs, a step of one redraws no row but its progress, and a change of one
 *    job redraws that row only, although the backend sends every job anew: renders of the rows
 *    (calls of `fileName`, which each row makes once per render), the row's text.
 */
import { invoke } from "@tauri-apps/api/core";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ExportJob } from "../backend";
import { ErrorBanner, ErrorProvider } from "../errors";
import { fileName } from "../format";
import { QueueProvider } from "../queue/QueueProvider";
import { QueueStore } from "../queue/store";
import { Queue } from "./Queue";

// The real one, watched: each row calls it once per render.
vi.mock("../format", async (original) => {
  const format = await original<typeof import("../format")>();
  return { ...format, fileName: vi.fn(format.fileName) };
});

vi.mock("@tauri-apps/api/core", () => ({
  // No backend: the provider does not listen, and the test fills the store itself.
  isTauri: () => false,
  invoke: vi.fn(async () => undefined),
}));

const base = { replace: false, class: "remux", lane: "remux" } as const;

const RUNNING: ExportJob = { ...base, id: 1, source: "/v/Film.mkv", target: "/v/Film.mp4", state: "running" };
const WAITING: ExportJob = { ...base, id: 2, source: "/v/Holiday.mkv", target: "/v/Holiday.mp4", state: "waiting" };
const LATER: ExportJob = { ...base, id: 3, source: "/v/Later.mkv", target: "/v/Later.mp4", state: "waiting" };
const DONE: ExportJob = {
  ...base,
  id: 4,
  source: "/v/Concert.mkv",
  target: "/v/Concert.mp4",
  state: "done",
  path: "/v/Concert.mp4",
  note: "The hardware encoder h264_videotoolbox failed on this film, so the processor encoded it.",
  warnings: ["The audio track says no language."],
};
const FAILED: ExportJob = {
  ...base,
  id: 5,
  source: "/v/Old tape.avi",
  target: "/v/Old tape.mp4",
  state: "failed",
  kind: "ffmpeg_failed",
  message: "FFmpeg could not finish its work on the file.",
  detail: "Invalid data found when processing input",
};
const CANCELLED: ExportJob = { ...base, id: 6, source: "/v/Gone.mkv", target: "/v/Gone.mp4", state: "cancelled" };

let frames: (() => void)[] = [];
let store: QueueStore;

function renderQueue(jobs: ExportJob[]) {
  store = new QueueStore((run) => frames.push(run));
  store.apply({ kind: "changed", jobs });
  render(
    <ErrorProvider>
      <ErrorBanner />
      <QueueProvider store={store}>
        <Queue />
      </QueueProvider>
    </ErrorProvider>,
  );
}

function row(name: string) {
  return screen.getByRole("listitem", { name });
}

function nextFrame() {
  act(() => frames.splice(0).forEach((run) => run()));
}

function calls(command: string) {
  return vi
    .mocked(invoke)
    .mock.calls.filter(([name]) => name === command)
    .map(([, args]) => args);
}

beforeEach(() => {
  frames = [];
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockResolvedValue(undefined);
});

describe("Queue", () => {
  it("says how to add an export while there is none", () => {
    renderQueue([]);

    expect(screen.getByText("No exports yet. Add one in the Export view.")).toBeInTheDocument();
  });

  it("shows how far a running job is, and cancels it", async () => {
    renderQueue([RUNNING]);

    act(() => store.apply({ kind: "progress", progress: { id: 1, fraction: 0.58, speed: 3.2, secondsLeft: 42 } }));
    nextFrame();

    const film = row("Film.mp4");
    expect(within(film).getByRole("progressbar")).toHaveAttribute("value", "0.58");
    expect(film).toHaveTextContent("58 %");
    expect(film).toHaveTextContent("3.2×");
    expect(film).toHaveTextContent("0:42 left");
    await userEvent.click(within(film).getByRole("button", { name: "Cancel" }));
    expect(calls("cancel_export")).toEqual([{ id: 1 }]);
  });

  it("moves waiting jobs up and down", async () => {
    renderQueue([RUNNING, WAITING, LATER]);
    const holiday = row("Holiday.mp4");

    expect(holiday).toHaveTextContent("Waiting");
    await userEvent.click(within(holiday).getByRole("button", { name: "Move down" }));
    within(holiday).getByRole("button", { name: "Move up" }).focus();
    await userEvent.keyboard("{Enter}");

    expect(calls("move_export")).toEqual([
      { id: 2, to: 2 },
      { id: 2, to: 0 },
    ]);
    expect(within(row("Later.mp4")).getByRole("button", { name: "Move down" })).toBeDisabled();
    expect(within(row("Film.mp4")).queryByRole("button", { name: "Move up" })).not.toBeInTheDocument();
  });

  it("says a done job plays, with its warnings and note, and shows it in its folder", async () => {
    renderQueue([DONE]);
    const concert = row("Concert.mp4");

    expect(concert).toHaveTextContent("Done: plays in Media Player");
    expect(concert).toHaveTextContent("The audio track says no language.");
    expect(concert).toHaveTextContent("so the processor encoded it");
    await userEvent.click(within(concert).getByRole("button", { name: "Show in folder" }));
    await userEvent.click(within(concert).getByRole("button", { name: "Remove" }));

    expect(calls("show_export")).toEqual([{ id: 4 }]);
    expect(calls("remove_export")).toEqual([{ id: 4 }]);
  });

  it("shows why a job failed, keeps FFmpeg's output, and retries it", async () => {
    renderQueue([FAILED]);
    const tape = row("Old tape.mp4");

    expect(tape).toHaveTextContent("Failed: FFmpeg could not finish its work on the file.");
    await userEvent.click(within(tape).getByText("FFmpeg's output"));
    expect(within(tape).getByText("Invalid data found when processing input")).toBeVisible();
    await userEvent.click(within(tape).getByRole("button", { name: "Retry" }));

    expect(calls("retry_export")).toEqual([{ id: 5 }]);
  });

  it("retries or removes a cancelled job", async () => {
    renderQueue([CANCELLED]);
    const gone = row("Gone.mp4");

    expect(gone).toHaveTextContent("Cancelled");
    await userEvent.click(within(gone).getByRole("button", { name: "Retry" }));
    await userEvent.click(within(gone).getByRole("button", { name: "Remove" }));

    expect(calls("retry_export")).toEqual([{ id: 6 }]);
    expect(calls("remove_export")).toEqual([{ id: 6 }]);
  });

  it("reports a command that fails in the banner", async () => {
    vi.mocked(invoke).mockRejectedValue({ kind: "io", message: "The folder could not be shown.", detail: null });
    renderQueue([DONE]);

    await userEvent.click(within(row("Concert.mp4")).getByRole("button", { name: "Show in folder" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("The folder could not be shown.");
  });

  it("redraws only what a step or a change of one job touches, with ten jobs listed", () => {
    const jobs = Array.from({ length: 10 }, (_, index) => ({
      ...RUNNING,
      id: index + 1,
      target: `/v/${index + 1}.mp4`,
    }));
    renderQueue(jobs);
    // Each row names its file once per render.
    vi.mocked(fileName).mockClear();

    act(() => store.apply({ kind: "progress", progress: { id: 3, fraction: 0.5, speed: 1, secondsLeft: 9 } }));
    nextFrame();

    expect(vi.mocked(fileName)).not.toHaveBeenCalled();
    expect(within(row("3.mp4")).getByText("50 %")).toBeInTheDocument();
    act(() =>
      store.apply({
        kind: "changed",
        jobs: jobs.map((job) => (job.id === 3 ? { ...job, state: "cancelled" } : { ...job })),
      }),
    );
    expect(vi.mocked(fileName).mock.calls).toEqual([["/v/3.mp4"]]);
  });
});
