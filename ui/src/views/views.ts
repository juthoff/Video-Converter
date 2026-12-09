/** The app's top-level views, in navigation order. See `docs/design/ui.md`. */
export const VIEWS = [
  {
    id: "library",
    title: "Library",
    summary: "Import videos and see at a glance which ones Media Player can already play.",
  },
  {
    id: "editor",
    title: "Editor",
    summary: "Preview a video, trim and cut it on the timeline, and add named chapters.",
  },
  {
    id: "export",
    title: "Export",
    summary: "Choose the output profile. The default produces files Media Player plays directly.",
  },
  {
    id: "queue",
    title: "Queue",
    summary: "Watch running conversions, their progress and their results.",
  },
] as const;

export type ViewId = (typeof VIEWS)[number]["id"];
