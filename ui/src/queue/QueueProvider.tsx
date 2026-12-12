import { createContext, type ReactNode, useContext, useEffect, useState, useSyncExternalStore } from "react";
import { type ExportJob, type ExportProgress, hasBackend, listExports, onExports } from "../backend";
import { useReportError } from "../errors";
import { QueueStore } from "./store";

const StoreContext = createContext<QueueStore | null>(null);

/**
 * Follows the export queue for the whole window: the Queue view and the sidebar's badge read it.
 * It sits above the views in `App.tsx`, so the list is there whichever view is shown. `store` is
 * for tests.
 */
export function QueueProvider({ children, store }: { children: ReactNode; store?: QueueStore }) {
  const reportError = useReportError();
  const [queue] = useState(() => store ?? new QueueStore());

  useEffect(() => {
    if (!hasBackend()) return;
    let current = true;
    let stop: (() => void) | null = null;
    // Listening first: a change between the list and the subscription is not lost.
    onExports(queue.apply)
      .then((unlisten) => {
        if (!current) {
          unlisten();
          return;
        }
        stop = unlisten;
        return listExports().then((jobs) => current && queue.load(jobs));
      })
      .catch((error: unknown) => current && reportError(error));
    return () => {
      current = false;
      stop?.();
    };
  }, [queue, reportError]);

  return <StoreContext.Provider value={queue}>{children}</StoreContext.Provider>;
}

function useStore(): QueueStore {
  const store = useContext(StoreContext);
  if (store === null) throw new Error("the queue hooks need a QueueProvider above them");
  return store;
}

/** The export jobs in their order. Re-renders only when the list changes. */
export function useJobs(): ExportJob[] {
  const store = useStore();
  return useSyncExternalStore(store.subscribe, store.jobs);
}

/** How far job `id` is. Re-renders only when that job's progress changes. */
export function useJobProgress(id: number): ExportProgress | null {
  const store = useStore();
  return useSyncExternalStore(store.subscribe, () => store.progress(id));
}

/** How many exports wait or run, for the sidebar's badge. */
export function useUnfinished(): number {
  const store = useStore();
  return useSyncExternalStore(store.subscribe, store.unfinished);
}
