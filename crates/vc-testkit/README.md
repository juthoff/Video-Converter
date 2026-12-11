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
| `Mp4Rich` | MP4, H.264, AAC `eng` (default) + AAC `deu`, `mov_text` subtitle `eng`, container tags `title` and `artist`, chapters "Opening" and "Ending", MJPEG cover picture | a real film file with everything ffprobe can report |
| `Mp4Fragmented` | MP4, H.264 + AAC, fragmented (`moof`/`mdat` after an empty `moov`) | what streaming recorders write |
| `Mp4Hvc1Aac`, `Mp4Hev1Aac` | MP4, HEVC + AAC, faststart, marked `hvc1` or `hev1` | a file that plays as is, and one Safari shows no picture of |
| `Mp4Ac3ThenAac` | MP4, H.264 + AC-3 (default) and AAC, faststart | a file whose main track does not play |
| `MkvH264TenBit` | Matroska, 10-bit H.264 + AAC | video that devices cannot decode |
| `MkvH264Surround` | Matroska, H.264 + AC-3 5.1 | sound in more than two channels |

To add a clip, add a variant with its `spec` and file name. `Clip::recipe` derives the FFmpeg
arguments from the spec; teach it the encoder and the muxer if the codec or the extension is new.
A clip too rich for a spec, such as `Mp4Rich`, has its own recipe function; text files it reads
(chapters, subtitles) are listed in `Clip::side_inputs`, and `generate` writes them next to the
clip under `.part` names and removes them afterwards.
When a recipe changes, raise `RECIPE_VERSION` so that clips cached from the old one are not reused.

Recipes only use encoders every GPL build of FFmpeg has. Only test helpers belong here: nothing the
app itself needs.
