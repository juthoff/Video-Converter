# Crates

The Rust libraries behind the app. They do not depend on Tauri, so they can be tested, and later
used from a command line tool, without a window.

| Crate | Purpose | May do I/O? |
|---|---|---|
| [`vc-core`](vc-core/) | domain: media model, projects, chapters, compatibility, export plans | no |
| [`vc-ffmpeg`](vc-ffmpeg/) | finds and runs `ffprobe`/`ffmpeg`, builds arguments, parses output | yes |
| [`vc-testkit`](vc-testkit/) | test support: generates the media clips integration tests need | yes, in tests only |
| [`vc-webkit`](vc-webkit/) | turns off WebKit features of the main webview on macOS; the only crate with `unsafe` | no |

`vc-ffmpeg` may depend on `vc-core`, never the other way round. `vc-webkit` is the one exception
to "no Tauri": it takes a Tauri window, so the cast to WebKit's view stays in the crate that may
use `unsafe` ([ADR 0010](../docs/decisions/0010-webkit-switches-with-unsafe.md)).
