import {
  type CSSProperties,
  type KeyboardEvent,
  memo,
  type ReactElement,
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { flushSync } from "react-dom";
import { showView } from "../route";
import { Inspector } from "../library/Inspector";
import {
  addExport,
  type ExportClass,
  hasBackend,
  type ImportLimits,
  pickFiles,
  pickFolders,
  toBackendError,
} from "../backend";
import { useReportError } from "../errors";
import { formatDuration, mainCodecs } from "../format";
import { type Assessment, type LibraryEntry, useLibrary } from "../library/LibraryProvider";
import { useRowWindow } from "../library/rowWindow";
import { Placeholder } from "./Placeholder";

/** What a screen reader hears after the list changed. Nothing for an empty list. */
function summary(entries: LibraryEntry[]): string {
  if (entries.length === 0) return "";
  const probing = entries.filter((entry) => entry.status === "probing").length;
  const files = `${entries.length} file${entries.length === 1 ? "" : "s"} in the library`;
  return probing > 0 ? `${files}, ${probing} still being read.` : `${files}.`;
}

/**
 * What the imports did not take in, one sentence per reason. The numbers are the backend's
 * limits (`src-tauri/src/import.rs`), not copies of them.
 */
export function limitNotes(limits: ImportLimits | null): string[] {
  if (limits === null) return [];
  const count = (value: number) => value.toLocaleString("en-US");
  const notes: string[] = [];
  if (limits.leftOut === "files") {
    notes.push(`Only the first ${count(limits.maxFiles)} files were added.`);
  } else if (limits.leftOut === "entries") {
    notes.push(
      "The search stopped early because the folders hold too many files. Not every video was added.",
    );
  } else if (limits.leftOut === "stopped") {
    notes.push("The search was stopped. Not every video was added.");
  } else if (limits.leftOut === "timed_out") {
    notes.push("The search took too long and was stopped. Not every video was added.");
  }
  if (limits.skippedDeep) {
    notes.push(`Folders more than ${count(limits.maxDepth)} levels deep were not searched.`);
  }
  if (limits.unreadable === 1) {
    notes.push("1 folder could not be read to its end.");
  } else if (limits.unreadable > 1) {
    notes.push(`${count(limits.unreadable)} folders could not be read to their end.`);
  }
  return notes;
}

/** The words of each badge, and the sign before it, which a screen reader does not read. */
// As in `docs/design/ui.md`, "Library".
const BADGES: Record<ExportClass, { words: string; sign: string }> = {
  nothing: { words: "Plays as is", sign: "✓" },
  remux: { words: "Remux", sign: "●" },
  audio_transcode: { words: "Audio convert", sign: "●" },
  full_transcode: { words: "Full convert", sign: "●" },
};

/** What Media Player makes of a file, as a badge. Nothing while that is not known. */
function Badge({ assessment }: { assessment: Assessment | null }) {
  if (assessment === null) return null;
  const { words, sign, why, tone } =
    "cannot" in assessment
      ? { words: "Cannot convert", sign: "✕", why: assessment.cannot, tone: "cannot" }
      : { ...BADGES[assessment.class], why: assessment.reason, tone: assessment.class };
  return (
    <span className={`badge badge-${tone}`} title={why}>
      <span aria-hidden="true">{`${sign} `}</span>
      {words}
    </span>
  );
}

/** The paths of the entries an export would change: known to need work, and to be able to. */
export function toConvert(entries: LibraryEntry[]): string[] {
  return entries
    .filter(
      ({ assessment }) =>
        assessment !== null && "class" in assessment && assessment.class !== "nothing",
    )
    .map((entry) => entry.path);
}

/** What "Convert all" did, in one sentence. */
function queuedNote(added: number, refused: string[]): string {
  const files = (count: number) => `${count} file${count === 1 ? "" : "s"}`;
  if (refused.length === 0) {
    return `${files(added)} ${added === 1 ? "was" : "were"} added to the queue.`;
  }
  const verb = refused.length === 1 ? "was" : "were";
  return `${files(refused.length)} ${verb} not added to the queue: ${refused[0]}`;
}

/**
 * The height of every row in pixels. One for all, so that a row's place in a list of thousands
 * is known without laying out the rows above it; longer text is cut off.
 */
export const ROW_HEIGHT = 56;

/** The `aria-rowindex` of the first file: rows count from 1, and 1 is the header. */
const FIRST_ROW = 2;

/** What a row says about the file's contents: what it holds, or why that is not known. */
function contents(entry: LibraryEntry): string {
  if (entry.status === "probing") return "Reading…";
  if (entry.media !== null) return mainCodecs(entry.media);
  // Holds text from outside the app (the file's name). It is only ever rendered as text.
  return entry.error?.message ?? "";
}

/**
 * Memoised: each answer from ffprobe replaces one entry only, so the other rows (up to 10,000)
 * are not rendered again for it.
 */
const Row = memo(function Row({
  entry,
  rowIndex,
  selected,
  tabStop,
  onSelect,
  onOpen,
  onRemove,
}: {
  entry: LibraryEntry;
  /** The row's `aria-rowindex`. */
  rowIndex: number;
  selected: boolean;
  /**
   * This row is the one the Tab key reaches, and then its button; the arrow keys go on from
   * it. The buttons of the other rows are for the mouse: thousands of them in the tab order
   * would lock the keyboard into the list.
   */
  tabStop: boolean;
  onSelect: (path: string) => void;
  onOpen: (entry: LibraryEntry) => void;
  onRemove: (path: string) => void;
}) {
  // A cover that could not be loaded is not tried again while the row is in the document. The
  // address is kept, not a flag, so that a different cover later still gets its try.
  const [brokenUrl, setBrokenUrl] = useState<string | null>(null);
  // Only the small copy: the cover itself may have megabytes, and every row would load it.
  const smallUrl = entry.cover?.smallUrl ?? null;
  const cover = smallUrl === brokenUrl ? null : smallUrl;
  // The cover beside the file wins over a frame taken from it: somebody chose it.
  const picture = cover ?? entry.thumbnails?.poster ?? null;
  const text = contents(entry);
  return (
    <tr
      aria-rowindex={rowIndex}
      aria-selected={selected}
      tabIndex={tabStop ? 0 : -1}
      onDoubleClick={(event) => {
        if (!(event.target as Element).closest("button")) onOpen(entry);
      }}
      onClick={(event) => {
        // A click on a button in the row does what the button says and nothing else.
        if (!(event.target as Element).closest("button")) onSelect(entry.path);
      }}
    >
      <th scope="row" title={entry.path}>
        {/* Decoration: the name beside it says which file this is. The box keeps the place
            while the picture is made, and for files that never get one. */}
        {picture === null ? (
          <span className="library-poster" aria-hidden="true" />
        ) : (
          <img
            className="library-poster"
            src={picture}
            alt=""
            loading="lazy"
            decoding="async"
            // The cache may have been emptied meanwhile. Then the frame is worth a try.
            onError={cover === null ? undefined : () => setBrokenUrl(cover)}
          />
        )}
        {entry.name}
      </th>
      <td>{formatDuration(entry.media?.duration ?? null)}</td>
      <td title={text}>{text}</td>
      <td>
        <Badge assessment={entry.assessment} />
      </td>
      <td>
        {/* Every row has this button; the label says which file it removes. */}
        <button
          type="button"
          tabIndex={tabStop ? 0 : -1}
          aria-label={`Remove ${entry.name}`}
          onClick={() => onRemove(entry.path)}
        >
          Remove
        </button>
      </td>
    </tr>
  );
});

/** Takes the place of `rows` rows that are not in the document. */
function Gap({ rows }: { rows: number }) {
  return (
    <tr className="library-gap" aria-hidden="true" style={{ height: rows * ROW_HEIGHT }}>
      <td colSpan={5} />
    </tr>
  );
}

/** Where files come in. See "Library" in `docs/design/ui.md`. */
export function Library() {
  const reportError = useReportError();
  const { entries, limits, selected, searching, add, remove, clear, select, open, stopSearch } =
    useLibrary();
  const notes = limitNotes(limits);
  const status = [summary(entries), ...notes].filter((text) => text !== "").join(" ");
  const selectedIndex = entries.findIndex((entry) => entry.path === selected);
  const current = entries[selectedIndex];
  // One row is in the tab order: the selected one, or the first while none is.
  const tabStop = Math.max(selectedIndex, 0);
  const body = useRef<HTMLTableSectionElement>(null);
  const { first, end } = useRowWindow(body, entries.length, ROW_HEIGHT);
  // Read once: the backend does not come or go while the window is open.
  const [backend] = useState(hasBackend);
  const empty = entries.length === 0;
  // A search that stopped early may have found nothing: its note can be cleared all the same.
  const clearable = backend && (!empty || notes.length > 0);
  const convertible = toConvert(entries);
  // What the last "Convert all" did, while it is news; and whether one is under way.
  const [queued, setQueued] = useState<string | null>(null);
  const [converting, setConverting] = useState(false);
  const canConvert = backend && !converting && convertible.length > 0;

  const addFiles = useRef<HTMLButtonElement>(null);
  // What `removeRow` needs of the latest render, read when it runs, so that it keeps its
  // identity for the memo on `Row`.
  const latest = useRef({ entries, selected });
  useLayoutEffect(() => {
    latest.current = { entries, selected };
  });

  /** Puts every file that needs work in the queue, one after the other, as the list has them. */
  const convertAll = async () => {
    if (!canConvert) return;
    setConverting(true);
    setQueued(null);
    let added = 0;
    const refused: string[] = [];
    // One at a time: the queue refuses past its limit, and the refusals are counted.
    for (const path of convertible) {
      // Removed, or cleared, while the files before it were added.
      if (!latest.current.entries.some((entry) => entry.path === path)) continue;
      try {
        await addExport(path);
        added += 1;
      } catch (error) {
        refused.push(toBackendError(error).message);
      }
    }
    setQueued(queuedNote(added, refused));
    setConverting(false);
  };

  /**
   * Removes the file at `path`. In place of a removed selected file its neighbour is selected,
   * the next or else the one before, and the focus moves there too if it was in the removed row
   * (or to Add files when no file is left), so the place in the list is kept (#122).
   */
  const removeRow = useCallback(
    (path: string) => {
      const { entries, selected } = latest.current;
      const index = entries.findIndex((entry) => entry.path === path);
      if (path !== selected || index === -1) {
        remove(path);
        return;
      }
      const rowAt = (at: number) =>
        body.current?.querySelector<HTMLElement>(`[aria-rowindex="${at + FIRST_ROW}"]`);
      const hadFocus = rowAt(index)?.contains(document.activeElement) ?? false;
      const next = entries[index + 1];
      const neighbour = next ?? entries[index - 1];
      flushSync(() => {
        remove(path);
        if (neighbour !== undefined) select(neighbour.path);
      });
      if (!hadFocus) return;
      if (neighbour === undefined) addFiles.current?.focus();
      // The next file takes the removed one's place; the one before keeps its own.
      else rowAt(next === undefined ? index - 1 : index)?.focus();
    },
    [remove, select],
  );

  const addPicked = (pick: () => Promise<string[]>) => {
    if (!backend) return;
    pick().then(add, reportError);
  };

  /** Shows `entry` in the Editor. A file that is not read (yet) is selected and stays here. */
  const openInEditor = useCallback(
    (entry: LibraryEntry) => {
      if (entry.status !== "ready") {
        select(entry.path);
        return;
      }
      open(entry.path);
      showView("editor");
    },
    [open, select],
  );

  /** Up, Down, Home and End move the selection, and the focus with it, from row to row. */
  const moveSelection = (event: KeyboardEvent<HTMLTableSectionElement>) => {
    // Only keys pressed on a row itself: in a button of the row they belong to the button.
    if (!(event.target instanceof HTMLTableRowElement)) return;
    const from = Number(event.target.getAttribute("aria-rowindex")) - FIRST_ROW;
    const last = entries.length - 1;
    // Space selects the focused row, as a click does. Enter opens it, as a double-click does,
    // and only selects a row that cannot be opened.
    if (event.key === "Enter" || event.key === " ") {
      const focused = entries[from];
      if (focused === undefined) return;
      event.preventDefault();
      if (event.key === "Enter") openInEditor(focused);
      else select(focused.path);
      return;
    }
    const steps = new Map([
      ["ArrowDown", Math.min(from + 1, last)],
      ["ArrowUp", Math.max(from - 1, 0)],
      ["Home", 0],
      ["End", last],
    ]);
    const to = steps.get(event.key);
    const entry = to === undefined ? undefined : entries[to];
    if (to === undefined || entry === undefined) return;
    // Otherwise the keys would also scroll the view.
    event.preventDefault();
    // At once, because the row may not be in the document yet: the selected one always is.
    flushSync(() => select(entry.path));
    body.current?.querySelector<HTMLElement>(`[aria-rowindex="${to + FIRST_ROW}"]`)?.focus();
  };

  /** The rows on screen and the tab stop, with gaps in place of all others. */
  const rows = () => {
    const shown = Array.from({ length: end - first }, (_, offset) => first + offset);
    // Always there, so that the row with the focus does not lose it by scrolling away.
    if (tabStop < first) shown.unshift(tabStop);
    else if (tabStop >= end) shown.push(tabStop);

    const elements: ReactElement[] = [];
    let next = 0;
    const gapUpTo = (index: number) => {
      if (index === next) return;
      // INVARIANT: a gap keeps its side of the tab stop. React would otherwise move that row in
      // the document when a gap changes sides, and a row that is moved loses the focus.
      const side = index <= tabStop ? "before" : "after";
      elements.push(<Gap key={`gap-${side}-${elements.length}`} rows={index - next} />);
    };
    for (const index of shown) {
      const entry = entries[index];
      if (entry === undefined) continue;
      gapUpTo(index);
      next = index + 1;
      elements.push(
        <Row
          key={entry.path}
          entry={entry}
          rowIndex={index + FIRST_ROW}
          selected={index === selectedIndex}
          tabStop={index === tabStop}
          // `select` keeps its identity in the provider (`useCallback`), and `openInEditor` and
          // `removeRow` here; a new function at every render would undo the memo on `Row`.
          onSelect={select}
          onOpen={openInEditor}
          onRemove={removeRow}
        />,
      );
    }
    gapUpTo(entries.length);
    return elements;
  };

  return (
    <>
      {/* `aria-disabled`, not `disabled`: a disabled button loses keyboard focus in WebKit. */}
      <div className="toolbar" role="toolbar" aria-label="Library">
        <button
          ref={addFiles}
          type="button"
          aria-disabled={!backend}
          onClick={() => addPicked(pickFiles)}
        >
          Add files
        </button>
        <button type="button" aria-disabled={!backend} onClick={() => addPicked(pickFolders)}>
          Add folder
        </button>
        <button
          type="button"
          aria-disabled={!clearable}
          onClick={() => {
            if (!clearable) return;
            setQueued(null);
            clear();
          }}
        >
          Clear
        </button>
        <button type="button" aria-disabled={!canConvert} onClick={() => void convertAll()}>
          {`Convert all (${convertible.length})`}
        </button>
        {searching && (
          <button
            type="button"
            onClick={() => {
              // The button goes when the search ends: the focus moves on before it is lost.
              addFiles.current?.focus();
              stopSearch();
            }}
          >
            Stop search
          </button>
        )}
      </div>
      {/* Always there: a live region is announced when its content changes, not when it appears.
          The notes below appear with their text, so they are said here too. */}
      {/* Not atomic, and the selection in an element of its own: the arrow keys change only that
          part, and only what changed is read out. */}
      <p className="visually-hidden" role="status" aria-atomic="false">
        {status !== "" && <span>{status}</span>}
        {queued !== null && <span>{` ${queued}`}</span>}
        {/* A new element for each file: a change of text alone is not read out everywhere. */}
        {current !== undefined && <span key={current.path}>{` ${current.name} selected.`}</span>}
      </p>
      {[...notes, ...(queued === null ? [] : [queued])].map((note) => (
        <p className="library-note" key={note}>
          {note}
        </p>
      ))}
      {empty ? (
        <>
          <Placeholder view="library" />
          <p className="placeholder">Drop files or folders onto the window, or use Add files.</p>
        </>
      ) : (
        <div className="library-split">
          {/* A grid and not a plain table: only there may a row be selected. */}
          <div className="library-list">
            <table
              className="library-table"
              role="grid"
              aria-label="Files"
              aria-rowcount={entries.length + 1}
              style={{ "--row-height": `${ROW_HEIGHT}px` } as CSSProperties}
            >
              <thead>
                <tr aria-rowindex={1}>
                  <th scope="col">Name</th>
                  <th scope="col">Duration</th>
                  <th scope="col">Contents</th>
                  <th scope="col">Status</th>
                  <th scope="col" />
                </tr>
              </thead>
              <tbody ref={body} onKeyDown={moveSelection}>
                {rows()}
              </tbody>
            </table>
          </div>
          <Inspector />
        </div>
      )}
    </>
  );
}
