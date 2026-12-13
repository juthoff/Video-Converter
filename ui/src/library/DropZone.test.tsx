/**
 * Scenarios and the attributes they check (Tauri's drag-and-drop subscription is faked; events
 * are delivered to every handler that is still subscribed):
 * 1. With a backend it subscribes once on mount; without one it does not subscribe: calls to
 *    `onDragDropEvent`.
 * 2. The overlay "Drop to add to the Library" (a status) shows from "enter" to the next "leave"
 *    or "drop", and "over" changes nothing: overlay text, its visibility, role `status`.
 * 3. A drop adds the dropped paths to the library and calls `onDropped` once: arguments of
 *    `expand_paths`, the library's entries, calls to `onDropped`.
 * 4. Unmounting unsubscribes: calls to the unlisten function, handlers still subscribed.
 * 5. A subscription that resolves only after unmount is unsubscribed as soon as it resolves:
 *    calls to the unlisten function, handlers still subscribed.
 * 6. In StrictMode one subscription stays, so a drop is handled once: handlers still
 *    subscribed, calls to `onDropped` and `expand_paths`.
 * 7. The status is in the document and empty before any drag (a live region that appeared with
 *    its text would not be announced), and the overlay text appears inside that same element on
 *    "enter": role `status`, its emptiness, element identity, overlay text inside it.
 * 8. After a re-render with a new `onDropped`, a drop calls the new one and not the old one,
 *    through the subscription made at mount: calls to `onDragDropEvent`, calls to each
 *    `onDropped`, arguments of `expand_paths`.
 */
import { invoke } from "@tauri-apps/api/core";
import { act, render, screen } from "@testing-library/react";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ErrorBanner, ErrorProvider } from "../errors";
import { DropZone } from "./DropZone";
import { LibraryProvider, useLibrary } from "./LibraryProvider";

const OVERLAY = "Drop to add to the Library";

/** What the fake backend answers; each test may replace it. */
const backend = vi.hoisted(() => ({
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
  /** The cover found beside the file at `path`: none. Unasked while files stay "probing". */
  findCover: (() => Promise.resolve(null)) as (path: string) => Promise<unknown>,
}));

/** The webview `getCurrentWebview()` returns. */
const webview = vi.hoisted(() => ({ onDragDropEvent: vi.fn() }));

vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => backend.isTauri,
  invoke: vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === "expand_paths") return backend.expandPaths(args.paths as string[]);
    // Reading the files is not this component's business; they stay "probing".
    if (command === "probe_file") return new Promise(() => undefined);
    if (command === "find_cover") return backend.findCover(args.path as string);
    // The library's assessment of a read file (issue #20): not this component's business.
    if (command === "plan_export") return new Promise(() => undefined);
    throw new Error(`unexpected command ${command}`);
  }),
  convertFileSrc: (path: string) => `asset://localhost/${encodeURIComponent(path)}`,
}));

// The library listens for thumbnails; none arrive in these tests.
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => undefined)),
}));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => webview,
}));

type TauriHandler = (event: { event: string; id: number; payload: unknown }) => void;

/** The handlers subscribed right now, and the unlisten function of every subscription. */
let subscribed: Set<TauriHandler>;
let unlistens: ReturnType<typeof vi.fn>[];

/** Subscribes `handler` and returns its unlisten function. */
function subscribe(handler: TauriHandler) {
  subscribed.add(handler);
  const unlisten = vi.fn(() => {
    subscribed.delete(handler);
  });
  unlistens.push(unlisten);
  return unlisten;
}

/** Delivers a drag-and-drop payload as Tauri would, to every handler still subscribed. */
function emit(payload: unknown) {
  act(() => {
    for (const handler of [...subscribed]) {
      handler({ event: "tauri://drag-drop", id: 1, payload });
    }
  });
}

const POSITION = { type: "Physical", x: 120, y: 80 };

/** Lets every pending promise callback and the React updates they cause run. */
async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
}

/** Lists the library's paths, to see what a drop added. */
function Entries() {
  const { entries } = useLibrary();
  return (
    <ul aria-label="Entries">
      {entries.map((entry) => (
        <li key={entry.path}>{entry.path}</li>
      ))}
    </ul>
  );
}

function tree(onDropped: () => void) {
  return (
    <ErrorProvider>
      <ErrorBanner />
      <LibraryProvider>
        <DropZone onDropped={onDropped} />
        <Entries />
      </LibraryProvider>
    </ErrorProvider>
  );
}

/** Asserts a text is not shown: either not rendered at all or rendered hidden. */
function expectNotShown(text: string) {
  const element = screen.queryByText(text);
  if (element !== null) expect(element).not.toBeVisible();
}

function expectOverlayShown() {
  const overlay = screen.getByText(OVERLAY);
  expect(overlay).toBeVisible();
  expect(overlay.closest('[role="status"]')).not.toBeNull();
}

function expandCalls() {
  return vi.mocked(invoke).mock.calls.filter(([command]) => command === "expand_paths");
}

function entryPaths() {
  return Array.from(screen.getByRole("list", { name: "Entries" }).children).map(
    (item) => item.textContent,
  );
}

beforeEach(() => {
  backend.isTauri = true;
  backend.expandPaths = (paths) =>
    Promise.resolve({
      files: paths,
      leftOut: null,
      skippedDeep: false,
      maxFiles: 10000,
      maxDepth: 16,
      unreadable: 0,
    });
  backend.findCover = () => Promise.resolve(null);
  subscribed = new Set();
  unlistens = [];
  webview.onDragDropEvent.mockReset();
  webview.onDragDropEvent.mockImplementation((handler: TauriHandler) =>
    Promise.resolve(subscribe(handler)),
  );
  vi.mocked(invoke).mockClear();
});

describe("DropZone subscription", () => {
  it("subscribes once on mount when there is a backend", async () => {
    render(tree(vi.fn()));
    await settle();

    expect(webview.onDragDropEvent).toHaveBeenCalledTimes(1);
    expect(subscribed.size).toBe(1);
  });

  it("does not subscribe without a backend", async () => {
    backend.isTauri = false;

    render(tree(vi.fn()));
    await settle();

    expect(webview.onDragDropEvent).not.toHaveBeenCalled();
  });

  it("unsubscribes when unmounted", async () => {
    const { unmount } = render(tree(vi.fn()));
    await settle();

    unmount();

    expect(unlistens).toHaveLength(1);
    expect(unlistens[0]).toHaveBeenCalledTimes(1);
    expect(subscribed.size).toBe(0);
  });

  it("unsubscribes a subscription that resolves only after unmount", async () => {
    let finish!: () => void;
    webview.onDragDropEvent.mockImplementationOnce(
      (handler: TauriHandler) =>
        new Promise((resolve) => {
          finish = () => resolve(subscribe(handler));
        }),
    );
    const { unmount } = render(tree(vi.fn()));
    await settle();

    unmount();
    finish();
    await settle();

    expect(unlistens).toHaveLength(1);
    expect(unlistens[0]).toHaveBeenCalledTimes(1);
    expect(subscribed.size).toBe(0);
  });

  it("keeps one subscription in StrictMode, so a drop is handled once", async () => {
    const onDropped = vi.fn();
    render(<StrictMode>{tree(onDropped)}</StrictMode>);
    await settle();

    expect(subscribed.size).toBe(1);

    emit({ type: "drop", paths: ["/Users/me/a.mp4"], position: POSITION });
    await settle();

    expect(onDropped).toHaveBeenCalledTimes(1);
    expect(expandCalls()).toEqual([
      ["expand_paths", { paths: ["/Users/me/a.mp4"], search: expect.any(Number) }],
    ]);
  });
});

describe("DropZone overlay", () => {
  it("shows from enter until leave, and over changes nothing", async () => {
    render(tree(vi.fn()));
    await settle();
    expectNotShown(OVERLAY);

    emit({ type: "over", position: POSITION });
    expectNotShown(OVERLAY);

    emit({ type: "enter", paths: ["/Users/me/a.mp4"], position: POSITION });
    expectOverlayShown();

    emit({ type: "over", position: POSITION });
    expectOverlayShown();

    emit({ type: "leave" });
    expectNotShown(OVERLAY);
  });

  it("keeps an empty status in the document before any drag, and fills that one on enter", async () => {
    render(tree(vi.fn()));
    await settle();

    const status = screen.getByRole("status");
    expect(status).toBeEmptyDOMElement();

    emit({ type: "enter", paths: ["/Users/me/a.mp4"], position: POSITION });

    expect(screen.getByRole("status")).toBe(status);
    expect(status).toHaveTextContent(OVERLAY);
  });

  it("goes away on drop", async () => {
    render(tree(vi.fn()));
    await settle();

    emit({ type: "enter", paths: ["/Users/me/a.mp4"], position: POSITION });
    expectOverlayShown();
    emit({ type: "drop", paths: ["/Users/me/a.mp4"], position: POSITION });
    await settle();

    expectNotShown(OVERLAY);
  });
});

describe("DropZone drop", () => {
  it("adds the dropped paths to the library and calls onDropped once", async () => {
    const onDropped = vi.fn();
    render(tree(onDropped));
    await settle();

    const dropped = ["/Users/me/a.mp4", "/Users/me/Movies"];
    emit({ type: "enter", paths: dropped, position: POSITION });
    emit({ type: "drop", paths: dropped, position: POSITION });
    await settle();

    expect(expandCalls()).toEqual([
      ["expand_paths", { paths: dropped, search: expect.any(Number) }],
    ]);
    expect(entryPaths()).toEqual(dropped);
    expect(onDropped).toHaveBeenCalledTimes(1);
  });

  it("calls the onDropped of the latest render, through the subscription made at mount", async () => {
    const first = vi.fn();
    const latest = vi.fn();
    const { rerender } = render(tree(first));
    await settle();

    rerender(tree(latest));
    await settle();
    emit({ type: "drop", paths: ["/Users/me/a.mp4"], position: POSITION });
    await settle();

    expect(webview.onDragDropEvent).toHaveBeenCalledTimes(1);
    expect(first).not.toHaveBeenCalled();
    expect(latest).toHaveBeenCalledTimes(1);
    expect(expandCalls()).toEqual([
      ["expand_paths", { paths: ["/Users/me/a.mp4"], search: expect.any(Number) }],
    ]);
  });
});
