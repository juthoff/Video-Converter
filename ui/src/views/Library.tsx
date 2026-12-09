import { memo, useState } from "react";
import { hasBackend, pickFiles, pickFolders } from "../backend";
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

/** What a row says about the file's contents: what it holds, or why that is not known. */
function Contents({ entry }: { entry: LibraryEntry }) {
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
  onRemove,
}: {
  entry: LibraryEntry;
  onRemove: (path: string) => void;
}) {
  return (
    <tr>
      <th scope="row" title={entry.path}>
        {entry.name}
      </th>
      <td>{formatDuration(entry.media?.duration ?? null)}</td>
      <td>
        <Contents entry={entry} />
      </td>
      <td>
        {/* Every row has this button; the label says which file it removes. */}
        <button
          type="button"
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
  const { entries, truncated, add, remove, clear } = useLibrary();
  // Read once: the backend does not come or go while the window is open.
  const [backend] = useState(hasBackend);
  const empty = entries.length === 0;

  const addPicked = (pick: () => Promise<string[]>) => {
    if (!backend) return;
    pick().then(add, reportError);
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
          aria-disabled={!backend || empty}
          onClick={() => {
            if (backend && !empty) clear();
          }}
        >
          Clear
        </button>
      </div>
      {/* Always there: a live region is announced when its content changes, not when it appears. */}
      <p className="visually-hidden" role="status">
        {summary(entries)}
      </p>
      {/* 10,000 is `MAX_FILES` in `src-tauri/src/import.rs`; change the two together. */}
      {truncated && <p className="library-note">Only the first 10,000 files were added.</p>}
      {empty ? (
        <>
          <Placeholder view="library" />
          <p className="placeholder">Drop files or folders onto the window, or use Add files.</p>
        </>
      ) : (
        <table className="library-table" aria-label="Files">
          <thead>
            <tr>
              <th scope="col">Name</th>
              <th scope="col">Duration</th>
              <th scope="col">Contents</th>
              <th scope="col" />
            </tr>
          </thead>
          <tbody>
            {entries.map((entry) => (
              <Row key={entry.path} entry={entry} onRemove={remove} />
            ))}
          </tbody>
        </table>
      )}
    </>
  );
}
