import { VIEWS, type ViewId } from "./views";

/** What a view shows until it is built: one sentence on what it will do. */
export function Placeholder({ view }: { view: ViewId }) {
  const summary = VIEWS.find((candidate) => candidate.id === view)?.summary;
  return <p className="placeholder">{summary}</p>;
}
