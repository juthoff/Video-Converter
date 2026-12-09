# vc-ffmpeg

Everything that knows how `ffprobe` and `ffmpeg` are called. The rest of the app describes *what*
should happen; this crate turns that into processes and argument lists and reads the results back.

Argument lists are built as plain data, so they are unit-tested without running FFmpeg. Tests that
do run FFmpeg generate their own clips of a few seconds.

| Module | Holds |
|---|---|
| `version` | parsing of `-version` output |

Planned modules, by milestone: `locate` (M1), `probe` (M2), `args`, `run`, `progress` and
`encoders` (M3).
