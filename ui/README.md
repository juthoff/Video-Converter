# ui

The React 18 + TypeScript interface, built with Vite. Design: [`docs/design/ui.md`](../docs/design/ui.md).

- `src/App.tsx`: the window layout and navigation.
- `src/views/`: one module per view (Library, Editor, Export, Queue).
- `src/backend.ts`: the only module that calls the Rust backend. Add one typed function per command.
- `src/*.test.tsx`: Vitest tests, with `backend.ts`'s Tauri import mocked.

Vite, TypeScript and ESLint are configured at the repository root. Run `npm run dev` for the UI
alone in a browser (no backend), or `npm run tauri dev` for the real app.
