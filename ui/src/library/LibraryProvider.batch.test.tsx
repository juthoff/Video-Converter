/**
 * Scenarios and the attributes they check (the LibraryProvider inside ErrorProvider, with the
 * backend, Tauri's `listen` and the browser's animation frames faked; a probe component records
 * each `entries` array it is rendered with):
 *
 * What was found out about files (probe results, covers, thumbnails) changes `entries` only at
 * the next animation frame, so that thousands of answers are not thousands of renders. No frame
 * runs here unless the test runs it.
 *
 * One frame, many answers
 * 1. The answers of three files, one of them a failure, show at the frame and not before, all
 *    in one new list: identity of `entries`, every entry's `status`, number of lists rendered.
 * 2. One frame is asked for while one is pending, and a new one for the first answer after it:
 *    number of frames asked for.
 * 3. The probe result, the cover and the thumbnails of one file all show at the same frame,
 *    while the cover and the thumbnails were asked for without one: identity of `entries`,
 *    arguments of `find_cover` and `request_thumbnails`, the entry's `status`, `media`, `cover`
 *    and `thumbnails`, number of lists rendered.
 * 4. Entries without an answer keep their object: identity of each entry.
 * 5. In StrictMode (React runs effects and state updates twice in development) the answers show
 *    at the frame too: every entry's `status`.
 *
 * Without a frame (a window in the background gets none)
 * 6. All of 20 files are read, 4 at a time, and none shows its answer: paths of the `probe_file`
 *    calls, highest number of unsettled calls, every entry's `status`, number of frames asked
 *    for.
 * 7. `select`, `add`, `remove` and `clear` take effect at once while an answer waits for its
 *    frame, and do not show that answer: `selected`, every entry's `status`.
 *
 * Files that go before the frame
 * 8. A removed file does not come back at the frame, and the others get their answers: every
 *    entry's `status`.
 * 9. Nor does any file after `clear`: `entries`.
 * 10. A file removed and added again is "probing" after the frame, without anything the first
 *     listing's answers held: the entry's `status`, `media`, `cover`, `thumbnails` and
 *     `assessment` (null, issue #20).
 * 11. When the second listing's answer also comes before the frame, only that one shows: the
 *     entry's `status`, `media`, `cover`, `thumbnails` and `assessment`.
 *
 * Unmounting
 * 12. Unmounting while a frame is pending cancels it: frames pending.
 */
import { invoke } from "@tauri-apps/api/core";
import { act, render } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MediaInfo } from "../backend";
import { ErrorBanner, ErrorProvider } from "../errors";
import { type Library, type LibraryEntry, LibraryProvider, useLibrary } from "./LibraryProvider";

/** A promise the test settles by hand, to observe what happens while a command runs. */
function pending() {
  let resolve!: (value: unknown) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<unknown>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

/** What the fake backend answers; each test may replace it. */
const backend = vi.hoisted(() => ({
  probeFile: (path: string): Promise<unknown> =>
    Promise.reject(new Error(`unexpected probe of ${path}`)),
  /** The cover found beside the file at `path`: none. */
  findCover: (() => Promise.resolve(null)) as (path: string) => Promise<unknown>,
}));

vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => true,
  invoke: vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === "expand_paths") {
      return {
        files: args.paths,
        leftOut: null,
        skippedDeep: false,
        maxFiles: 10000,
        maxDepth: 16,
        unreadable: 0,
      };
    }
    if (command === "probe_file") return backend.probeFile(args.path as string);
    if (command === "find_cover") return backend.findCover(args.path as string);
    // Thumbnails are asked for and cancelled without an answer; they arrive as events.
    if (command === "request_thumbnails" || command === "cancel_thumbnails") return null;
    // The library's assessment of a read file (issue #20): never answered here.
    if (command === "plan_export") return new Promise(() => undefined);
    throw new Error(`unexpected command ${command}`);
  }),
  // What Tauri does on macOS and Linux.
  convertFileSrc: (path: string) => `asset://localhost/${encodeURIComponent(path)}`,
}));

/** Tauri's event subscriptions: the handlers subscribed right now, by event name. */
const events = vi.hoisted(() => ({
  handlers: new Map<string, Set<(event: { event: string; id: number; payload: unknown }) => void>>(),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(
    async (event: string, handler: (event: { event: string; id: number; payload: unknown }) => void) => {
      const handlers = events.handlers.get(event) ?? new Set();
      handlers.add(handler);
      events.handlers.set(event, handlers);
      return () => {
        handlers.delete(handler);
      };
    },
  ),
}));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: vi.fn() }),
}));

/** The browser's animation frames, driven by hand: `runFrame` runs the ones asked for. */
const frames = {
  /** How many were asked for so far. */
  asked: 0,
  /** The callbacks that have neither run nor been cancelled, by the id they were given. */
  pending: new Map<number, FrameRequestCallback>(),
};

/** Runs the pending animation frame, as the browser does before it paints. */
function runFrame() {
  const callbacks = [...frames.pending.values()];
  frames.pending.clear();
  act(() => {
    for (const callback of callbacks) callback(performance.now());
  });
}

const A = "/videos/a.mp4";
const B = "/videos/b.mp4";
const C = "/videos/c.mp4";
const THUMBS = "/cache/thumbs/0123456789abcdef";

const UNREADABLE = {
  kind: "media_unreadable",
  message: "c.mp4 is not a video or audio file that Video Converter can read.",
  detail: null,
};

/** A film of `duration` seconds, by which the tests tell one answer from another. */
function film(duration: number): MediaInfo {
  return {
    container: "mov,mp4,m4a,3gp,3g2,mj2",
    containerName: null,
    duration,
    size: null,
    bitRate: null,
    streams: [
      {
        index: 0,
        kind: "video",
        codec: "h264",
        profile: null,
        codecTag: null,
        language: null,
        title: null,
        duration: null,
        bitRate: null,
        dispositions: [],
        tags: [],
        encrypted: false,
        video: {
          width: 1920,
          height: 1080,
          pixelFormat: "yuv420p",
          frameRate: { num: 25, den: 1 },
          bitDepth: 8,
          coverArt: false,
        },
        audio: null,
      },
    ],
    tags: [],
    chapters: [],
    mp4Layout: null,
  };
}

function asset(path: string) {
  return `asset://localhost/${encodeURIComponent(path)}`;
}

/** The library as the probe component saw it on its latest render. */
let latest: Library | null = null;

/** Every `entries` array the probe component was rendered with, each once, in order. */
let lists: LibraryEntry[][] = [];

function LibraryProbe() {
  const current = useLibrary();
  latest = current;
  if (lists.at(-1) !== current.entries) lists.push(current.entries);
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

/** Lets every pending promise callback and the React updates they cause run. No frame runs. */
async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
}

/** Adds the files and lets the reading of them begin. */
async function add(paths: string[]) {
  await act(async () => {
    await library().add(paths);
  });
  await settle();
}

function calls(command: string) {
  return vi
    .mocked(invoke)
    .mock.calls.filter(([name]) => name === command)
    .map(([, args]) => args);
}

function statuses() {
  return library().entries.map((entry) => [entry.path, entry.status]);
}

function entry(path: string) {
  const found = library().entries.find((candidate) => candidate.path === path);
  if (found === undefined) throw new Error(`${path} is not listed`);
  return found;
}

/**
 * Answers `probe_file` with a promise per call that the test settles. `answer` and `fail` settle
 * the oldest unsettled one of a path, and let the provider react.
 */
function holdProbes() {
  const held: { path: string; resolve: (value: unknown) => void; reject: (reason: unknown) => void }[] =
    [];
  let mostUnsettled = 0;
  backend.probeFile = (path) => {
    const { promise, resolve, reject } = pending();
    held.push({ path, resolve, reject });
    mostUnsettled = Math.max(mostUnsettled, held.length);
    return promise;
  };
  function take(path: string) {
    const index = held.findIndex((probe) => probe.path === path);
    const [probe] = index === -1 ? [] : held.splice(index, 1);
    if (probe === undefined) throw new Error(`no unsettled probe of ${path}`);
    return probe;
  }
  return {
    mostUnsettled: () => mostUnsettled,
    async answer(path: string, media: MediaInfo = film(60)) {
      take(path).resolve(media);
      await settle();
    },
    async fail(path: string) {
      take(path).reject(UNREADABLE);
      await settle();
    },
  };
}

/** Delivers the thumbnails of `path` as the backend would. */
function thumbnailsReady(path: string) {
  act(() => {
    for (const handler of [...(events.handlers.get("thumbnails://ready") ?? [])]) {
      handler({
        event: "thumbnails://ready",
        id: 1,
        payload: { path, poster: `${THUMBS}/poster.jpg`, strip: [`${THUMBS}/strip-00.jpg`] },
      });
    }
  });
}

const THUMBNAILS = {
  poster: asset(`${THUMBS}/poster.jpg`),
  strip: [asset(`${THUMBS}/strip-00.jpg`)],
};

beforeEach(() => {
  latest = null;
  lists = [];
  backend.findCover = () => Promise.resolve(null);
  events.handlers.clear();
  vi.mocked(invoke).mockClear();
  frames.asked = 0;
  frames.pending.clear();
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
    frames.asked += 1;
    frames.pending.set(frames.asked, callback);
    return frames.asked;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => {
    frames.pending.delete(id);
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("LibraryProvider at an animation frame", () => {
  it("shows all answers that came since the last frame, in one new list", async () => {
    const probes = holdProbes();
    renderLibrary();
    await add([A, B, C]);
    const before = library().entries;

    await probes.answer(A);
    await probes.answer(B);
    await probes.fail(C);

    // The same list, not one that looks the same: nothing that shows it renders again.
    expect(library().entries).toBe(before);
    expect(statuses()).toEqual([
      [A, "probing"],
      [B, "probing"],
      [C, "probing"],
    ]);
    lists = [before];

    runFrame();

    expect(statuses()).toEqual([
      [A, "ready"],
      [B, "ready"],
      [C, "failed"],
    ]);
    expect(entry(C).error).toEqual(UNREADABLE);
    expect(lists).toHaveLength(2);
  });

  it("is asked for once while one is pending, and again for the first answer after it", async () => {
    const probes = holdProbes();
    renderLibrary();
    await add([A, B, C]);

    expect(frames.asked).toBe(0);

    await probes.answer(A);
    await probes.answer(B);

    expect(frames.asked).toBe(1);

    runFrame();

    expect(frames.asked).toBe(1);

    await probes.answer(C);

    expect(frames.asked).toBe(2);
    expect(statuses()[2]).toEqual([C, "probing"]);

    runFrame();

    expect(statuses()[2]).toEqual([C, "ready"]);
  });

  it("shows a file's probe result, cover and thumbnails together when all came before it", async () => {
    const probes = holdProbes();
    backend.findCover = () => Promise.resolve("/videos/cover.jpg");
    renderLibrary();
    await add([A]);
    const before = library().entries;

    await probes.answer(A, film(60));

    // What follows on a probe's answer does not wait for the frame that shows it.
    expect(calls("find_cover")).toEqual([{ path: A }]);
    expect(calls("request_thumbnails")).toEqual([{ path: A, duration: 60 }]);

    thumbnailsReady(A);
    await settle();

    expect(library().entries).toBe(before);
    lists = [before];

    runFrame();

    expect(entry(A)).toEqual({
      path: A,
      name: "a.mp4",
      status: "ready",
      media: film(60),
      error: null,
      cover: { url: asset("/videos/cover.jpg"), name: "cover.jpg" },
      thumbnails: THUMBNAILS,
      // This fake never answers `plan_export`.
      assessment: null,
    });
    expect(lists).toHaveLength(2);
  });

  it("leaves the entries without an answer as they were", async () => {
    const probes = holdProbes();
    renderLibrary();
    await add([A, B, C]);
    await probes.answer(A);
    runFrame();
    const [a, b, c] = library().entries;

    await probes.answer(B);

    expect(entry(B)).toBe(b);

    runFrame();

    expect(entry(A)).toBe(a);
    expect(entry(B)).not.toBe(b);
    expect(entry(C)).toBe(c);
  });

  it("shows the answers in StrictMode, too", async () => {
    const probes = holdProbes();
    renderLibrary({ strict: true });
    await add([A, B]);
    await probes.answer(A);
    await probes.answer(B);
    expect(statuses()).toEqual([
      [A, "probing"],
      [B, "probing"],
    ]);

    runFrame();

    expect(statuses()).toEqual([
      [A, "ready"],
      [B, "ready"],
    ]);
  });
});

describe("LibraryProvider without an animation frame", () => {
  it("reads all files, 4 at a time", async () => {
    const files = Array.from({ length: 20 }, (_, index) => `/videos/${index + 1}.mp4`);
    const probes = holdProbes();
    renderLibrary();
    await add(files);

    for (const path of files) await probes.answer(path);

    expect(calls("probe_file")).toEqual(files.map((path) => ({ path })));
    expect(probes.mostUnsettled()).toBe(4);
    expect(statuses()).toEqual(files.map((path) => [path, "probing"]));
    expect(frames.asked).toBe(1);
  });

  it("selects, adds, removes and clears at once, without showing an answer that waits", async () => {
    const probes = holdProbes();
    renderLibrary();
    await add([A, B]);
    await probes.answer(A);
    // The premise: an answer waits for its frame.
    expect(frames.pending.size).toBe(1);

    act(() => library().select(A));
    expect(library().selected).toBe(A);

    await add([C]);
    expect(statuses()).toEqual([
      [A, "probing"],
      [B, "probing"],
      [C, "probing"],
    ]);

    act(() => library().remove(B));
    expect(statuses()).toEqual([
      [A, "probing"],
      [C, "probing"],
    ]);

    act(() => library().clear());
    expect(library().entries).toEqual([]);
    expect(library().selected).toBeNull();
  });
});

describe("LibraryProvider files gone before the animation frame", () => {
  it("does not bring a removed file back", async () => {
    const probes = holdProbes();
    renderLibrary();
    await add([A, B]);
    await probes.answer(A);
    await probes.answer(B);
    // The premise: the answers wait for their frame.
    expect(frames.pending.size).toBe(1);

    act(() => library().remove(A));
    runFrame();

    expect(statuses()).toEqual([[B, "ready"]]);
  });

  it("brings no file back after clear", async () => {
    const probes = holdProbes();
    renderLibrary();
    await add([A, B]);
    await probes.answer(A);
    // The premise: the answer waits for its frame.
    expect(frames.pending.size).toBe(1);

    act(() => library().clear());
    runFrame();

    expect(library().entries).toEqual([]);
  });

  /** Adds A and lets its probe, cover and thumbnails arrive; removes it and adds it again. */
  async function listTwice() {
    const probes = holdProbes();
    backend.findCover = () => Promise.resolve("/videos/cover.jpg");
    renderLibrary();
    await add([A]);
    await probes.answer(A, film(111));
    thumbnailsReady(A);
    await settle();
    // The premise: the answers wait for their frame.
    expect(frames.pending.size).toBe(1);

    // Nothing is found for the second listing but what its probe answers.
    backend.findCover = () => Promise.resolve(null);
    act(() => library().remove(A));
    await add([A]);
    return probes;
  }

  const NOTHING_FOUND = {
    status: "probing",
    media: null,
    error: null,
    cover: null,
    thumbnails: null,
    assessment: null,
  };

  it("shows a file that was removed and added again as being read, without its old answers", async () => {
    await listTwice();

    runFrame();

    expect(entry(A)).toEqual({ ...NOTHING_FOUND, path: A, name: "a.mp4" });
  });

  it("shows only the second listing's answer when that came before the frame as well", async () => {
    const probes = await listTwice();
    await probes.answer(A, film(222));
    // The premise: the second answer waits for its frame, too.
    expect(entry(A)).toEqual({ ...NOTHING_FOUND, path: A, name: "a.mp4" });

    runFrame();

    expect(entry(A)).toEqual({
      ...NOTHING_FOUND,
      path: A,
      name: "a.mp4",
      status: "ready",
      media: film(222),
    });
  });
});

describe("LibraryProvider unmounting before the animation frame", () => {
  it("cancels the frame", async () => {
    const probes = holdProbes();
    const { unmount } = renderLibrary();
    await add([A]);
    await probes.answer(A);
    // The premise: there is a frame to cancel.
    expect(frames.pending.size).toBe(1);

    unmount();

    expect(frames.pending.size).toBe(0);
  });
});
