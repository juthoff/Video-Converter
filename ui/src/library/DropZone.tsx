import { useEffect, useRef, useState } from "react";
import { hasBackend, onFilesDropped } from "../backend";
import { useReportError } from "../errors";
import { useLibrary } from "./LibraryProvider";

/**
 * Takes files and folders dropped anywhere on the window into the library, and says so while
 * they are dragged over it. It renders nothing otherwise.
 *
 * `onDropped` runs after a drop, so that the caller can show the Library.
 */
export function DropZone({ onDropped }: { onDropped: () => void }) {
  const reportError = useReportError();
  const { add } = useLibrary();
  const [dragging, setDragging] = useState(false);

  // The subscription is made once and must always call the latest functions, so they are
  // read through refs and not listed as the effect's dependencies.
  const latest = useRef({ add, onDropped });
  useEffect(() => {
    latest.current = { add, onDropped };
  });

  useEffect(() => {
    if (!hasBackend()) return;
    let unmounted = false;
    let unlisten: (() => void) | undefined;
    onFilesDropped((event) => {
      // Between unmount and the end of the subscription an event can still arrive.
      if (unmounted) return;
      setDragging(event.type === "enter");
      if (event.type !== "drop") return;
      void latest.current.add(event.paths);
      latest.current.onDropped();
    }).then(
      (stop) => {
        // Subscribing takes a moment. If the component is gone by then (as in StrictMode's
        // first mount), nothing would ever end this subscription but this.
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
  }, [reportError]);

  // The live region is always there: one that appears together with its text is not announced.
  return (
    <div className="drop-zone" role="status">
      {dragging && <div className="drop-overlay">Drop to add to the Library</div>}
    </div>
  );
}
