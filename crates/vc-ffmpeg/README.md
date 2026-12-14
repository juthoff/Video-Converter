# vc-ffmpeg

Everything that knows how `ffprobe` and `ffmpeg` are called. The rest of the app describes *what*
should happen; this crate turns that into processes and argument lists and reads the results back.

Argument lists are built as plain data, so they are unit-tested without running FFmpeg. Tests that
do run FFmpeg generate their own clips of a few seconds.

| Module | Holds |
|---|---|
| `error` | `FfmpegError`, the error type of this crate |
| `export` | an export: the FFmpeg arguments for a plan of `vc_core::export`, and running them |
| `input` | how FFmpeg is given a file: by its full path, and limited to local files |
| `job` | running FFmpeg for work that takes a while: cancellable, and at low priority when asked |
| `job_log` | the file that keeps one job's FFmpeg stderr |
| `progress` | reading what FFmpeg prints with `-progress`: how far a job is |
| `proxy` | the preview proxy: a small H.264/AAC MP4 of a file the webview cannot play itself |
| `keyframes` | where a file's keyframes are, read from its packets with ffprobe and cached per file |
| `thumbnail` | a file's poster frame and thumbnail strip, made with keyframe seeks into a cache folder |
| `cache` | writing and checking files in the app's cache folder, without following links |
| `cover` | the small copy of a cover picture, made into the same cache folder as the thumbnails |
| `encoders` | parsing of `-encoders` output, the encoders the app requires, each video encoder's options, and the test of which hardware encoders work |
| `locate` | finding `ffmpeg` and `ffprobe` (bundled, settings, `PATH`) and checking them |
| `probe` | reading a file with `ffprobe` into `vc_core::media::MediaInfo`, and the MP4 box headers ffprobe does not report on |
| `process` | starting a program and reading what it prints, for `job` and `run` |
| `run` | running a program to completion with a time limit, for short questions to FFmpeg |
| `version` | parsing of `-version` output and the minimum version, 6.0 |
