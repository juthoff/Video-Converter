# Crates

The Rust libraries behind the app. They do not depend on Tauri, so they can be tested, and later
used from a command line tool, without a window.

| Crate | Purpose | May do I/O? |
|---|---|---|
| [`vc-core`](vc-core/) | domain: media model, projects, chapters, compatibility, export plans | no |
| [`vc-ffmpeg`](vc-ffmpeg/) | finds and runs `ffprobe`/`ffmpeg`, builds arguments, parses output | yes |
| [`vc-testkit`](vc-testkit/) | test support: generates the media clips integration tests need | yes, in tests only |

`vc-ffmpeg` may depend on `vc-core`, never the other way round.
