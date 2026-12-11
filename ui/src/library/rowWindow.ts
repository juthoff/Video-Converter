/**
 * Which rows of a long list have to be in the document: the ones on screen and a few around
 * them. A list of 10,000 rows takes the webview seconds to lay out; thirty take none.
 */
import { type RefObject, useCallback, useEffect, useLayoutEffect, useState } from "react";

/** Rows kept above and below the visible ones, so that scrolling does not outrun rendering. */
const OVERSCAN = 10;

/** Rows from `first` up to, and without, `end`. */
export interface RowWindow {
  first: number;
  end: number;
}

/**
 * The rows to render of a list of `count` rows, all `rowHeight` pixels high, which fill the
 * element `body` from its top.
 */
export function useRowWindow(
  body: RefObject<HTMLElement | null>,
  count: number,
  rowHeight: number,
): RowWindow {
  const [range, setRange] = useState<RowWindow>({ first: 0, end: OVERSCAN });

  // Measured against the window, not the element that scrolls: rows behind its edges are
  // rendered needlessly, but the list need not know which element that is.
  const measure = useCallback(() => {
    if (body.current === null) return;
    const top = body.current.getBoundingClientRect().top;
    const first = Math.max(0, Math.floor(-top / rowHeight) - OVERSCAN);
    const end = Math.max(first, Math.ceil((window.innerHeight - top) / rowHeight) + OVERSCAN);
    // Most scroll events stay within a row: the same object then spares a render.
    setRange((current) =>
      current.first === first && current.end === end ? current : { first, end },
    );
  }, [body, rowHeight]);

  // Before the list is painted, so that no empty rows flash up.
  useLayoutEffect(measure, [measure, count]);

  useEffect(() => {
    // Captured: a scroll event of an element inside the document does not bubble.
    document.addEventListener("scroll", measure, true);
    window.addEventListener("resize", measure);
    return () => {
      document.removeEventListener("scroll", measure, true);
      window.removeEventListener("resize", measure);
    };
  }, [measure]);

  // The list may have become so short since it was measured that the range lies behind its end.
  const length = range.end - range.first;
  const first = range.first < count ? range.first : Math.max(0, count - length);
  return { first, end: Math.min(count, first + length) };
}
