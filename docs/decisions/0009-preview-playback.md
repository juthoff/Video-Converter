# 0009: Preview through the asset protocol, with a proxy for what the webview cannot decode

Status: accepted (2026-12-10)

## Context

The editor has to play the file being edited, and show the exact frame a cut will fall on. The
UI is a webview (ADR 0001): WebKit on macOS and Linux, Chromium on Windows. A webview plays what
its platform decodes, and that differs. H.264 with AAC in MP4 plays everywhere. Matroska, AC-3,
ProRes, HEVC and 10-bit video each play on some platforms and not on others, and a `<video>`
element that cannot play a file says little about why.

The file also has to reach the webview. The options:

- **Read the file in Rust and hand the bytes over** through a command or a custom protocol.
  Full control, but we would write range requests and caching ourselves.
- **Tauri's asset protocol.** It serves local files to the webview with range requests, and a
  scope says which files. It is a feature flag of Tauri, off by default.
- **Decode in FFmpeg and draw frames on a canvas.** Plays everything, frame exact by
  construction. But it is a video player to write and keep fast, with audio sync, on three
  platforms.

## Decision

1. **The webview's `<video>` element plays, over the asset protocol.** The static scope is the
   app's cache folders for thumbnails and proxies only. A source file is added to the scope at
   run time, that one file, at the moment it is opened for direct playback.
2. **A pure rule decides per file** (`vc_core::preview::playback`): a file is played directly
   only when it is in the MP4 family with 8-bit 4:2:0 H.264 video and AAC or MP3 audio; video
   or audio may be missing. Everything else gets a proxy. The rule is deliberately narrower
   than what any one platform can do, so that it is the same rule on all of them.
3. **The proxy is a small H.264/AAC MP4** made by FFmpeg in the background
   (`vc_ffmpeg::proxy`): at most 540 pixels high, the main video and the main audio only,
   every frame of the source kept with its own time (`-fps_mode passthrough`), a keyframe
   every 12 frames, the index first. It lives in the app's cache under a key made of the
   source's path, size and modification time, so the next opening of the file finds it.
4. **The proxy is for looking only.** Exports are always made from the source (ADR 0005,
   ADR 0006). The proxy keeps every frame of the source, in order and with the same distances
   in time, counted from zero: frame N of the proxy is frame N of the source. A source that
   does not start at time zero is shifted by its start time.

## Consequences

- An MP4 from a phone or a camera plays at once. An MKV or a ProRes file plays after its proxy
  is made, which takes a fraction of the film's length; progress is shown and the work can be
  cancelled.
- The player's timecode names frames. It steps by seeking to the middle of a frame, and the
  proxy's short distance between keyframes keeps such seeks quick and exact.
- Some files that a platform could play directly get a proxy anyway (HEVC on macOS, for
  example). Widening the rule per platform is possible later and needs testing on each webview.
- The player's times count from the first frame. For a file whose first frame is not at time
  zero they differ from the source's own times by that start time (checked with FFmpeg on a
  transport stream), and a variable frame rate makes the frame arithmetic approximate. The cut
  logic of M4 has to turn player times into source times with what the probe says, not assume
  they are the same.
- Known gap: when a file's sound starts before its picture, as in many transport streams, the
  proxy's first frame lands one frame after zero instead of at zero, and the timecode is one
  frame off against the source (issue #103).
- HDR sources are converted to 8-bit without tone mapping and may look flat in the preview.
- The cache grows with every file opened. Enforcing `cacheLimitMb` is issue #41.
- The asset protocol can read whatever its scope allows. The scope is therefore kept to the
  cache folders plus single opened files, and `open_preview` should only accept files that came
  in through the import (issue #78).
