# 0002: FFmpeg runs as a separate process

Status: accepted (2026-12-09)

## Context

FFmpeg can be used in two ways: by linking its libraries (libavcodec and friends) into the app, or
by running the `ffmpeg` and `ffprobe` programs. Linking gives frame-level control. Running the
programs is simpler and isolates them.

## Decision

The app runs `ffmpeg` and `ffprobe` as child processes. Release builds bundle both as Tauri
sidecar binaries; development builds use the copies on `PATH`. The app reads `ffprobe`'s JSON
output and `ffmpeg`'s `-progress` stream.

## Consequences

- A crash, hang or memory spike in FFmpeg cannot take the app down. Cancelling a job is ending a
  process.
- Every hardware encoder FFmpeg supports is available without binding code.
- No C toolchain or FFmpeg headers are needed to build the app, on any platform.
- An export is one argument list, which is easy to log, test and reproduce in a terminal.
- There is no direct access to decoded frames. Thumbnails, waveforms and proxies are produced by
  extra FFmpeg runs and cached. Frame-exact preview depends on the webview.
- The app depends on the output formats of `ffprobe -of json` and `-progress`. Both are stable
  interfaces, and the bundled version is pinned.
- Licensing stays simple: see ADR 0003.
