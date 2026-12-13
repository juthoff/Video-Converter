# vc-core

The domain logic of Video Converter: what a media file is, what a project is, whether Media Player
can play a file, and what an export has to do.

This crate does **no I/O**. It does not open files, start processes or read the clock. Functions
take data and return data, which keeps every rule testable in microseconds.

| Module | Holds |
|---|---|
| `error` | `ErrorKind`, the list of error kinds every layer shares, and `CoreError` |
| `export` | the export planner: what an export does with each stream, and which choices of the user break it |
| `media` | the media model: `MediaInfo` with its streams, tags and chapters, as ffprobe reports them |
| `media_player` | the Media Player compatibility profile (`docs/media-player-compatibility.md`): the `verdict` whether a file plays, and why not |
| `preview` | which frames stand for a file (poster, thumbnail strip), the name of its cache folder, and whether the webview plays it directly or needs a proxy |
| `project` | the project (ADR 0006): a source plus its edit list of kept and removed sections, chapters, tag changes and export choices; the edits that make a new project from an old one, the mapping between source and result time, and `History` for undo |
| `cut` | which parts of the source an export of a project takes: the kept ranges as copied pieces that start on a keyframe (ADR 0005), and where each cut really lands |
| `smart_cut` | whether the edges of a frame-exact cut can be encoded to match the source's video, with what encoder, profile, level and pixel format, or why not |
| `project_file` | the `.vcproj` format: a project as versioned JSON, older formats migrated, and whether the source is still the file the project was made from |
| `queue` | the export queue as plain state: lanes, order, which job may start, and where an export goes by default |
| `settings` | the user's `Settings`: reading them from JSON leniently, migrating older files, checking new values |

Planned modules, by milestone: `chapter` (M5), `tags` (M6).
