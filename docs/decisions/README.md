# Decisions

One short record per decision that is expensive to reverse. Each has the sections **Context**,
**Decision** and **Consequences**, and a status: *accepted* or *superseded by NNNN*. Records are
never rewritten; a changed decision gets a new record.

| # | Decision |
|---|---|
| [0001](0001-tauri-with-rust-core.md) | Tauri 2 with a Rust core and a React UI |
| [0002](0002-ffmpeg-as-sidecar.md) | FFmpeg runs as a separate process |
| [0003](0003-gpl-3-license.md) | GPL-3.0-or-later |
| [0004](0004-media-player-profile-default.md) | The Media Player profile is the default export target |
| [0005](0005-copy-before-encode.md) | Copy streams before encoding them |
| [0006](0006-non-destructive-projects.md) | Editing is non-destructive |
| [0007](0007-chapter-formats.md) | Chapters are written as a QuickTime track and a Nero atom |
| [0008](0008-ffmpeg-build-source.md) | Bundled FFmpeg comes from pinned third-party builds |
| [0009](0009-preview-playback.md) | Preview through the asset protocol, with a proxy for what the webview cannot decode |
| [0010](0010-webkit-switches-with-unsafe.md) | WebKit's private feature switches, from one crate that may use `unsafe` |
