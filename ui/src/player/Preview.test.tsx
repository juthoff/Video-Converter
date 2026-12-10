/**
 * Scenarios and the attributes they check (Preview inside ErrorProvider with the banner; the
 * backend and Tauri's `listen` are faked, proxy events go to every handler still subscribed;
 * `./Player` is replaced by a stub that records its props and renders a region "Player"):
 *
 * Opening
 * 1. On mount the preview of the path is asked for once, and "Opening preview…" is shown while
 *    it is: arguments of `open_preview`, role `status` and its text, region "Player".
 * 2. A file the webview plays is shown in the Player from where it is, at the main video's frame
 *    rate (not the cover's) and the file's duration: Player props, `status` gone.
 * 3. A file without video is shown with no frame rate: Player props.
 * 4. A file whose proxy is in the cache is shown in the Player from the proxy: Player `src`.
 * 5. A failing `open_preview` is shown in an alert in the preview, not in the banner: number of
 *    alerts, its text, region "Player".
 *
 * Building a proxy
 * 6. A file whose proxy is still to be built shows the reason and an empty progress bar, and no
 *    Player: reason text, `progressbar` "Building preview" without `value`, region "Player".
 * 7. Progress for this file fills the bar; progress for another file is ignored: `value`, text.
 * 8. "Ready" for this file shows the Player over the proxy file and the bar goes; "ready" for
 *    another file is ignored: Player `src`, `progressbar`.
 * 9. "Failed" for this file is shown in an alert in the preview, not in the banner, and the bar
 *    goes: number of alerts, its text, `progressbar`, region "Player".
 * 10. Cancel cancels the build, says so, and "Build preview" asks for the preview again:
 *     arguments of `cancel_preview`, text, number and arguments of `open_preview` calls, bar.
 *
 * Leaving
 * 11. Unmounting while the proxy is built cancels it: arguments of `cancel_preview`.
 * 11a. Left while the file is still being opened, and the same file opened again: the late answer
 *     cancels with the ticket of the opening that was left, and the proxy still arrives at the
 *     new one: arguments of `cancel_preview`, bar, Player props.
 * 12. Unmounting a direct preview, one over a cached proxy, one whose proxy became ready, one
 *     that failed, or one already cancelled cancels nothing (more): calls to `cancel_preview`.
 * 13. The proxy events are listened to while mounted and no longer after: handlers subscribed
 *     per event.
 * 14. A new path starts over: the new file is asked for and shown, the old file's build is
 *     cancelled, and its events are ignored: arguments of `open_preview` and `cancel_preview`,
 *     Player `src`, `progressbar`.
 *
 * Subscribing before opening (`listen` can be held until the test lets it complete)
 * 15. `open_preview` is sent only once all three proxy events are subscribed, not while the
 *     first or the second subscription is still under way: calls to `listen`, calls to
 *     `open_preview` after each completes, handlers per event at the moment `open_preview` runs.
 * 16. Unmounted while still subscribing, the preview opens nothing, cancels nothing and keeps no
 *     subscription: calls to `listen`, `open_preview` and `cancel_preview`, handlers per event.
 * 17. A subscription that fails is shown in an alert in the preview, nothing is opened, and the
 *     part already subscribed is ended: alert text, number of alerts, calls to `open_preview`,
 *     handlers per event, region "Player".
 * 18. "Ready" that arrives before the answer to `open_preview` shows the Player over the proxy,
 *     and the late answer (proxy still to build) does not bring the bar back: Player props,
 *     region "Player", `progressbar`.
 *
 * StrictMode (effects run, are cleaned up and run again on mount)
 * 19. The file is opened once, no `cancel_preview` is sent for the proxy that is still wanted,
 *     there is one handler per event, and "ready" then shows the Player: arguments of
 *     `open_preview`, calls to `cancel_preview` before and after "ready", handlers per event,
 *     Player props.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MediaInfo, MediaStream, PreviewSource, Rational } from "../backend";
import { ErrorBanner, ErrorProvider } from "../errors";
import { Preview } from "./Preview";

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
  openPreview: (path: string): Promise<unknown> =>
    Promise.reject(new Error(`unexpected open_preview of ${path}`)),
}));

vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => true,
  invoke: vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === "open_preview") return backend.openPreview(args.path as string);
    if (command === "cancel_preview") return null;
    throw new Error(`unexpected command ${command}`);
  }),
  // What Tauri does on macOS and Linux.
  convertFileSrc: (path: string) => `asset://localhost/${encodeURIComponent(path)}`,
}));

/**
 * Tauri's event subscriptions: the handlers subscribed right now, by event name. While `held`
 * is set, every `listen` waits for the test to call the next function in `waiting`.
 */
const events = vi.hoisted(() => ({
  handlers: new Map<string, Set<(event: { event: string; id: number; payload: unknown }) => void>>(),
  held: false,
  waiting: [] as (() => void)[],
  /** An event whose `listen` fails with this message, as Tauri's would without its plugin. */
  refused: null as { event: string; message: string } | null,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(
    async (event: string, handler: (event: { event: string; id: number; payload: unknown }) => void) => {
      if (events.held) await new Promise<void>((resolve) => events.waiting.push(resolve));
      if (events.refused?.event === event) throw events.refused.message;
      const handlers = events.handlers.get(event) ?? new Set();
      handlers.add(handler);
      events.handlers.set(event, handlers);
      return () => {
        handlers.delete(handler);
      };
    },
  ),
}));

interface PlayerProps {
  src: string;
  frameRate: Rational | null;
  duration: number | null;
}

/** The props of every render of the stub Player, in order. */
const player = vi.hoisted(() => ({ renders: [] as PlayerProps[] }));

vi.mock("./Player", async () => {
  const { createElement } = await import("react");
  return {
    Player: (props: PlayerProps) => {
      player.renders.push(props);
      return createElement("section", { "aria-label": "Player", "data-src": props.src });
    },
  };
});

const FILM = "/Users/me/Movies/Film (2020).mkv";
const HOLIDAY = "/Users/me/Movies/Holiday.mp4";
const PROXY_FILE = "/cache/proxies/0123456789abcdef.mp4";
const AC3_TEXT = "This file's audio (AC-3) cannot be played here directly.";

function asset(path: string) {
  return `asset://localhost/${encodeURIComponent(path)}`;
}

function stream(index: number, kind: MediaStream["kind"], codec: string): MediaStream {
  return {
    index,
    kind,
    codec,
    profile: null,
    codecTag: null,
    language: null,
    title: null,
    duration: null,
    bitRate: null,
    dispositions: [],
    tags: [],
    encrypted: false,
    video: null,
    audio: null,
  };
}

const FILM_RATE: Rational = { num: 24000, den: 1001 };

/** A film whose cover comes first: a 25 fps MJPEG picture, which is no video to play. */
const MEDIA: MediaInfo = {
  container: "matroska,webm",
  containerName: null,
  duration: 6730.48,
  size: null,
  bitRate: null,
  streams: [
    {
      ...stream(0, "video", "mjpeg"),
      dispositions: ["attached_pic"],
      video: {
        width: 600,
        height: 600,
        pixelFormat: "yuvj420p",
        frameRate: { num: 25, den: 1 },
        bitDepth: 8,
        coverArt: true,
      },
    },
    {
      ...stream(1, "video", "h264"),
      video: {
        width: 1920,
        height: 1080,
        pixelFormat: "yuv420p",
        frameRate: FILM_RATE,
        bitDepth: 8,
        coverArt: false,
      },
    },
    {
      ...stream(2, "audio", "ac3"),
      audio: { channels: 6, channelLayout: "5.1(side)", sampleRate: 48000 },
    },
  ],
  tags: [],
  chapters: [],
  mp4Layout: null,
};

const SONG: MediaInfo = {
  ...MEDIA,
  container: "mov,mp4,m4a,3gp,3g2,mj2",
  duration: 180,
  streams: [
    {
      ...stream(0, "audio", "aac"),
      audio: { channels: 2, channelLayout: "stereo", sampleRate: 48000 },
    },
  ],
};

const AC3 = { kind: "audio", value: "ac3" } as const;
const DIRECT = (path: string): PreviewSource => ({ kind: "direct", path, reason: null, ticket: null });
const CACHED: PreviewSource = { kind: "proxy", path: PROXY_FILE, reason: AC3, ticket: null };
/** The answer for a file whose proxy is still to build, to the opening with this ticket. */
const toBuild = (ticket: number): PreviewSource => ({ kind: "proxy", path: null, reason: AC3, ticket });
const TICKET = 7;
const TO_BUILD = toBuild(TICKET);

/** The Player props of FILM played over `src`. */
function filmProps(src: string): PlayerProps {
  return { src, frameRate: FILM_RATE, duration: 6730.48 };
}

const FAILED = {
  kind: "ffmpeg_failed",
  message: "FFmpeg could not finish the work.",
  detail: "Conversion failed!",
};

function renderPreview(path = FILM, media = MEDIA) {
  const tree = (at: string, info: MediaInfo) => (
    <ErrorProvider>
      <ErrorBanner />
      <Preview path={at} media={info} />
    </ErrorProvider>
  );
  const rendered = render(tree(path, media));
  return {
    ...rendered,
    rerenderWith: (at: string, info: MediaInfo) => rendered.rerender(tree(at, info)),
  };
}

/** Lets every pending promise callback and the React updates they cause run. */
async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
}

/** Delivers a proxy event as the backend would, to every handler still subscribed. */
function emit(kind: "progress" | "ready" | "failed", payload: unknown) {
  const event = `proxy://${kind}`;
  act(() => {
    for (const handler of [...(events.handlers.get(event) ?? [])]) {
      handler({ event, id: 1, payload });
    }
  });
}

function calls(command: string) {
  return vi.mocked(invoke).mock.calls.filter(([name]) => name === command);
}

function playerRegion() {
  return screen.queryByRole("region", { name: "Player" });
}

function lastPlayerProps() {
  return player.renders.at(-1);
}

function bar() {
  return screen.queryByRole("progressbar", { name: "Building preview" });
}

/** Renders the preview of FILM with its proxy still to build, and waits for the bar. */
async function renderBuilding() {
  backend.openPreview = () => Promise.resolve(TO_BUILD);
  const rendered = renderPreview();
  await waitFor(() => expect(bar()).toBeInTheDocument());
  return rendered;
}

/** How many handlers each proxy event has right now: progress, ready, failed. */
function subscribed() {
  return ["progress", "ready", "failed"].map((kind) => events.handlers.get(`proxy://${kind}`)?.size ?? 0);
}

/** Lets the `listen` that waits longest complete, and what follows from it run. */
async function completeNextListen() {
  const next = events.waiting.shift();
  if (next === undefined) throw new Error("no listen is waiting");
  next();
  await settle();
}

beforeEach(() => {
  backend.openPreview = (path) => Promise.resolve(DIRECT(path));
  vi.mocked(invoke).mockClear();
  vi.mocked(listen).mockClear();
  events.handlers.clear();
  events.held = false;
  events.waiting = [];
  events.refused = null;
  player.renders = [];
});

describe("Preview subscribing before opening", () => {
  it("opens the file only once all three proxy events are subscribed", async () => {
    events.held = true;
    let subscribedWhenOpened: number[] | null = null;
    backend.openPreview = (path) => {
      subscribedWhenOpened = subscribed();
      return Promise.resolve(DIRECT(path));
    };

    renderPreview();
    await settle();

    expect(vi.mocked(listen)).toHaveBeenCalledTimes(1);
    expect(calls("open_preview")).toEqual([]);

    await completeNextListen();

    expect(vi.mocked(listen)).toHaveBeenCalledTimes(2);
    expect(calls("open_preview")).toEqual([]);

    await completeNextListen();

    expect(vi.mocked(listen)).toHaveBeenCalledTimes(3);
    expect(calls("open_preview")).toEqual([]);

    await completeNextListen();

    expect(calls("open_preview")).toEqual([["open_preview", { path: FILM }]]);
    expect(subscribedWhenOpened).toEqual([1, 1, 1]);
    await waitFor(() => expect(playerRegion()).toBeInTheDocument());
  });

  it("opens nothing, cancels nothing and keeps no subscription when unmounted while subscribing", async () => {
    events.held = true;
    const { unmount } = renderPreview();
    await settle();

    unmount();
    await completeNextListen();
    await completeNextListen();
    await completeNextListen();

    expect(vi.mocked(listen)).toHaveBeenCalledTimes(3);
    expect(calls("open_preview")).toEqual([]);
    expect(calls("cancel_preview")).toEqual([]);
    expect(subscribed()).toEqual([0, 0, 0]);
  });

  it("shows a failing subscription in its own alert and opens nothing", async () => {
    events.refused = { event: "proxy://ready", message: "The event plugin is missing." };

    renderPreview();

    await waitFor(() =>
      expect(screen.getByRole("alert")).toHaveTextContent("The event plugin is missing."),
    );
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(calls("open_preview")).toEqual([]);
    expect(subscribed()).toEqual([0, 0, 0]);
    expect(playerRegion()).not.toBeInTheDocument();
  });

  it("plays the proxy when ready arrives before the answer to open_preview", async () => {
    const opening = pending();
    backend.openPreview = () => opening.promise;
    renderPreview();
    await waitFor(() => expect(calls("open_preview")).toHaveLength(1));

    emit("ready", { path: FILM, file: PROXY_FILE });
    await act(async () => opening.resolve(TO_BUILD));

    expect(lastPlayerProps()).toEqual(filmProps(asset(PROXY_FILE)));
    expect(playerRegion()).toBeInTheDocument();
    expect(bar()).not.toBeInTheDocument();
  });
});

describe("Preview in StrictMode", () => {
  it("opens the file once, cancels nothing while the proxy is wanted, and plays it once ready", async () => {
    backend.openPreview = () => Promise.resolve(TO_BUILD);

    render(
      <StrictMode>
        <ErrorProvider>
          <ErrorBanner />
          <Preview path={FILM} media={MEDIA} />
        </ErrorProvider>
      </StrictMode>,
    );
    await waitFor(() => expect(bar()).toBeInTheDocument());
    await settle();

    expect(calls("open_preview")).toEqual([["open_preview", { path: FILM }]]);
    expect(calls("cancel_preview")).toEqual([]);
    expect(subscribed()).toEqual([1, 1, 1]);

    emit("ready", { path: FILM, file: PROXY_FILE });

    await waitFor(() => expect(playerRegion()).toBeInTheDocument());
    expect(lastPlayerProps()).toEqual(filmProps(asset(PROXY_FILE)));
    expect(calls("cancel_preview")).toEqual([]);
  });
});

describe("Preview opening", () => {
  it("asks for the preview once and says it is opening while it waits", async () => {
    const opening = pending();
    backend.openPreview = () => opening.promise;

    renderPreview();
    await settle();

    expect(calls("open_preview")).toEqual([["open_preview", { path: FILM }]]);
    expect(screen.getByRole("status")).toHaveTextContent("Opening preview…");
    expect(playerRegion()).not.toBeInTheDocument();
  });

  it("plays a direct file from where it is, at the main video's rate and the file's duration", async () => {
    renderPreview();

    await waitFor(() => expect(playerRegion()).toBeInTheDocument());

    expect(lastPlayerProps()).toEqual(filmProps(asset(FILM)));
    expect(screen.queryByText("Opening preview…")).not.toBeInTheDocument();
  });

  it("gives the Player no frame rate for a file without video", async () => {
    renderPreview(HOLIDAY, SONG);

    await waitFor(() => expect(playerRegion()).toBeInTheDocument());

    expect(lastPlayerProps()).toEqual({ src: asset(HOLIDAY), frameRate: null, duration: 180 });
  });

  it("plays the proxy that is in the cache", async () => {
    backend.openPreview = () => Promise.resolve(CACHED);

    renderPreview();

    await waitFor(() => expect(playerRegion()).toBeInTheDocument());
    expect(lastPlayerProps()).toEqual(filmProps(asset(PROXY_FILE)));
    expect(bar()).not.toBeInTheDocument();
  });

  it("shows a failing open_preview in its own alert, not in the banner", async () => {
    backend.openPreview = () =>
      Promise.reject({ kind: "ffmpeg_not_found", message: "FFmpeg was not found.", detail: null });

    renderPreview();

    await waitFor(() =>
      expect(screen.getByRole("alert")).toHaveTextContent("FFmpeg was not found."),
    );
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(within(screen.getByRole("alert")).queryByRole("button", { name: "Dismiss" })).toBeNull();
    expect(playerRegion()).not.toBeInTheDocument();
  });
});

describe("Preview building a proxy", () => {
  it("shows the reason and an empty bar, and no Player", async () => {
    await renderBuilding();

    expect(screen.getByText(AC3_TEXT)).toBeInTheDocument();
    expect(bar()).not.toHaveAttribute("value");
    expect(playerRegion()).not.toBeInTheDocument();
  });

  it("fills the bar with progress for this file and ignores progress for another", async () => {
    await renderBuilding();

    emit("progress", { path: FILM, fraction: 0.42 });

    expect(bar()).toHaveAttribute("value", "0.42");
    expect(screen.getByText("42 %")).toBeInTheDocument();

    emit("progress", { path: HOLIDAY, fraction: 0.9 });

    expect(bar()).toHaveAttribute("value", "0.42");
    expect(screen.queryByText("90 %")).not.toBeInTheDocument();
  });

  it("plays the proxy once it is ready, and ignores ready for another file", async () => {
    await renderBuilding();

    emit("ready", { path: HOLIDAY, file: "/cache/proxies/fedcba9876543210.mp4" });

    expect(bar()).toBeInTheDocument();
    expect(playerRegion()).not.toBeInTheDocument();

    emit("ready", { path: FILM, file: PROXY_FILE });

    await waitFor(() => expect(playerRegion()).toBeInTheDocument());
    expect(lastPlayerProps()).toEqual(filmProps(asset(PROXY_FILE)));
    expect(bar()).not.toBeInTheDocument();
  });

  it("shows a failed build in its own alert, not in the banner", async () => {
    await renderBuilding();

    emit("failed", { path: FILM, error: FAILED });

    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent(FAILED.message));
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(within(screen.getByRole("alert")).queryByRole("button", { name: "Dismiss" })).toBeNull();
    expect(bar()).not.toBeInTheDocument();
    expect(playerRegion()).not.toBeInTheDocument();
  });

  it("cancels with Cancel, says so, and builds again with Build preview", async () => {
    await renderBuilding();

    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));

    expect(calls("cancel_preview")).toEqual([["cancel_preview", { path: FILM, ticket: TICKET }]]);
    expect(await screen.findByText("Preview cancelled.")).toBeInTheDocument();
    expect(bar()).not.toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "Build preview" }));

    expect(calls("open_preview")).toEqual([
      ["open_preview", { path: FILM }],
      ["open_preview", { path: FILM }],
    ]);
    await waitFor(() => expect(bar()).toBeInTheDocument());
    expect(screen.queryByText("Preview cancelled.")).not.toBeInTheDocument();
  });
});

describe("Preview leaving", () => {
  it("cancels the build when it is unmounted while the proxy is built", async () => {
    const { unmount } = await renderBuilding();

    unmount();
    await settle();

    expect(calls("cancel_preview")).toEqual([["cancel_preview", { path: FILM, ticket: TICKET }]]);
  });

  it("cancels its own opening and not a newer one of the same file", async () => {
    const left = pending();
    const opened = pending();
    const answers = [left.promise, opened.promise];
    backend.openPreview = () => answers.shift() ?? Promise.reject(new Error("a third opening"));
    const { unmount } = renderPreview();
    await waitFor(() => expect(calls("open_preview")).toHaveLength(1));
    unmount();
    renderPreview();
    await waitFor(() => expect(calls("open_preview")).toHaveLength(2));

    await act(async () => {
      left.resolve(toBuild(1));
      opened.resolve(toBuild(2));
    });
    await settle();

    expect(calls("cancel_preview")).toEqual([["cancel_preview", { path: FILM, ticket: 1 }]]);
    expect(bar()).toBeInTheDocument();

    emit("ready", { path: FILM, file: PROXY_FILE });

    expect(lastPlayerProps()).toEqual(filmProps(asset(PROXY_FILE)));
    expect(playerRegion()).toBeInTheDocument();
  });

  it.each([
    ["a direct preview", async () => {
      backend.openPreview = (path: string) => Promise.resolve(DIRECT(path));
      const rendered = renderPreview();
      await waitFor(() => expect(playerRegion()).toBeInTheDocument());
      return { rendered, cancels: 0 };
    }],
    ["a preview over a cached proxy", async () => {
      backend.openPreview = () => Promise.resolve(CACHED);
      const rendered = renderPreview();
      await waitFor(() => expect(playerRegion()).toBeInTheDocument());
      return { rendered, cancels: 0 };
    }],
    ["a preview whose proxy became ready", async () => {
      const rendered = await renderBuilding();
      emit("ready", { path: FILM, file: PROXY_FILE });
      await waitFor(() => expect(playerRegion()).toBeInTheDocument());
      return { rendered, cancels: 0 };
    }],
    ["a preview whose build failed", async () => {
      const rendered = await renderBuilding();
      emit("failed", { path: FILM, error: FAILED });
      await waitFor(() => expect(screen.getByRole("alert")).toBeInTheDocument());
      return { rendered, cancels: 0 };
    }],
    ["a preview already cancelled", async () => {
      const rendered = await renderBuilding();
      await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
      await screen.findByText("Preview cancelled.");
      return { rendered, cancels: 1 };
    }],
  ])("cancels nothing more when %s is unmounted", async (_name, arrange) => {
    const { rendered, cancels } = await arrange();

    rendered.unmount();
    await settle();

    expect(calls("cancel_preview")).toHaveLength(cancels);
  });

  it("listens to the proxy events while mounted and no longer after", async () => {
    const { unmount } = await renderBuilding();
    for (const kind of ["progress", "ready", "failed"]) {
      expect(events.handlers.get(`proxy://${kind}`)?.size).toBe(1);
    }

    unmount();
    await settle();

    for (const kind of ["progress", "ready", "failed"]) {
      expect(events.handlers.get(`proxy://${kind}`)?.size ?? 0).toBe(0);
    }
  });

  it("starts over for a new path, cancelling the old build and ignoring its events", async () => {
    const { rerenderWith } = await renderBuilding();
    backend.openPreview = (path) => Promise.resolve(DIRECT(path));

    rerenderWith(HOLIDAY, SONG);
    await waitFor(() => expect(playerRegion()).toBeInTheDocument());

    expect(calls("open_preview")).toEqual([
      ["open_preview", { path: FILM }],
      ["open_preview", { path: HOLIDAY }],
    ]);
    expect(calls("cancel_preview")).toEqual([["cancel_preview", { path: FILM, ticket: TICKET }]]);
    expect(lastPlayerProps()?.src).toBe(asset(HOLIDAY));

    emit("failed", { path: FILM, error: FAILED });
    emit("ready", { path: FILM, file: PROXY_FILE });
    await settle();

    expect(lastPlayerProps()?.src).toBe(asset(HOLIDAY));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
});
