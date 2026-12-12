# ui

The React 19 + TypeScript interface, built with Vite. Design: [`docs/design/ui.md`](../docs/design/ui.md).

- `src/App.tsx`: the window layout. It puts the pieces below together and owns the keyboard
  shortcuts and the FFmpeg check.
- `src/Sidebar.tsx`: the list of views, with arrow-key navigation.
- `src/route.ts`: which view is shown, kept in the URL hash (`#/editor`).
- `src/errors.tsx`: the one place a failed command is shown. Report with `useReportError()`;
  `ErrorBanner` shows it.
- `src/FfmpegNotice.tsx`: the notice shown while the app has no usable FFmpeg.
- `src/library/`: the imported files and the reading of them. See its
  [README](src/library/README.md).
- `src/player/`: the preview of one file. See its [README](src/player/README.md).
- `src/export/`: how one file's export is set up before it goes to the queue. See its
  [README](src/export/README.md).
- `src/queue/`: the export queue as the window follows it. See its
  [README](src/queue/README.md).
- `src/format.ts`: how values of the media model are worded: durations, codec names, channels.
- `src/views/`: one module per view (Library, Editor, Export, Queue), and `views.ts` with their
  order and titles.
- `src/backend.ts`: the only module that calls the Rust backend. Add one typed function per command.
- `src/styles.css`: all styles. Colours are variables with a dark and a light value.
- `src/*.test.ts(x)`: Vitest tests, with `backend.ts`'s Tauri import mocked.

Vite, TypeScript and ESLint are configured at the repository root. Run `npm run dev` for the UI
alone in a browser (no backend: the sidebar says so and no command is called), or
`npm run tauri dev` for the real app.

## Rules for new UI

- A failed command goes to `useReportError()`. Do not invent another place to show errors.
  The one exception is an outcome the user expects to meet and that belongs to one item: a
  file that cannot be read is shown in its row of the Library, not in the banner.
- Text from outside the app (messages, FFmpeg output, file names, tags) is rendered as text,
  never as HTML.
- Everything works by keyboard. Do not remove the focus outline; `styles.css` has one for all.
- A new colour is a variable in `styles.css` with a value in both themes.
