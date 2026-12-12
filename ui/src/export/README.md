# export

The Export view's parts: how one file's export is set up before it goes to the queue. The view
itself, which picks the file, is `../views/Export.tsx`.

- `ExportProvider.tsx`: the choices and the picked name of every file, kept above the views in
  `App.tsx`, so they are still there after a switch to another view. `useExportDraft(path)`
  gives one file's draft and a function that changes it.
- `ExportForm.tsx`: the form. It asks the backend for the plan (`planExport`) whenever a choice
  changes and shows it per stream, with the video options when the video is encoded, where the
  file goes, and the summary line with "Add to queue".
- `summary.ts`: the words: whether Media Player will play the result, what is done, how long it
  takes, what happens to each stream, what each encoder runs on.

Nothing here decides what an export does. The planner in `crates/vc-core/src/export.rs` does,
and the backend plans again when the export is added: the queue never takes a plan from the UI.
Where the export goes is suggested by the backend; another name comes only from the Save dialog,
which Rust opens (`pickOutput`).
