/**
 * Scenarios and the attributes they check (the Library view with long lists, inside
 * ErrorProvider and LibraryProvider, with the backend faked; files are added through
 * `useLibrary()`). `Library.test.tsx` has the view with a few files.
 *
 * Only the rows around the part of the list that can be seen are in the document; gap rows take
 * the place of the others. jsdom lays nothing out: the list's place comes from a faked
 * `getBoundingClientRect` of the table's body, and the window is 768 px high, 13.7 rows.
 * "Places" below means: every row in the document has the `aria-rowindex` and the file of its
 * place in the whole list, rows and gaps (class, `aria-hidden`, height) add up to all files, and
 * the row of each place is where rows of one height put it.
 *
 * The window
 * 1. Of 10,000 files, those that can be seen and 10 more are in the document, fewer than 100 in
 *    all, while the grid says how many there are: number of `tr`, `aria-rowcount`, places.
 * 2. A row is 56 px high, and the table hands that to the style sheet: `ROW_HEIGHT`,
 *    `--row-height` of the table.
 * 3. Scrolled to the middle, whichever element scrolled, the rows seen there are in the document
 *    with 10 more on both sides, and so is the first row, the tab stop, but not the rows between:
 *    places, `tabindex` of every row.
 * 4. Scrolled to the end, the last row is in the document and no gap is after it; scrolled back,
 *    the list is as at first: places, class of the last row.
 * 5. A higher window shows more rows: places.
 * 6. Three files are all in the document, without gaps: places, number of gap rows.
 *
 * The tab stop outside the window
 * 7. The selected row, scrolled far out above or below, stays in the document as the same
 *    element, focused and in the tab order: places, element identity, focus, `tabindex`.
 *
 * Keyboard
 * 8. ArrowDown on the last row in the document selects and focuses the next one, and so on:
 *    focus, `aria-selected`, places.
 * 9. End on the first row selects and focuses the last of all files, Home the first again:
 *    focus, `aria-selected`, places.
 * 10. ArrowDown and ArrowUp on a focused row far outside the window go to its neighbours: focus,
 *     `aria-selected`, places.
 * 11. Space on a row of a scrolled list selects that row's file: `aria-selected`.
 * 12. Scrolling does not take the focus back to a row the keyboard went to: focus.
 *
 * Lists that get shorter while scrolled
 * 13. After Clear there is no list, and three files added then are all shown: role `grid`,
 *     places.
 * 14. After all but three files were removed, these are shown, without a scroll: places.
 * 15. The same when the browser still reports the old scroll position: nothing is thrown, and
 *     the three are shown from the next scroll on: places.
 * 16. Removing the file of one row moves the ones after it up: places, `aria-rowcount`.
 *
 * Rendering
 * 17. When one file's probe answers, only its row is rendered again: arguments of the calls to
 *     `formatDuration` and `mainCodecs`.
 * 18. Nothing listens for scrolling or resizing any more after unmounting: listeners added to
 *     and removed from `document` and `window`.
 *
 * Failed rows (one line high, like all rows)
 * 19. A failed row shows its message, whole on hover, and no detail and no Details button; once
 *     selected, the inspector shows message and detail: text and `title` of the Contents cell,
 *     buttons and `pre` elements of the row, texts of region "Inspector".
 */
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MediaInfo } from "../backend";
import { ErrorBanner, ErrorProvider } from "../errors";
import { formatDuration, mainCodecs } from "../format";
import { type Library as LibraryState, LibraryProvider, useLibrary } from "../library/LibraryProvider";
import { Library, ROW_HEIGHT } from "./Library";

/** What the fake backend answers; each test may replace it. */
const backend = vi.hoisted(() => ({
  /** By default a file is being read for ever. */
  probeFile: (() => new Promise(() => undefined)) as (path: string) => Promise<unknown>,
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
    // No cover beside the files.
    if (command === "find_cover") return null;
    if (command === "request_thumbnails" || command === "cancel_thumbnails") return null;
    // The library's assessment of a read file (issue #20): never answered here, so no badge.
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
  getCurrentWebview: () => ({ onDragDropEvent: vi.fn() }),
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

/** The most rows, gaps and header included, that count as "only a part of the list". */
const FEW = 100;

/** The places whose rows can be seen, at least in part, while the list is not scrolled. */
const SEEN = { first: 0, last: 13 };

/** Where the body of the table is in the window, in px. Negative: scrolled up by so much. */
let bodyTop = 0;

/** The library as the handle component saw it on its latest render. */
let latest: LibraryState | null = null;

function LibraryHandle() {
  latest = useLibrary();
  return null;
}

function library(): LibraryState {
  if (latest === null) throw new Error("the handle component has not rendered");
  return latest;
}

/** The path of file `number`: /videos/00000.mp4, /videos/00001.mp4 … */
function path(number: number) {
  return `/videos/${String(number).padStart(5, "0")}.mp4`;
}

function paths(count: number) {
  return Array.from({ length: count }, (_, number) => path(number));
}

async function add(files: string[]) {
  await act(async () => {
    await library().add(files);
  });
}

function remove(files: string[]) {
  act(() => {
    for (const file of files) library().remove(file);
  });
}

/** Renders the Library with `count` files, all of them being read. */
async function renderList(count: number) {
  const { unmount } = render(
    <ErrorProvider>
      <ErrorBanner />
      <LibraryProvider>
        <LibraryHandle />
        <Library />
      </LibraryProvider>
    </ErrorProvider>,
  );
  await add(paths(count));
  // The premise of all tests here. First, and without roles, which take long in a long list.
  expect(document.querySelectorAll("tr").length).toBeLessThan(FEW);
  return { unmount };
}

function grid() {
  return screen.getByRole<HTMLTableElement>("grid", { name: "Files" });
}

/** The rows of the table's body, gaps included. */
function bodyRows() {
  return Array.from(grid().tBodies[0]!.rows);
}

function isGap(row: HTMLTableRowElement) {
  return row.classList.contains("library-gap");
}

/** The place in the whole list, from 0 on, that a row says it has. */
function placeOf(row: Element) {
  return Number(row.getAttribute("aria-rowindex")) - 2;
}

/** The row of the file at `place` in the whole list, which must be in the document. */
function row(place: number) {
  const found = bodyRows().find((candidate) => !isGap(candidate) && placeOf(candidate) === place);
  if (found === undefined) throw new Error(`the row at place ${place} is not in the document`);
  return found;
}

function nameCell(place: number) {
  return within(row(place)).getByRole("rowheader");
}

/**
 * The places in the document. Asserts on the way that rows and gaps stand for all files, every
 * row in its place.
 */
function places() {
  const { entries } = library();
  const found: number[] = [];
  let place = 0;
  for (const each of bodyRows()) {
    if (isGap(each)) {
      expect(each).toHaveAttribute("aria-hidden", "true");
      expect(each.style.height).toMatch(/^\d+px$/);
      place += Number.parseInt(each.style.height, 10) / ROW_HEIGHT;
      continue;
    }
    expect(placeOf(each)).toBe(place);
    expect(within(each).getByRole("rowheader")).toHaveAttribute("title", entries[place]?.path);
    found.push(place);
    place += 1;
  }
  expect(place).toBe(entries.length);
  return found;
}

/** All places from `first` to `last`. */
function range(first: number, last: number) {
  return Array.from({ length: last - first + 1 }, (_, index) => first + index);
}

/**
 * Asserts that the rows in the document are those that can be seen, `first` to `last`, with 10
 * more on each side, and the row at `tabStop`. A row or two more than 10 is rounding.
 */
function expectWindow({ first, last }: { first: number; last: number }, tabStop: number) {
  const top = Math.max(first - 10, 0);
  const bottom = Math.min(last + 10, library().entries.length - 1);
  const found = places();
  expect(found).toEqual(expect.arrayContaining([...range(top, bottom), tabStop]));
  expect(found.filter((place) => place !== tabStop && (place < top - 2 || place > bottom + 2))).toEqual(
    [],
  );
}

/** Scrolls so that the row at `place` is at the top of the window. */
function scrollTo(place: number) {
  bodyTop = -place * ROW_HEIGHT;
  // `scroll` does not bubble: only a listener on the element, or one that captures, hears it.
  fireEvent.scroll(document.querySelector(".library-split")!);
}

/** The places of the rows that say they are selected. */
function selectedPlaces() {
  return bodyRows()
    .filter((each) => each.getAttribute("aria-selected") === "true")
    .map(placeOf);
}

function expectSelectedAndFocused(place: number) {
  expect(row(place)).toHaveFocus();
  expect(selectedPlaces()).toEqual([place]);
}

beforeEach(() => {
  bodyTop = 0;
  latest = null;
  backend.probeFile = () => new Promise(() => undefined);
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const top = this.tagName === "TBODY" ? bodyTop : 0;
    const rect = { x: 0, y: top, left: 0, right: 0, top, bottom: top, width: 0, height: 0 };
    return { ...rect, toJSON: () => rect };
  });
});

afterEach(() => {
  vi.mocked(Element.prototype.getBoundingClientRect).mockRestore();
  vi.unstubAllGlobals();
});

describe("Library with thousands of files", () => {
  it("has only the rows that can be seen, and 10 more, of 10,000 in the document", async () => {
    await renderList(10_000);

    expect(document.querySelectorAll("tr").length).toBeLessThan(FEW);
    expect(grid()).toHaveAttribute("aria-rowcount", "10001");
    expectWindow(SEEN, 0);
  });

  it("gives every row the height that its style sheet is told", async () => {
    await renderList(1);

    expect(ROW_HEIGHT).toBe(56);
    expect(grid().style.getPropertyValue("--row-height")).toBe("56px");
  });

  it("has the rows around the place scrolled to, and the first row as the tab stop", async () => {
    await renderList(10_000);

    scrollTo(5000);

    expect(document.querySelectorAll("tr").length).toBeLessThan(FEW);
    expectWindow({ first: 5000, last: 5013 }, 0);
    expect(places()).not.toContain(100);
    const inTabOrder = bodyRows().filter((each) => !isGap(each) && each.tabIndex === 0);
    expect(inTabOrder.map(placeOf)).toEqual([0]);
  });

  it("has the last row and no gap after it at the end, and the first rows back at the top", async () => {
    await renderList(10_000);

    // The end of the list is at the bottom of the window.
    scrollTo(10_000 - 768 / ROW_HEIGHT);

    expectWindow({ first: 9986, last: 9999 }, 0);
    expect(isGap(bodyRows().at(-1)!)).toBe(false);

    scrollTo(0);

    expectWindow(SEEN, 0);
  });

  it("has more rows in the document once the window is higher", async () => {
    await renderList(10_000);
    expect(places()).not.toContain(45);

    vi.stubGlobal("innerHeight", 2000);
    fireEvent(window, new Event("resize"));

    // 2000 px are 35.7 rows.
    expectWindow({ first: 0, last: 35 }, 0);
  });

  it("has all of three files in the document, and no gaps", async () => {
    await renderList(3);

    expect(places()).toEqual([0, 1, 2]);
    expect(bodyRows().filter(isGap)).toEqual([]);
  });
});

describe("Library with the tab stop outside the window", () => {
  it.each([
    ["above", 3, 5000],
    ["below", 5003, 0],
  ])("keeps the selected row in the document and focused %s it", async (_where, selected, to) => {
    await renderList(10_000);
    scrollTo(selected);
    await userEvent.click(nameCell(selected));
    const element = row(selected);
    // The premise: a click selects and focuses.
    expectSelectedAndFocused(selected);

    scrollTo(to);

    expectWindow({ first: to, last: to + 13 }, selected);
    expect(row(selected)).toBe(element);
    expect(element).toHaveFocus();
    expect(element).toHaveAttribute("tabindex", "0");

    scrollTo(selected);

    expect(row(selected)).toBe(element);
    expect(element).toHaveFocus();
  });
});

describe("Library keyboard in a long list", () => {
  it("goes with ArrowDown past the last row in the document", async () => {
    await renderList(10_000);
    const last = places().at(-1)!;
    act(() => row(last).focus());

    await userEvent.keyboard("{ArrowDown}");

    expectSelectedAndFocused(last + 1);
    expect(places()).toContain(last + 1);

    await userEvent.keyboard("{ArrowDown}{ArrowDown}");

    expectSelectedAndFocused(last + 3);
  });

  it("goes with End to the last of all files and with Home back to the first", async () => {
    await renderList(10_000);
    act(() => row(0).focus());

    await userEvent.keyboard("{End}");

    expectSelectedAndFocused(9999);
    expect(places().at(-1)).toBe(9999);

    await userEvent.keyboard("{Home}");

    expectSelectedAndFocused(0);
    expectWindow(SEEN, 0);
  });

  it("goes with the arrow keys from a focused row far outside the window to its neighbours", async () => {
    await renderList(10_000);
    scrollTo(5000);
    await userEvent.click(nameCell(5002));
    scrollTo(0);
    // The premise: the focused row is far below the window.
    expectSelectedAndFocused(5002);
    expect(places()).not.toContain(5003);

    await userEvent.keyboard("{ArrowDown}");

    expectSelectedAndFocused(5003);
    expect(places()).toContain(5003);

    await userEvent.keyboard("{ArrowUp}{ArrowUp}");

    expectSelectedAndFocused(5001);
  });

  it("selects the file of the focused row with Space in a scrolled list", async () => {
    await renderList(10_000);
    scrollTo(5000);
    act(() => row(5005).focus());

    await userEvent.keyboard(" ");

    expect(library().selected).toBe(path(5005));
    expectSelectedAndFocused(5005);
  });

  it("leaves the focus where it went after a key, when the list is scrolled", async () => {
    await renderList(10_000);
    act(() => row(0).focus());
    await userEvent.keyboard("{End}");
    const clear = screen.getByRole("button", { name: "Clear" });
    act(() => clear.focus());

    scrollTo(5000);
    scrollTo(9990);

    expect(clear).toHaveFocus();
  });
});

describe("Library list that gets shorter while scrolled", () => {
  /** A list of 200 files, scrolled down to place 150. */
  async function renderScrolled() {
    await renderList(200);
    scrollTo(150);
    // The premise: the first files are not in the document, but for the tab stop.
    expectWindow({ first: 150, last: 163 }, 0);
  }

  it("shows the files added after Clear", async () => {
    await renderScrolled();

    act(() => library().clear());

    expect(screen.queryByRole("grid")).not.toBeInTheDocument();

    // The place of the new list, which the browser reports without a scroll.
    bodyTop = 0;
    await add(paths(3));

    expect(places()).toEqual([0, 1, 2]);
  });

  it("shows the files that are left after the others were removed", async () => {
    await renderScrolled();

    // The browser moves a list that became too short to be scrolled.
    bodyTop = 0;
    remove(paths(200).slice(3));

    expect(places()).toEqual([0, 1, 2]);
    expect(grid()).toHaveAttribute("aria-rowcount", "4");
  });

  it("does not fail while the old place of a shorter list is still reported", async () => {
    await renderScrolled();

    remove(paths(200).slice(3));

    expect(places()).toContain(0);

    scrollTo(0);

    expect(places()).toEqual([0, 1, 2]);
  });

  it("moves the rows after a removed one up", async () => {
    await renderScrolled();

    await userEvent.click(within(row(155)).getByRole("button", { name: "Remove 00155.mp4" }));

    expect(grid()).toHaveAttribute("aria-rowcount", "200");
    expectWindow({ first: 150, last: 163 }, 0);
    expect(nameCell(155)).toHaveAttribute("title", path(156));
  });
});

describe("Library rendering of a long list", () => {
  const HOLIDAY: MediaInfo = {
    container: "mov,mp4,m4a,3gp,3g2,mj2",
    containerName: null,
    duration: 271,
    size: null,
    bitRate: null,
    streams: [],
    tags: [],
    chapters: [],
    mp4Layout: null,
  };

  it("renders only the row of the file whose probe answers again", async () => {
    let answer!: (media: MediaInfo) => void;
    backend.probeFile = (asked) =>
      new Promise((resolve) => {
        if (asked === path(2)) answer = resolve;
      });
    await renderList(1000);
    vi.mocked(formatDuration).mockClear();
    vi.mocked(mainCodecs).mockClear();

    await act(async () => answer(HOLIDAY));

    await waitFor(() => expect(row(2)).toHaveTextContent("4:31"));
    // Every other row would ask for the duration it does not know: null.
    expect(new Set(vi.mocked(formatDuration).mock.calls.map(([seconds]) => seconds))).toEqual(
      new Set([271]),
    );
    expect(new Set(vi.mocked(mainCodecs).mock.calls.map(([media]) => media))).toEqual(
      new Set([HOLIDAY]),
    );
  });

  it("listens for nothing any more once it is unmounted", async () => {
    /** The listeners for scrolling and resizing, as they were added or removed. */
    function listeners(method: "addEventListener" | "removeEventListener") {
      return [document, window].flatMap((target) =>
        vi
          .mocked<EventTarget["addEventListener"]>(target[method])
          .mock.calls.filter(([type]) => type === "scroll" || type === "resize")
          .map(([type, listener, options]) => ({
            target: target === document ? "document" : "window",
            type,
            listener,
            capture: typeof options === "object" ? options.capture === true : options === true,
          })),
      );
    }
    const spies = [document, window].flatMap((target) => [
      vi.spyOn(target, "addEventListener"),
      vi.spyOn(target, "removeEventListener"),
    ]);
    try {
      const { unmount } = await renderList(1000);
      scrollTo(500);
      // The premise: it listens.
      expect(listeners("addEventListener")).toContainEqual(
        expect.objectContaining({ target: "document", type: "scroll", capture: true }),
      );
      expect(listeners("addEventListener")).toContainEqual(
        expect.objectContaining({ target: "window", type: "resize" }),
      );

      unmount();

      const removed = listeners("removeEventListener");
      for (const added of listeners("addEventListener")) expect(removed).toContainEqual(added);
    } finally {
      for (const spy of spies) spy.mockRestore();
    }
  });
});

describe("Library failed rows", () => {
  const UNREADABLE = {
    kind: "media_unreadable",
    message: "00000.mp4 is not a video or audio file that Video Converter can read.",
    detail: "Invalid data found when processing input",
  };

  it("shows the message on hover and leaves the detail to the inspector", async () => {
    backend.probeFile = () => Promise.reject(UNREADABLE);
    await renderList(1);
    await waitFor(() => expect(row(0)).toHaveTextContent(UNREADABLE.message));

    const contents = row(0).cells[2]!;
    expect(contents).toHaveTextContent(UNREADABLE.message);
    expect(contents).toHaveAttribute("title", UNREADABLE.message);
    expect(within(row(0)).getAllByRole("button").map((button) => button.textContent)).toEqual([
      "Remove",
    ]);
    expect(row(0).querySelector("pre")).toBeNull();
    expect(row(0)).not.toHaveTextContent(UNREADABLE.detail);

    await userEvent.click(nameCell(0));

    const inspector = within(screen.getByRole("region", { name: "Inspector" }));
    expect(inspector.getByText(UNREADABLE.message)).toBeVisible();
    expect(inspector.getByText(UNREADABLE.detail)).toBeVisible();
  });
});
