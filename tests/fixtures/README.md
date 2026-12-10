# Test fixtures

Media files are not committed. A test that needs a clip asks `vc-testkit` for it:

```rust
let source = vc_testkit::clip(vc_testkit::Clip::MkvH264Ac3);
```

The first call generates the clip here with FFmpeg's built-in test sources (two seconds, 320x180);
later calls reuse the file. The catalogue of clips, and what each one is for, is the `Clip` enum in
[`crates/vc-testkit`](../../crates/vc-testkit/). FFmpeg must be on your `PATH` to run these tests.

Generated clips in this directory are ignored by git, and deleting them is always safe. Small text
fixtures (ffprobe JSON, chapter files, subtitles) may be committed.

## `ffprobe/`

What `ffprobe -v error -of json -show_format -show_streams -show_chapters` prints, for the unit
tests of `vc-ffmpeg::probe` (they load the files with `include_str!`). The first three are real
output of ffprobe 9.1 on clips generated with FFmpeg's test sources; only `format.filename` was
replaced by a neutral name. The last two are edited by hand.

| File | What it is |
|---|---|
| `mp4-h264-aac.json` | MP4, H.264 + AAC, faststart: the same recipe as `Clip::Mp4H264Aac` |
| `mkv-hevc-ac3-chapters.json` | Matroska, HEVC Main 10 (`yuv420p10le`, no `bits_per_raw_sample`) + AC-3 5.1 in German, two chapters, container and stream titles, no default dispositions |
| `mp4-cover-two-audio-subtitle.json` | MP4, H.264, AAC `eng` (default) + AAC `deu`, `mov_text` subtitle, the chapter text track (`bin_data`), an MJPEG cover (`attached_pic`, no `tags` object), container tags and two chapters: what `Clip::Mp4Rich` holds |
| `mp4-encrypted.json` | Hand-edited: sample entries `encv` and `enca`. ffprobe 9.1 prints the original format (`avc1`, `mp4a`) for a CENC file made by FFmpeg, so this cannot be produced with it |
| `odd-fields.json` | Hand-edited: `N/A` values, an empty and a `[0][0][0][0]` codec tag, `0/0` frame rates, a missing codec name, no `tags`, no `disposition`, no `chapters`, an attachment, two dispositions set |
