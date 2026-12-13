/**
 * The files the user imported, and the reading of them. The list lives here, above the views,
 * so that it is still there when the user comes back to the Library.
 */
import {
  createContext,
  type ReactNode,
  use,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  assetUrl,
  findCover,
  type BackendError,
  cancelThumbnails,
  expandPaths,
  type ExportClass,
  hasBackend,
  type ImportLimits,
  type MediaInfo,
  onThumbnails,
  planExport,
  probeFile,
  requestThumbnails,
  smallCover,
  stopSearch as stopSearchById,
  type Thumbnails,
  toBackendError,
} from "../backend";
import { useReportError } from "../errors";
import { fileName, folderOf, mainVideo } from "../format";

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
  /** The file's poster and frame strip, once they are made. Audio files never get any. */
  thumbnails: Thumbnails | null;
  /**
   * The cover picture that lies beside the file (`cover.jpg`), if there is one: a URL an
   * `<img>` can load, the picture's file name, and the URL of a small copy once that is made.
   * A cover inside the file is a stream of `media` instead.
   */
  cover: { url: string; name: string; smallUrl?: string } | null;
  /** What an export with the default choices would do to the file, once that is known. */
  assessment: Assessment | null;
}

/**
 * How much work the file needs to play in Media Player, and why in one sentence; or why no
 * export makes it playable.
 */
export type Assessment = { class: ExportClass; reason: string } | { cannot: string };

/** The paths of a folder's cover and of its small copy, once they are known. */
interface FolderCover {
  full: Promise<string | null>;
  /** Never rejects. */
  small: Promise<string | null>;
}

export interface Library {
  entries: LibraryEntry[];
  /**
   * What the imports since the last `clear()` left out or skipped, with the limits that say
   * why. Nothing while every import took in all it found.
   */
  limits: ImportLimits | null;
  /** The path of the entry the inspector shows, if one is selected. */
  selected: string | null;
  /** Selects the entry with this path, or nothing. A path that is not listed changes nothing. */
  select(path: string | null): void;
  /** The path of the entry the Editor shows, if one was opened. */
  opened: string | null;
  /** Opens the entry with this path in the Editor and selects it. Not listed: nothing changes. */
  open(path: string): void;
  /**
   * Adds files, and the video files in folders. Resolves when they are listed, not when read. A
   * file that is listed already stays as it is, unless it could not be read: then it is read again.
   */
  add(paths: string[]): Promise<void>;
  remove(path: string): void;
  /** Empties the library and stops the folder searches that are under way. */
  clear(): void;
  /** Whether a folder search of an `add` is under way. */
  searching: boolean;
  /** Stops the folder searches under way. Each lists what it found by then. */
  stopSearch(): void;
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

/** Whether a search that ended for this reason did not look at everything. */
function isIncomplete(leftOut: ImportLimits["leftOut"] | undefined): boolean {
  return leftOut === "entries" || leftOut === "stopped" || leftOut === "timed_out";
}

/** Holds the library. Wrap the app in it once, inside the `ErrorProvider`. */
export function LibraryProvider({ children }: { children: ReactNode }) {
  const reportError = useReportError();
  const [entries, setEntries] = useState<LibraryEntry[]>([]);
  const [limits, setLimits] = useState<ImportLimits | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [opened, setOpened] = useState<string | null>(null);
  // The ids of the folder searches under way. Their number is the state that renders.
  const searches = useRef(new Set<number>());
  // Counted from the clock, not from 0: after a reload of the page, the searches of the page
  // before may still run in the backend under their ids. A thousand ids per millisecond stay
  // below `Number.MAX_SAFE_INTEGER` for centuries.
  const nextSearch = useRef(Date.now() * 1000);
  const [searchCount, setSearchCount] = useState(0);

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
  // Raised by every Clear. An import whose search was under way then lists nothing (#116).
  const clears = useRef(0);
  // The files read whose export is still to be planned, and how many plans are under way.
  const toAssess = useRef<{ path: string; ticket: number }[]>([]);
  const assessing = useRef(0);
  // The listed paths that could not be read. Adding one of them again reads it again.
  const failed = useRef(new Set<string>());

  // The paths whose thumbnails were asked for and have neither arrived nor failed: the ones
  // there is still something to cancel for.
  const awaited = useRef(new Set<string>());

  // The covers asked for, by folder: all files of one share the answers. Forgotten when a file
  // is removed, so that one added again sees what lies there by then.
  const covers = useRef(new Map<string, FolderCover>());

  // What became known of entries since the last animation frame, and the frame that will show it.
  const changes = useRef(new Map<string, Partial<LibraryEntry>>());
  const frame = useRef<number | null>(null);

  /**
   * Replaces part of the entry with this path. The other entries keep their identity.
   *
   * At the next animation frame, with all that arrived by then: an import of thousands of files
   * gets many answers between two frames, and each change copies the whole list. A hidden window
   * has no frames: the files are read all the same, and shown when it is visible again.
   */
  const change = useCallback((path: string, part: Partial<LibraryEntry>) => {
    changes.current.set(path, { ...changes.current.get(path), ...part });
    frame.current ??= requestAnimationFrame(() => {
      frame.current = null;
      const changed = changes.current;
      changes.current = new Map();
      setEntries((current) =>
        current.map((entry) => {
          const parts = changed.get(entry.path);
          return parts === undefined ? entry : { ...entry, ...parts };
        }),
      );
    });
  }, []);

  useEffect(
    () => () => {
      if (frame.current !== null) cancelAnimationFrame(frame.current);
      frame.current = null;
    },
    [],
  );

  /** The cover of the folder `path` lies in, asked for now if it was not before. */
  const coverBeside = useCallback((path: string): FolderCover => {
    const folder = folderOf(path);
    const known = covers.current.get(folder);
    if (known !== undefined) return known;
    const full = findCover(path);
    const asked: FolderCover = {
      full,
      // Without a small copy the row shows what it shows for a file without a cover. A failed
      // lookup of the cover itself is reported where `full` is awaited.
      small: full.then((found) => (found === null ? null : smallCover(path))).catch(() => null),
    };
    covers.current.set(folder, asked);
    full.catch(() => {
      if (covers.current.get(folder) === asked) covers.current.delete(folder);
    });
    return asked;
  }, []);

  /**
   * Plans the export of files that were read, `PROBE_CONCURRENCY` at a time, for the badge in
   * the list. Each plan reads its file again (the colour fields of `media` do not reach the UI),
   * so an import of thousands must not start them all at once. A lane of its own: a plan that
   * takes long does not hold up the reading of the next files.
   */
  const assessNext = useCallback(() => {
    while (assessing.current < PROBE_CONCURRENCY) {
      const next = toAssess.current.shift();
      if (next === undefined) return;
      const { path, ticket } = next;
      // Removed, or added again, while it waited.
      if (listed.current.get(path) !== ticket) continue;
      assessing.current += 1;
      planExport(path, {})
        .then(
          ({ plan }) => {
            if (listed.current.get(path) === ticket) {
              change(path, { assessment: { class: plan.class, reason: plan.reason } });
            }
          },
          (error: unknown) => {
            if (listed.current.get(path) !== ticket) return;
            const failure = toBackendError(error);
            // A file no export makes playable is an outcome to show, not an error of the app.
            if (failure.kind === "cannot_convert") {
              change(path, { assessment: { cannot: failure.message } });
            } else {
              reportError(error);
            }
          },
        )
        .finally(() => {
          assessing.current -= 1;
          assessNext();
        });
    }
  }, [change, reportError]);

  const finish = useCallback(
    (path: string, ticket: number, result: Pick<LibraryEntry, "status" | "media" | "error">) => {
      if (listed.current.get(path) !== ticket) return;
      change(path, result);
      if (result.status === "failed") failed.current.add(path);
      if (result.media === null) return;
      toAssess.current.push({ path, ticket });
      assessNext();
      // Every file that was read may have a cover beside it, music included.
      const { full, small } = coverBeside(path);
      full.then(async (found) => {
        // As for the probe: an answer for a file removed meanwhile, or for an earlier listing
        // of it, has nowhere to go.
        if (found === null || listed.current.get(path) !== ticket) return;
        const cover = { url: assetUrl(found), name: fileName(found) };
        change(path, { cover });
        const copy = await small;
        if (copy === null || listed.current.get(path) !== ticket) return;
        change(path, { cover: { ...cover, smallUrl: assetUrl(copy) } });
      }, (error: unknown) => {
        // A file removed meanwhile is no reason for a message.
        if (listed.current.get(path) === ticket) reportError(error);
      });
      // Frames only for what has a picture: not for audio files, and cover art is none.
      if (mainVideo(result.media) === undefined) return;
      awaited.current.add(path);
      requestThumbnails(path, result.media.duration).catch((error: unknown) => {
        awaited.current.delete(path);
        reportError(error);
      });
    },
    [assessNext, change, coverBeside, reportError],
  );

  useEffect(() => {
    if (!hasBackend()) return;
    let unmounted = false;
    let unlisten: (() => void) | undefined;
    onThumbnails((event) => {
      if (unmounted) return;
      awaited.current.delete(event.path);
      // A file without thumbnails keeps its placeholder; that needs no message. And an answer
      // for a file that was removed meanwhile has nowhere to go.
      if (event.type === "ready" && listed.current.has(event.path)) {
        change(event.path, { thumbnails: event.thumbnails });
      }
    }).then(
      (stop) => {
        // See `DropZone`: a subscription that resolves after unmount must still be ended.
        if (unmounted) stop();
        else unlisten = stop;
      },
      (error: unknown) => {
        if (!unmounted) reportError(error);
      },
    );
    return () => {
      unmounted = true;
      unlisten?.();
    };
  }, [change, reportError]);

  /** Stops the work on thumbnails nobody is waiting for any more. */
  const cancelAwaited = useCallback((path: string) => {
    // The backend sends no event for cancelled work, so the path is forgotten here.
    if (!awaited.current.delete(path)) return;
    // Nothing depends on the cancel: at worst the pictures are made and never shown.
    cancelThumbnails(path).catch(() => undefined);
  }, []);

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
      const cleared = clears.current;
      const search = nextSearch.current++;
      searches.current.add(search);
      setSearchCount(searches.current.size);
      let expanded;
      try {
        expanded = await expandPaths(paths, search);
      } catch (error) {
        if (clears.current === cleared) reportError(error);
        return;
      } finally {
        searches.current.delete(search);
        setSearchCount(searches.current.size);
      }
      // Cleared while the search ran: the user no longer wants what it found.
      if (clears.current !== cleared) return;
      const added: LibraryEntry[] = [];
      for (const path of expanded.files) {
        const again = failed.current.delete(path);
        if (listed.current.has(path) && !again) continue;
        listed.current.set(path, nextTicket.current++);
        waiting.current.push(path);
        if (again) {
          change(path, { status: "probing", error: null });
          continue;
        }
        added.push({
          path,
          name: fileName(path),
          status: "probing",
          media: null,
          error: null,
          thumbnails: null,
          cover: null,
          assessment: null,
        });
      }
      if (added.length > 0) setEntries((current) => [...current, ...added]);
      const { leftOut, skippedDeep, maxFiles, maxDepth, unreadable } = expanded;
      // An import that took in all it found says nothing new: what an earlier one left out
      // is still missing from the list.
      if (leftOut !== null || skippedDeep || unreadable > 0) {
        setLimits((earlier) => ({
          // As within one search (`Search::keep` in `src-tauri/src/import.rs`), an incomplete
          // search outranks a full list. Of two incomplete ones, the first is kept.
          leftOut: isIncomplete(earlier?.leftOut)
            ? (earlier?.leftOut ?? null)
            : (leftOut ?? earlier?.leftOut ?? null),
          skippedDeep: skippedDeep || (earlier?.skippedDeep ?? false),
          maxFiles,
          maxDepth,
          unreadable: unreadable + (earlier?.unreadable ?? 0),
        }));
      }
      readNext();
    },
    [change, readNext, reportError],
  );

  const remove = useCallback((path: string) => {
    listed.current.delete(path);
    failed.current.delete(path);
    covers.current.delete(folderOf(path));
    // Added again before the frame, the path would get the old answer.
    changes.current.delete(path);
    // Also from the queue: added again before its turn, the path would be read twice.
    waiting.current = waiting.current.filter((queued) => queued !== path);
    cancelAwaited(path);
    setEntries((current) => current.filter((entry) => entry.path !== path));
    setSelected((current) => (current === path ? null : current));
    setOpened((current) => (current === path ? null : current));
  }, [cancelAwaited]);

  const open = useCallback((path: string) => {
    if (!listed.current.has(path)) return;
    // The opened file is also the selected one: back in the Library, it is where one was.
    setSelected(path);
    setOpened(path);
  }, []);

  const select = useCallback((path: string | null) => {
    // A path that is not listed (any more) leaves the selection as it is.
    if (path === null || listed.current.has(path)) setSelected(path);
  }, []);

  const stopSearch = useCallback(() => {
    // Nothing depends on the stop: at worst the search ends on its own.
    for (const search of searches.current) stopSearchById(search).catch(() => undefined);
  }, []);

  const clear = useCallback(() => {
    stopSearch();
    clears.current += 1;
    listed.current.clear();
    failed.current.clear();
    covers.current.clear();
    changes.current.clear();
    waiting.current = [];
    toAssess.current = [];
    for (const path of [...awaited.current]) cancelAwaited(path);
    // `running` stays as it is: the reads under way still end and count themselves down.
    setEntries([]);
    setLimits(null);
    setSelected(null);
    setOpened(null);
  }, [cancelAwaited, stopSearch]);

  const searching = searchCount > 0;
  const library = useMemo(
    () => ({
      entries,
      limits,
      selected,
      opened,
      searching,
      add,
      remove,
      clear,
      select,
      open,
      stopSearch,
    }),
    [entries, limits, selected, opened, searching, add, remove, clear, select, open, stopSearch],
  );
  return <LibraryContext value={library}>{children}</LibraryContext>;
}
