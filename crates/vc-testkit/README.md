# vc-testkit

Test support. Other crates use it as a dev-dependency; it is never part of the app.

It generates the short media clips that integration tests need, because no media file is committed
(`tests/fixtures/README.md`). `clip(Clip::…)` returns the path of a clip, creating it on first use
with FFmpeg's `lavfi` test sources and caching it in `tests/fixtures/`.

| Clip | Contains | Stands for |
|---|---|---|
| `Mp4H264Aac` | MP4, H.264 + AAC, faststart | a file Media Player plays as is |
| `Mp4H264AacNoFaststart` | MP4, H.264 + AAC, index at the end | a remux |
| `M4vH264Aac` | M4V, H.264 + AAC, faststart | the other accepted extension |
| `MkvH264Ac3` | Matroska, H.264 + AC-3 | a remux with an audio conversion |
| `MovProresPcm` | QuickTime, ProRes + PCM | a full conversion |
| `AviMpeg4Mp2` | AVI, MPEG-4 part 2 + MP2 | a full conversion from an old container |
| `M4aAac` | M4A, AAC only | a file without video |
| `Mp4H264NoAudio` | MP4, H.264 only | a file without audio |

To add a clip, add a variant with its `spec` and file name. `Clip::recipe` derives the FFmpeg
arguments from the spec; teach it the encoder and the muxer if the codec or the extension is new.
When a recipe changes, raise `RECIPE_VERSION` so that clips cached from the old one are not reused.

Recipes only use encoders every GPL build of FFmpeg has. Only test helpers belong here: nothing the
app itself needs.
