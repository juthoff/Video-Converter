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
 * 16. A truncated expansion says that only the first 10,000 files were added: paragraph text.
 *
 * Rows (`../format` is the real module, with `formatDuration` and `mainCodecs` wrapped in spies)
 * 17. Each Remove button is named "Remove <file name>" by `aria-label` and reads "Remove":
 *     `aria-label`, accessible name, text.
 * 18. When one file's probe answers, the other rows keep their elements: identity of the `tr`
 *     and its cells.
 * 19. When one file's probe answers, the other rows are not rendered again: arguments of the
 *     calls to `formatDuration` and `mainCodecs`.
 */
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MediaInfo, MediaStream } from "../backend";
import { ErrorBanner, ErrorProvider } from "../errors";
import { formatDuration, mainCodecs } from "../format";
import { LibraryProvider } from "../library/LibraryProvider";
import { Library } from "./Library";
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
    Promise.resolve({ files: paths, truncated: false }),
  probeFile: (path: string): Promise<unknown> =>
    Promise.reject(new Error(`unexpected probe of ${path}`)),
}));

vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => backend.isTauri,
  invoke: vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === "expand_paths") return backend.expandPaths(args.paths as string[]);
    if (command === "probe_file") return backend.probeFile(args.path as string);
    throw new Error(`unexpected command ${command}`);
  }),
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
  backend.expandPaths = (paths) => Promise.resolve({ files: paths, truncated: false });
  backend.probeFile = (path) =>
    path in MEDIA ? Promise.resolve(MEDIA[path]) : Promise.reject(UNREADABLE);
  vi.mocked(invoke).mockClear();
  vi.mocked(open).mockClear();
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
    backend.expandPaths = () => Promise.resolve({ files: [FILM, HOLIDAY], truncated: false });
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

  it("says that only the first 10,000 files were added when the expansion was cut short", async () => {
    backend.open = () => Promise.resolve(["/Volumes/Archive"]);
    backend.expandPaths = () => Promise.resolve({ files: [FILM], truncated: true });
    const truncated = "Only the first 10,000 files were added.";
    renderLibrary();
    expect(screen.queryByText(truncated)).not.toBeInTheDocument();

    await userEvent.click(toolbarButton("Add folder"));

    expect(await screen.findByText(truncated)).toBeInTheDocument();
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
