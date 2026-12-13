# Video Converter

Cross-platform desktop app (Tauri 2: Rust core, React/TypeScript UI) that cuts, trims, chapters and
converts videos so `juthoff/Media-Player` can play them. FFmpeg does the media work as a separate
process.

## Read first

- `docs/architecture.md`: components and the rules they follow.
- `docs/media-player-compatibility.md`: what the output must look like, and why.
- `docs/decisions/`: why things are the way they are. Add a record for any decision that is
  expensive to reverse.
- `CONTRIBUTING.md`: branch, commit and issue conventions.

## Layout

- `crates/vc-core`: domain logic. No I/O, no processes, fully unit-tested.
- `crates/vc-ffmpeg`: everything that runs or parses `ffprobe`/`ffmpeg`.
- `crates/vc-webkit`: WebKit's private switches on macOS. The only place `unsafe` is allowed
  (ADR 0010).
- `src-tauri`: thin shell. Commands and events only, no domain logic.
- `ui`: React app. Talks to the backend only through `ui/src/backend.ts`.

## Checks

Run all of these before a change is called done:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npm run lint && npm run typecheck && npm test
```

`npm run tauri dev` runs the app; `npm run tauri build -- --debug --no-bundle` proves it builds.

## Rules

- Test first. A behaviour change starts with a failing test.
- Copy streams before encoding them; never re-encode what can be kept (ADR 0005).
- Never modify a source file. Edits live in the project, output goes to a new file (ADR 0006).
- Media work never runs on the UI thread or blocks a Tauri command; it is a cancellable job.
- A change to what Media Player accepts is made in `docs/media-player-compatibility.md` and
  `vc-core::media_player` together, with the Media-Player source named.
- No media files in git. Tests generate their clips.
- Every directory with code has a README that says what belongs there.
