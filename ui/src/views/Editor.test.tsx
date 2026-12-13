/**
 * Scenarios and the attributes they check (the Editor inside ErrorProvider and LibraryProvider,
 * with the backend and Tauri's `listen` faked; files are added and opened through
 * `useLibrary()`; the Player is the real one):
 * 1. With nothing opened the Editor keeps its placeholder text and shows no file and no
 *    preview: summary text, level-2 heading, region "Player", calls to `open_preview`.
 * 2. With a file opened it shows the file's name as the level-2 heading and the preview of that
 *    file: heading, arguments of `open_preview`, `src` of the video in region "Player",
 *    placeholder text.
 * 3. Opening another file shows that one: heading, arguments of `open_preview`, `src`.
 * 4. Removing the opened file brings the placeholder back: summary text, level-2 heading,
 *    region "Player".
 */
import { invoke } from "@tauri-apps/api/core";
import { act, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MediaInfo } from "../backend";
import { ErrorBanner, ErrorProvider } from "../errors";
import { type Library, LibraryProvider, useLibrary } from "../library/LibraryProvider";
import { Editor } from "./Editor";
import { VIEWS } from "./views";

/** What `probe_file` answers: a readable MP4 without streams. */
const probed = vi.hoisted(
  (): MediaInfo => ({
    container: "mov,mp4,m4a,3gp,3g2,mj2",
    containerName: null,
    duration: 2,
    size: null,
    bitRate: null,
    streams: [],
    tags: [],
    chapters: [],
    mp4Layout: null,
  }),
);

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
    if (command === "probe_file") return probed;
    if (command === "open_preview") return { kind: "direct", path: args.path, reason: null, ticket: null };
    // Thumbnails and previews are asked for and cancelled without an answer.
    if (command === "request_thumbnails" || command === "cancel_thumbnails") return null;
    if (command === "cancel_preview") return null;
    // No cover beside the files.
    if (command === "find_cover") return null;
    // The library's assessment of a read file (issue #20): not the Editor's business.
    if (command === "plan_export") return new Promise(() => undefined);
    throw new Error(`unexpected command ${command}`);
  }),
  // What Tauri does on macOS and Linux.
  convertFileSrc: (path: string) => `asset://localhost/${encodeURIComponent(path)}`,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => undefined)),
}));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: vi.fn() }),
}));

const SUMMARY = VIEWS.find((view) => view.id === "editor")!.summary;
const FILM = "/Users/me/Movies/Film (2020).mp4";
const HOLIDAY = "/Users/me/Movies/Holiday.mp4";

function asset(path: string) {
  return `asset://localhost/${encodeURIComponent(path)}`;
}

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

/** Lets every pending promise callback and the React updates they cause run. */
async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
}

/** Renders the Editor with FILM and HOLIDAY read into the library. */
async function renderEditor() {
  render(
    <ErrorProvider>
      <ErrorBanner />
      <LibraryProvider>
        <LibraryProbe />
        <Editor />
      </LibraryProvider>
    </ErrorProvider>,
  );
  await act(async () => {
    await library().add([FILM, HOLIDAY]);
  });
  await waitFor(() =>
    expect(library().entries.map((entry) => entry.status)).toEqual(["ready", "ready"]),
  );
}

function openPreviewCalls() {
  return vi.mocked(invoke).mock.calls.filter(([command]) => command === "open_preview");
}

function fileHeading() {
  return screen.queryByRole("heading", { level: 2 });
}

/** The `src` of the video in the Player, once it is shown. */
async function playerSource() {
  const player = await screen.findByRole("region", { name: "Player" });
  return player.querySelector("video")?.getAttribute("src");
}

beforeEach(() => {
  latest = null;
  vi.mocked(invoke).mockClear();
});

describe("Editor", () => {
  it("keeps its placeholder and shows no file while nothing is opened", async () => {
    await renderEditor();
    await settle();

    expect(screen.getByText(SUMMARY)).toBeInTheDocument();
    expect(fileHeading()).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Player" })).not.toBeInTheDocument();
    expect(openPreviewCalls()).toEqual([]);
  });

  it("shows the opened file's name and its preview", async () => {
    await renderEditor();

    act(() => library().open(FILM));

    expect(screen.getByRole("heading", { level: 2, name: "Film (2020).mp4" })).toBeInTheDocument();
    expect(await playerSource()).toBe(asset(FILM));
    expect(openPreviewCalls()).toEqual([["open_preview", { path: FILM }]]);
    expect(screen.queryByText(SUMMARY)).not.toBeInTheDocument();
  });

  it("shows another file once that one is opened", async () => {
    await renderEditor();
    act(() => library().open(FILM));
    await playerSource();

    act(() => library().open(HOLIDAY));

    expect(screen.getByRole("heading", { level: 2, name: "Holiday.mp4" })).toBeInTheDocument();
    await waitFor(async () => expect(await playerSource()).toBe(asset(HOLIDAY)));
    expect(openPreviewCalls()).toEqual([
      ["open_preview", { path: FILM }],
      ["open_preview", { path: HOLIDAY }],
    ]);
  });

  it("brings the placeholder back once the opened file is removed", async () => {
    await renderEditor();
    act(() => library().open(FILM));
    await playerSource();

    act(() => library().remove(FILM));

    expect(screen.getByText(SUMMARY)).toBeInTheDocument();
    expect(fileHeading()).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Player" })).not.toBeInTheDocument();
  });
});
