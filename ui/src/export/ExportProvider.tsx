import { createContext, type ReactNode, useCallback, useContext, useMemo, useState } from "react";
import type { Choices } from "../backend";

/** What the user set up for the export of one file, before it is added to the queue. */
export interface ExportDraft {
  /** What differs from the planner; empty for its plan. */
  choices: Choices;
  /** The name picked in the Save dialog, or `null` for the suggested one. */
  target: string | null;
}

const EMPTY: ExportDraft = { choices: {}, target: null };

interface Drafts {
  drafts: ReadonlyMap<string, ExportDraft>;
  change: (path: string, change: Partial<ExportDraft>) => void;
}

const DraftsContext = createContext<Drafts | null>(null);

/**
 * Holds the drafts of every file. It sits above the views in `App.tsx`: a view unmounts when
 * another is shown, and the choices must still be there when the user comes back.
 */
export function ExportProvider({ children }: { children: ReactNode }) {
  const [drafts, setDrafts] = useState<ReadonlyMap<string, ExportDraft>>(() => new Map());
  const change = useCallback((path: string, change: Partial<ExportDraft>) => {
    setDrafts((current) => new Map(current).set(path, { ...(current.get(path) ?? EMPTY), ...change }));
  }, []);
  const value = useMemo(() => ({ drafts, change }), [drafts, change]);
  return <DraftsContext.Provider value={value}>{children}</DraftsContext.Provider>;
}

/** The draft of the file at `path`, and a function that changes parts of it. */
export function useExportDraft(path: string): [ExportDraft, (change: Partial<ExportDraft>) => void] {
  const context = useContext(DraftsContext);
  if (context === null) throw new Error("useExportDraft needs an ExportProvider above it");
  const { drafts, change } = context;
  const draft = drafts.get(path) ?? EMPTY;
  const changeThis = useCallback((part: Partial<ExportDraft>) => change(path, part), [change, path]);
  return [draft, changeThis];
}
