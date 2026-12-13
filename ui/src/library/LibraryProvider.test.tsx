/**
 * Scenarios and the attributes they check (through a probe component that holds `useLibrary()`):
 *
 * Adding
 * 1. `add` expands the given paths (with a search id), lists every file as "probing" in the
 *    order the backend returned, and each becomes "ready" with its media: arguments of
 *    `expand_paths`, each entry's `path`, `name`, `status`, `media`, `error`, `thumbnails`,
 *    `cover`, `assessment`.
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
 * Limits (what an import left out or skipped)
 * 9. `limits` is null at first and after an import that hit nothing; an import that left files
 *    out sets it to what the backend said; a later import that hit nothing keeps it; `clear()`
 *    makes it null again: `limits`.
 * 9a. An import that only skipped deep folders sets `limits` with `leftOut` null: `limits`.
 * 9b. A later report merges with the earlier one: `leftOut` "entries" replaces "files", a null
 *     one keeps the earlier, and `skippedDeep` stays true once it was: `limits` after each import.
 * 9c. A later `leftOut` "files" does not replace an earlier "entries" (an incomplete search
 *     outranks a full list), but does count again after `clear()`: `limits` after each import.
 * 9d. `unreadable` is summed over the imports, and an import whose only report is unreadable
 *     folders sets `limits` (issue #115): `limits` after each import, and after `clear()`.
 * 9e. "stopped" and "timed_out" outrank "files" either way round, and of two incomplete
 *     reasons ("entries", "stopped", "timed_out") the earlier is kept (issue #115):
 *     `limits.leftOut` after two imports, for each pair.
 *
 * Removing and clearing
 * 10. `remove` drops one entry and keeps the others in order: entries.
 * 11. A probe that finishes for a removed path changes nothing: entries.
 * 12. A removed entry still waiting for its turn is never probed: paths of the `probe_file`
 *     calls, entries.
 * 13. `clear` empties the list and the queue: entries, calls to `probe_file` after the running
 *     probes settle.
 * 13a. An `expand_paths` that answers after a `clear` it was pending through adds nothing, even
 *      with files left out: entries, `limits`, paths of the `probe_file` calls.
 * 13b. An import after that lists and reads its files as usual: entries' paths and `status`,
 *      paths of the `probe_file` calls, `limits`.
 * 13c. Of two imports pending at a `clear` and a third after it, only the third's files are
 *      listed, though the first two answer after the third, in reverse order: entries' paths,
 *      paths of the `probe_file` calls, `limits`.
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
 *
 * Thumbnails (Tauri's `listen` is faked; events go to every handler still subscribed)
 * 25. A new entry has no thumbnails: `thumbnails` is null (pinned by 1, 4, 14 and 15 too).
 * 26. With a backend the provider subscribes to `thumbnails://ready` and `thumbnails://failed`
 *     on mount, once each, and ends both on unmount: handlers subscribed per event.
 * 27. Without a backend it subscribes to nothing: calls to `listen`.
 * 28. A subscription that resolves only after unmount is ended as soon as it resolves: calls to
 *     each unlisten function, number of `listen` calls.
 * 29. In StrictMode exactly one subscription per event stays: handlers subscribed per event.
 * 30. Thumbnails are requested once, with the duration, when a file with a main video is read,
 *     not before, and not again when another file is read: arguments of the
 *     `request_thumbnails` calls.
 * 31. An unknown duration is requested as null: arguments of `request_thumbnails`.
 * 32. Nothing is requested for an audio-only file, a file whose only picture is cover art, or a
 *     file that could not be read: calls to `request_thumbnails`.
 * 33. "Ready" for a listed file sets its thumbnails as asset URLs and leaves the other entries
 *     alone: every entry's `thumbnails`.
 * 34. "Ready" for a path that is not listed changes nothing: entries.
 * 35. "Failed" leaves the entry's thumbnails null and raises no alert: `thumbnails`, role
 *     `alert`.
 * 36. A rejected request goes to the error banner: role `alert` and its text.
 * 37. Removing a file whose thumbnails were requested and have not come cancels them; removing
 *     one whose thumbnails came, failed or were never asked for (audio only, still being read)
 *     cancels nothing: arguments of the `cancel_thumbnails` calls.
 * 38. `clear` cancels exactly the thumbnails still awaited: paths of the `cancel_thumbnails`
 *     calls.
 * 39. A rejected cancel is ignored: role `alert`, entries.
 *
 * Opening (the file the Editor shows)
 * 40. Nothing is opened at first: `opened`.
 * 41. `open` of a listed path opens it and selects it; another path moves both: `opened`,
 *     `selected`.
 * 42. `open` of a path that is not listed changes neither, opened or not: `opened`, `selected`.
 * 43. Removing the opened file opens nothing; removing another keeps it open: `opened`,
 *     entries.
 * 44. `clear` opens nothing: `opened`.
 *
 * Cover (a picture file beside the video, found by `find_cover`)
 * 45. A new entry has no cover: `cover` is null (pinned by the whole entries of 1, 4, 14 and
 *     15).
 * 46. `find_cover` is asked once, with the path, after a file was read, not before; for a film,
 *     a sound-only file and a file whose only picture is cover art alike, and not for a file
 *     that could not be read: arguments of the `find_cover` calls, in order.
 * 47. A found cover sets the entry's `cover` to the asset URL of the found path and the cover's
 *     file name; no cover leaves it null; the other entries keep theirs: every entry's `cover`.
 * 48. An answer for a file removed meanwhile changes nothing: entries.
 * 49. For a file removed while its cover was looked for and added again, the old answer is
 *     dropped: the entry keeps a null cover until its own answer arrives, then has that one:
 *     number of `find_cover` calls for it, the entry's `status` and `cover` after each answer.
 * 50. A rejected `find_cover` goes to the error banner and leaves the entry "ready" without a
 *     cover: role `alert` and its text, the entry's `status` and `cover`.
 * 51. Covers and thumbnails do not touch each other: a film with a cover still gets its
 *     thumbnails requested exactly as before, thumbnails arriving after the cover keep the cover,
 *     and a cover arriving after the thumbnails keeps the thumbnails: arguments of the
 *     `request_thumbnails` calls, the entry's `cover` and `thumbnails`.
 * 52. A rejected lookup for a file removed meanwhile, and the old lookup's rejection for a file
 *     removed and added again, raise no error banner; the new listing's rejection still does:
 *     role `alert` after each rejection, and its text at the end.
 * 53. `find_cover` and `small_cover` are asked once for all files of a folder, also of a later
 *     import, and every file gets what was found; a folder below and a Windows path have their
 *     own: arguments of the calls, every entry's `cover`.
 * 54. A folder one of whose files was removed, or that was cleared, is asked about again:
 *     arguments of the `find_cover` calls.
 * 55. So is one whose lookup was rejected: arguments of the `find_cover` calls, the later
 *     entry's `cover`.
 * 56. An entry has its cover before the small copy is made; one whose copy is not made or is
 *     rejected keeps the cover without one, and no error banner shows: every entry's `cover`,
 *     role `alert`.
 *
 * Adding a file again that could not be read
 * 57. It is read again, in its place in the list: entries after adding it again and after the
 *     answer, number of `probe_file` calls. One that is being read again is not read a third
 *     time.
 *
 * Stopping a folder search (issue #115)
 * 58. Every `add` sends its own numeric search id with its paths: `search` of each
 *     `expand_paths` call, how many distinct ids.
 * 59. `searching` is false at first, true while any `expand_paths` is pending, true until the
 *     last of two pending ones answers, and false again after one that fails: `searching` after
 *     each step.
 * 60. `stopSearch()` sends `stop_search` once with the id of every search still running, not
 *     of one that answered: arguments of the `stop_search` calls.
 * 61. `stopSearch()` with no search running sends nothing: calls to `stop_search`.
 * 62. The files a stopped search found are listed and read, and `limits` says it was stopped:
 *     entries' paths, paths of the `probe_file` calls, `limits`.
 * 63. `clear()` stops the searches still running: arguments of the `stop_search` calls.
 *
 * Assessment: what Media Player makes of a file (issue #20; `plan_export` answers only when a
 * test says so)
 * 64. A new entry has no assessment, and keeps none while its plan has not answered: `assessment`
 *     is null (pinned by the whole entries of 1, 4, 14 and 15 too).
 * 65. Once a file was read, and not before, it is planned once with no choices, each file for
 *     itself: arguments of the `plan_export` calls, in order.
 * 66. The plan's class and reason become the entry's assessment; the other entries keep none:
 *     every entry's `assessment`.
 * 67. A plan refused with "cannot_convert" makes the assessment say why, and raises no alert:
 *     `assessment`, role `alert`.
 * 68. Any other refusal goes to the error banner and leaves the assessment null: role `alert` and
 *     its text, `assessment`.
 * 69. A file that could not be read is never planned: calls to `plan_export`, `assessment`.
 * 70. A plan that answers for a file removed meanwhile changes nothing; for a file removed and
 *     added again, the old answer is dropped and only its own counts: entries, the entry's
 *     `assessment` after each answer.
 * 71. No more than PROBE_CONCURRENCY plans run at once, and the next starts when one answers,
 *     while every file is read all the same: the paths of the `plan_export` calls.
 *
 * Without a backend nothing is invoked because nothing can be added: pinned by
 * `Library.test.tsx` (6) and `App.test.tsx` (7).
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { act, render, screen } from "@testing-library/react";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  ExpandedPaths,
  ExportClass,
  ExportPreview,
  MediaInfo,
  MediaStream,
} from "../backend";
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
const backend = vi.hoisted(() => {
  /** Accepts at once and answers nothing, as Tauri does for a command without a result. */
  const accept = (): Promise<unknown> => Promise.resolve(null);
  return {
    isTauri: true,
    expandPaths: (paths: string[]): Promise<unknown> =>
      Promise.resolve({
        files: paths,
        leftOut: null,
        skippedDeep: false,
        maxFiles: 10000,
        maxDepth: 16,
        unreadable: 0,
      }),
    stopSearch: accept as (args: Record<string, unknown>) => Promise<unknown>,
    probeFile: (path: string): Promise<unknown> =>
      Promise.reject(new Error(`no media for ${path}`)),
    requestThumbnails: accept as (args: Record<string, unknown>) => Promise<unknown>,
    cancelThumbnails: accept as (args: Record<string, unknown>) => Promise<unknown>,
    /** No cover beside the file. */
    findCover: accept as (path: string) => Promise<unknown>,
    /** No small copy of the cover. */
    smallCover: accept as (path: string) => Promise<unknown>,
    /** The plan the library asks for to assess a file: none comes unless a test answers it. */
    planExport: ((): Promise<unknown> => new Promise(() => undefined)) as (
      args: Record<string, unknown>,
    ) => Promise<unknown>,
  };
});

vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => backend.isTauri,
  invoke: vi.fn(async (command: string, args: Record<string, unknown>) => {
    // The search id is read from the recorded calls (`searchIds`).
    if (command === "expand_paths") return backend.expandPaths(args.paths as string[]);
    if (command === "stop_search") return backend.stopSearch(args);
    if (command === "probe_file") return backend.probeFile(args.path as string);
    if (command === "request_thumbnails") return backend.requestThumbnails(args);
    if (command === "cancel_thumbnails") return backend.cancelThumbnails(args);
    if (command === "find_cover") return backend.findCover(args.path as string);
    if (command === "small_cover") return backend.smallCover(args.path as string);
    if (command === "plan_export") return backend.planExport(args);
    throw new Error(`unexpected command ${command}`);
  }),
  // What Tauri does on macOS and Linux.
  convertFileSrc: (path: string) => `asset://localhost/${encodeURIComponent(path)}`,
}));

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: vi.fn() }),
}));

type TauriHandler = (event: { event: string; id: number; payload: unknown }) => void;

/** The handlers subscribed right now, by event name. */
let subscribed: Map<string, Set<TauriHandler>>;

/** Subscribes `handler` to `event` and returns its unlisten function. */
function subscribe(event: string, handler: TauriHandler) {
  const handlers = subscribed.get(event) ?? new Set();
  handlers.add(handler);
  subscribed.set(event, handlers);
  return vi.fn(() => {
    handlers.delete(handler);
  });
}

function handlerCount(event: string) {
  return subscribed.get(event)?.size ?? 0;
}

/** Delivers an event as Tauri would, to every handler still subscribed to it. */
function emit(event: string, payload: unknown) {
  act(() => {
    for (const handler of [...(subscribed.get(event) ?? [])]) {
      handler({ event, id: 1, payload });
    }
  });
}

/** The asset URL the faked `convertFileSrc` makes of `path`. */
function asset(path: string) {
  return `asset://localhost/${encodeURIComponent(path)}`;
}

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

function stream(index: number, kind: MediaStream["kind"], coverArt = false): MediaStream {
  return {
    index,
    kind,
    codec: kind === "video" ? (coverArt ? "mjpeg" : "h264") : "aac",
    profile: null,
    codecTag: null,
    language: null,
    title: null,
    duration: null,
    bitRate: null,
    dispositions: coverArt ? ["attached_pic"] : ["default"],
    tags: [],
    encrypted: false,
    video:
      kind === "video"
        ? {
            width: coverArt ? 600 : 1920,
            height: coverArt ? 600 : 1080,
            pixelFormat: "yuv420p",
            frameRate: coverArt ? null : { num: 25, den: 1 },
            bitDepth: 8,
            coverArt,
          }
        : null,
    audio:
      kind === "audio" ? { channels: 2, channelLayout: "stereo", sampleRate: 48000 } : null,
  };
}

/** A film: a main video and sound. */
function film(duration: number | null): MediaInfo {
  return { ...media(0), duration, streams: [stream(0, "video"), stream(1, "audio")] };
}

/** Sound only. */
const AUDIO_ONLY: MediaInfo = { ...media(180), streams: [stream(0, "audio")] };

/** Sound with a cover picture, which is a video stream for ffprobe and no video to play. */
const AUDIO_WITH_COVER: MediaInfo = {
  ...media(180),
  streams: [stream(0, "audio"), stream(1, "video", true)],
};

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

function renderLibrary({ strict = false } = {}) {
  const tree = (
    <ErrorProvider>
      <ErrorBanner />
      <LibraryProvider>
        <LibraryProbe />
      </LibraryProvider>
    </ErrorProvider>
  );
  return render(strict ? <StrictMode>{tree}</StrictMode> : tree);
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

/**
 * What `expand_paths` answers: `files`, and by default nothing left out or skipped under the
 * limits of `expand_paths`.
 */
function found(files: string[], hit: Partial<Omit<ExpandedPaths, "files">> = {}): ExpandedPaths {
  return {
    files,
    leftOut: null,
    skippedDeep: false,
    maxFiles: 10000,
    maxDepth: 16,
    unreadable: 0,
    ...hit,
  };
}

/** The search ids `expand_paths` was sent, in order. */
function searchIds() {
  return calls("expand_paths").map(([, args]) => (args as { search: unknown }).search);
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
  backend.isTauri = true;
  backend.expandPaths = (paths) => Promise.resolve(found(paths));
  backend.stopSearch = () => Promise.resolve(null);
  backend.probeFile = (path) => Promise.reject(new Error(`no media for ${path}`));
  backend.requestThumbnails = () => Promise.resolve(null);
  backend.cancelThumbnails = () => Promise.resolve(null);
  backend.findCover = () => Promise.resolve(null);
  backend.smallCover = () => Promise.resolve(null);
  backend.planExport = () => new Promise(() => undefined);
  vi.mocked(invoke).mockClear();
  subscribed = new Map();
  vi.mocked(listen).mockReset();
  vi.mocked(listen).mockImplementation(async (event, handler) =>
    subscribe(String(event), handler as unknown as TauriHandler),
  );
});

describe("LibraryProvider adding", () => {
  it("lists the expanded files as probing in order, then ready with their media", async () => {
    backend.expandPaths = () =>
      Promise.resolve(found(["/videos/b/Film (2020).mkv", "/videos/a.mp4"]));
    const probes = holdProbes();
    renderLibrary();

    await add(["/videos"]);

    expect(calls("expand_paths")).toEqual([
      ["expand_paths", { paths: ["/videos"], search: expect.any(Number) }],
    ]);
    expect(library().entries).toEqual([
      {
        path: "/videos/b/Film (2020).mkv",
        name: "Film (2020).mkv",
        status: "probing",
        media: null,
        error: null,
        thumbnails: null,
        cover: null,
        assessment: null,
      },
      {
        path: "/videos/a.mp4",
        name: "a.mp4",
        status: "probing",
        media: null,
        error: null,
        thumbnails: null,
        cover: null,
        assessment: null,
      },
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
        thumbnails: null,
        cover: null,
        assessment: null,
      },
      {
        path: "/videos/a.mp4",
        name: "a.mp4",
        status: "ready",
        media: media(2),
        error: null,
        thumbnails: null,
        cover: null,
        assessment: null,
      },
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

  it("reads a file again that could not be read, in its place in the list", async () => {
    const probes = holdProbes();
    renderLibrary();
    await add(["/videos/a.mp4", "/videos/b.mp4"]);
    probes.held[0]?.answer.reject(UNREADABLE);
    await probes.resolve("/videos/b.mp4", media(2));
    expect(statuses()).toEqual([
      ["/videos/a.mp4", "failed"],
      ["/videos/b.mp4", "ready"],
    ]);

    await add(["/videos/a.mp4"]);
    await add(["/videos/a.mp4"]);

    expect(statuses()).toEqual([
      ["/videos/a.mp4", "probing"],
      ["/videos/b.mp4", "ready"],
    ]);
    expect(library().entries[0]?.error).toBeNull();

    await probes.resolve("/videos/a.mp4", media(3));

    expect(library().entries[0]).toMatchObject({ status: "ready", media: media(3), error: null });
    expect(probedPaths().filter((path) => path === "/videos/a.mp4")).toHaveLength(2);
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
        thumbnails: null,
        cover: null,
        assessment: null,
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
    backend.expandPaths = () => Promise.resolve(found(files));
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

describe("LibraryProvider limits", () => {
  it("holds what an import left out, through a later complete one, until the list is cleared", async () => {
    holdProbes();
    renderLibrary();
    expect(library().limits).toBeNull();

    await add(["/small"]);
    expect(library().limits).toBeNull();

    backend.expandPaths = () =>
      Promise.resolve(found(["/big/1.mp4"], { leftOut: "files", maxFiles: 2500 }));
    await add(["/big"]);
    expect(library().limits).toEqual({
      leftOut: "files",
      skippedDeep: false,
      maxFiles: 2500,
      maxDepth: 16,
      unreadable: 0,
    });

    backend.expandPaths = () => Promise.resolve(found(["/other/1.mp4"]));
    await add(["/other"]);
    expect(library().limits).toEqual({
      leftOut: "files",
      skippedDeep: false,
      maxFiles: 2500,
      maxDepth: 16,
      unreadable: 0,
    });

    act(() => library().clear());
    expect(library().limits).toBeNull();
  });

  it("reports deep folders that were skipped while no files were left out", async () => {
    holdProbes();
    renderLibrary();
    backend.expandPaths = () =>
      Promise.resolve(found(["/deep/1.mp4"], { skippedDeep: true, maxDepth: 5 }));

    await add(["/deep"]);

    expect(library().limits).toEqual({
      leftOut: null,
      skippedDeep: true,
      maxFiles: 10000,
      maxDepth: 5,
      unreadable: 0,
    });
  });

  it('merges a later report: "entries" replaces "files", a null leftOut does not, skippedDeep stays', async () => {
    holdProbes();
    renderLibrary();

    backend.expandPaths = () =>
      Promise.resolve(found(["/one/1.mp4"], { leftOut: "files", skippedDeep: true }));
    await add(["/one"]);
    backend.expandPaths = () => Promise.resolve(found(["/two/1.mp4"], { leftOut: "entries" }));
    await add(["/two"]);

    expect(library().limits).toEqual({
      leftOut: "entries",
      skippedDeep: true,
      maxFiles: 10000,
      maxDepth: 16,
      unreadable: 0,
    });

    backend.expandPaths = () => Promise.resolve(found(["/three/1.mp4"], { skippedDeep: true }));
    await add(["/three"]);

    expect(library().limits).toEqual({
      leftOut: "entries",
      skippedDeep: true,
      maxFiles: 10000,
      maxDepth: 16,
      unreadable: 0,
    });
  });

  it('keeps "entries" through a later "files", until the list is cleared', async () => {
    holdProbes();
    renderLibrary();

    backend.expandPaths = () => Promise.resolve(found(["/one/1.mp4"], { leftOut: "entries" }));
    await add(["/one"]);
    backend.expandPaths = () => Promise.resolve(found(["/two/1.mp4"], { leftOut: "files" }));
    await add(["/two"]);

    // The premise: the second import took place.
    expect(library().entries.map((entry) => entry.path)).toEqual(["/one/1.mp4", "/two/1.mp4"]);
    expect(library().limits).toEqual({
      leftOut: "entries",
      skippedDeep: false,
      maxFiles: 10000,
      maxDepth: 16,
      unreadable: 0,
    });

    act(() => library().clear());
    await add(["/two"]);

    expect(library().limits).toEqual({
      leftOut: "files",
      skippedDeep: false,
      maxFiles: 10000,
      maxDepth: 16,
      unreadable: 0,
    });
  });

  it("sums unreadable folders over the imports, and they alone are a report", async () => {
    holdProbes();
    renderLibrary();

    backend.expandPaths = () => Promise.resolve(found(["/one/1.mp4"], { unreadable: 1 }));
    await add(["/one"]);

    expect(library().limits).toEqual({
      leftOut: null,
      skippedDeep: false,
      maxFiles: 10000,
      maxDepth: 16,
      unreadable: 1,
    });

    backend.expandPaths = () => Promise.resolve(found(["/two/1.mp4"]));
    await add(["/two"]);
    backend.expandPaths = () =>
      Promise.resolve(found(["/three/1.mp4"], { unreadable: 2, leftOut: "files" }));
    await add(["/three"]);

    expect(library().limits).toEqual({
      leftOut: "files",
      skippedDeep: false,
      maxFiles: 10000,
      maxDepth: 16,
      unreadable: 3,
    });

    act(() => library().clear());
    expect(library().limits).toBeNull();
  });

  it.each([
    ["files", "stopped", "stopped"],
    ["files", "timed_out", "timed_out"],
    ["stopped", "files", "stopped"],
    ["timed_out", "files", "timed_out"],
    ["entries", "stopped", "entries"],
    ["stopped", "entries", "stopped"],
    ["stopped", "timed_out", "stopped"],
    ["timed_out", "stopped", "timed_out"],
  ] as const)('after "%s" then "%s" the reason is "%s"', async (earlier, later, reason) => {
    holdProbes();
    renderLibrary();

    backend.expandPaths = () => Promise.resolve(found(["/one/1.mp4"], { leftOut: earlier }));
    await add(["/one"]);
    backend.expandPaths = () => Promise.resolve(found(["/two/1.mp4"], { leftOut: later }));
    await add(["/two"]);

    // The premise: the second import took place.
    expect(library().entries.map((entry) => entry.path)).toEqual(["/one/1.mp4", "/two/1.mp4"]);
    expect(library().limits?.leftOut).toBe(reason);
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

  it("adds nothing when an expansion pending through clear answers after it", async () => {
    const expansion = pending();
    backend.expandPaths = () => expansion.promise;
    renderLibrary();
    await add(["/big"]);

    act(() => library().clear());
    expansion.resolve(found(["/big/1.mp4", "/big/2.mp4"], { leftOut: "files", maxFiles: 2 }));
    await settle();

    expect(library().entries).toEqual([]);
    expect(library().limits).toBeNull();
    expect(probedPaths()).toEqual([]);
  });

  it("lists and reads the files of an import after a clear that an expansion was pending through", async () => {
    const expansion = pending();
    backend.expandPaths = () => expansion.promise;
    const probes = holdProbes();
    renderLibrary();
    await add(["/big"]);
    act(() => library().clear());
    expansion.resolve(found(["/big/1.mp4"], { leftOut: "files" }));
    await settle();

    backend.expandPaths = (paths) => Promise.resolve(found(paths));
    await add(["/videos/a.mp4"]);

    expect(statuses()).toEqual([["/videos/a.mp4", "probing"]]);
    expect(probedPaths()).toEqual(["/videos/a.mp4"]);

    await probes.resolve("/videos/a.mp4", media(2));

    expect(statuses()).toEqual([["/videos/a.mp4", "ready"]]);
    expect(library().limits).toBeNull();
  });

  it("lists only the files of the import after a clear that two expansions were pending through", async () => {
    const one = pending();
    const two = pending();
    backend.expandPaths = ([path]) => {
      if (path === "/one") return one.promise;
      if (path === "/two") return two.promise;
      return Promise.resolve(found(["/three/1.mp4"]));
    };
    holdProbes();
    renderLibrary();
    await add(["/one"]);
    await add(["/two"]);

    act(() => library().clear());
    await add(["/three"]);
    // The premise: the third import is listed before the earlier two answer.
    expect(library().entries.map((entry) => entry.path)).toEqual(["/three/1.mp4"]);

    two.resolve(found(["/two/1.mp4"], { leftOut: "entries" }));
    await settle();
    one.resolve(found(["/one/1.mp4"], { skippedDeep: true }));
    await settle();

    expect(library().entries.map((entry) => entry.path)).toEqual(["/three/1.mp4"]);
    expect(probedPaths()).toEqual(["/three/1.mp4"]);
    expect(library().limits).toBeNull();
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
      thumbnails: null,
      cover: null,
      assessment: null,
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
      {
        path,
        name: "a.mp4",
        status: "probing",
        media: null,
        error: null,
        thumbnails: null,
        cover: null,
        assessment: null,
      },
    ]);

    await probes.resolve(path, media(222));

    expect(library().entries).toEqual([
      {
        path,
        name: "a.mp4",
        status: "ready",
        media: media(222),
        error: null,
        thumbnails: null,
        cover: null,
        assessment: null,
      },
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

describe("LibraryProvider stopping a search", () => {
  it("sends a new numeric search id with every add", async () => {
    holdProbes();
    renderLibrary();

    await add(["/one"]);
    await add(["/two"]);
    await add(["/one"]);

    const ids = searchIds();
    expect(ids).toEqual([expect.any(Number), expect.any(Number), expect.any(Number)]);
    expect(new Set(ids).size).toBe(3);
  });

  it("is searching while any expansion is pending, and not after the last one ends", async () => {
    const one = pending();
    const two = pending();
    backend.expandPaths = ([path]) => (path === "/one" ? one.promise : two.promise);
    holdProbes();
    renderLibrary();
    expect(library().searching).toBe(false);

    await add(["/one"]);
    expect(library().searching).toBe(true);
    await add(["/two"]);

    one.resolve(found(["/one/1.mp4"]));
    await settle();
    expect(library().searching).toBe(true);

    two.reject({ kind: "io", message: "The folder could not be read.", detail: null });
    await settle();
    expect(library().searching).toBe(false);
  });

  it("stops every search still running, and not one that answered", async () => {
    const one = pending();
    const two = pending();
    backend.expandPaths = ([path]) => {
      if (path === "/one") return one.promise;
      if (path === "/two") return two.promise;
      return Promise.resolve(found(["/three/1.mp4"]));
    };
    holdProbes();
    renderLibrary();
    await add(["/one"]);
    await add(["/three"]);
    await add(["/two"]);
    const [oneId, threeId, twoId] = searchIds();
    // The premise: the third search answered and is no longer running.
    expect(library().entries.map((entry) => entry.path)).toEqual(["/three/1.mp4"]);

    act(() => library().stopSearch());
    await settle();

    const stopped = calls("stop_search").map(([, args]) => (args as { search: unknown }).search);
    expect([...stopped].sort()).toEqual([oneId, twoId].sort());
    expect(stopped).not.toContain(threeId);
  });

  it("sends no stop when no search is running", async () => {
    holdProbes();
    renderLibrary();
    await add(["/one"]);

    act(() => library().stopSearch());
    await settle();

    expect(calls("stop_search")).toEqual([]);
  });

  it("lists and reads the files a stopped search found, and says it was stopped", async () => {
    const expansion = pending();
    backend.expandPaths = () => expansion.promise;
    holdProbes();
    renderLibrary();
    await add(["/big"]);

    act(() => library().stopSearch());
    expansion.resolve(found(["/big/1.mp4", "/big/2.mp4"], { leftOut: "stopped" }));
    await settle();

    expect(library().entries.map((entry) => entry.path)).toEqual(["/big/1.mp4", "/big/2.mp4"]);
    expect(probedPaths()).toEqual(["/big/1.mp4", "/big/2.mp4"]);
    expect(library().limits).toEqual({
      leftOut: "stopped",
      skippedDeep: false,
      maxFiles: 10000,
      maxDepth: 16,
      unreadable: 0,
    });
    expect(library().searching).toBe(false);
  });

  it("stops the searches still running on clear", async () => {
    const expansion = pending();
    backend.expandPaths = () => expansion.promise;
    renderLibrary();
    await add(["/big"]);
    const [id] = searchIds();

    act(() => library().clear());
    await settle();

    expect(calls("stop_search")).toEqual([["stop_search", { search: id }]]);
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

describe("LibraryProvider thumbnail subscription", () => {
  it("subscribes to ready and failed once each on mount and ends both on unmount", async () => {
    const { unmount } = renderLibrary();
    await settle();

    expect(handlerCount("thumbnails://ready")).toBe(1);
    expect(handlerCount("thumbnails://failed")).toBe(1);

    unmount();

    expect(handlerCount("thumbnails://ready")).toBe(0);
    expect(handlerCount("thumbnails://failed")).toBe(0);
  });

  it("subscribes to nothing without a backend", async () => {
    backend.isTauri = false;

    renderLibrary();
    await settle();

    expect(listen).not.toHaveBeenCalled();
  });

  it("ends a subscription that resolves only after unmount", async () => {
    const held: ((unlisten: () => void) => void)[] = [];
    vi.mocked(listen).mockImplementation(
      () => new Promise<() => void>((resolve) => held.push(resolve)),
    );
    const { unmount } = renderLibrary();
    await settle();

    unmount();
    // Each subscription resolves now; one made only after another resolved is answered too.
    const ends: ReturnType<typeof vi.fn>[] = [];
    for (let round = 0; round < 5; round += 1) {
      while (ends.length < held.length) {
        const end = vi.fn();
        held[ends.length]!(end);
        ends.push(end);
      }
      await settle();
    }

    expect(held).toHaveLength(2);
    for (const end of ends) expect(end).toHaveBeenCalledTimes(1);
  });

  it("keeps exactly one subscription per event in StrictMode", async () => {
    renderLibrary({ strict: true });
    await settle();

    expect(handlerCount("thumbnails://ready")).toBe(1);
    expect(handlerCount("thumbnails://failed")).toBe(1);
  });
});

describe("LibraryProvider thumbnails", () => {
  const FILM = "/videos/Film (2020).mkv";
  const HOLIDAY = "/videos/Holiday.mov";
  const THUMBS = "/cache/thumbs/0123456789abcdef";

  /** What the backend sends when the thumbnails of `path` are made: file paths. */
  function ready(path: string) {
    return {
      path,
      poster: `${THUMBS}/poster.jpg`,
      strip: [`${THUMBS}/strip-00.jpg`, `${THUMBS}/strip-01.jpg`],
    };
  }

  /** What the entry of `path` holds once `ready(path)` arrived: asset URLs. */
  const READY_THUMBNAILS = {
    poster: asset(`${THUMBS}/poster.jpg`),
    strip: [asset(`${THUMBS}/strip-00.jpg`), asset(`${THUMBS}/strip-01.jpg`)],
  };

  const FAILED = {
    kind: "ffmpeg_failed",
    message: "FFmpeg could not finish the work.",
    detail: "Invalid data found when processing input",
  };

  function thumbnailsOf(path: string) {
    const entry = library().entries.find((candidate) => candidate.path === path);
    if (entry === undefined) throw new Error(`${path} is not listed`);
    return entry.thumbnails;
  }

  function cancelledPaths() {
    return calls("cancel_thumbnails").map(([, args]) => (args as { path: string }).path);
  }

  it("requests thumbnails once, with the duration, when a file with a main video is read", async () => {
    const probes = holdProbes();
    renderLibrary();
    await add([FILM]);

    expect(calls("request_thumbnails")).toEqual([]);

    await probes.resolve(FILM, film(6730.48));

    expect(calls("request_thumbnails")).toEqual([
      ["request_thumbnails", { path: FILM, duration: 6730.48 }],
    ]);

    await add(["/videos/other.mp4"]);
    await probes.resolve("/videos/other.mp4", media(2));

    expect(calls("request_thumbnails")).toHaveLength(1);
  });

  it("requests an unknown duration as null", async () => {
    backend.probeFile = () => Promise.resolve(film(null));
    renderLibrary();

    await add([FILM]);

    expect(calls("request_thumbnails")).toEqual([
      ["request_thumbnails", { path: FILM, duration: null }],
    ]);
  });

  it("requests nothing for sound only, cover art only, or a file that could not be read", async () => {
    const answers: Record<string, MediaInfo> = {
      "/music/song.m4a": AUDIO_ONLY,
      "/music/album.m4a": AUDIO_WITH_COVER,
    };
    backend.probeFile = (path) =>
      path in answers ? Promise.resolve(answers[path]) : Promise.reject(UNREADABLE);
    renderLibrary();

    await add(["/music/song.m4a", "/music/album.m4a", "/videos/notes.txt"]);

    expect(statuses()).toEqual([
      ["/music/song.m4a", "ready"],
      ["/music/album.m4a", "ready"],
      ["/videos/notes.txt", "failed"],
    ]);
    expect(calls("request_thumbnails")).toEqual([]);
  });

  it("sets the thumbnails of a listed file as asset URLs and leaves the others", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    renderLibrary();
    await add([FILM, HOLIDAY]);

    emit("thumbnails://ready", ready(FILM));
    await settle();

    expect(thumbnailsOf(FILM)).toEqual(READY_THUMBNAILS);
    expect(thumbnailsOf(HOLIDAY)).toBeNull();
  });

  it("changes nothing for thumbnails of a path that is not listed", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    renderLibrary();
    await add([FILM]);
    const before = library().entries;

    emit("thumbnails://ready", ready("/videos/gone.mp4"));

    expect(library().entries).toEqual(before);
  });

  it("keeps no thumbnails and raises no alert when they failed", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    renderLibrary();
    await add([FILM]);

    emit("thumbnails://failed", { path: FILM, error: FAILED });
    await settle();

    expect(thumbnailsOf(FILM)).toBeNull();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("reports a rejected request in the error banner", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    backend.requestThumbnails = () =>
      Promise.reject({ kind: "internal", message: "The thumbnails could not be asked for.", detail: null });
    renderLibrary();

    await add([FILM]);

    expect(screen.getByRole("alert")).toHaveTextContent("The thumbnails could not be asked for.");
  });

  it("cancels the thumbnails of a removed file that has not got them yet", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    renderLibrary();
    await add([FILM]);
    expect(calls("request_thumbnails")).toHaveLength(1);

    act(() => library().remove(FILM));
    await settle();

    expect(calls("cancel_thumbnails")).toEqual([["cancel_thumbnails", { path: FILM }]]);
  });

  it("cancels nothing on remove when the thumbnails came, failed or were never asked for", async () => {
    const came = "/videos/came.mkv";
    const failed = "/videos/failed.mkv";
    const song = "/music/song.m4a";
    const reading = "/videos/still-reading.mkv";
    const probes = holdProbes();
    renderLibrary();
    await add([came, failed, song, reading]);
    await probes.resolve(came, film(60));
    await probes.resolve(failed, film(60));
    await probes.resolve(song, AUDIO_ONLY);
    emit("thumbnails://ready", ready(came));
    emit("thumbnails://failed", { path: failed, error: FAILED });

    for (const path of [came, failed, song, reading]) act(() => library().remove(path));
    await settle();

    expect(library().entries).toEqual([]);
    expect(calls("cancel_thumbnails")).toEqual([]);
  });

  it("cancels on clear exactly the thumbnails still awaited", async () => {
    const waitingA = "/videos/a.mkv";
    const came = "/videos/came.mkv";
    const failed = "/videos/failed.mkv";
    const song = "/music/song.m4a";
    const waitingB = "/videos/b.mkv";
    const answers: Record<string, MediaInfo> = { [song]: AUDIO_ONLY };
    backend.probeFile = (path) => Promise.resolve(answers[path] ?? film(60));
    renderLibrary();
    await add([waitingA, came, failed, song, waitingB]);
    emit("thumbnails://ready", ready(came));
    emit("thumbnails://failed", { path: failed, error: FAILED });

    act(() => library().clear());
    await settle();

    expect(cancelledPaths().sort()).toEqual([waitingA, waitingB]);
  });

  it("ignores a cancel that is rejected", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    backend.cancelThumbnails = () => Promise.reject("the worker is gone");
    renderLibrary();
    await add([FILM]);

    act(() => library().remove(FILM));
    await settle();

    expect(calls("cancel_thumbnails")).toHaveLength(1);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(library().entries).toEqual([]);
  });
});

describe("LibraryProvider opening", () => {
  it("opens nothing at first", () => {
    renderLibrary();

    expect(library().opened).toBeNull();
  });

  it("opens and selects a listed path, and another path moves both", async () => {
    backend.probeFile = () => Promise.resolve(media(2));
    renderLibrary();
    await add(["/videos/a.mp4", "/videos/b.mp4"]);

    act(() => library().open("/videos/a.mp4"));

    expect(library().opened).toBe("/videos/a.mp4");
    expect(library().selected).toBe("/videos/a.mp4");

    act(() => library().open("/videos/b.mp4"));

    expect(library().opened).toBe("/videos/b.mp4");
    expect(library().selected).toBe("/videos/b.mp4");
  });

  it("changes nothing for a path that is not listed", async () => {
    backend.probeFile = () => Promise.resolve(media(2));
    renderLibrary();
    await add(["/videos/a.mp4", "/videos/b.mp4"]);

    act(() => library().open("/videos/elsewhere.mp4"));

    expect(library().opened).toBeNull();
    expect(library().selected).toBeNull();

    act(() => library().open("/videos/a.mp4"));
    act(() => library().select("/videos/b.mp4"));
    act(() => library().open("/videos/elsewhere.mp4"));

    expect(library().opened).toBe("/videos/a.mp4");
    expect(library().selected).toBe("/videos/b.mp4");
  });

  it("opens nothing once the opened file is removed, and keeps it when another is", async () => {
    backend.probeFile = () => Promise.resolve(media(2));
    renderLibrary();
    await add(["/videos/a.mp4", "/videos/b.mp4", "/videos/c.mp4"]);
    act(() => library().open("/videos/b.mp4"));

    act(() => library().remove("/videos/a.mp4"));

    expect(library().opened).toBe("/videos/b.mp4");

    act(() => library().remove("/videos/b.mp4"));

    expect(library().opened).toBeNull();
    expect(library().entries.map((entry) => entry.path)).toEqual(["/videos/c.mp4"]);
  });

  it("opens nothing after clear", async () => {
    backend.probeFile = () => Promise.resolve(media(2));
    renderLibrary();
    await add(["/videos/a.mp4"]);
    act(() => library().open("/videos/a.mp4"));

    act(() => library().clear());

    expect(library().opened).toBeNull();
  });
});

describe("LibraryProvider cover", () => {
  const FILM = "/videos/Film (2020).mkv";
  const FILM_COVER = "/videos/cover.jpg";
  const HOLIDAY = "/holiday/Holiday.mov";
  const HOLIDAY_COVER = "/holiday/cover.webp";
  const SONG = "/music/song.m4a";
  const ALBUM = "/albums/album.m4a";
  const NOTES = "/videos/notes.txt";
  const THUMBS = "/cache/thumbs/0123456789abcdef";
  const SMALL_COVER = "/cache/thumbs/fedcba9876543210/cover.jpg";

  function entry(path: string) {
    const found = library().entries.find((candidate) => candidate.path === path);
    if (found === undefined) throw new Error(`${path} is not listed`);
    return found;
  }

  function askedPaths() {
    return calls("find_cover").map(([, args]) => (args as { path: string }).path);
  }

  /** Answers `find_cover` with a promise per call that the test settles; records them in order. */
  function holdCovers() {
    const held: { path: string; answer: Pending }[] = [];
    backend.findCover = (path) => {
      const answer = pending();
      held.push({ path, answer });
      return answer.promise;
    };
    return {
      /**
       * Settles the oldest unsettled lookup of `path` with `found`, and lets the provider react.
       * A path removed and added again can have two.
       */
      async resolve(path: string, found: string | null) {
        const lookup = held.find(
          (candidate) => candidate.path === path && !candidate.answer.settled,
        );
        if (lookup === undefined) throw new Error(`no unsettled cover lookup of ${path}`);
        lookup.answer.resolve(found);
        await settle();
      },
      /** Rejects the oldest unsettled lookup of `path` with `error`, and lets the provider react. */
      async reject(path: string, error: unknown) {
        const lookup = held.find(
          (candidate) => candidate.path === path && !candidate.answer.settled,
        );
        if (lookup === undefined) throw new Error(`no unsettled cover lookup of ${path}`);
        lookup.answer.reject(error);
        await settle();
      },
    };
  }

  /** Delivers thumbnails of `path` as the backend would. */
  function thumbnailsReady(path: string) {
    emit("thumbnails://ready", {
      path,
      poster: `${THUMBS}/poster.jpg`,
      strip: [`${THUMBS}/strip-00.jpg`],
    });
  }

  const THUMBNAILS = {
    poster: asset(`${THUMBS}/poster.jpg`),
    strip: [asset(`${THUMBS}/strip-00.jpg`)],
  };

  it("asks for the cover once after a file was read, whatever it holds, but not for an unreadable file", async () => {
    const probes = holdProbes();
    renderLibrary();
    await add([FILM, SONG, ALBUM, NOTES]);

    expect(calls("find_cover")).toEqual([]);

    await probes.resolve(FILM, film(60));

    expect(calls("find_cover")).toEqual([["find_cover", { path: FILM }]]);

    await probes.resolve(SONG, AUDIO_ONLY);
    await probes.resolve(ALBUM, AUDIO_WITH_COVER);
    probes.held.find((probe) => probe.path === NOTES)!.answer.reject(UNREADABLE);
    await settle();

    expect(statuses()).toEqual([
      [FILM, "ready"],
      [SONG, "ready"],
      [ALBUM, "ready"],
      [NOTES, "failed"],
    ]);
    expect(calls("find_cover")).toEqual([
      ["find_cover", { path: FILM }],
      ["find_cover", { path: SONG }],
      ["find_cover", { path: ALBUM }],
    ]);
  });

  it("sets a found cover as its asset URL and file name, and leaves a file without one at null", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    backend.findCover = (path) => Promise.resolve(path === FILM ? FILM_COVER : null);
    renderLibrary();

    await add([FILM, HOLIDAY]);

    expect(entry(FILM).cover).toEqual({ url: asset(FILM_COVER), name: "cover.jpg" });
    expect(entry(HOLIDAY).cover).toBeNull();
  });

  it("asks once for all files of a folder, and every one gets the cover and its small copy", async () => {
    const files = ["/videos/a.mkv", "/videos/b.mkv", "/videos/c.mkv"];
    const below = "/videos/extras/d.mkv";
    const windows = ["C:\\Videos\\e.mkv", "C:\\Videos\\f.mkv"];
    const cover = { url: asset(FILM_COVER), name: "cover.jpg", smallUrl: asset(SMALL_COVER) };
    backend.probeFile = () => Promise.resolve(film(60));
    backend.findCover = (path) => Promise.resolve(path === files[0] ? FILM_COVER : null);
    backend.smallCover = () => Promise.resolve(SMALL_COVER);
    renderLibrary();

    await add([...files, below, ...windows]);

    expect(askedPaths()).toEqual([files[0], below, windows[0]]);
    expect(calls("small_cover")).toEqual([["small_cover", { path: files[0] }]]);
    expect(files.map((path) => entry(path).cover)).toEqual([cover, cover, cover]);

    const later = "/videos/z.mkv";
    await add([later]);

    expect(askedPaths()).toHaveLength(3);
    expect(entry(later).cover).toEqual(cover);
  });

  it("asks again for a folder whose file was removed, and for every folder after a clear", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    renderLibrary();
    await add([FILM, HOLIDAY]);

    act(() => library().remove(FILM));
    await add([FILM]);

    expect(askedPaths()).toEqual([FILM, HOLIDAY, FILM]);

    act(() => library().clear());
    await add([FILM, HOLIDAY]);

    expect(askedPaths()).toEqual([FILM, HOLIDAY, FILM, FILM, HOLIDAY]);
  });

  it("asks again for a folder whose lookup was rejected", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    backend.findCover = () => Promise.reject({ kind: "io", message: "No.", detail: null });
    renderLibrary();
    await add([FILM]);
    backend.findCover = () => Promise.resolve(FILM_COVER);

    await add(["/videos/later.mkv"]);

    expect(askedPaths()).toEqual([FILM, "/videos/later.mkv"]);
    expect(entry("/videos/later.mkv").cover?.name).toBe("cover.jpg");
  });

  it("has the cover before its small copy, and keeps it when there is none", async () => {
    const copies = { film: pending(), holiday: pending(), song: pending() };
    const of: Record<string, Pending> = {
      [FILM]: copies.film,
      [HOLIDAY]: copies.holiday,
      [SONG]: copies.song,
    };
    const cover = { url: asset(FILM_COVER), name: "cover.jpg" };
    backend.probeFile = () => Promise.resolve(film(60));
    backend.findCover = () => Promise.resolve(FILM_COVER);
    backend.smallCover = (path) => of[path]!.promise;
    renderLibrary();

    await add([FILM, HOLIDAY, SONG]);

    expect(entry(FILM).cover).toEqual(cover);

    copies.film.resolve(SMALL_COVER);
    copies.holiday.resolve(null);
    copies.song.reject({ kind: "ffmpeg_failed", message: "No picture.", detail: null });
    await settle();

    expect(entry(FILM).cover).toEqual({ ...cover, smallUrl: asset(SMALL_COVER) });
    expect(entry(HOLIDAY).cover).toEqual(cover);
    expect(entry(SONG).cover).toEqual(cover);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("changes nothing for the cover of a file removed while it was looked for", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    const covers = holdCovers();
    renderLibrary();
    await add([FILM, HOLIDAY]);
    // The premise: both lookups run.
    expect(askedPaths()).toEqual([FILM, HOLIDAY]);

    act(() => library().remove(FILM));
    const before = library().entries;
    await covers.resolve(FILM, FILM_COVER);

    expect(library().entries).toEqual(before);
  });

  it("drops the old cover answer for a file removed while it was looked for and added again", async () => {
    const probes = holdProbes();
    const covers = holdCovers();
    renderLibrary();
    await add([FILM]);
    await probes.resolve(FILM, film(60));

    act(() => library().remove(FILM));
    await add([FILM]);
    await probes.resolve(FILM, film(60));

    // The removed entry's lookup still runs; the new entry has one of its own.
    expect(askedPaths()).toEqual([FILM, FILM]);

    // The old answer: what was beside the file when it was first looked for.
    await covers.resolve(FILM, "/videos/cover.png");

    expect(entry(FILM).status).toBe("ready");
    expect(entry(FILM).cover).toBeNull();

    await covers.resolve(FILM, FILM_COVER);

    expect(entry(FILM).cover).toEqual({ url: asset(FILM_COVER), name: "cover.jpg" });
  });

  it("reports a rejected lookup in the error banner and keeps the entry ready without a cover", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    backend.findCover = () =>
      Promise.reject({
        kind: "io",
        message: "The folder of the file could not be read.",
        detail: "os error 13",
      });
    renderLibrary();

    await add([FILM]);

    expect(screen.getByRole("alert")).toHaveTextContent(
      "The folder of the file could not be read.",
    );
    expect(entry(FILM).status).toBe("ready");
    expect(entry(FILM).cover).toBeNull();
  });

  it("raises no alert for the rejected lookup of a file removed meanwhile, or of an earlier listing", async () => {
    const denied = (path: string) => ({
      kind: "io",
      message: `The folder of ${path} could not be read.`,
      detail: "os error 13",
    });
    backend.probeFile = () => Promise.resolve(film(60));
    const covers = holdCovers();
    renderLibrary();
    await add([FILM, HOLIDAY]);

    act(() => library().remove(FILM));
    act(() => library().remove(HOLIDAY));
    await add([HOLIDAY]);
    // The premise: Film's and Holiday's first lookups still run, and Holiday has a new one.
    expect(askedPaths()).toEqual([FILM, HOLIDAY, HOLIDAY]);

    await covers.reject(FILM, denied(FILM));

    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    // The oldest unsettled lookup of Holiday: the one of its first listing.
    await covers.reject(HOLIDAY, denied("the first Holiday"));

    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    await covers.reject(HOLIDAY, denied(HOLIDAY));

    expect(screen.getByRole("alert")).toHaveTextContent(
      `The folder of ${HOLIDAY} could not be read.`,
    );
  });

  it("requests thumbnails as before, and keeps cover and thumbnails whichever comes first", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    const covers = holdCovers();
    renderLibrary();
    await add([FILM, HOLIDAY]);

    // Asked for while both lookups are still unanswered.
    expect(calls("request_thumbnails")).toHaveLength(2);
    expect(calls("request_thumbnails")).toEqual(
      expect.arrayContaining([
        ["request_thumbnails", { path: FILM, duration: 60 }],
        ["request_thumbnails", { path: HOLIDAY, duration: 60 }],
      ]),
    );
    expect(askedPaths().sort()).toEqual([FILM, HOLIDAY].sort());

    // Film: the cover first, then the thumbnails. Holiday: the other way round.
    await covers.resolve(FILM, FILM_COVER);
    thumbnailsReady(FILM);
    thumbnailsReady(HOLIDAY);
    await covers.resolve(HOLIDAY, HOLIDAY_COVER);

    expect(entry(FILM).cover).toEqual({ url: asset(FILM_COVER), name: "cover.jpg" });
    expect(entry(FILM).thumbnails).toEqual(THUMBNAILS);
    expect(entry(HOLIDAY).cover).toEqual({ url: asset(HOLIDAY_COVER), name: "cover.webp" });
    expect(entry(HOLIDAY).thumbnails).toEqual(THUMBNAILS);
  });
});

describe("LibraryProvider assessment", () => {
  const FILM = "/videos/Film (2020).mkv";
  const HOLIDAY = "/holiday/Holiday.mov";
  const NOTES = "/videos/notes.txt";

  /** What `plan_export` answers for a plan of `kind` that says `reason`. */
  function preview(kind: ExportClass, reason: string): ExportPreview {
    return {
      plan: { class: kind, reason, streams: [], addSilence: false, estimate: 1, brokenBy: [] },
      target: "/videos/Film (2020).mp4",
    };
  }

  function assessmentOf(path: string) {
    const found = library().entries.find((candidate) => candidate.path === path);
    if (found === undefined) throw new Error(`${path} is not listed`);
    return found.assessment;
  }

  function plannedPaths() {
    return calls("plan_export").map(([, args]) => (args as { path: string }).path);
  }

  /** Answers `plan_export` with a promise per call that the test settles; records them in order. */
  function holdPlans() {
    const held: { path: string; answer: Pending }[] = [];
    backend.planExport = (args) => {
      const answer = pending();
      held.push({ path: args.path as string, answer });
      return answer.promise;
    };
    /** The oldest unsettled plan of `path`. A path removed and added again can have two. */
    const oldest = (path: string) => {
      const plan = held.find((candidate) => candidate.path === path && !candidate.answer.settled);
      if (plan === undefined) throw new Error(`no unsettled plan of ${path}`);
      return plan;
    };
    return {
      async resolve(path: string, value: ExportPreview) {
        oldest(path).answer.resolve(value);
        await settle();
      },
      async reject(path: string, error: unknown) {
        oldest(path).answer.reject(error);
        await settle();
      },
    };
  }

  it("plans at most PROBE_CONCURRENCY files at once, and the next when one answers", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    const plans = holdPlans();
    const paths = Array.from({ length: PROBE_CONCURRENCY + 2 }, (_, index) => `/v/${index}.mp4`);
    renderLibrary();
    await add(paths);
    await settle();
    // The premise: every file is read; the plans wait their turn.
    expect(statuses().every(([, status]) => status === "ready")).toBe(true);

    expect(plannedPaths()).toEqual(paths.slice(0, PROBE_CONCURRENCY));

    await plans.resolve(paths[0] ?? "", preview("remux", "Why."));

    expect(plannedPaths()).toEqual(paths.slice(0, PROBE_CONCURRENCY + 1));
  });

  it("has no assessment at first, nor once the file is read while its plan has not answered", async () => {
    const probes = holdProbes();
    holdPlans();
    renderLibrary();
    await add([FILM]);

    expect(assessmentOf(FILM)).toBeNull();

    await probes.resolve(FILM, film(60));

    expect(statuses()).toEqual([[FILM, "ready"]]);
    expect(assessmentOf(FILM)).toBeNull();
  });

  it("plans each file once with no choices once it is read, and not before", async () => {
    const probes = holdProbes();
    holdPlans();
    renderLibrary();
    await add([FILM, HOLIDAY]);

    expect(calls("plan_export")).toEqual([]);

    await probes.resolve(FILM, film(60));

    expect(calls("plan_export")).toEqual([["plan_export", { path: FILM, choices: {} }]]);

    await probes.resolve(HOLIDAY, AUDIO_ONLY);

    expect(calls("plan_export")).toEqual([
      ["plan_export", { path: FILM, choices: {} }],
      ["plan_export", { path: HOLIDAY, choices: {} }],
    ]);
  });

  it("takes the plan's class and reason as the assessment, and leaves the other entries without", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    const plans = holdPlans();
    renderLibrary();
    await add([FILM, HOLIDAY]);
    // The premise: both files are being planned.
    expect(plannedPaths()).toEqual([FILM, HOLIDAY]);

    await plans.resolve(FILM, preview("remux", "Media Player does not play Matroska files."));

    expect(assessmentOf(FILM)).toEqual({
      class: "remux",
      reason: "Media Player does not play Matroska files.",
    });
    expect(assessmentOf(HOLIDAY)).toBeNull();
  });

  it("says why a file cannot be converted when the plan is refused so, without an alert", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    const plans = holdPlans();
    renderLibrary();
    await add([FILM]);
    expect(plannedPaths()).toEqual([FILM]);

    await plans.reject(FILM, {
      kind: "cannot_convert",
      message: "The video is copy-protected (DRM) and cannot be converted.",
      detail: null,
    });

    expect(assessmentOf(FILM)).toEqual({
      cannot: "The video is copy-protected (DRM) and cannot be converted.",
    });
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("reports any other refusal in the error banner and keeps the assessment null", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    const plans = holdPlans();
    renderLibrary();
    await add([FILM]);
    expect(plannedPaths()).toEqual([FILM]);

    await plans.reject(FILM, {
      kind: "io",
      message: "The file could not be planned.",
      detail: "os error 5",
    });

    expect(screen.getByRole("alert")).toHaveTextContent("The file could not be planned.");
    expect(assessmentOf(FILM)).toBeNull();
  });

  it("never plans a file that could not be read", async () => {
    backend.probeFile = () => Promise.reject(UNREADABLE);
    holdPlans();
    renderLibrary();

    await add([NOTES]);

    expect(statuses()).toEqual([[NOTES, "failed"]]);
    expect(calls("plan_export")).toEqual([]);
    expect(assessmentOf(NOTES)).toBeNull();
  });

  it("drops the plan of a file removed meanwhile, and the old plan of one added again", async () => {
    backend.probeFile = () => Promise.resolve(film(60));
    const plans = holdPlans();
    renderLibrary();
    await add([FILM, HOLIDAY]);
    expect(plannedPaths()).toEqual([FILM, HOLIDAY]);

    act(() => library().remove(FILM));
    const before = library().entries;
    await plans.resolve(FILM, preview("remux", "Media Player does not play Matroska files."));

    expect(library().entries).toEqual(before);

    act(() => library().remove(HOLIDAY));
    await add([HOLIDAY]);
    // The removed listing's plan still runs; the new listing has one of its own.
    expect(plannedPaths()).toEqual([FILM, HOLIDAY, HOLIDAY]);

    await plans.resolve(HOLIDAY, preview("full_transcode", "The old answer."));

    expect(assessmentOf(HOLIDAY)).toBeNull();

    await plans.resolve(HOLIDAY, preview("audio_transcode", "The new answer."));

    expect(assessmentOf(HOLIDAY)).toEqual({ class: "audio_transcode", reason: "The new answer." });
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
