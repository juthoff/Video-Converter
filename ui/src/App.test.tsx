/**
 * Scenarios and the attributes they check:
 * 1. The app starts on the library view and offers all four views: heading, nav buttons,
 *    `aria-current`.
 * 2. A navigation button switches the view: heading, `aria-current`.
 * 3. The footer shows the app version the backend reports: footer text.
 * 4. The sidebar shows the FFmpeg version in use, with its path on hover: text `FFmpeg 9.1`,
 *    its `title`.
 * 5. FFmpeg not found is shown in the sidebar with the reason on hover, and the views still
 *    work: text `FFmpeg not found`, its `title`, heading, nav buttons.
 * 6. Any other FFmpeg failure is shown as not usable: text `FFmpeg not usable`.
 *
 * Backend presence
 * 7. Without a backend (browser preview) no command runs and the sidebar says so, with no alert
 *    and no FFmpeg notice, and the views still switch: calls to `invoke`, footer text, roles
 *    `alert` and `region`, heading.
 *
 * Routing (the view lives in the URL hash)
 * 8. An unknown hash starts on the library view: heading, `aria-current`.
 * 9. A view hash starts on that view: heading, `aria-current`.
 * 10. Choosing a view writes its hash: `window.location.hash`.
 * 11. A hash change switches the view and focuses its heading: heading, `aria-current`, focus.
 *
 * Sidebar keyboard and shortcuts
 * 12. ArrowDown and ArrowUp move focus between the nav buttons and wrap around, without
 *     switching the view: focus, heading, `aria-current`.
 * 13. Home and End move focus to the first and last nav button: focus.
 * 14. With Alt, Ctrl or Meta held, ArrowDown moves no focus: focus.
 * 15. Enter and Space on a focused nav button switch the view: heading, `aria-current`, focus.
 * 16. Ctrl+1..4 and Meta+1..4 switch to the view with that number wherever focus is: heading,
 *     `aria-current`, `window.location.hash`, focus.
 * 17. A shortcut follows the physical key, also when that key types another character (`&` on
 *     a French keyboard) or sits on the number pad, and takes over the key's default action:
 *     heading, `aria-current`, focus, `defaultPrevented`.
 * 18. A digit without a modifier, or Ctrl+5, switches nothing: heading, `aria-current`.
 * 19. A digit with Shift or Alt held as well, a repeated keydown, Ctrl+5 and a digit without a
 *     modifier switch nothing and leave the key's default action alone: heading,
 *     `aria-current`, `defaultPrevented`.
 * 20. Every nav button names its shortcuts: `aria-keyshortcuts`.
 *
 * Focus and view content
 * 21. Every view shows its title and summary inside `main`: heading, summary text.
 * 22. A click moves focus to the new view's heading, which is focusable by script only: focus,
 *     `tabindex`.
 * 23. The first render leaves focus where it is: focus of the heading and of `body`.
 *
 * Error banner (the one place for backend errors)
 * 24. A failing command shows its message in an alert, with the detail hidden until "Details"
 *     is pressed: role `alert`, its text, detail visibility, `aria-expanded`.
 * 25. An error without detail offers no "Details" button: buttons in the alert.
 * 26. "Dismiss" removes the alert: role `alert`.
 * 27. "Dismiss" moves focus to the heading of the view on screen: focus.
 * 28. A second error replaces the first: number of alerts, their text.
 * 29. Message and detail are shown as text, never as markup: alert text, number of `img`
 *     elements.
 *
 * FFmpeg first-run notice
 * 30. A missing or unusable FFmpeg shows the notice with the message and "Check again", not an
 *     alert, and the views still work: region "FFmpeg is needed", its level-2 heading, its text,
 *     button, role `alert`, heading after a switch.
 * 31. "Check again" checks again, shows "Checking…" while it runs and ignores clicks meanwhile,
 *     and removes the notice when FFmpeg is found: calls to `ffmpeg_status`, button name,
 *     `aria-disabled` and focus, region, sidebar text.
 * 32. When the notice goes because "Check again" found FFmpeg, focus moves to the heading of the
 *     view on screen: focus.
 * 33. "Check again" that fails again keeps the notice with the new message: region text.
 * 34. The notice's status line is empty after the app's own check and while a check runs, and
 *     says "FFmpeg is still not usable." after "Check again" failed again, while the button
 *     keeps focus: text of role `status`, focus.
 * 35. Any other failure of the FFmpeg check is an alert, not the notice: role `alert` and its
 *     text, region, sidebar text.
 *
 * StrictMode (React runs every effect twice in development)
 * 36. With FFmpeg found the sidebar shows one FFmpeg line, and there is no alert and no notice:
 *     number of sidebar lines, role `alert`, region.
 * 37. With FFmpeg missing there is one notice whose check has settled, with an empty status
 *     line and no alert: number of regions, `aria-disabled` of "Check again", text of role
 *     `status`, role `alert`.
 * 38. The answer of the check that the second effect run overtook is dropped, even a failure
 *     that would raise an alert: calls to `ffmpeg_status`, role `alert`, sidebar text.
 *
 * Library (shared by all views)
 * 39. The list survives switching views, without reading the files again: rows of grid
 *     "Files" after Queue and back, calls to `probe_file`.
 * 40. Files dropped while another view is shown are added and the Library view is shown:
 *     heading, `aria-current`, arguments of `expand_paths`, rows of grid "Files".
 * 41. The drop zone's status and the Library's status are both there, each with its own text,
 *     during a drag: number of role `status` elements, their texts in document order.
 *
 * Opening a file in the Editor
 * 42. A double-click on the row of a read file shows the Editor with the file's name as its
 *     level-2 heading and asks for its preview: level-1 heading, `aria-current`, level-2
 *     heading in `main`, arguments of `open_preview`.
 * 43. Enter on the focused row of a read file does the same: level-1 heading, level-2 heading,
 *     arguments of `open_preview`.
 * 44. Space on that row only selects it, and the Library stays; Enter then opens it: level-1
 *     heading, `aria-selected`, calls to `open_preview`.
 * 45. A file still being read is not opened by a double-click; once read, it is: level-1
 *     heading, calls to `open_preview`.
 * 46. The opened file is still open after a switch to the Library and back: level-1 headings,
 *     grid "Files", level-2 heading.
 * 47. Opening a file writes the Editor's hash: `window.location.hash`.
 *
 * Routing from outside the sidebar (`showView` in `route.ts`)
 * 48. `showView` writes the view's hash, and the App follows through `hashchange` without
 *     anything else being done: `window.location.hash`, level-1 heading, `aria-current`.
 *
 * Cover
 * 49. A file added with Add files whose `find_cover` answers `/videos/cover.jpg` shows the small
 *     copy of that picture in its row and, once the row is selected, the picture in the
 *     inspector with its file name:
 *     arguments of `find_cover`, `src` of the row's `.library-poster`, `src` of the
 *     inspector's `.inspector-cover`, text of the inspector's "Cover" value.
 */
import { invoke } from "@tauri-apps/api/core";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { showView } from "./route";
import { VIEWS } from "./views/views";

/** What the fake backend answers; each test may replace it. */
const backend = vi.hoisted(() => ({
  isTauri: true,
  appInfo: (): Promise<unknown> => Promise.resolve(null),
  ffmpegStatus: (): Promise<unknown> => Promise.resolve(null),
  /** What the user picks in the backend's file dialog: nothing. */
  open: (): Promise<unknown> => Promise.resolve([]),
  expandPaths: (paths: string[]): Promise<unknown> =>
    Promise.resolve({
      files: paths,
      leftOut: null,
      skippedDeep: false,
      maxFiles: 10000,
      maxDepth: 16,
      unreadable: 0,
    }),
  probeFile: (path: string): Promise<unknown> =>
    Promise.reject(new Error(`unexpected probe of ${path}`)),
  openPreview: (path: string): Promise<unknown> =>
    Promise.resolve({ kind: "direct", path, reason: null, ticket: null }),
  /** The cover found beside the file at `path`: none. */
  findCover: (() => Promise.resolve(null)) as (path: string) => Promise<unknown>,
}));

vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => backend.isTauri,
  invoke: vi.fn(async (command: string, args?: Record<string, unknown>) => {
    if (command === "app_info") return backend.appInfo();
    if (command === "ffmpeg_status") return backend.ffmpegStatus();
    if (command === "pick_files" || command === "pick_folders") return backend.open();
    if (command === "expand_paths") return backend.expandPaths(args?.paths as string[]);
    if (command === "probe_file") return backend.probeFile(args?.path as string);
    if (command === "find_cover") return backend.findCover(args?.path as string);
    if (command === "small_cover") return "/cache/thumbs/0123456789abcdef/cover.jpg";
    if (command === "open_preview") return backend.openPreview(args?.path as string);
    if (command === "cancel_preview") return null;
    // No exports yet; the Queue follows the list.
    if (command === "list_exports") return [];
    // The library's assessment of a read file (issue #20): not this file's business, never answered.
    if (command === "plan_export") return new Promise(() => undefined);
    throw new Error(`unexpected command ${command}`);
  }),
  convertFileSrc: (path: string) => `asset://localhost/${encodeURIComponent(path)}`,
}));

// The library listens for thumbnails; none arrive in these tests.
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => undefined)),
}));

/** Tauri's drag-and-drop subscription: the handlers subscribed right now. */
const dragDrop = vi.hoisted(() => {
  const handlers = new Set<(event: { event: string; id: number; payload: unknown }) => void>();
  return {
    handlers,
    onDragDropEvent: (
      handler: (event: { event: string; id: number; payload: unknown }) => void,
    ) => {
      handlers.add(handler);
      return Promise.resolve(() => {
        handlers.delete(handler);
      });
    },
  };
});

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: dragDrop.onDragDropEvent }),
}));

const APP_INFO = { name: "Video Converter", version: "9.9.9" };

const FFMPEG_STATUS = {
  source: "path",
  ffmpeg: { path: "/opt/homebrew/bin/ffmpeg", version: "9.1" },
  ffprobe: { path: "/opt/homebrew/bin/ffprobe", version: "9.1" },
};

const NOT_FOUND_MESSAGE =
  "FFmpeg was not found. Install FFmpeg 6.0 or newer and make sure it is on your PATH.";

const NOT_FOUND = { kind: "ffmpeg_not_found", message: NOT_FOUND_MESSAGE, detail: null };

const IO_ERROR = {
  kind: "io",
  message: "The app information could not be read.",
  detail: "disk on fire (os error 5)",
};

const NAV_NAMES = ["Library", "Editor", "Export", "Queue"] as const;

const FILM = "/Users/me/Movies/Film (2020).mkv";
const HOLIDAY = "/Users/me/Movies/Holiday.mov";

/** What `probe_file` answers: a readable file without streams. */
const NO_STREAMS = {
  container: "matroska,webm",
  containerName: null,
  duration: 6730,
  size: null,
  bitRate: null,
  streams: [],
  tags: [],
  chapters: [],
  mp4Layout: null,
};

function probeFileCalls() {
  return vi.mocked(invoke).mock.calls.filter(([command]) => command === "probe_file").length;
}

/** The full paths of the rows in the Library's grid "Files", in order. */
function libraryRows() {
  return within(screen.getByRole("grid", { name: "Files" }))
    .getAllByTitle(/^\//)
    .map((element) => element.getAttribute("title"));
}

/** Delivers a drag-and-drop payload as Tauri would, to every handler still subscribed. */
function emitDragDrop(payload: unknown) {
  act(() => {
    for (const handler of [...dragDrop.handlers]) {
      handler({ event: "tauri://drag-drop", id: 1, payload });
    }
  });
}

function sidebar() {
  return within(screen.getByRole("navigation", { name: "Views" }));
}

function navButton(name: string) {
  return sidebar().getByRole("button", { name });
}

function heading(name: string) {
  return screen.getByRole("heading", { level: 1, name });
}

function ffmpegNotice() {
  return screen.queryByRole("region", { name: "FFmpeg is needed" });
}

function ffmpegStatusCalls() {
  return vi.mocked(invoke).mock.calls.filter(([command]) => command === "ffmpeg_status").length;
}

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

/**
 * Presses a key on the window, where the shortcuts listen. Returns whether the app took the key
 * over, that is called `preventDefault` on it.
 */
function pressOnWindow(init: KeyboardEventInit): boolean {
  return !fireEvent.keyDown(window, init);
}

/** Asserts a text is not shown: either not rendered at all or rendered hidden. */
function expectNotShown(text: string) {
  const element = screen.queryByText(text);
  if (element !== null) expect(element).not.toBeVisible();
}

beforeEach(() => {
  backend.isTauri = true;
  backend.appInfo = () => Promise.resolve(APP_INFO);
  backend.ffmpegStatus = () => Promise.resolve(FFMPEG_STATUS);
  backend.open = () => Promise.resolve([]);
  backend.expandPaths = (paths) =>
    Promise.resolve({
      files: paths,
      leftOut: null,
      skippedDeep: false,
      maxFiles: 10000,
      maxDepth: 16,
      unreadable: 0,
    });
  backend.probeFile = () => Promise.resolve(NO_STREAMS);
  backend.openPreview = (path) => Promise.resolve({ kind: "direct", path, reason: null, ticket: null });
  backend.findCover = () => Promise.resolve(null);
  dragDrop.handlers.clear();
  vi.mocked(invoke).mockClear();
  // `replaceState` rather than `location.hash = ""`: jsdom fires `hashchange` for a hash
  // assignment a task later, which would reach the next test's App.
  window.history.replaceState(null, "", window.location.pathname);
});

describe("App", () => {
  it("starts on the library view and offers all four views", () => {
    render(<App />);

    expect(screen.getByRole("heading", { level: 1, name: "Library" })).toBeInTheDocument();
    for (const name of ["Library", "Editor", "Export", "Queue"]) {
      expect(screen.getByRole("button", { name })).toBeInTheDocument();
    }
    expect(screen.getByRole("button", { name: "Library" })).toHaveAttribute("aria-current", "page");
  });

  it("switches the view when a navigation button is pressed", async () => {
    render(<App />);

    await userEvent.click(screen.getByRole("button", { name: "Editor" }));

    expect(screen.getByRole("heading", { level: 1, name: "Editor" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Editor" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("button", { name: "Library" })).not.toHaveAttribute("aria-current");
  });

  it("shows the version the backend reports", async () => {
    render(<App />);

    expect(await screen.findByText("Video Converter 9.9.9")).toBeInTheDocument();
  });

  it("shows the FFmpeg version in the sidebar with its path on hover", async () => {
    render(<App />);

    const ffmpeg = await sidebar().findByText("FFmpeg 9.1");

    expect(ffmpeg).toHaveAttribute("title", "/opt/homebrew/bin/ffmpeg");
  });

  it("shows FFmpeg not found with the reason on hover and keeps the views working", async () => {
    backend.ffmpegStatus = () =>
      Promise.reject({ kind: "ffmpeg_not_found", message: NOT_FOUND_MESSAGE, detail: null });

    render(<App />);

    const ffmpeg = await sidebar().findByText("FFmpeg not found");
    expect(ffmpeg).toHaveAttribute("title", NOT_FOUND_MESSAGE);
    expect(screen.getByRole("heading", { level: 1, name: "Library" })).toBeInTheDocument();
    for (const name of ["Library", "Editor", "Export", "Queue"]) {
      expect(screen.getByRole("button", { name })).toBeInTheDocument();
    }
  });

  it.each(["ffmpeg_too_old", "ffmpeg_missing_encoder", "ffmpeg_unusable", "internal"])(
    "shows FFmpeg not usable when the check fails with %s",
    async (kind) => {
      backend.ffmpegStatus = () =>
        Promise.reject({ kind, message: "FFmpeg cannot be used.", detail: null });

      render(<App />);

      expect(await sidebar().findByText("FFmpeg not usable")).toBeInTheDocument();
    },
  );
});

describe("App without a backend", () => {
  it("runs no command, says it is a browser preview and keeps the views working", async () => {
    backend.isTauri = false;

    render(<App />);

    expect(await sidebar().findByText("Browser preview, no backend")).toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalled();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(ffmpegNotice()).not.toBeInTheDocument();

    await userEvent.click(navButton("Export"));

    expect(heading("Export")).toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalled();
  });
});

describe("App routing", () => {
  it("starts on the library view when the hash names no view", () => {
    window.location.hash = "#/nope";

    render(<App />);

    expect(heading("Library")).toBeInTheDocument();
    expect(navButton("Library")).toHaveAttribute("aria-current", "page");
  });

  it("starts on the view the hash names", () => {
    window.location.hash = "#/queue";

    render(<App />);

    expect(heading("Queue")).toBeInTheDocument();
    expect(navButton("Queue")).toHaveAttribute("aria-current", "page");
    expect(navButton("Library")).not.toHaveAttribute("aria-current");
  });

  it("writes the chosen view into the hash", async () => {
    render(<App />);

    await userEvent.click(navButton("Editor"));

    expect(window.location.hash).toBe("#/editor");
  });

  it("switches the view and focuses its heading when the hash changes", () => {
    render(<App />);

    act(() => {
      window.location.hash = "#/export";
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });

    expect(heading("Export")).toBeInTheDocument();
    expect(navButton("Export")).toHaveAttribute("aria-current", "page");
    expect(heading("Export")).toHaveFocus();
  });
});

describe("App sidebar keyboard", () => {
  it("moves focus with ArrowDown and ArrowUp, wrapping around, without switching the view", async () => {
    render(<App />);
    act(() => navButton("Library").focus());

    await userEvent.keyboard("{ArrowDown}");
    expect(navButton("Editor")).toHaveFocus();

    await userEvent.keyboard("{ArrowUp}{ArrowUp}");
    expect(navButton("Queue")).toHaveFocus();

    await userEvent.keyboard("{ArrowDown}");
    expect(navButton("Library")).toHaveFocus();

    expect(heading("Library")).toBeInTheDocument();
    expect(navButton("Library")).toHaveAttribute("aria-current", "page");
  });

  it("moves focus to the last button with End and to the first with Home", async () => {
    render(<App />);
    act(() => navButton("Editor").focus());

    await userEvent.keyboard("{End}");
    expect(navButton("Queue")).toHaveFocus();

    await userEvent.keyboard("{Home}");
    expect(navButton("Library")).toHaveFocus();
  });

  it.each(["Alt", "Control", "Meta"])(
    "moves no focus with ArrowDown while %s is held",
    async (modifier) => {
      render(<App />);
      act(() => navButton("Editor").focus());

      await userEvent.keyboard(`{${modifier}>}{ArrowDown}{/${modifier}}`);

      expect(navButton("Editor")).toHaveFocus();
    },
  );

  it.each([
    ["Enter", "{Enter}"],
    ["Space", " "],
  ])("switches to the focused view with %s", async (_key, keys) => {
    render(<App />);
    act(() => navButton("Library").focus());

    await userEvent.keyboard(`{ArrowDown}${keys}`);

    expect(heading("Editor")).toBeInTheDocument();
    expect(navButton("Editor")).toHaveAttribute("aria-current", "page");
    expect(heading("Editor")).toHaveFocus();
  });

  it.each(
    ["Control", "Meta"].flatMap((modifier) =>
      VIEWS.map((view, index) => ({ modifier, digit: index + 1, id: view.id, title: view.title })),
    ),
  )("switches to $title with $modifier+$digit", async ({ modifier, digit, id, title }) => {
    // Start somewhere else, so the shortcut has something to switch.
    window.location.hash = id === "library" ? "#/queue" : "#/library";
    render(<App />);

    await userEvent.keyboard(`{${modifier}>}${digit}{/${modifier}}`);

    expect(heading(title)).toBeInTheDocument();
    expect(navButton(title)).toHaveAttribute("aria-current", "page");
    expect(window.location.hash).toBe(`#/${id}`);
    expect(heading(title)).toHaveFocus();
  });

  it("switches with a shortcut while a nav button has focus", async () => {
    render(<App />);
    act(() => navButton("Library").focus());

    await userEvent.keyboard("{Meta>}3{/Meta}");

    expect(heading("Export")).toBeInTheDocument();
    expect(heading("Export")).toHaveFocus();
  });

  it.each([
    {
      name: "Ctrl and the key that types & on a French keyboard",
      init: { key: "&", code: "Digit1", ctrlKey: true },
      title: "Library",
    },
    {
      name: "Meta and 3 on the number pad",
      init: { key: "3", code: "Numpad3", metaKey: true },
      title: "Export",
    },
  ])("switches to $title with $name and takes over the key", ({ init, title }) => {
    window.location.hash = "#/queue";
    render(<App />);

    const taken = pressOnWindow(init);

    expect(heading(title)).toBeInTheDocument();
    expect(navButton(title)).toHaveAttribute("aria-current", "page");
    expect(heading(title)).toHaveFocus();
    expect(taken).toBe(true);
  });

  it.each([
    { name: "Ctrl+Shift+1", init: { key: "!", code: "Digit1", ctrlKey: true, shiftKey: true } },
    { name: "Ctrl+Alt+1", init: { key: "1", code: "Digit1", ctrlKey: true, altKey: true } },
    { name: "a repeated Ctrl+1", init: { key: "1", code: "Digit1", ctrlKey: true, repeat: true } },
    { name: "Ctrl+5", init: { key: "5", code: "Digit5", ctrlKey: true } },
    { name: "1 without a modifier", init: { key: "1", code: "Digit1" } },
  ])("switches nothing on $name and leaves the key alone", ({ init }) => {
    window.location.hash = "#/queue";
    render(<App />);

    const taken = pressOnWindow(init);

    expect(heading("Queue")).toBeInTheDocument();
    expect(navButton("Queue")).toHaveAttribute("aria-current", "page");
    expect(taken).toBe(false);
  });

  it.each([
    ["a digit without a modifier", "2"],
    ["Ctrl+5", "{Control>}5{/Control}"],
  ])("switches nothing on %s", async (_name, keys) => {
    render(<App />);

    await userEvent.keyboard(keys);

    expect(heading("Library")).toBeInTheDocument();
    expect(navButton("Library")).toHaveAttribute("aria-current", "page");
  });

  it("names the shortcuts on every nav button", () => {
    render(<App />);

    NAV_NAMES.forEach((name, index) => {
      expect(navButton(name)).toHaveAttribute(
        "aria-keyshortcuts",
        `Control+${index + 1} Meta+${index + 1}`,
      );
    });
  });
});

describe("App focus and view content", () => {
  it.each(VIEWS.map((view) => ({ ...view })))(
    "shows the title and summary of $title in main",
    ({ id, title, summary }) => {
      window.location.hash = `#/${id}`;

      render(<App />);

      const main = within(screen.getByRole("main"));
      expect(main.getByRole("heading", { level: 1, name: title })).toBeInTheDocument();
      expect(main.getByText(summary)).toBeInTheDocument();
    },
  );

  it("moves focus to the heading of the view a click chose", async () => {
    render(<App />);

    await userEvent.click(navButton("Queue"));

    expect(heading("Queue")).toHaveFocus();
    expect(heading("Queue")).toHaveAttribute("tabindex", "-1");
  });

  it("leaves focus alone on the first render", async () => {
    render(<App />);

    await sidebar().findByText("FFmpeg 9.1");

    expect(heading("Library")).not.toHaveFocus();
    expect(document.body).toHaveFocus();
  });
});

describe("App error banner", () => {
  it("shows a failing command's message, with the detail behind Details", async () => {
    backend.appInfo = () => Promise.reject(IO_ERROR);

    render(<App />);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(IO_ERROR.message);
    const details = within(alert).getByRole("button", { name: "Details" });
    expect(details).toHaveAttribute("aria-expanded", "false");
    expectNotShown(IO_ERROR.detail);

    await userEvent.click(details);

    expect(within(alert).getByText(IO_ERROR.detail)).toBeVisible();
    expect(details).toHaveAttribute("aria-expanded", "true");
  });

  it("offers no Details button for an error without detail", async () => {
    backend.appInfo = () => Promise.reject({ ...IO_ERROR, detail: null });

    render(<App />);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(IO_ERROR.message);
    expect(within(alert).queryByRole("button", { name: "Details" })).not.toBeInTheDocument();
  });

  it("removes the alert when Dismiss is pressed", async () => {
    backend.appInfo = () => Promise.reject(IO_ERROR);
    render(<App />);
    const alert = await screen.findByRole("alert");

    await userEvent.click(within(alert).getByRole("button", { name: "Dismiss" }));

    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("moves focus to the heading of the view on screen when Dismiss is pressed", async () => {
    window.location.hash = "#/export";
    backend.appInfo = () => Promise.reject(IO_ERROR);
    render(<App />);
    const alert = await screen.findByRole("alert");

    await userEvent.click(within(alert).getByRole("button", { name: "Dismiss" }));

    expect(heading("Export")).toHaveFocus();
  });

  it("replaces the first error with the second", async () => {
    const appInfo = pending();
    backend.appInfo = () => appInfo.promise;
    backend.ffmpegStatus = () =>
      Promise.reject({ kind: "internal", message: "The first thing failed.", detail: null });
    render(<App />);
    expect(await screen.findByRole("alert")).toHaveTextContent("The first thing failed.");

    await act(async () => {
      appInfo.reject({ kind: "io", message: "The second thing failed.", detail: null });
    });

    await waitFor(() =>
      expect(screen.getByRole("alert")).toHaveTextContent("The second thing failed."),
    );
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(screen.queryByText("The first thing failed.")).not.toBeInTheDocument();
  });

  it("shows message and detail as text, never as markup", async () => {
    backend.appInfo = () =>
      Promise.reject({
        kind: "io",
        message: "<img src=x onerror=alert(1)>",
        detail: "<img src=y onerror=alert(2)>",
      });
    render(<App />);
    const alert = await screen.findByRole("alert");

    await userEvent.click(within(alert).getByRole("button", { name: "Details" }));

    expect(within(alert).getByText("<img src=x onerror=alert(1)>")).toBeInTheDocument();
    expect(within(alert).getByText("<img src=y onerror=alert(2)>")).toBeInTheDocument();
    expect(document.querySelectorAll("img")).toHaveLength(0);
  });
});

describe("App FFmpeg notice", () => {
  it.each(["ffmpeg_not_found", "ffmpeg_too_old", "ffmpeg_missing_encoder", "ffmpeg_unusable"])(
    "shows the FFmpeg notice, not an alert, when the check fails with %s",
    async (kind) => {
      backend.ffmpegStatus = () =>
        Promise.reject({ kind, message: NOT_FOUND_MESSAGE, detail: "searched: /usr/bin" });

      render(<App />);

      const notice = await screen.findByRole("region", { name: "FFmpeg is needed" });
      expect(
        within(notice).getByRole("heading", { level: 2, name: "FFmpeg is needed" }),
      ).toBeInTheDocument();
      expect(within(notice).getByText(NOT_FOUND_MESSAGE)).toBeInTheDocument();
      expect(within(notice).getByRole("button", { name: "Check again" })).toBeEnabled();
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();

      await userEvent.click(navButton("Editor"));

      expect(heading("Editor")).toBeInTheDocument();
    },
  );

  it("checks again, shows Checking… meanwhile and removes the notice when FFmpeg is found", async () => {
    backend.ffmpegStatus = () =>
      Promise.reject({ kind: "ffmpeg_not_found", message: NOT_FOUND_MESSAGE, detail: null });
    render(<App />);
    const notice = await screen.findByRole("region", { name: "FFmpeg is needed" });
    const check = pending();
    backend.ffmpegStatus = () => check.promise;

    await userEvent.click(within(notice).getByRole("button", { name: "Check again" }));

    expect(ffmpegStatusCalls()).toBe(2);
    // `aria-disabled`, not `disabled`: the button must keep keyboard focus while it waits.
    const checking = within(notice).getByRole("button", { name: "Checking…" });
    expect(checking).toHaveAttribute("aria-disabled", "true");
    expect(checking).toHaveFocus();
    await userEvent.click(checking);
    expect(ffmpegStatusCalls()).toBe(2);
    expect(within(notice).queryByRole("button", { name: "Check again" })).not.toBeInTheDocument();

    await act(async () => {
      check.resolve(FFMPEG_STATUS);
    });

    await waitFor(() => expect(ffmpegNotice()).not.toBeInTheDocument());
    expect(sidebar().getByText("FFmpeg 9.1")).toBeInTheDocument();
  });

  it("moves focus to the heading of the view on screen when Check again makes the notice go", async () => {
    window.location.hash = "#/editor";
    backend.ffmpegStatus = () => Promise.reject(NOT_FOUND);
    render(<App />);
    const notice = await screen.findByRole("region", { name: "FFmpeg is needed" });
    backend.ffmpegStatus = () => Promise.resolve(FFMPEG_STATUS);

    await userEvent.click(within(notice).getByRole("button", { name: "Check again" }));

    await waitFor(() => expect(ffmpegNotice()).not.toBeInTheDocument());
    expect(heading("Editor")).toHaveFocus();
  });

  it("keeps the notice with the new message when the check fails again", async () => {
    backend.ffmpegStatus = () =>
      Promise.reject({ kind: "ffmpeg_not_found", message: NOT_FOUND_MESSAGE, detail: null });
    render(<App />);
    const notice = await screen.findByRole("region", { name: "FFmpeg is needed" });
    const tooOld = "FFmpeg 5.1 is too old. Install FFmpeg 6.0 or newer.";
    backend.ffmpegStatus = () =>
      Promise.reject({ kind: "ffmpeg_too_old", message: tooOld, detail: null });

    await userEvent.click(within(notice).getByRole("button", { name: "Check again" }));

    const updated = await screen.findByRole("region", { name: "FFmpeg is needed" });
    await waitFor(() => expect(within(updated).getByText(tooOld)).toBeInTheDocument());
    expect(within(updated).queryByText(NOT_FOUND_MESSAGE)).not.toBeInTheDocument();
    expect(within(updated).getByRole("button", { name: "Check again" })).toBeEnabled();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("says in its status line that FFmpeg is still not usable once Check again failed again", async () => {
    backend.ffmpegStatus = () => Promise.reject(NOT_FOUND);
    render(<App />);
    const notice = await screen.findByRole("region", { name: "FFmpeg is needed" });
    // The first check is the app's own: the user asked nothing, so there is nothing to answer.
    expect(within(notice).getByRole("status")).toBeEmptyDOMElement();
    const check = pending();
    backend.ffmpegStatus = () => check.promise;

    await userEvent.click(within(notice).getByRole("button", { name: "Check again" }));

    expect(within(notice).getByRole("status")).toBeEmptyDOMElement();

    // The same message as before: only the status line tells that the check happened.
    await act(async () => {
      check.reject(NOT_FOUND);
    });

    const updated = await screen.findByRole("region", { name: "FFmpeg is needed" });
    await waitFor(() =>
      expect(within(updated).getByRole("status")).toHaveTextContent(
        "FFmpeg is still not usable.",
      ),
    );
    expect(within(updated).getByRole("button", { name: "Check again" })).toHaveFocus();
  });

  it("shows any other failure of the FFmpeg check as an alert, not the notice", async () => {
    backend.ffmpegStatus = () =>
      Promise.reject({ kind: "internal", message: "The check crashed.", detail: null });

    render(<App />);

    expect(await screen.findByRole("alert")).toHaveTextContent("The check crashed.");
    expect(ffmpegNotice()).not.toBeInTheDocument();
    expect(sidebar().getByText("FFmpeg not usable")).toBeInTheDocument();
  });
});

describe("App in StrictMode", () => {
  function renderStrict() {
    render(
      <StrictMode>
        <App />
      </StrictMode>,
    );
  }

  it("shows one FFmpeg line and no alert or notice when FFmpeg is found", async () => {
    renderStrict();

    await sidebar().findByText("FFmpeg 9.1");

    expect(sidebar().getAllByText(/^FFmpeg/)).toHaveLength(1);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(ffmpegNotice()).not.toBeInTheDocument();
  });

  it("shows one settled notice with an empty status line and no alert when FFmpeg is missing", async () => {
    backend.ffmpegStatus = () => Promise.reject(NOT_FOUND);

    renderStrict();

    const notice = await screen.findByRole("region", { name: "FFmpeg is needed" });
    expect(screen.getAllByRole("region", { name: "FFmpeg is needed" })).toHaveLength(1);
    expect(within(notice).getByRole("button", { name: "Check again" })).toHaveAttribute(
      "aria-disabled",
      "false",
    );
    expect(within(notice).getByRole("status")).toBeEmptyDOMElement();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("drops the answer of the check that the second effect run overtook", async () => {
    const overtaken = pending();
    const latest = pending();
    const answers = [overtaken.promise, latest.promise];
    backend.ffmpegStatus = () => answers.shift() ?? Promise.reject(new Error("a third check"));
    renderStrict();
    // The premise: the effect ran twice, so two checks are under way.
    expect(ffmpegStatusCalls()).toBe(2);

    // The overtaken check answers first, with a failure that would raise an alert if it counted.
    // It is settled first, so it has been handled once the latest answer shows.
    await act(async () => {
      overtaken.reject({ kind: "internal", message: "The overtaken check failed.", detail: null });
      latest.resolve(FFMPEG_STATUS);
    });

    expect(await sidebar().findByText("FFmpeg 9.1")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(sidebar().queryByText("FFmpeg not usable")).not.toBeInTheDocument();
  });
});

describe("App library", () => {
  it("keeps the list when the view is switched, without reading the files again", async () => {
    backend.open = () => Promise.resolve([FILM, HOLIDAY]);
    render(<App />);

    const main = within(screen.getByRole("main"));
    await userEvent.click(main.getByRole("button", { name: "Add files" }));
    await waitFor(() => expect(libraryRows()).toEqual([FILM, HOLIDAY]));
    await waitFor(() => expect(probeFileCalls()).toBe(2));

    await userEvent.click(navButton("Queue"));
    expect(heading("Queue")).toBeInTheDocument();
    expect(screen.queryByRole("grid", { name: "Files" })).not.toBeInTheDocument();
    await userEvent.click(navButton("Library"));

    expect(libraryRows()).toEqual([FILM, HOLIDAY]);
    expect(probeFileCalls()).toBe(2);
  });

  it("adds files dropped while the Editor is shown and shows the Library", async () => {
    window.location.hash = "#/editor";
    render(<App />);
    await sidebar().findByText("FFmpeg 9.1");
    // The premise: the window listens for drops while the Editor is on screen.
    await waitFor(() => expect(dragDrop.handlers.size).toBe(1));

    const position = { type: "Physical", x: 1, y: 1 };
    emitDragDrop({ type: "enter", paths: [FILM, HOLIDAY], position });
    emitDragDrop({ type: "drop", paths: [FILM, HOLIDAY], position });

    expect(await screen.findByRole("heading", { level: 1, name: "Library" })).toBeInTheDocument();
    expect(navButton("Library")).toHaveAttribute("aria-current", "page");
    await waitFor(() => expect(libraryRows()).toEqual([FILM, HOLIDAY]));
    expect(
      vi.mocked(invoke).mock.calls.filter(([command]) => command === "expand_paths"),
    ).toEqual([["expand_paths", { paths: [FILM, HOLIDAY], search: expect.any(Number) }]]);
  });

  it("keeps the drop zone's status and the Library's status side by side", async () => {
    backend.open = () => Promise.resolve([FILM]);
    render(<App />);
    await sidebar().findByText("FFmpeg 9.1");
    await waitFor(() => expect(dragDrop.handlers.size).toBe(1));
    const main = within(screen.getByRole("main"));
    await userEvent.click(main.getByRole("button", { name: "Add files" }));
    await waitFor(() => expect(main.getByRole("status")).toHaveTextContent("1 file in the library."));

    emitDragDrop({ type: "enter", paths: [HOLIDAY], position: { type: "Physical", x: 1, y: 1 } });

    // The drop zone comes first in the document, the Library's summary inside `main`.
    expect(screen.getAllByRole("status").map((status) => status.textContent)).toEqual([
      "Drop to add to the Library",
      "1 file in the library.",
    ]);
  });
});

describe("App opening a file in the Editor", () => {
  function openPreviewCalls() {
    return vi.mocked(invoke).mock.calls.filter(([command]) => command === "open_preview");
  }

  /** The row of the file at `path` in the Library's grid "Files". */
  function row(path: string) {
    const found = within(screen.getByRole("grid", { name: "Files" }))
      .getByTitle(path)
      .closest("tr");
    if (found === null) throw new Error(`no row for ${path}`);
    return found;
  }

  function fileHeading(name: string) {
    return within(screen.getByRole("main")).queryByRole("heading", { level: 2, name });
  }

  /** Adds FILM and HOLIDAY with Add files; resolves once both are read. */
  async function addTwo() {
    backend.open = () => Promise.resolve([FILM, HOLIDAY]);
    render(<App />);
    const main = within(screen.getByRole("main"));
    await userEvent.click(main.getByRole("button", { name: "Add files" }));
    await waitFor(() => expect(libraryRows()).toEqual([FILM, HOLIDAY]));
    await waitFor(() => expect(main.getByRole("status")).toHaveTextContent("2 files in the library."));
  }

  it("shows the Editor with the file and asks for its preview on a double-click", async () => {
    await addTwo();

    await userEvent.dblClick(within(row(FILM)).getByTitle(FILM));

    expect(await screen.findByRole("heading", { level: 1, name: "Editor" })).toBeInTheDocument();
    expect(navButton("Editor")).toHaveAttribute("aria-current", "page");
    expect(fileHeading("Film (2020).mkv")).toBeInTheDocument();
    await waitFor(() => expect(openPreviewCalls()).toEqual([["open_preview", { path: FILM }]]));
  });

  it("shows the Editor with the file and asks for its preview on Enter", async () => {
    await addTwo();
    act(() => row(HOLIDAY).focus());

    fireEvent.keyDown(row(HOLIDAY), { key: "Enter" });

    expect(await screen.findByRole("heading", { level: 1, name: "Editor" })).toBeInTheDocument();
    expect(fileHeading("Holiday.mov")).toBeInTheDocument();
    await waitFor(() => expect(openPreviewCalls()).toEqual([["open_preview", { path: HOLIDAY }]]));
  });

  it("only selects the row on Space and stays in the Library, where Enter then opens it", async () => {
    await addTwo();
    act(() => row(HOLIDAY).focus());

    fireEvent.keyDown(row(HOLIDAY), { key: " " });

    expect(heading("Library")).toBeInTheDocument();
    expect(row(HOLIDAY)).toHaveAttribute("aria-selected", "true");
    expect(openPreviewCalls()).toEqual([]);

    fireEvent.keyDown(row(HOLIDAY), { key: "Enter" });

    expect(await screen.findByRole("heading", { level: 1, name: "Editor" })).toBeInTheDocument();
  });

  it("does not open a file while it is read, and opens it once it is", async () => {
    let answer!: (media: unknown) => void;
    backend.probeFile = () => new Promise((resolve) => (answer = resolve));
    backend.open = () => Promise.resolve([FILM]);
    render(<App />);
    const main = within(screen.getByRole("main"));
    await userEvent.click(main.getByRole("button", { name: "Add files" }));
    await waitFor(() => expect(libraryRows()).toEqual([FILM]));

    await userEvent.dblClick(within(row(FILM)).getByTitle(FILM));

    expect(heading("Library")).toBeInTheDocument();
    expect(openPreviewCalls()).toEqual([]);

    await act(async () => answer(NO_STREAMS));
    await waitFor(() => expect(main.getByRole("status")).toHaveTextContent("1 file in the library."));
    await userEvent.dblClick(within(row(FILM)).getByTitle(FILM));

    expect(await screen.findByRole("heading", { level: 1, name: "Editor" })).toBeInTheDocument();
    await waitFor(() => expect(openPreviewCalls()).toEqual([["open_preview", { path: FILM }]]));
  });

  it("keeps the opened file across a switch to the Library and back", async () => {
    await addTwo();
    await userEvent.dblClick(within(row(FILM)).getByTitle(FILM));
    expect(await screen.findByRole("heading", { level: 1, name: "Editor" })).toBeInTheDocument();

    await userEvent.click(navButton("Library"));

    expect(heading("Library")).toBeInTheDocument();
    expect(screen.getByRole("grid", { name: "Files" })).toBeInTheDocument();

    await userEvent.click(navButton("Editor"));

    expect(heading("Editor")).toBeInTheDocument();
    expect(fileHeading("Film (2020).mkv")).toBeInTheDocument();
  });

  it("writes the Editor's hash when a file is opened", async () => {
    await addTwo();
    expect(window.location.hash).toBe("");

    await userEvent.dblClick(within(row(FILM)).getByTitle(FILM));

    expect(window.location.hash).toBe("#/editor");
    expect(await screen.findByRole("heading", { level: 1, name: "Editor" })).toBeInTheDocument();
  });
});

describe("App cover", () => {
  it("shows the cover found beside an added file in its row and in the inspector", async () => {
    const video = "/videos/Holiday.mov";
    const cover = "asset://localhost/%2Fvideos%2Fcover.jpg";
    const small = "asset://localhost/%2Fcache%2Fthumbs%2F0123456789abcdef%2Fcover.jpg";
    backend.open = () => Promise.resolve([video]);
    backend.findCover = (path) => Promise.resolve(path === video ? "/videos/cover.jpg" : null);
    render(<App />);
    const main = within(screen.getByRole("main"));

    await userEvent.click(main.getByRole("button", { name: "Add files" }));
    await waitFor(() => expect(libraryRows()).toEqual([video]));

    const name = within(screen.getByRole("grid", { name: "Files" })).getByTitle(video);
    await waitFor(() =>
      expect(name.querySelector(".library-poster")).toHaveAttribute("src", small),
    );
    expect(
      vi.mocked(invoke).mock.calls.filter(([command]) => command === "find_cover"),
    ).toEqual([["find_cover", { path: video }]]);

    await userEvent.click(name);

    const inspector = screen.getByRole("region", { name: "Inspector" });
    expect(inspector.querySelector(".inspector-cover")).toHaveAttribute("src", cover);
    expect(within(inspector).getByText("Cover").nextElementSibling).toHaveTextContent(
      /cover\.jpg.*beside the file/,
    );
  });
});

describe("App routing through showView", () => {
  it("writes the view's hash and follows it through hashchange", async () => {
    render(<App />);

    act(() => showView("queue"));

    expect(window.location.hash).toBe("#/queue");
    expect(await screen.findByRole("heading", { level: 1, name: "Queue" })).toBeInTheDocument();
    expect(navButton("Queue")).toHaveAttribute("aria-current", "page");
    expect(navButton("Library")).not.toHaveAttribute("aria-current");
  });
});
