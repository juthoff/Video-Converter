import { useLibrary } from "../library/LibraryProvider";
import { Preview } from "../player/Preview";
import { Placeholder } from "./Placeholder";

/**
 * Where one file is trimmed, cut and given chapters. See "Editor" in `docs/design/ui.md`.
 * For now it plays the file that was opened from the Library.
 */
export function Editor() {
  const { entries, opened } = useLibrary();
  const entry = entries.find((candidate) => candidate.path === opened);
  // Only a file that was read can be opened, so there is media; the check is for the types.
  if (entry === undefined || entry.media === null) return <Placeholder view="editor" />;
  return (
    <>
      <h2 title={entry.path}>{entry.name}</h2>
      <Preview path={entry.path} media={entry.media} />
    </>
  );
}
