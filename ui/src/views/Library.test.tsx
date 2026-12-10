/**
 * Scenarios and the attributes they check (the Library view inside ErrorProvider and
 * LibraryProvider, with the backend and the file dialog faked):
 *
 * Toolbar
 * 1. A toolbar named "Library" offers Add files, Add folder and Clear; Clear is marked disabled
 *    while the list is empty, and pressing it then runs nothing: role `toolbar`, button names,
 *    `aria-disabled`, calls to `invoke`.
 * 2. Add files opens the file dialog and adds what was picked: options passed to `open`,
 *    arguments of `expand_paths`, rows.
 * 3. Add folder opens the folder dialog and adds what the folder holds: options passed to
 *    `open`, arguments of `expand_paths`, rows.
 * 4. A cancelled dialog adds nothing and runs no `expand_paths`, for both buttons: calls to
 *    `invoke`, table.
 * 5. A dialog that fails shows its error in the banner: role `alert` and its text.
 * 6. Without a backend the three buttons are marked disabled and call nothing:
 *    `aria-disabled`, calls to `open` and `invoke`.
 *
 * The list
 * 7. An empty list shows the Library's summary and the drop hint, and no table: texts, role
 *    `table`.
 * 8. The table "Files" has the columns Name, Duration, Contents and an unnamed one for actions:
 *    role `table` and its name, column header texts.
 * 9. A row shows the file name (full path on hover), and "–" and "Reading…" while the file is
 *    read, then its duration and main codecs: cell texts, `title`.
 * 10. A failed row shows the error message, with the detail in a `<pre>` behind "Details":
 *     row text, `aria-expanded`, detail visibility and element.
 * 11. A failed row without detail offers no Details button: buttons in the row.
 * 12. Message and detail of a failure are shown as text, never as markup: row text, number of
 *     `img` elements.
 * 13. "Remove <name>" removes that row only: rows.
 * 14. Clear empties the list and brings the empty view back: rows, table, summary,
 *     `aria-disabled`.
 *
 * Status
 * 15. The status line counts the files and those still being read, in singular and plural,
 *     and is empty for an empty list: text of role `status`.
 * 16. An expansion that left files out says "Only the first 10,000 files were added." in a
 *     visible note, and the status line says it after the summary, so that it is announced;
 *     nothing is said before: text and class of the note paragraph, text of role `status`.
 * 44. The number of files comes from the backend's `maxFiles`: 2500 says "2,500" and nowhere
 *     "10,000": note text, text of role `status`.
 * 45. An expansion stopped by the entry limit says the search stopped early and not every video
 *     was added: note text and class, text of role `status`.
 * 46. Folders skipped for their depth say "Folders more than 16 levels deep were not searched.",
 *     the number taken from `maxDepth`: note text and class, text of role `status`.
 * 47. Files left out and folders skipped are two notes, the files first, and the status line
 *     says both in that order: document order of the notes, text of role `status`.
 * 48. Clear takes the notes away and empties the status line: notes in the document, role
 *     `status`.
 * 54. A search that stopped early without finding a video shows its note over the empty list,
 *     and the status line holds that note alone, without a leading space: role `table`, text of
 *     role `status`, visibility and class of the note paragraph.
 * 55. Clear takes such a note away although no file is listed: text of role `status`, the note.
 *
 * limitNotes (the pure function behind the notes)
 * 49. No limits, and limits that hit nothing, give no notes: return value.
 * 50. `leftOut` "files" gives the files note with `maxFiles` written in US English (10,000,
 *     2,500): return value.
 * 51. `leftOut` "entries" gives the note that the search stopped early: return value.
 * 52. `skippedDeep` gives the depth note with `maxDepth`: return value.
 * 53. A left-out note and the depth note come in that order: return value.
 *
 * Rows (`../format` is the real module, with `formatDuration` and `mainCodecs` wrapped in spies)
 * 17. Each Remove button is named "Remove <file name>" by `aria-label` and reads "Remove":
 *     `aria-label`, accessible name, text.
 * 18. When one file's probe answers, the other rows keep their elements: identity of the `tr`
 *     and its cells.
 * 19. When one file's probe answers, the other rows are not rendered again: arguments of the
 *     calls to `formatDuration` and `mainCodecs`.
 *
 * Selection (three rows: Film and Holiday read, notes.txt failed with a detail)
 * 20. No row is selected at first; clicking a row selects it, clicking another moves the
 *     selection: `aria-selected` of every body row.
 * 21. Remove and Details do not select their row, and leave the selection where it was:
 *     `aria-selected` of every body row, rows, `aria-expanded` of Details.
 * 22. Exactly one row is in the tab order: the first while none is selected, then the selected
 *     one: `tabindex` of every body row.
 * 23. ArrowDown and ArrowUp on a focused row select and focus the next and previous row and stop
 *     at the ends: `aria-selected` of every body row, focus.
 * 24. Home and End on a focused row select and focus the first and last row: `aria-selected`,
 *     focus.
 * 25. Arrow keys, Home and End while a button inside a row has focus change nothing: `aria-selected`,
 *     focus.
 * 27. Enter and Space on a focused row select it, and their default (Space scrolls) is prevented:
 *     `aria-selected`, return value of `dispatchEvent` (false when prevented).
 * 28. Enter and Space on a row's Details or Remove button do what the button says and do not
 *     select the row; their default is not prevented: `aria-selected`, `aria-expanded`, rows,
 *     return value of `dispatchEvent`.
 * 29. ArrowDown, ArrowUp, Home and End on a row are prevented, also where the selection cannot
 *     move further: return value of `dispatchEvent`.
 * 30. Other keys (a letter, Tab, Escape) on a row change nothing and are not prevented:
 *     `aria-selected`, return value of `dispatchEvent`.
 * 31. Removing the selected row makes the first row the tab stop again: `aria-selected` and
 *     `tabindex` of every body row.
 * 32. A row selected while it is read stays selected, the tab stop and focused once its probe
 *     answers: `aria-selected`, `tabindex`, focus, cell texts.
 *
 * Inspector
 * 26. There is no inspector while the list is empty; with files there is one after the table,
 *     which shows the row clicked, and it goes with Clear: region "Inspector", its document
 *     position, its level-2 heading.
 *
 * Poster (Tauri's `listen` is faked; thumbnails arrive as a "thumbnails://ready" event)
 * 33. Before its thumbnails arrive, a row's Name cell shows a placeholder before the name: an
 *     element with class `library-poster` that is no `img` and has `aria-hidden="true"`, the
 *     row header's accessible name, the cell text, number of `img` elements.
 * 34. Once they arrive, the Name cell shows the poster before the name, as `<img
 *     class="library-poster" alt="">` with the poster's asset URL, loaded lazily and decoded
 *     off the main thread, and the placeholder is gone; the row header's accessible name is
 *     still the file name, and the column headers are unchanged: `src`, `alt`, class,
 *     `loading`, `decoding`, document position, accessible name, column header texts.
 *
 * Cover (`find_cover` answers a picture beside the file; 33 and 34 are the rows without one)
 * 39. A read file with a cover shows it before the name before any thumbnails arrived, as the
 *     cell's only `<img class="library-poster" alt="">`, with the cover's asset URL, loaded
 *     lazily and decoded off the main thread; the row header's accessible name is still the file
 *     name: `src`, `alt`, class, `loading`, `decoding`, number of `.library-poster`, document
 *     position, accessible name.
 * 40. A sound-only file with a cover shows the cover: `src` of the cell's `.library-poster`.
 * 41. Thumbnails arriving after the cover do not replace it: `src` of the only
 *     `.library-poster`.
 * 42. A cover that cannot be loaded (`error` on its `img`) gives way to the thumbnail poster:
 *     `src` of the only `.library-poster`.
 * 43. A cover that cannot be loaded, with no thumbnails yet, gives way to the placeholder, and
 *     thumbnails arriving later show their poster, never the cover again: tag name and
 *     `aria-hidden` of the only `.library-poster`, then its `src`.
 * The row remembers which cover URL failed, so that a different cover would get its try; that is
 * not reachable from here: the provider finds a file's cover once per listing, and a file removed
 * and added again is a new row (rows are keyed by path, and `add` waits for `expand_paths`).
 *
 * Opening (a probe component next to the view reads `useLibrary()`; that the Editor is then
 * shown is pinned in `App.test.tsx`)
 * 35. A double-click on a row whose file was read opens that file and selects its row:
 *     `opened`, `aria-selected` of every body row.
 * 36. Enter on a focused row whose file was read opens it and selects it, and its default is
 *     prevented: `opened`, `aria-selected`, return value of `dispatchEvent`.
 * 37. Space on such a row only selects it: `opened`, `aria-selected`.
 * 38. A row still being read or whose file failed is not opened by a double-click or by Enter;
 *     Enter still selects it: `opened`, `aria-selected`.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ExpandedPaths, MediaInfo, MediaStream } from "../backend";
import { ErrorBanner, ErrorProvider } from "../errors";
import { formatDuration, mainCodecs } from "../format";
import { type Library as LibraryState, LibraryProvider, useLibrary } from "../library/LibraryProvider";
import { Library, limitNotes } from "./Library";
import { VIEWS } from "./views";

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

/** What the fake backend and dialog answer; each test may replace it. */
const backend = vi.hoisted(() => ({
  isTauri: true,
  /** What the dialog returns. The options it was opened with are in `open`'s mock calls. */
  open: (): Promise<unknown> => Promise.resolve(null),
  expandPaths: (paths: string[]): Promise<unknown> =>
    Promise.resolve({
      files: paths,
      leftOut: null,
      skippedDeep: false,
      maxFiles: 10000,
      maxDepth: 16,
    }),
  probeFile: (path: string): Promise<unknown> =>
    Promise.reject(new Error(`unexpected probe of ${path}`)),
  /** The cover found beside the file at `path`: none. */
  findCover: (() => Promise.resolve(null)) as (path: string) => Promise<unknown>,
}));

vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => backend.isTauri,
  invoke: vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === "expand_paths") return backend.expandPaths(args.paths as string[]);
    if (command === "probe_file") return backend.probeFile(args.path as string);
    if (command === "find_cover") return backend.findCover(args.path as string);
    // Thumbnails are asked for and cancelled without an answer; they arrive as events.
    if (command === "request_thumbnails" || command === "cancel_thumbnails") return null;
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

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(() => backend.open()),
}));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: vi.fn(() => Promise.resolve(() => undefined)) }),
}));

// The real functions, watched: a row that is rendered calls them for its cells.
vi.mock("../format", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../format")>();
  return {
    ...actual,
    formatDuration: vi.fn(actual.formatDuration),
    mainCodecs: vi.fn(actual.mainCodecs),
  };
});

const SUMMARY = VIEWS.find((view) => view.id === "library")!.summary;
const HINT = "Drop files or folders onto the window, or use Add files.";

const FILM = "/Users/me/Movies/Film (2020).mkv";
const HOLIDAY = "/Users/me/Movies/Holiday.mov";
const NOTES = "/Users/me/Movies/notes.txt";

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

function media(duration: number, videoCodec: string, audioCodec: string, layout: string) {
  const video: MediaStream = {
    ...stream(0, "video", videoCodec),
    video: {
      width: 1920,
      height: 1080,
      pixelFormat: "yuv420p",
      frameRate: { num: 25, den: 1 },
      bitDepth: 8,
      coverArt: false,
    },
  };
  const audio: MediaStream = {
    ...stream(1, "audio", audioCodec),
    audio: { channels: null, channelLayout: layout, sampleRate: 48000 },
  };
  const info: MediaInfo = {
    container: "matroska,webm",
    containerName: null,
    duration,
    size: null,
    bitRate: null,
    streams: [video, audio],
    tags: [],
    chapters: [],
    mp4Layout: null,
  };
  return info;
}

/** Film: 1:52:10, "HEVC · AC-3 5.1". Holiday: 4:31, "H.264 · AAC Stereo". */
const MEDIA: Record<string, MediaInfo> = {
  [FILM]: media(6730, "hevc", "ac3", "5.1(side)"),
  [HOLIDAY]: media(271, "h264", "aac", "stereo"),
};

const UNREADABLE = {
  kind: "media_unreadable",
  message: "notes.txt is not a video or audio file that Video Converter can read.",
  detail: "Invalid data found when processing input",
};

/**
 * What `expand_paths` answers: `files`, and by default nothing left out or skipped under the
 * limits of `expand_paths`.
 */
function found(files: string[], hit: Partial<Omit<ExpandedPaths, "files">> = {}): ExpandedPaths {
  return { files, leftOut: null, skippedDeep: false, maxFiles: 10000, maxDepth: 16, ...hit };
}

/** The notes the Library shows for what an import left out or skipped. */
const FILES_NOTE = "Only the first 10,000 files were added.";
const ENTRIES_NOTE =
  "The search stopped early because the folders hold too many files. Not every video was added.";
const DEEP_NOTE = "Folders more than 16 levels deep were not searched.";

function renderLibrary() {
  render(
    <ErrorProvider>
      <ErrorBanner />
      <LibraryProvider>
        <Library />
      </LibraryProvider>
    </ErrorProvider>,
  );
}

function toolbar() {
  return within(screen.getByRole("toolbar", { name: "Library" }));
}

function toolbarButton(name: string) {
  return toolbar().getByRole("button", { name });
}

function table() {
  return screen.getByRole("table", { name: "Files" });
}

/** The table row of the file at `path`, found by the full path on its name. */
function row(path: string) {
  const name = within(table()).getByTitle(path);
  const found = name.closest("tr");
  if (found === null) throw new Error(`no row for ${path}`);
  return found;
}

/** The texts of the Name, Duration and Contents cells of the row of `path`. */
function cells(path: string) {
  return Array.from(row(path).children)
    .slice(0, 3)
    .map((cell) => cell.textContent?.trim());
}

function rowPaths() {
  return within(table())
    .getAllByTitle(/^\//)
    .map((element) => element.getAttribute("title"));
}

function statusText() {
  return screen.getByRole("status").textContent;
}

function expandCalls() {
  return vi.mocked(invoke).mock.calls.filter(([command]) => command === "expand_paths");
}

/** Asserts a text is not shown: either not rendered at all or rendered hidden. */
function expectNotShown(text: string) {
  const element = screen.queryByText(text);
  if (element !== null) expect(element).not.toBeVisible();
}

/** Picks `paths` with Add files and waits until the rows are there. */
async function addFiles(paths: string[]) {
  backend.open = () => Promise.resolve(paths);
  await userEvent.click(toolbarButton("Add files"));
  await waitFor(() => expect(rowPaths()).toEqual(expect.arrayContaining(paths)));
}

beforeEach(() => {
  backend.isTauri = true;
  backend.open = () => Promise.resolve(null);
  backend.expandPaths = (paths) => Promise.resolve(found(paths));
  backend.probeFile = (path) =>
    path in MEDIA ? Promise.resolve(MEDIA[path]) : Promise.reject(UNREADABLE);
  backend.findCover = () => Promise.resolve(null);
  vi.mocked(invoke).mockClear();
  vi.mocked(open).mockClear();
  vi.mocked(listen).mockClear();
  events.handlers.clear();
});

describe("Library toolbar", () => {
  it("offers Add files, Add folder and Clear, with Clear marked disabled and inert while empty", async () => {
    renderLibrary();

    expect(toolbarButton("Add files")).toBeInTheDocument();
    expect(toolbarButton("Add folder")).toBeInTheDocument();
    const clear = toolbarButton("Clear");
    // `aria-disabled`, not `disabled`: the button keeps keyboard focus (see FfmpegNotice).
    expect(clear).toHaveAttribute("aria-disabled", "true");
    expect(clear).not.toBeDisabled();

    await userEvent.click(clear);

    expect(invoke).not.toHaveBeenCalled();
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
  });

  it("adds the files picked with Add files", async () => {
    renderLibrary();

    await addFiles([FILM, HOLIDAY]);

    expect(open).toHaveBeenCalledTimes(1);
    expect(vi.mocked(open).mock.lastCall?.[0]).toMatchObject({
      multiple: true,
      directory: false,
      title: "Add files",
    });
    expect(expandCalls()).toEqual([["expand_paths", { paths: [FILM, HOLIDAY] }]]);
    expect(rowPaths()).toEqual([FILM, HOLIDAY]);
  });

  it("adds what the folder picked with Add folder holds", async () => {
    backend.open = () => Promise.resolve(["/Users/me/Movies"]);
    backend.expandPaths = () => Promise.resolve(found([FILM, HOLIDAY]));
    renderLibrary();

    await userEvent.click(toolbarButton("Add folder"));

    await waitFor(() => expect(rowPaths()).toEqual([FILM, HOLIDAY]));
    expect(vi.mocked(open).mock.lastCall?.[0]).toMatchObject({
      multiple: true,
      directory: true,
      title: "Add folder",
    });
    expect(expandCalls()).toEqual([["expand_paths", { paths: ["/Users/me/Movies"] }]]);
  });

  it.each(["Add files", "Add folder"])(
    "adds nothing and runs no command when the %s dialog is cancelled",
    async (name) => {
      backend.open = () => Promise.resolve(null);
      renderLibrary();

      await userEvent.click(toolbarButton(name));
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0));
      });

      expect(open).toHaveBeenCalledTimes(1);
      expect(invoke).not.toHaveBeenCalled();
      expect(screen.queryByRole("table")).not.toBeInTheDocument();
    },
  );

  it.each(["Add files", "Add folder"])(
    "shows the error in the banner when the %s dialog fails",
    async (name) => {
      backend.open = () => Promise.reject("The dialog could not be opened.");
      renderLibrary();

      await userEvent.click(toolbarButton(name));

      expect(await screen.findByRole("alert")).toHaveTextContent(
        "The dialog could not be opened.",
      );
    },
  );

  it("marks the three buttons disabled and calls nothing without a backend", async () => {
    backend.isTauri = false;
    backend.open = () => Promise.resolve([FILM]);
    renderLibrary();

    for (const name of ["Add files", "Add folder", "Clear"]) {
      const button = toolbarButton(name);
      expect(button).toHaveAttribute("aria-disabled", "true");
      await userEvent.click(button);
    }

    expect(open).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalled();
  });
});

describe("Library list", () => {
  it("shows the summary and the drop hint and no table while the list is empty", () => {
    renderLibrary();

    expect(screen.getByText(SUMMARY)).toBeInTheDocument();
    expect(screen.getByText(HINT)).toBeInTheDocument();
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
  });

  it("has the columns Name, Duration, Contents and an unnamed one for actions", async () => {
    renderLibrary();

    await addFiles([FILM]);

    const headers = within(table()).getAllByRole("columnheader");
    expect(headers.map((header) => header.textContent?.trim())).toEqual([
      "Name",
      "Duration",
      "Contents",
      "",
    ]);
  });

  it("shows Reading… while a file is read, then its duration and main codecs", async () => {
    const film = pending();
    backend.probeFile = (path) => (path === FILM ? film.promise : Promise.resolve(MEDIA[path]));
    renderLibrary();

    await addFiles([FILM, HOLIDAY]);

    expect(within(table()).getByTitle(FILM)).toHaveTextContent("Film (2020).mkv");
    expect(cells(FILM)).toEqual(["Film (2020).mkv", "–", "Reading…"]);
    await waitFor(() =>
      expect(cells(HOLIDAY)).toEqual(["Holiday.mov", "4:31", "H.264 · AAC Stereo"]),
    );

    await act(async () => {
      film.resolve(MEDIA[FILM]);
    });

    await waitFor(() =>
      expect(cells(FILM)).toEqual(["Film (2020).mkv", "1:52:10", "HEVC · AC-3 5.1"]),
    );
  });

  it("shows a failed file's message, with the detail in a pre behind Details", async () => {
    renderLibrary();

    await addFiles([NOTES]);

    const failed = within(row(NOTES));
    await waitFor(() => expect(failed.getByText(UNREADABLE.message)).toBeInTheDocument());
    const details = failed.getByRole("button", { name: "Details" });
    expect(details).toHaveAttribute("aria-expanded", "false");
    expectNotShown(UNREADABLE.detail);

    await userEvent.click(details);

    const detail = failed.getByText(UNREADABLE.detail);
    expect(detail).toBeVisible();
    expect(detail.tagName).toBe("PRE");
    expect(details).toHaveAttribute("aria-expanded", "true");

    await userEvent.click(details);

    expect(details).toHaveAttribute("aria-expanded", "false");
    expectNotShown(UNREADABLE.detail);
  });

  it("offers no Details button for a failure without detail", async () => {
    backend.probeFile = () => Promise.reject({ ...UNREADABLE, detail: null });
    renderLibrary();

    await addFiles([NOTES]);

    const failed = within(row(NOTES));
    await waitFor(() => expect(failed.getByText(UNREADABLE.message)).toBeInTheDocument());
    expect(failed.queryByRole("button", { name: "Details" })).not.toBeInTheDocument();
  });

  it("shows the message and detail of a failure as text, never as markup", async () => {
    backend.probeFile = () =>
      Promise.reject({
        kind: "media_unreadable",
        message: "<img src=x onerror=alert(1)>",
        detail: "<img src=y onerror=alert(2)>",
      });
    renderLibrary();

    await addFiles([NOTES]);

    const failed = within(row(NOTES));
    await waitFor(() =>
      expect(failed.getByText("<img src=x onerror=alert(1)>")).toBeInTheDocument(),
    );
    await userEvent.click(failed.getByRole("button", { name: "Details" }));

    expect(failed.getByText("<img src=y onerror=alert(2)>")).toBeInTheDocument();
    expect(document.querySelectorAll("img")).toHaveLength(0);
  });

  it("removes only the row whose Remove button is pressed", async () => {
    renderLibrary();
    await addFiles([FILM, HOLIDAY]);

    await userEvent.click(screen.getByRole("button", { name: "Remove Film (2020).mkv" }));

    expect(rowPaths()).toEqual([HOLIDAY]);
  });

  it("empties the list with Clear and shows the empty view again", async () => {
    renderLibrary();
    await addFiles([FILM, HOLIDAY]);
    expect(toolbarButton("Clear")).not.toHaveAttribute("aria-disabled", "true");

    await userEvent.click(toolbarButton("Clear"));

    expect(screen.queryByRole("table")).not.toBeInTheDocument();
    expect(screen.getByText(SUMMARY)).toBeInTheDocument();
    expect(toolbarButton("Clear")).toHaveAttribute("aria-disabled", "true");
  });
});

describe("Library status", () => {
  it("counts the files and those still being read, and is empty for an empty list", async () => {
    const film = pending();
    backend.probeFile = (path) => {
      if (path === FILM) return film.promise;
      if (path in MEDIA) return Promise.resolve(MEDIA[path]);
      return Promise.reject(UNREADABLE);
    };
    renderLibrary();
    expect(screen.getByRole("status")).toBeEmptyDOMElement();

    await addFiles([FILM, HOLIDAY, NOTES]);

    // Holiday is read and notes.txt failed: only Film is still being read.
    await waitFor(() =>
      expect(statusText()).toBe("3 files in the library, 1 still being read."),
    );

    await act(async () => {
      film.resolve(MEDIA[FILM]);
    });
    await waitFor(() => expect(statusText()).toBe("3 files in the library."));

    await userEvent.click(screen.getByRole("button", { name: "Remove Film (2020).mkv" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove notes.txt" }));
    expect(statusText()).toBe("1 file in the library.");

    await userEvent.click(toolbarButton("Clear"));
    expect(screen.getByRole("status")).toBeEmptyDOMElement();
  });

  /** Adds the folder /Volumes/Archive, whose expansion is `answer`, with Add folder. */
  async function addArchive(answer: ExpandedPaths) {
    backend.open = () => Promise.resolve(["/Volumes/Archive"]);
    backend.expandPaths = () => Promise.resolve(answer);
    await userEvent.click(toolbarButton("Add folder"));
  }

  /** Expects `text` shown as a visible note of its own, not only inside the status line. */
  async function expectNote(text: string) {
    const note = await screen.findByText(text);
    expect(note.tagName).toBe("P");
    expect(note).toHaveClass("library-note");
    expect(note).not.toHaveAttribute("role");
  }

  it("says in a note and in the status line that only the first 10,000 files were added", async () => {
    renderLibrary();
    expect(screen.queryByText(FILES_NOTE)).not.toBeInTheDocument();
    expect(screen.getByRole("status")).toBeEmptyDOMElement();

    await addArchive(found([FILM], { leftOut: "files" }));

    await expectNote(FILES_NOTE);
    await waitFor(() => expect(statusText()).toBe(`1 file in the library. ${FILES_NOTE}`));
  });

  it("takes the number of files from the backend", async () => {
    renderLibrary();

    await addArchive(found([FILM], { leftOut: "files", maxFiles: 2500 }));

    const note = "Only the first 2,500 files were added.";
    await expectNote(note);
    await waitFor(() => expect(statusText()).toBe(`1 file in the library. ${note}`));
    expect(screen.queryByText(/10,000/)).not.toBeInTheDocument();
  });

  it("says that the search stopped early when it looked at too many entries", async () => {
    renderLibrary();

    await addArchive(found([FILM], { leftOut: "entries" }));

    await expectNote(ENTRIES_NOTE);
    await waitFor(() => expect(statusText()).toBe(`1 file in the library. ${ENTRIES_NOTE}`));
    expect(screen.queryByText(FILES_NOTE)).not.toBeInTheDocument();
  });

  it("says how deep folders were searched when deeper ones were skipped, from the backend", async () => {
    renderLibrary();

    await addArchive(found([FILM], { skippedDeep: true }));

    await expectNote(DEEP_NOTE);
    await waitFor(() => expect(statusText()).toBe(`1 file in the library. ${DEEP_NOTE}`));
    expect(screen.queryByText(FILES_NOTE)).not.toBeInTheDocument();
    expect(screen.queryByText(ENTRIES_NOTE)).not.toBeInTheDocument();
  });

  it("takes the depth from the backend", async () => {
    renderLibrary();

    await addArchive(found([FILM], { skippedDeep: true, maxDepth: 5 }));

    await expectNote("Folders more than 5 levels deep were not searched.");
  });

  it("shows files left out and folders skipped as two notes, files first, and says both", async () => {
    renderLibrary();

    await addArchive(found([FILM], { leftOut: "files", skippedDeep: true }));

    await expectNote(FILES_NOTE);
    await expectNote(DEEP_NOTE);
    const files = screen.getByText(FILES_NOTE);
    const deep = screen.getByText(DEEP_NOTE);
    expect(files.compareDocumentPosition(deep) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    await waitFor(() =>
      expect(statusText()).toBe(`1 file in the library. ${FILES_NOTE} ${DEEP_NOTE}`),
    );
  });

  it("takes the notes away with Clear", async () => {
    renderLibrary();
    await addArchive(found([FILM], { leftOut: "files", skippedDeep: true }));
    await expectNote(FILES_NOTE);

    await userEvent.click(toolbarButton("Clear"));

    expect(screen.queryByText(FILES_NOTE)).not.toBeInTheDocument();
    expect(screen.queryByText(DEEP_NOTE)).not.toBeInTheDocument();
    expect(screen.getByRole("status")).toBeEmptyDOMElement();
  });

  it("shows the note over an empty list, and the status line holds nothing but the note", async () => {
    renderLibrary();

    await addArchive(found([], { leftOut: "entries" }));

    // Compared exactly: no summary of no files, and no space where it would be.
    await waitFor(() => expect(statusText()).toBe(ENTRIES_NOTE));
    // The status line has the same text here, so the note is found by its class.
    expect(screen.getByText(ENTRIES_NOTE, { selector: "p.library-note" })).toBeVisible();
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
  });

  it("takes the note over an empty list away with Clear", async () => {
    renderLibrary();
    await addArchive(found([], { leftOut: "entries" }));
    await waitFor(() => expect(statusText()).toBe(ENTRIES_NOTE));

    await userEvent.click(screen.getByRole("button", { name: "Clear" }));

    expect(statusText()).toBe("");
    expect(screen.queryByText(ENTRIES_NOTE)).not.toBeInTheDocument();
  });
});

describe("limitNotes", () => {
  type Limits = NonNullable<LibraryState["limits"]>;

  /** Limits that hit nothing under the limits of `expand_paths`, with `hit` on top. */
  function limits(hit: Partial<Limits> = {}): Limits {
    return { leftOut: null, skippedDeep: false, maxFiles: 10000, maxDepth: 16, ...hit };
  }

  it("gives no notes for no limits, nor for limits that hit nothing", () => {
    expect(limitNotes(null)).toEqual([]);
    expect(limitNotes(limits())).toEqual([]);
  });

  it.each([
    [10000, "Only the first 10,000 files were added."],
    [2500, "Only the first 2,500 files were added."],
    [999, "Only the first 999 files were added."],
  ])("says files were left out with maxFiles %d written in US English", (maxFiles, note) => {
    expect(limitNotes(limits({ leftOut: "files", maxFiles }))).toEqual([note]);
  });

  it("says the search stopped early when entries were left out", () => {
    expect(limitNotes(limits({ leftOut: "entries" }))).toEqual([ENTRIES_NOTE]);
  });

  it.each([
    [16, DEEP_NOTE],
    [5, "Folders more than 5 levels deep were not searched."],
  ])("says folders more than %d levels deep were not searched", (maxDepth, note) => {
    expect(limitNotes(limits({ skippedDeep: true, maxDepth }))).toEqual([note]);
  });

  it.each([
    ["files", FILES_NOTE],
    ["entries", ENTRIES_NOTE],
  ] as const)("puts the %s note before the depth note", (leftOut, note) => {
    expect(limitNotes(limits({ leftOut, skippedDeep: true }))).toEqual([note, DEEP_NOTE]);
  });
});

describe("Library rows", () => {
  /** Adds Film and Holiday, with Film's probe held; resolves once Holiday is shown as read. */
  async function addWithFilmHeld() {
    const film = pending();
    backend.probeFile = (path) => (path === FILM ? film.promise : Promise.resolve(MEDIA[path]));
    renderLibrary();
    await addFiles([FILM, HOLIDAY]);
    await waitFor(() =>
      expect(cells(HOLIDAY)).toEqual(["Holiday.mov", "4:31", "H.264 · AAC Stereo"]),
    );
    return {
      async answerFilm() {
        await act(async () => {
          film.resolve(MEDIA[FILM]);
        });
        await waitFor(() =>
          expect(cells(FILM)).toEqual(["Film (2020).mkv", "1:52:10", "HEVC · AC-3 5.1"]),
        );
      },
    };
  }

  it("names each Remove button after its file while the button reads Remove", async () => {
    renderLibrary();

    await addFiles([FILM, HOLIDAY]);

    for (const [path, name] of [
      [FILM, "Film (2020).mkv"],
      [HOLIDAY, "Holiday.mov"],
    ] as const) {
      const remove = within(row(path)).getByRole("button", { name: `Remove ${name}` });
      expect(remove).toHaveAttribute("aria-label", `Remove ${name}`);
      expect(remove).toHaveAccessibleName(`Remove ${name}`);
      expect(remove.textContent).toBe("Remove");
    }
  });

  it("keeps the other rows' elements when one file's probe answers", async () => {
    const { answerFilm } = await addWithFilmHeld();
    const holiday = row(HOLIDAY);
    const holidayCells = Array.from(holiday.children);

    await answerFilm();

    expect(row(HOLIDAY)).toBe(holiday);
    Array.from(row(HOLIDAY).children).forEach((cell, index) => {
      expect(cell).toBe(holidayCells[index]);
    });
  });

  it("does not render the other rows again when one file's probe answers", async () => {
    const { answerFilm } = await addWithFilmHeld();
    vi.mocked(formatDuration).mockClear();
    vi.mocked(mainCodecs).mockClear();

    await answerFilm();

    // The premise: the spies see the row that changed.
    expect(formatDuration).toHaveBeenCalledWith(MEDIA[FILM]!.duration);
    expect(mainCodecs).toHaveBeenCalledWith(MEDIA[FILM]);
    expect(formatDuration).not.toHaveBeenCalledWith(MEDIA[HOLIDAY]!.duration);
    expect(mainCodecs).not.toHaveBeenCalledWith(MEDIA[HOLIDAY]);
  });
});

describe("Library selection", () => {
  /** The rows of the table body, in order: every row but the header row. */
  function bodyRows() {
    return within(table()).getAllByRole("row").slice(1);
  }

  /** `aria-selected` of every body row, in order. */
  function selection() {
    return bodyRows().map((element) => element.getAttribute("aria-selected"));
  }

  /** `tabindex` of every body row, in order. */
  function tabIndexes() {
    return bodyRows().map((element) => element.getAttribute("tabindex"));
  }

  /** Clicks the name cell of the row of `path`, as a user picks a file. */
  async function clickRow(path: string) {
    await userEvent.click(within(table()).getByTitle(path));
  }

  /** Renders the Library with Film, Holiday and notes.txt, all three read. */
  async function renderThree() {
    renderLibrary();
    await addFiles([FILM, HOLIDAY, NOTES]);
    await waitFor(() => expect(within(row(NOTES)).getByText(UNREADABLE.message)).toBeVisible());
  }

  it("selects no row at first, then the row clicked, then the next one clicked", async () => {
    await renderThree();

    expect(selection()).toEqual(["false", "false", "false"]);

    await clickRow(HOLIDAY);
    expect(selection()).toEqual(["false", "true", "false"]);

    await clickRow(FILM);
    expect(selection()).toEqual(["true", "false", "false"]);
  });

  it("neither selects with Remove or Details nor moves the selection away", async () => {
    await renderThree();
    await clickRow(HOLIDAY);

    const details = within(row(NOTES)).getByRole("button", { name: "Details" });
    await userEvent.click(details);

    expect(details).toHaveAttribute("aria-expanded", "true");
    expect(selection()).toEqual(["false", "true", "false"]);

    await userEvent.click(screen.getByRole("button", { name: "Remove Film (2020).mkv" }));

    expect(rowPaths()).toEqual([HOLIDAY, NOTES]);
    expect(selection()).toEqual(["true", "false"]);
  });

  it("puts the first row in the tab order while none is selected, then the selected one", async () => {
    await renderThree();

    expect(tabIndexes()).toEqual(["0", "-1", "-1"]);

    await clickRow(NOTES);

    expect(tabIndexes()).toEqual(["-1", "-1", "0"]);
  });

  it("selects and focuses the next and previous row with ArrowDown and ArrowUp, stopping at the ends", async () => {
    await renderThree();
    act(() => row(FILM).focus());

    await userEvent.keyboard("{ArrowDown}");
    expect(selection()).toEqual(["false", "true", "false"]);
    expect(row(HOLIDAY)).toHaveFocus();

    await userEvent.keyboard("{ArrowDown}");
    expect(selection()).toEqual(["false", "false", "true"]);
    expect(row(NOTES)).toHaveFocus();

    await userEvent.keyboard("{ArrowDown}");
    expect(selection()).toEqual(["false", "false", "true"]);
    expect(row(NOTES)).toHaveFocus();

    await userEvent.keyboard("{ArrowUp}{ArrowUp}");
    expect(selection()).toEqual(["true", "false", "false"]);
    expect(row(FILM)).toHaveFocus();

    await userEvent.keyboard("{ArrowUp}");
    expect(selection()).toEqual(["true", "false", "false"]);
    expect(row(FILM)).toHaveFocus();
  });

  it("selects and focuses the last row with End and the first with Home", async () => {
    await renderThree();
    act(() => row(HOLIDAY).focus());

    await userEvent.keyboard("{End}");
    expect(selection()).toEqual(["false", "false", "true"]);
    expect(row(NOTES)).toHaveFocus();

    await userEvent.keyboard("{Home}");
    expect(selection()).toEqual(["true", "false", "false"]);
    expect(row(FILM)).toHaveFocus();
  });

  it("changes nothing for keys pressed while a button inside a row has focus", async () => {
    await renderThree();
    await clickRow(HOLIDAY);
    const remove = within(row(FILM)).getByRole("button", { name: "Remove Film (2020).mkv" });
    act(() => remove.focus());

    await userEvent.keyboard("{ArrowDown}{ArrowUp}{End}{Home}");

    expect(selection()).toEqual(["false", "true", "false"]);
    expect(remove).toHaveFocus();
  });

  /**
   * Presses `key` on `element` as a single cancelable keydown. True when nothing prevented its
   * default, false when something did.
   */
  function pressKey(element: Element, key: string) {
    return fireEvent.keyDown(element, { key });
  }

  it.each([
    ["Enter", "Enter"],
    ["Space", " "],
  ])("selects the focused row with %s and prevents the key's default", async (_name, key) => {
    await renderThree();
    act(() => row(HOLIDAY).focus());

    expect(pressKey(row(HOLIDAY), key)).toBe(false);
    expect(selection()).toEqual(["false", "true", "false"]);

    await userEvent.click(within(table()).getByTitle(FILM));
    act(() => row(NOTES).focus());

    expect(pressKey(row(NOTES), key)).toBe(false);
    expect(selection()).toEqual(["false", "false", "true"]);
  });

  it.each([
    ["Enter", "Enter", "{Enter}"],
    ["Space", " ", " "],
  ])(
    "neither selects with %s on Details or Remove nor keeps the button from acting",
    async (_name, key, typed) => {
      await renderThree();
      await clickRow(HOLIDAY);
      const details = within(row(NOTES)).getByRole("button", { name: "Details" });
      const remove = within(row(FILM)).getByRole("button", { name: "Remove Film (2020).mkv" });

      // The keydown alone: nothing prevents what the browser does with it.
      expect(pressKey(details, key)).toBe(true);
      expect(pressKey(remove, key)).toBe(true);
      expect(selection()).toEqual(["false", "true", "false"]);

      // The whole key press, as a user makes it: the button is pressed, the row not selected.
      act(() => details.focus());
      await userEvent.keyboard(typed);

      expect(details).toHaveAttribute("aria-expanded", "true");
      expect(selection()).toEqual(["false", "true", "false"]);

      act(() => remove.focus());
      await userEvent.keyboard(typed);

      expect(rowPaths()).toEqual([HOLIDAY, NOTES]);
      expect(selection()).toEqual(["true", "false"]);
    },
  );

  it.each([
    ["ArrowDown", "the middle", HOLIDAY],
    ["ArrowUp", "the middle", HOLIDAY],
    ["Home", "the middle", HOLIDAY],
    ["End", "the middle", HOLIDAY],
    ["ArrowDown", "the last", NOTES],
    ["ArrowUp", "the first", FILM],
    ["Home", "the first", FILM],
    ["End", "the last", NOTES],
  ])("prevents the default of %s on %s row", async (key, _where, path) => {
    await renderThree();

    expect(pressKey(row(path), key)).toBe(false);
  });

  it.each([
    ["a letter", "a"],
    ["Tab", "Tab"],
    ["Escape", "Escape"],
  ])("changes nothing and prevents nothing for %s on a row", async (_name, key) => {
    await renderThree();
    await clickRow(HOLIDAY);

    expect(pressKey(row(FILM), key)).toBe(true);
    expect(pressKey(row(HOLIDAY), key)).toBe(true);
    expect(selection()).toEqual(["false", "true", "false"]);
  });

  it("makes the first row the tab stop again once the selected row is removed", async () => {
    await renderThree();
    await clickRow(HOLIDAY);
    expect(tabIndexes()).toEqual(["-1", "0", "-1"]);

    await userEvent.click(screen.getByRole("button", { name: "Remove Holiday.mov" }));

    expect(selection()).toEqual(["false", "false"]);
    expect(tabIndexes()).toEqual(["0", "-1"]);
  });

  it("keeps a row selected, in the tab order and focused when its probe answers", async () => {
    const holiday = pending();
    backend.probeFile = (path) =>
      path === HOLIDAY ? holiday.promise : Promise.resolve(MEDIA[path]);
    renderLibrary();
    await addFiles([FILM, HOLIDAY]);
    await clickRow(HOLIDAY);
    expect(cells(HOLIDAY)).toEqual(["Holiday.mov", "–", "Reading…"]);
    expect(selection()).toEqual(["false", "true"]);
    expect(row(HOLIDAY)).toHaveFocus();

    await act(async () => {
      holiday.resolve(MEDIA[HOLIDAY]);
    });

    await waitFor(() =>
      expect(cells(HOLIDAY)).toEqual(["Holiday.mov", "4:31", "H.264 · AAC Stereo"]),
    );
    expect(selection()).toEqual(["false", "true"]);
    expect(tabIndexes()).toEqual(["-1", "0"]);
    expect(row(HOLIDAY)).toHaveFocus();
  });
});

describe("Library poster", () => {
  const THUMBS = "/cache/thumbs/0123456789abcdef";

  /** Delivers the thumbnails of `path` as the backend would. */
  function thumbnailsReady(path: string) {
    act(() => {
      for (const handler of [...(events.handlers.get("thumbnails://ready") ?? [])]) {
        handler({
          event: "thumbnails://ready",
          id: 1,
          payload: {
            path,
            poster: `${THUMBS}/poster.jpg`,
            strip: [`${THUMBS}/strip-00.jpg`],
          },
        });
      }
    });
  }

  /** The Name cell of the row of `path`. */
  function nameCell(path: string) {
    return within(table()).getByTitle(path);
  }

  /** Whether `element` comes before the text `name` inside `cell`. */
  function comesBeforeName(cell: HTMLElement, element: Element, name: string) {
    const walker = document.createTreeWalker(cell, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
      if (node.textContent?.includes(name)) {
        return (element.compareDocumentPosition(node) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
      }
    }
    throw new Error(`"${name}" is not in the cell`);
  }

  async function addFilm() {
    renderLibrary();
    await addFiles([FILM]);
    await waitFor(() =>
      expect(cells(FILM)).toEqual(["Film (2020).mkv", "1:52:10", "HEVC · AC-3 5.1"]),
    );
  }

  it("shows a hidden placeholder before the name until the thumbnails arrive", async () => {
    await addFilm();

    const cell = nameCell(FILM);
    const placeholder = cell.querySelector(".library-poster");
    expect(placeholder).not.toBeNull();
    expect(placeholder!.tagName).not.toBe("IMG");
    expect(placeholder).toHaveAttribute("aria-hidden", "true");
    expect(comesBeforeName(cell, placeholder!, "Film (2020).mkv")).toBe(true);
    expect(within(table()).getByRole("rowheader", { name: "Film (2020).mkv" })).toBe(cell);
    expect(cell.textContent?.trim()).toBe("Film (2020).mkv");
    expect(cell.querySelectorAll("img")).toHaveLength(0);
  });

  it("shows the poster before the name once the thumbnails arrive, the name unchanged", async () => {
    await addFilm();

    thumbnailsReady(FILM);

    const cell = nameCell(FILM);
    const poster = await waitFor(() => {
      const found = cell.querySelector("img");
      expect(found).not.toBeNull();
      return found!;
    });
    expect(poster).toHaveAttribute(
      "src",
      `asset://localhost/${encodeURIComponent(`${THUMBS}/poster.jpg`)}`,
    );
    expect(poster).toHaveAttribute("alt", "");
    expect(poster).toHaveClass("library-poster");
    expect(poster).toHaveAttribute("loading", "lazy");
    expect(poster).toHaveAttribute("decoding", "async");
    expect(cell.querySelectorAll(".library-poster")).toHaveLength(1);
    expect(comesBeforeName(cell, poster, "Film (2020).mkv")).toBe(true);
    expect(within(table()).getByRole("rowheader", { name: "Film (2020).mkv" })).toBe(cell);
    expect(
      within(table())
        .getAllByRole("columnheader")
        .map((header) => header.textContent?.trim()),
    ).toEqual(["Name", "Duration", "Contents", ""]);
  });

  describe("with a cover", () => {
    const FILM_COVER = "/Users/me/Movies/cover.jpg";
    const SONG = "/Users/me/Music/Song.m4a";
    const SONG_COVER = "/Users/me/Music/cover.png";
    const asset = (path: string) => `asset://localhost/${encodeURIComponent(path)}`;
    const THUMBNAIL_POSTER = asset(`${THUMBS}/poster.jpg`);

    /** The cell's one picture or placeholder. */
    function posterOf(path: string) {
      const found = nameCell(path).querySelectorAll(".library-poster");
      expect(found).toHaveLength(1);
      return found[0]!;
    }

    /** Adds `path`, whose `find_cover` answers `cover`; resolves once the cover is shown. */
    async function addWithCover(path: string, cover: string) {
      backend.findCover = (asked) => Promise.resolve(asked === path ? cover : null);
      renderLibrary();
      await addFiles([path]);
      await waitFor(() => expect(posterOf(path)).toHaveAttribute("src", asset(cover)));
    }

    it("shows the cover before the name before any thumbnails arrived, the name unchanged", async () => {
      await addWithCover(FILM, FILM_COVER);

      const cell = nameCell(FILM);
      const cover = posterOf(FILM);
      expect(cover.tagName).toBe("IMG");
      expect(cover).toHaveAttribute("alt", "");
      expect(cover).toHaveAttribute("loading", "lazy");
      expect(cover).toHaveAttribute("decoding", "async");
      expect(comesBeforeName(cell, cover, "Film (2020).mkv")).toBe(true);
      expect(within(table()).getByRole("rowheader", { name: "Film (2020).mkv" })).toBe(cell);
      expect(cell.textContent?.trim()).toBe("Film (2020).mkv");
    });

    it("shows the cover of a sound-only file", async () => {
      const film = MEDIA[FILM]!;
      const song: MediaInfo = {
        ...film,
        streams: film.streams.filter((each) => each.kind === "audio"),
      };
      backend.probeFile = () => Promise.resolve(song);

      await addWithCover(SONG, SONG_COVER);

      expect(posterOf(SONG)).toHaveAttribute("src", asset(SONG_COVER));
    });

    it("keeps the cover when the thumbnails arrive", async () => {
      await addWithCover(FILM, FILM_COVER);

      thumbnailsReady(FILM);
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0));
      });

      expect(posterOf(FILM)).toHaveAttribute("src", asset(FILM_COVER));
    });

    it("shows the thumbnail poster instead when the cover cannot be loaded", async () => {
      await addWithCover(FILM, FILM_COVER);
      thumbnailsReady(FILM);

      fireEvent.error(posterOf(FILM));

      await waitFor(() => expect(posterOf(FILM)).toHaveAttribute("src", THUMBNAIL_POSTER));
    });

    it("shows the placeholder when the cover cannot be loaded, and later thumbnails, never the cover", async () => {
      await addWithCover(FILM, FILM_COVER);

      fireEvent.error(posterOf(FILM));

      await waitFor(() => expect(posterOf(FILM).tagName).not.toBe("IMG"));
      expect(posterOf(FILM)).toHaveAttribute("aria-hidden", "true");

      thumbnailsReady(FILM);

      await waitFor(() => expect(posterOf(FILM)).toHaveAttribute("src", THUMBNAIL_POSTER));
    });
  });
});

describe("Library opening", () => {
  /** The library as the probe component saw it on its latest render. */
  let latest: LibraryState | null = null;

  function LibraryProbe() {
    latest = useLibrary();
    return null;
  }

  function opened() {
    if (latest === null) throw new Error("the probe component has not rendered");
    return latest.opened;
  }

  /** `aria-selected` of every body row, in order. */
  function selection() {
    return within(table())
      .getAllByRole("row")
      .slice(1)
      .map((element) => element.getAttribute("aria-selected"));
  }

  /**
   * Renders the Library with a probe beside it and adds Film (still being read), Holiday (read)
   * and notes.txt (failed).
   */
  async function renderThree() {
    latest = null;
    backend.probeFile = (path) => {
      if (path === FILM) return pending().promise;
      if (path in MEDIA) return Promise.resolve(MEDIA[path]);
      return Promise.reject(UNREADABLE);
    };
    render(
      <ErrorProvider>
        <ErrorBanner />
        <LibraryProvider>
          <Library />
          <LibraryProbe />
        </LibraryProvider>
      </ErrorProvider>,
    );
    await addFiles([FILM, HOLIDAY, NOTES]);
    await waitFor(() => expect(within(row(NOTES)).getByText(UNREADABLE.message)).toBeVisible());
    await waitFor(() =>
      expect(cells(HOLIDAY)).toEqual(["Holiday.mov", "4:31", "H.264 · AAC Stereo"]),
    );
    expect(cells(FILM)).toEqual(["Film (2020).mkv", "–", "Reading…"]);
  }

  it("opens and selects a read file with a double-click on its row", async () => {
    await renderThree();
    expect(opened()).toBeNull();

    await userEvent.dblClick(within(table()).getByTitle(HOLIDAY));

    expect(opened()).toBe(HOLIDAY);
    expect(selection()).toEqual(["false", "true", "false"]);
  });

  it("opens and selects a read file with Enter on its row, preventing the default", async () => {
    await renderThree();
    act(() => row(HOLIDAY).focus());

    expect(fireEvent.keyDown(row(HOLIDAY), { key: "Enter" })).toBe(false);

    expect(opened()).toBe(HOLIDAY);
    expect(selection()).toEqual(["false", "true", "false"]);
  });

  it("only selects a read file with Space", async () => {
    await renderThree();
    act(() => row(HOLIDAY).focus());

    fireEvent.keyDown(row(HOLIDAY), { key: " " });

    expect(opened()).toBeNull();
    expect(selection()).toEqual(["false", "true", "false"]);
  });

  it.each([
    ["still being read", FILM, ["true", "false", "false"]],
    ["whose file failed", NOTES, ["false", "false", "true"]],
  ])("opens no row %s, by double-click or Enter, and Enter still selects it", async (_name, path, selected) => {
    await renderThree();

    await userEvent.dblClick(within(table()).getByTitle(path));

    expect(opened()).toBeNull();

    act(() => latest?.select(null));
    act(() => row(path).focus());
    fireEvent.keyDown(row(path), { key: "Enter" });

    expect(opened()).toBeNull();
    expect(selection()).toEqual(selected);
  });
});

describe("Library inspector", () => {
  function inspector() {
    return screen.queryByRole("region", { name: "Inspector" });
  }

  it("is shown after the table while there are files, shows the row clicked, and goes with Clear", async () => {
    renderLibrary();
    expect(inspector()).not.toBeInTheDocument();

    await addFiles([FILM, HOLIDAY]);

    const region = inspector();
    expect(region).toBeInTheDocument();
    expect(table()).not.toContainElement(region);
    expect(
      table().compareDocumentPosition(region!) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();

    await userEvent.click(within(table()).getByTitle(HOLIDAY));

    expect(
      within(inspector()!).getByRole("heading", { level: 2, name: "Holiday.mov" }),
    ).toBeInTheDocument();

    await userEvent.click(toolbarButton("Clear"));

    expect(inspector()).not.toBeInTheDocument();
  });
});
