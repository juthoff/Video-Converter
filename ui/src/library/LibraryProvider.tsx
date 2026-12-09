/**
 * The files the user imported, and the reading of them. The list lives here, above the views,
 * so that it is still there when the user comes back to the Library.
 */
import {
  createContext,
  type ReactNode,
  use,
  useCallback,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  type BackendError,
  expandPaths,
  type MediaInfo,
  probeFile,
  toBackendError,
} from "../backend";
import { useReportError } from "../errors";
import { fileName } from "../format";

/**
 * How many files are read at the same time. Each one is an ffprobe process: four keep a fast
 * disk busy without starving the window of the machine's attention, however many files were
 * dropped.
 */
export const PROBE_CONCURRENCY = 4;

/** One imported file. */
export interface LibraryEntry {
  /** The full path, which also identifies the entry. */
  path: string;
  /** The file name, for display. */
  name: string;
  status: "probing" | "ready" | "failed";
  /** What the file holds, once it is read. */
  media: MediaInfo | null;
  /** Why the file could not be read, when `status` is "failed". */
  error: BackendError | null;
}

export interface Library {
  entries: LibraryEntry[];
  /** An import since the last `clear()` hit a limit and left files out. */
  truncated: boolean;
  /** The path of the entry the inspector shows, if one is selected. */
  selected: string | null;
  /** Selects the entry with this path, or nothing. A path that is not listed changes nothing. */
  select(path: string | null): void;
  /** Adds files, and the video files in folders. Resolves when they are listed, not when read. */
  add(paths: string[]): Promise<void>;
  remove(path: string): void;
  clear(): void;
}

const LibraryContext = createContext<Library | null>(null);

/** The imported files. Only inside a `LibraryProvider`. */
export function useLibrary(): Library {
  const library = use(LibraryContext);
  if (library === null) {
    throw new Error("The library can only be used inside a LibraryProvider.");
  }
  return library;
}

/** Holds the library. Wrap the app in it once, inside the `ErrorProvider`. */
export function LibraryProvider({ children }: { children: ReactNode }) {
  const reportError = useReportError();
  const [entries, setEntries] = useState<LibraryEntry[]>([]);
  const [truncated, setTruncated] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);

  // The reading queue is kept outside React's state: it changes many times between two
  // renders, and every decision ("is this path listed?", "is a place free?") needs its value
  // now, not the one of the last render.
  //
  // `listed` maps each listed path to a number that is new for every time the path is added.
  // An answer is only used when its number is still the path's: a file removed, or removed
  // and added again, while it was being read must not get the old answer.
  const listed = useRef(new Map<string, number>());
  const waiting = useRef<string[]>([]);
  const running = useRef(0);
  const nextTicket = useRef(0);

  const finish = useCallback(
    (path: string, ticket: number, result: Pick<LibraryEntry, "status" | "media" | "error">) => {
      if (listed.current.get(path) !== ticket) return;
      setEntries((current) =>
        current.map((entry) => (entry.path === path ? { ...entry, ...result } : entry)),
      );
    },
    [],
  );

  /** Starts reading waiting files until `PROBE_CONCURRENCY` are being read. */
  const readNext = useCallback(() => {
    while (running.current < PROBE_CONCURRENCY) {
      const path = waiting.current.shift();
      if (path === undefined) return;
      const ticket = listed.current.get(path);
      // Removed while it waited.
      if (ticket === undefined) continue;
      running.current += 1;
      probeFile(path)
        .then(
          (media) => finish(path, ticket, { status: "ready", media, error: null }),
          // A file that cannot be read is an expected outcome and is shown in its row.
          (error: unknown) =>
            finish(path, ticket, { status: "failed", media: null, error: toBackendError(error) }),
        )
        .finally(() => {
          running.current -= 1;
          readNext();
        });
    }
  }, [finish]);

  const add = useCallback(
    async (paths: string[]) => {
      if (paths.length === 0) return;
      let expanded;
      try {
        expanded = await expandPaths(paths);
      } catch (error) {
        reportError(error);
        return;
      }
      const added: LibraryEntry[] = [];
      for (const path of expanded.files) {
        if (listed.current.has(path)) continue;
        listed.current.set(path, nextTicket.current++);
        waiting.current.push(path);
        added.push({ path, name: fileName(path), status: "probing", media: null, error: null });
      }
      if (added.length > 0) setEntries((current) => [...current, ...added]);
      if (expanded.truncated) setTruncated(true);
      readNext();
    },
    [readNext, reportError],
  );

  const remove = useCallback((path: string) => {
    listed.current.delete(path);
    // Also from the queue: added again before its turn, the path would be read twice.
    waiting.current = waiting.current.filter((queued) => queued !== path);
    setEntries((current) => current.filter((entry) => entry.path !== path));
    setSelected((current) => (current === path ? null : current));
  }, []);

  const select = useCallback((path: string | null) => {
    // A path that is not listed (any more) leaves the selection as it is.
    if (path === null || listed.current.has(path)) setSelected(path);
  }, []);

  const clear = useCallback(() => {
    listed.current.clear();
    waiting.current = [];
    // `running` stays as it is: the reads under way still end and count themselves down.
    setEntries([]);
    setTruncated(false);
    setSelected(null);
  }, []);

  const library = useMemo(
    () => ({ entries, truncated, selected, add, remove, clear, select }),
    [entries, truncated, selected, add, remove, clear, select],
  );
  return <LibraryContext value={library}>{children}</LibraryContext>;
}
