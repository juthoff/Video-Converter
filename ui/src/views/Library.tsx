import { type KeyboardEvent, memo, useCallback, useState } from "react";
import { showView } from "../route";
import { Inspector } from "../library/Inspector";
import { hasBackend, type ImportLimits, pickFiles, pickFolders } from "../backend";
import { useReportError } from "../errors";
import { formatDuration, mainCodecs } from "../format";
import { type LibraryEntry, useLibrary } from "../library/LibraryProvider";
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
  }
  if (limits.skippedDeep) {
    notes.push(`Folders more than ${count(limits.maxDepth)} levels deep were not searched.`);
  }
  return notes;
}

/** What a row says about the file's contents: what it holds, or why that is not known. */
function Contents({ entry, tabStop }: { entry: LibraryEntry; tabStop: boolean }) {
  const [detailShown, setDetailShown] = useState(false);
  if (entry.status === "probing") return "Reading…";
  if (entry.media !== null) return mainCodecs(entry.media);
  // Message and detail hold text from outside the app (the file's name, FFmpeg's output).
  // They are only ever rendered as text.
  const detail = entry.error?.detail ?? null;
  return (
    <>
      <span className="library-problem">{entry.error?.message}</span>
      {detail !== null && (
        <button
          type="button"
          tabIndex={tabStop ? 0 : -1}
          aria-expanded={detailShown}
          onClick={() => setDetailShown((shown) => !shown)}
        >
          Details
        </button>
      )}
      {detail !== null && detailShown && <pre className="error-detail">{detail}</pre>}
    </>
  );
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
  /** The row's place in the grid, counted from 1, which is the header. */
  rowIndex: number;
  selected: boolean;
  /**
   * This row is the one the Tab key reaches, and then its buttons; the arrow keys go on from
   * it. The buttons of the other rows are for the mouse: thousands of them in the tab order
   * would lock the keyboard into the list.
   */
  tabStop: boolean;
  onSelect: (path: string) => void;
  onOpen: (entry: LibraryEntry) => void;
  onRemove: (path: string) => void;
}) {
  // A cover that could not be loaded is not tried again for this row. The address is kept, not
  // a flag, so that a different cover later still gets its try.
  const [brokenUrl, setBrokenUrl] = useState<string | null>(null);
  const cover = entry.cover?.url === brokenUrl ? null : entry.cover;
  // The cover beside the file wins over a frame taken from it: somebody chose it.
  const picture = cover?.url ?? entry.thumbnails?.poster ?? null;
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
            // Only the cover can be something else than a picture: any file may be named
            // `cover.jpg`. The frames are made by the app.
            onError={cover === null ? undefined : () => setBrokenUrl(cover.url)}
          />
        )}
        {entry.name}
      </th>
      <td>{formatDuration(entry.media?.duration ?? null)}</td>
      <td>
        <Contents entry={entry} tabStop={tabStop} />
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

/** Where files come in. See "Library" in `docs/design/ui.md`. */
export function Library() {
  const reportError = useReportError();
  const { entries, limits, selected, add, remove, clear, select, open } = useLibrary();
  const notes = limitNotes(limits);
  const status = [summary(entries), ...notes].filter((text) => text !== "").join(" ");
  const current = entries.find((entry) => entry.path === selected);
  // Read once: the backend does not come or go while the window is open.
  const [backend] = useState(hasBackend);
  const empty = entries.length === 0;
  // A search that stopped early may have found nothing: its note can be cleared all the same.
  const clearable = backend && (!empty || notes.length > 0);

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
    // INVARIANT: the body's rows are `entries`, one each and in the same order, so the index of
    // a row is the index of its entry.
    const rows = Array.from(event.currentTarget.rows);
    // Only keys pressed on a row itself: in a button of the row they belong to the button.
    const from = rows.indexOf(event.target as HTMLTableRowElement);
    if (from === -1) return;
    const last = rows.length - 1;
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
    select(entry.path);
    rows[to]?.focus();
  };

  return (
    <>
      {/* `aria-disabled`, not `disabled`: a disabled button loses keyboard focus in WebKit. */}
      <div className="toolbar" role="toolbar" aria-label="Library">
        <button type="button" aria-disabled={!backend} onClick={() => addPicked(pickFiles)}>
          Add files
        </button>
        <button type="button" aria-disabled={!backend} onClick={() => addPicked(pickFolders)}>
          Add folder
        </button>
        <button
          type="button"
          aria-disabled={!clearable}
          onClick={() => {
            if (clearable) clear();
          }}
        >
          Clear
        </button>
      </div>
      {/* Always there: a live region is announced when its content changes, not when it appears.
          The notes below appear with their text, so they are said here too. */}
      {/* Not atomic, and the selection in an element of its own: the arrow keys change only that
          part, and only what changed is read out. */}
      <p className="visually-hidden" role="status" aria-atomic="false">
        {status !== "" && <span>{status}</span>}
        {current !== undefined && <span>{` ${current.name} selected.`}</span>}
      </p>
      {notes.map((note) => (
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
          <table
            className="library-table"
            role="grid"
            aria-label="Files"
            aria-rowcount={entries.length + 1}
          >
            <thead>
              <tr aria-rowindex={1}>
                <th scope="col">Name</th>
                <th scope="col">Duration</th>
                <th scope="col">Contents</th>
                <th scope="col" />
              </tr>
            </thead>
            <tbody onKeyDown={moveSelection}>
              {entries.map((entry, index) => (
                <Row
                  key={entry.path}
                  entry={entry}
                  rowIndex={index + 2}
                  selected={entry.path === selected}
                  // One row is in the tab order: the selected one, or the first while none is.
                  tabStop={selected === null ? index === 0 : entry.path === selected}
                  // `select` and `remove` keep their identity in the provider (`useCallback`),
                  // and `openInEditor` here; a new function at every render would undo the memo
                  // on `Row`.
                  onSelect={select}
                  onOpen={openInEditor}
                  onRemove={remove}
                />
              ))}
            </tbody>
          </table>
          <Inspector />
        </div>
      )}
    </>
  );
}
