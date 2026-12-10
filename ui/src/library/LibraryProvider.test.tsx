/**
 * Scenarios and the attributes they check (through a probe component that holds `useLibrary()`):
 *
 * Adding
 * 1. `add` expands the given paths, lists every file as "probing" in the order the backend
 *    returned, and each becomes "ready" with its media: arguments of `expand_paths`, each
 *    entry's `path`, `name`, `status`, `media`, `error`.
 * 2. A path already in the list is ignored and its entry left as it was: entries, the kept
 *    entry's `media` (same object), number of `probe_file` calls for it.
 * 3. `add([])` does nothing and runs no command: calls to `invoke`, entries.
 * 4. A file that cannot be read becomes "failed" with the BackendError, and no alert is shown:
 *    entry `status`, `error`, `media`, role `alert`.
 * 5. A failing `expand_paths` goes to the error banner, adds nothing and `add` still resolves:
 *    alert text, entries, calls to `probe_file`, resolution of `add`.
 *
 * Probing at most PROBE_CONCURRENCY files at once
 * 6. PROBE_CONCURRENCY is 4: its value.
 * 7. With 100 files, never more than 4 `probe_file` calls are unsettled, files are probed in
 *    list order, and all end "ready": highest number of unsettled calls, order of `probe_file`
 *    paths, every entry's `status`.
 * 8. The limit holds across two overlapping `add` calls, and the second call's files wait for a
 *    free place: paths of the `probe_file` calls after each settle.
 *
 * Truncation
 * 9. `truncated` becomes true when an expansion reports it, stays true after a later complete
 *    one, and is false again after `clear()`: `truncated`.
 *
 * Removing and clearing
 * 10. `remove` drops one entry and keeps the others in order: entries.
 * 11. A probe that finishes for a removed path changes nothing: entries.
 * 12. A removed entry still waiting for its turn is never probed: paths of the `probe_file`
 *     calls, entries.
 * 13. `clear` empties the list and the queue: entries, calls to `probe_file` after the running
 *     probes settle.
 * 14. A path removed while it waits and then added again is probed exactly once and ends
 *     "ready": number of `probe_file` calls for it, its entry's `status` and `media`.
 * 15. A path removed while its probe runs and then added again ignores the old answer: it stays
 *     "probing" until its own probe answers, then is "ready" with the new media: number of
 *     `probe_file` calls for it, its entry's `status` and `media` after each answer.
 * 16. After `clear` while probes run, their answers change nothing, and adding the same paths
 *     again probes them afresh: entries, paths of the `probe_file` calls, entries' `status` and
 *     `media`.
 * 17. The limit of 4 holds through `remove` and `clear`: a probe of a removed entry keeps its
 *     place until it settles, and then frees it: highest number of unsettled calls, paths of the
 *     `probe_file` calls after each settle, every entry's `status`.
 *
 * Context
 * 18. `useLibrary` outside a provider throws an error naming `LibraryProvider`: thrown message.
 *
 * Selection
 * 19. Nothing is selected at first: `selected`.
 * 20. `select` of a listed path selects it, another path moves the selection, and `select(null)`
 *     selects nothing: `selected`.
 * 21. `select` of a path that is not listed leaves the selection as it was, empty or not:
 *     `selected`.
 * 22. Removing the selected entry selects nothing; removing another entry keeps the selection:
 *     `selected`, entries.
 * 23. `clear` selects nothing: `selected`.
 * 24. The selection survives the selected entry's probe answering: `selected`, the entry's
 *     `status`.
 */
import { invoke } from "@tauri-apps/api/core";
import { act, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MediaInfo } from "../backend";
import { ErrorBanner, ErrorProvider } from "../errors";
import { type Library, LibraryProvider, PROBE_CONCURRENCY, useLibrary } from "./LibraryProvider";

/** A promise the test settles by hand, to observe what happens while a command runs. */
function pending() {
  let resolve!: (value: unknown) => void;
  let reject!: (reason: unknown) => void;
  let settled = false;
  const promise = new Promise<unknown>((res, rej) => {
    resolve = (value) => {
      settled = true;
      res(value);
    };
    reject = (reason) => {
      settled = true;
      rej(reason);
    };
  });
  return {
    promise,
    resolve,
    reject,
    get settled() {
      return settled;
    },
  };
}

type Pending = ReturnType<typeof pending>;

/** What the fake backend answers; each test may replace it. */
const backend = vi.hoisted(() => ({
  expandPaths: (paths: string[]): Promise<unknown> =>
    Promise.resolve({ files: paths, truncated: false }),
  probeFile: (path: string): Promise<unknown> => Promise.reject(new Error(`no media for ${path}`)),
}));

vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => true,
  invoke: vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === "expand_paths") return backend.expandPaths(args.paths as string[]);
    if (command === "probe_file") return backend.probeFile(args.path as string);
    throw new Error(`unexpected command ${command}`);
  }),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: vi.fn() }),
}));

function media(duration: number): MediaInfo {
  return {
    container: "mov,mp4,m4a,3gp,3g2,mj2",
    containerName: null,
    duration,
    size: null,
    bitRate: null,
    streams: [],
    tags: [],
    chapters: [],
    mp4Layout: null,
  };
}

const UNREADABLE = {
  kind: "media_unreadable",
  message: "/videos/notes.txt is not a video or audio file that Video Converter can read.",
  detail: "Invalid data found when processing input",
};

/** The library as the probe component saw it on its latest render. */
let latest: Library | null = null;

function LibraryProbe() {
  latest = useLibrary();
  return null;
}

function library(): Library {
  if (latest === null) throw new Error("the probe component has not rendered");
  return latest;
}

function renderLibrary() {
  render(
    <ErrorProvider>
      <ErrorBanner />
      <LibraryProvider>
        <LibraryProbe />
      </LibraryProvider>
    </ErrorProvider>,
  );
}

/** Lets every pending promise callback and the React updates they cause run. */
async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
}

/**
 * Starts `add` without waiting for it (it may wait for the probes), then lets it get going.
 * Returns its promise wrapped, so that awaiting this helper does not wait for `add` itself.
 */
async function add(paths: string[]) {
  let done: Promise<void> | undefined;
  act(() => {
    done = library().add(paths);
  });
  await settle();
  return { done };
}

function calls(command: string) {
  return vi.mocked(invoke).mock.calls.filter(([name]) => name === command);
}

function probedPaths() {
  return calls("probe_file").map(([, args]) => (args as { path: string }).path);
}

function statuses() {
  return library().entries.map((entry) => [entry.path, entry.status]);
}

/** Answers `probe_file` with a promise per call that the test settles; records them in order. */
function holdProbes() {
  const held: { path: string; answer: Pending }[] = [];
  let mostUnsettled = 0;
  backend.probeFile = (path) => {
    const answer = pending();
    held.push({ path, answer });
    const unsettled = held.filter((probe) => !probe.answer.settled).length;
    mostUnsettled = Math.max(mostUnsettled, unsettled);
    return answer.promise;
  };
  return {
    held,
    mostUnsettled: () => mostUnsettled,
    /**
     * Settles the oldest unsettled probe of `path` with media, and lets the provider react. A
     * path removed and added again can have two.
     */
    async resolve(path: string, value: unknown = media(1)) {
      const probe = held.find((candidate) => candidate.path === path && !candidate.answer.settled);
      if (probe === undefined) throw new Error(`no unsettled probe of ${path}`);
      probe.answer.resolve(value);
      await settle();
    },
  };
}

/** `count` video paths in `/videos`, named so that their order is plain: 001.mp4, 002.mp4 … */
function videos(count: number) {
  return Array.from(
    { length: count },
    (_, index) => `/videos/${String(index + 1).padStart(3, "0")}.mp4`,
  );
}

beforeEach(() => {
  latest = null;
  backend.expandPaths = (paths) => Promise.resolve({ files: paths, truncated: false });
  backend.probeFile = (path) => Promise.reject(new Error(`no media for ${path}`));
  vi.mocked(invoke).mockClear();
});

describe("LibraryProvider adding", () => {
  it("lists the expanded files as probing in order, then ready with their media", async () => {
    backend.expandPaths = () =>
      Promise.resolve({ files: ["/videos/b/Film (2020).mkv", "/videos/a.mp4"], truncated: false });
    const probes = holdProbes();
    renderLibrary();

    await add(["/videos"]);

    expect(calls("expand_paths")).toEqual([["expand_paths", { paths: ["/videos"] }]]);
    expect(library().entries).toEqual([
      {
        path: "/videos/b/Film (2020).mkv",
        name: "Film (2020).mkv",
        status: "probing",
        media: null,
        error: null,
      },
      { path: "/videos/a.mp4", name: "a.mp4", status: "probing", media: null, error: null },
    ]);

    await probes.resolve("/videos/b/Film (2020).mkv", media(6730));
    await probes.resolve("/videos/a.mp4", media(2));

    expect(library().entries).toEqual([
      {
        path: "/videos/b/Film (2020).mkv",
        name: "Film (2020).mkv",
        status: "ready",
        media: media(6730),
        error: null,
      },
      { path: "/videos/a.mp4", name: "a.mp4", status: "ready", media: media(2), error: null },
    ]);
  });

  it("ignores a path that is already in the list and leaves its entry as it was", async () => {
    const probes = holdProbes();
    renderLibrary();
    await add(["/videos/a.mp4"]);
    await probes.resolve("/videos/a.mp4", media(2));
    const kept = library().entries[0];

    await add(["/videos/a.mp4", "/videos/b.mp4"]);

    expect(statuses()).toEqual([
      ["/videos/a.mp4", "ready"],
      ["/videos/b.mp4", "probing"],
    ]);
    expect(library().entries[0]?.media).toBe(kept?.media);
    expect(probedPaths().filter((path) => path === "/videos/a.mp4")).toHaveLength(1);
  });

  it("does nothing and runs no command for no paths", async () => {
    renderLibrary();

    await add([]);

    expect(invoke).not.toHaveBeenCalled();
    expect(library().entries).toEqual([]);
  });

  it("marks a file that cannot be read as failed with the error, without an alert", async () => {
    backend.probeFile = () => Promise.reject(UNREADABLE);
    renderLibrary();

    await add(["/videos/notes.txt"]);

    expect(library().entries).toEqual([
      {
        path: "/videos/notes.txt",
        name: "notes.txt",
        status: "failed",
        media: null,
        error: UNREADABLE,
      },
    ]);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("reports a failing expansion in the error banner, adds nothing and still resolves", async () => {
    backend.expandPaths = () =>
      Promise.reject({
        kind: "io",
        message: "The folder could not be read.",
        detail: "os error 13",
      });
    renderLibrary();

    const { done } = await add(["/videos"]);

    expect(screen.getByRole("alert")).toHaveTextContent("The folder could not be read.");
    expect(library().entries).toEqual([]);
    expect(calls("probe_file")).toHaveLength(0);
    await expect(done).resolves.toBeUndefined();
  });
});

describe("LibraryProvider probing", () => {
  it("probes at most 4 files at once", () => {
    expect(PROBE_CONCURRENCY).toBe(4);
  });

  it("keeps at most 4 probes unsettled for 100 files, in list order, and all end ready", async () => {
    const files = videos(100);
    // `add` is given the folder; the fake expands it to the 100 files.
    backend.expandPaths = () => Promise.resolve({ files, truncated: false });
    const probes = holdProbes();
    renderLibrary();

    await add(["/videos"]);

    expect(library().entries).toHaveLength(100);
    expect(probes.held).toHaveLength(4);
    // Settle the oldest unsettled probe, one at a time, until none is left.
    for (let round = 0; round < 100; round += 1) {
      const next = probes.held.find((probe) => !probe.answer.settled);
      if (next === undefined) break;
      await probes.resolve(next.path);
    }

    expect(probes.mostUnsettled()).toBeLessThanOrEqual(PROBE_CONCURRENCY);
    expect(probes.mostUnsettled()).toBe(4);
    expect(probedPaths()).toEqual(files);
    expect(library().entries.every((entry) => entry.status === "ready")).toBe(true);
  });

  it("keeps the limit across two overlapping adds, the second waiting for a free place", async () => {
    const probes = holdProbes();
    renderLibrary();

    await add(["/one/1.mp4", "/one/2.mp4", "/one/3.mp4"]);
    await add(["/two/1.mp4", "/two/2.mp4", "/two/3.mp4"]);

    expect(probedPaths()).toEqual(["/one/1.mp4", "/one/2.mp4", "/one/3.mp4", "/two/1.mp4"]);

    await probes.resolve("/one/2.mp4");

    expect(probedPaths()).toEqual([
      "/one/1.mp4",
      "/one/2.mp4",
      "/one/3.mp4",
      "/two/1.mp4",
      "/two/2.mp4",
    ]);
    expect(probes.mostUnsettled()).toBe(4);
  });
});

describe("LibraryProvider truncation", () => {
  it("is truncated once an expansion says so, until the list is cleared", async () => {
    holdProbes();
    renderLibrary();
    expect(library().truncated).toBe(false);

    backend.expandPaths = () => Promise.resolve({ files: ["/big/1.mp4"], truncated: true });
    await add(["/big"]);
    expect(library().truncated).toBe(true);

    backend.expandPaths = () => Promise.resolve({ files: ["/small/1.mp4"], truncated: false });
    await add(["/small"]);
    expect(library().truncated).toBe(true);

    act(() => library().clear());
    expect(library().truncated).toBe(false);
  });
});

describe("LibraryProvider removing and clearing", () => {
  it("removes one entry and keeps the others in order", async () => {
    backend.probeFile = () => Promise.resolve(media(2));
    renderLibrary();
    await add(["/videos/a.mp4", "/videos/b.mp4", "/videos/c.mp4"]);

    act(() => library().remove("/videos/b.mp4"));

    expect(statuses()).toEqual([
      ["/videos/a.mp4", "ready"],
      ["/videos/c.mp4", "ready"],
    ]);
  });

  it("changes nothing when a probe finishes for a removed path", async () => {
    const probes = holdProbes();
    renderLibrary();
    await add(["/videos/a.mp4", "/videos/b.mp4"]);

    act(() => library().remove("/videos/a.mp4"));
    await probes.resolve("/videos/a.mp4", media(2));

    expect(statuses()).toEqual([["/videos/b.mp4", "probing"]]);
  });

  it("never probes a removed entry that was still waiting for its turn", async () => {
    const files = videos(6);
    const probes = holdProbes();
    renderLibrary();
    await add(files);
    expect(probedPaths()).toEqual(files.slice(0, 4));

    act(() => library().remove(files[4]!));
    for (const path of files.slice(0, 4)) await probes.resolve(path);
    await probes.resolve(files[5]!);

    const kept = [...files.slice(0, 4), files[5]];
    expect(probedPaths()).toEqual(kept);
    expect(library().entries.map((entry) => entry.path)).toEqual(kept);
    expect(library().entries.every((entry) => entry.status === "ready")).toBe(true);
  });

  it("empties the list and the queue on clear", async () => {
    const files = videos(6);
    const probes = holdProbes();
    renderLibrary();
    await add(files);

    act(() => library().clear());
    for (const path of files.slice(0, 4)) await probes.resolve(path);

    expect(library().entries).toEqual([]);
    expect(probedPaths()).toEqual(files.slice(0, 4));
  });

  it("probes a path removed while it waited and added again exactly once, and it ends ready", async () => {
    const files = videos(5);
    const last = files[4]!;
    const probes = holdProbes();
    renderLibrary();
    await add(files);
    // The premise: the last file waits for a free place.
    expect(probedPaths()).toEqual(files.slice(0, 4));

    act(() => library().remove(last));
    await add([last]);
    for (const path of files.slice(0, 4)) await probes.resolve(path);
    await probes.resolve(last, media(5));

    expect(probedPaths().filter((path) => path === last)).toHaveLength(1);
    expect(library().entries.find((entry) => entry.path === last)).toEqual({
      path: last,
      name: "005.mp4",
      status: "ready",
      media: media(5),
      error: null,
    });
  });

  it("ignores the old answer for a path removed while it was read and added again", async () => {
    const path = "/videos/a.mp4";
    const probes = holdProbes();
    renderLibrary();
    await add([path]);

    act(() => library().remove(path));
    await add([path]);

    // The removed probe still runs; the new entry gets a probe of its own.
    expect(probedPaths()).toEqual([path, path]);

    await probes.resolve(path, media(111));

    expect(library().entries).toEqual([
      { path, name: "a.mp4", status: "probing", media: null, error: null },
    ]);

    await probes.resolve(path, media(222));

    expect(library().entries).toEqual([
      { path, name: "a.mp4", status: "ready", media: media(222), error: null },
    ]);
  });

  it("ignores the answers of probes running at clear, and probes the same paths afresh", async () => {
    const files = videos(2);
    const probes = holdProbes();
    renderLibrary();
    await add(files);

    act(() => library().clear());
    await add(files);
    // The answers of the probes from before `clear`.
    for (const path of files) await probes.resolve(path, media(111));

    expect(probedPaths()).toEqual([...files, ...files]);
    expect(statuses()).toEqual(files.map((path) => [path, "probing"]));

    for (const path of files) await probes.resolve(path, media(222));

    expect(library().entries.map((entry) => [entry.path, entry.status, entry.media])).toEqual(
      files.map((path) => [path, "ready", media(222)]),
    );
  });

  it("keeps the limit of 4 through remove and clear, until the removed entries' probes settle", async () => {
    const first = videos(4);
    const second = Array.from({ length: 6 }, (_, index) => `/more/${index + 1}.mp4`);
    const probes = holdProbes();
    renderLibrary();
    await add(first);

    act(() => library().remove(first[0]!));
    act(() => library().clear());
    await add(second);

    // The four probes of entries that are gone still run, so no new one starts.
    expect(probedPaths()).toEqual(first);

    await probes.resolve(first[0]!);

    expect(probedPaths()).toEqual([...first, second[0]]);

    // Settle the oldest unsettled probe, one at a time, until none is left.
    for (let round = 0; round < 20; round += 1) {
      const next = probes.held.find((probe) => !probe.answer.settled);
      if (next === undefined) break;
      await probes.resolve(next.path);
    }

    expect(probes.mostUnsettled()).toBe(PROBE_CONCURRENCY);
    expect(probedPaths()).toEqual([...first, ...second]);
    expect(statuses()).toEqual(second.map((path) => [path, "ready"]));
  });
});

describe("LibraryProvider selection", () => {
  it("selects nothing at first", () => {
    renderLibrary();

    expect(library().selected).toBeNull();
  });

  it("selects a listed path, moves to another, and selects nothing with null", async () => {
    holdProbes();
    renderLibrary();
    await add(["/videos/a.mp4", "/videos/b.mp4"]);

    act(() => library().select("/videos/a.mp4"));
    expect(library().selected).toBe("/videos/a.mp4");

    act(() => library().select("/videos/b.mp4"));
    expect(library().selected).toBe("/videos/b.mp4");

    act(() => library().select(null));
    expect(library().selected).toBeNull();
  });

  it("leaves the selection as it was for a path that is not listed", async () => {
    holdProbes();
    renderLibrary();
    await add(["/videos/a.mp4"]);

    act(() => library().select("/videos/elsewhere.mp4"));
    expect(library().selected).toBeNull();

    act(() => library().select("/videos/a.mp4"));
    act(() => library().select("/videos/elsewhere.mp4"));
    expect(library().selected).toBe("/videos/a.mp4");
  });

  it("selects nothing once the selected entry is removed, and keeps it when another is", async () => {
    holdProbes();
    renderLibrary();
    await add(["/videos/a.mp4", "/videos/b.mp4", "/videos/c.mp4"]);
    act(() => library().select("/videos/b.mp4"));

    act(() => library().remove("/videos/a.mp4"));
    expect(library().selected).toBe("/videos/b.mp4");

    act(() => library().remove("/videos/b.mp4"));
    expect(library().selected).toBeNull();
    expect(library().entries.map((entry) => entry.path)).toEqual(["/videos/c.mp4"]);
  });

  it("selects nothing after clear", async () => {
    holdProbes();
    renderLibrary();
    await add(["/videos/a.mp4"]);
    act(() => library().select("/videos/a.mp4"));

    act(() => library().clear());

    expect(library().selected).toBeNull();
  });

  it("keeps the selection when the selected entry's probe answers", async () => {
    const probes = holdProbes();
    renderLibrary();
    await add(["/videos/a.mp4"]);
    act(() => library().select("/videos/a.mp4"));

    await probes.resolve("/videos/a.mp4", media(2));

    expect(statuses()).toEqual([["/videos/a.mp4", "ready"]]);
    expect(library().selected).toBe("/videos/a.mp4");
  });
});

describe("useLibrary", () => {
  it("throws an error naming LibraryProvider when used outside it", () => {
    // React logs the render error before it reaches the test; keep the output readable.
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => undefined);
    try {
      expect(() => render(<LibraryProbe />)).toThrow(/LibraryProvider/);
    } finally {
      consoleError.mockRestore();
    }
  });
});
