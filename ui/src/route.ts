/**
 * Which view is shown, kept in the URL hash (`#/editor`). The hash survives a reload of the
 * window and gives the back and forward gestures of the webview something to work with. A
 * router library would be more than four fixed views need.
 */
import { useCallback, useEffect, useState } from "react";
import { VIEWS, type ViewId } from "./views/views";

const DEFAULT_VIEW: ViewId = VIEWS[0].id;

/** The view a hash names. An empty or unknown hash means the first view. */
function viewFromHash(hash: string): ViewId {
  const id = hash.replace(/^#\/?/, "");
  return VIEWS.find((view) => view.id === id)?.id ?? DEFAULT_VIEW;
}

/** The current view and a function that switches to another one. */
export function useRoute(): [ViewId, (view: ViewId) => void] {
  const [view, setView] = useState<ViewId>(() => viewFromHash(window.location.hash));

  useEffect(() => {
    // The hash is read from the location, not from the event: it is the same whoever changed
    // it, including `navigate` below, whose own event then changes nothing.
    const onHashChange = () => setView(viewFromHash(window.location.hash));
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, []);

  const navigate = useCallback((next: ViewId) => {
    // The state is set here and not left to the `hashchange` event, which arrives a task
    // later: the view switches in the same turn as the click.
    setView(next);
    window.location.hash = `#/${next}`;
  }, []);

  return [view, navigate];
}
