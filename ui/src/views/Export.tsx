import { ExportForm } from "../export/ExportForm";
import { useLibrary } from "../library/LibraryProvider";
import { Placeholder } from "./Placeholder";

/**
 * Where the output is defined. See "Export" in `docs/design/ui.md`. It shows the file selected
 * in the Library, or else the one opened in the Editor.
 */
export function Export() {
  const { entries, selected, opened } = useLibrary();
  const path = selected ?? opened;
  const entry = entries.find((candidate) => candidate.path === path);
  // Only a file that was read can be planned.
  if (entry === undefined || entry.media === null) return <Placeholder view="export" />;
  // Keyed: another file starts with its own plan, not the last answer for this one.
  return <ExportForm key={entry.path} path={entry.path} name={entry.name} media={entry.media} />;
}
