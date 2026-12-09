# Video Converter

A desktop app for macOS, Windows and Linux that prepares videos for
[Media Player](https://github.com/juthoff/Media-Player):

- **Convert** a video so Media Player plays it directly (MP4 with H.264 or HEVC video and AAC audio).
- **Cut and trim** it, without re-encoding wherever that is possible.
- **Create and name chapters.**
- **Edit tags, audio tracks and subtitles** the way Media Player reads them.

> **Status:** project setup. The app builds and opens a window with empty views. Features are
> tracked as [issues](https://github.com/juthoff/Video-Converter/issues) grouped into the
> milestones in [docs/roadmap.md](docs/roadmap.md).

## How it works

The app is built with [Tauri 2](https://tauri.app): a Rust core and a React/TypeScript UI. All
media work is done by FFmpeg, which runs as a separate process. The app copies streams instead of
re-encoding them whenever the result is the same, and uses hardware encoders when it has to encode.

| Path | What it holds |
|---|---|
| [`ui/`](ui/) | React UI: library, editor, export and queue views |
| [`src-tauri/`](src-tauri/) | Tauri shell: window, commands, events |
| [`crates/vc-core/`](crates/vc-core/) | Domain logic without I/O: projects, edit lists, chapters, compatibility checks |
| [`crates/vc-ffmpeg/`](crates/vc-ffmpeg/) | Runs `ffprobe` and `ffmpeg`, builds their arguments, parses their output |
| [`docs/`](docs/) | Architecture, UI design, Media Player compatibility, decisions |

Start with [docs/architecture.md](docs/architecture.md). What "compatible with Media Player" means
exactly is in [docs/media-player-compatibility.md](docs/media-player-compatibility.md).

## Develop

You need [Rust](https://rustup.rs) (stable), Node.js 22 or newer, and the
[Tauri prerequisites](https://tauri.app/start/prerequisites/) for your platform. FFmpeg 6.0 or
newer, with `libx264`, must be on your `PATH`: development builds and the tests use it.

```sh
npm ci
npm run tauri dev        # run the app with hot reload
```

Release builds bundle their own FFmpeg, so users need none:

```sh
npm run build:release    # downloads the pinned FFmpeg, checks it, builds the installers
```

Which FFmpeg that is, and why: [`scripts/README.md`](scripts/README.md) and
[ADR 0008](docs/decisions/0008-ffmpeg-build-source.md).

Checks, the same ones CI runs:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npm run lint
npm run typecheck
npm test
npm run tauri build -- --debug --no-bundle
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for branch, commit and issue conventions.

## License

Video Converter is licensed under the [GNU General Public License v3.0 or later](LICENSE).
It uses FFmpeg; see [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
