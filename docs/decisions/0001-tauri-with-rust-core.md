# 0001: Tauri 2 with a Rust core and a React UI

Status: accepted (2026-12-09)

## Context

The app must run on macOS, Windows and Linux, have a graphical UI with a timeline, and leave as
much of the machine as possible to the encoder. The options considered were Tauri 2 (Rust and a
web UI), Python with PySide6 (the stack of `mp4-tag-editor`), C++ with Qt 6, and Electron.

## Decision

Tauri 2. The core is Rust, the UI is React 18 with TypeScript, built with Vite.

## Consequences

- The UI uses the system webview, so the app is small and idle memory is low. Electron would ship
  a whole browser next to an encoder that wants the memory.
- Process supervision, the job queue and planning are Rust: no garbage collector pauses and safe
  concurrency. Python would have matched the sibling repo but makes a smooth timeline harder.
- The UI shares its stack with Media Player's web app (React 18, Vite), so patterns carry over.
- Webviews differ per platform (WebKit on macOS and Linux, Chromium on Windows). Preview playback
  depends on what each can decode, which is why unsupported sources get a proxy file.
- C++/Qt would allow frame-exact preview through libav directly. That is given up for a much
  simpler build and packaging story; see ADR 0002 for how FFmpeg is used instead.
