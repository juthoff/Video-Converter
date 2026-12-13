# src-tauri

The Tauri shell: it creates the window and connects the UI to the Rust crates.

- `src/lib.rs`: the commands the UI can call, and `run()`.
- `src/chosen.rs`: the paths the user dropped or picked, which are the only ones commands take.
- `src/cover.rs`: finds the cover picture that lies beside a video as `cover.jpg` and the like.
- `src/error.rs`: `CommandError`, the `{kind, message, detail}` object a failing command returns.
- `src/encoders.rs`: remembers which video encoders work with the FFmpeg in use, tested once.
- `src/exports.rs`: the export jobs, each on a thread of its own as its lane has room, and what
  the UI is told about them; and the background work (thumbnails, proxies, keyframes) in lanes of its own,
  one piece at a time each, cancellable by its key.
- `src/files.rs`: writes a file whole or not at all, and reads the size and modification time that
  identify a source.
- `src/guard.rs`: says which addresses the window may go to, which are the app's own only.
- `src/import.rs`: turns dropped or picked files and folders into the list of files to read.
- `src/media_scheme.rs`: the `media` scheme through which the webview loads thumbnails, covers
  and previews; it compares a path as text before it opens anything.
- `src/picked.rs`: the names the user gave exports in the Save dialog, the only targets
  `add_export` takes besides the suggested one.
- `src/preview.rs`: what the player is given for a file (the file or its proxy), where proxies
  are cached and what the UI is told while one is made.
- `src/projects.rs`: the open project with its undo history and file, and the list of recent
  projects in `recent-projects.json`.
- `src/proxy_queue.rs`: the proxies to make, in their lane of the export queue, each
  cancellable by the newest opening of its file.
- `src/keyframes.rs`: where a file's keyframes are cached and what the UI is told about them.
- `src/thumbnails.rs`: where a file's thumbnails are cached and what the UI is told about them.
- `src/toolchain.rs`: remembers the FFmpeg that was found, so that it is searched for once.
- `src/logging.rs`: the app log in the OS log directory.
- `src/settings_store.rs`: loads and saves `settings.json` in the OS config directory.
- `src/main.rs`: the binary entry point.
- `tauri.conf.json`: window, build and bundle settings.
- `tauri.release.conf.json`: what release builds add: `ffmpeg` and `ffprobe` as sidecars, and
  the license files. Used with `--config` (`npm run build:release`).
- `binaries/`: where `scripts/fetch-ffmpeg.mjs` puts the sidecars. Not in git.
- `capabilities/`: what the window is allowed to do. Add a permission only when a feature needs it.
- `icons/`: app icons. Regenerate with `npm run tauri icon <1024px.png>`. The current icon is a
  placeholder.

No domain logic belongs here. A command validates its arguments, calls `vc-core` or `vc-ffmpeg`
and returns the result. Each command has a typed counterpart in `ui/src/backend.ts`.
