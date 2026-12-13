# Media Player compatibility

[Media Player](https://github.com/juthoff/Media-Player) plays files directly. Its server never
re-encodes or rewrites anything, and its decision record 0005 says that encoding a file correctly
"sits with whoever adds it, outside this system". Video Converter is that step.

This document is the single source for what "compatible" means. The rules in
`crates/vc-core/src/media_player.rs` implement it. When Media Player changes, change both together.

Sources in the Media-Player repo: `server/internal/media/verdict.go`, `media/tracks.go`,
`media/tags.go`, `scanner/subtitles.go`, and decision records 0005, 0019 and 0028.
Last checked: 2026-12-11.

## What Media Player enforces

A file plays only if all of these hold. They are checked in this order, and the first failure is
the reason Media Player shows.

| # | Rule | What the converter does |
|---|---|---|
| 1 | The container is MP4, with the extension `.mp4` or `.m4v` | always writes `.mp4` |
| 2 | There is a video stream that is not cover art | refuses files without video |
| 3 | The video is not encrypted (DRM) | refuses; DRM cannot be converted |
| 4 | The video codec is H.264 or HEVC | copies these, encodes anything else |
| 5 | The default audio track exists, is not encrypted and is AAC | makes an AAC track the default |

Rule 5 has a trap: if the default track is, say, AC-3, the file does not play **even if an AAC
track follows it**. When no track is marked default, the first one is judged.

Additional audio tracks are judged one by one. A non-AAC track is listed in the player but cannot
be selected. The converter therefore converts every kept audio track to AAC unless told otherwise.

Cover art is a video stream that is marked as an attached picture or a still image, or whose codec
is one for pictures (`mjpeg`, `png`, `bmp`, `gif`, `webp`, `tiff`). A file whose only video is cover
art fails rule 2.

`vc_core::media_player::verdict` gives all the reasons a file fails, not only the first, so that
the user sees at once what there is to do. It also says of each audio track whether it can be
selected, and warns of what does not keep a file from playing but may keep it from playing well:
a missing faststart, fragments, `hev1`, pixels that devices do not decode, and audio tracks without
a language.

## What Media Player reads but does not enforce

| Property | Media Player's behaviour | What the converter does |
|---|---|---|
| Faststart (`moov` before `mdat`) | records it; without it playback is "slow over a network mount" | always writes faststart |
| Audio language | shows it; `und` counts as no language | asks for a language when missing |
| Track flags | default, forced, hearing impaired, captions | preserves and lets the user set them |
| Channel count | shows it in the audio menu | preserves the layout by default |
| Profile, level, bit depth, pixel format, resolution, frame rate | not checked | see "Device limits" below |

Not supported by Media Player and never produced: fragmented MP4 and HLS. Files are served with
plain HTTP range requests.

## Device limits

Media Player does not check whether the device can decode a file. Its player is a `<video>`
element, mainly in Safari on iPhone and iPad. The following is not from the Media-Player repo; it
is what Apple's decoders require, and the default profile respects it:

- HEVC must carry the `hvc1` sample entry tag. Safari does not play `hev1`.
- 8-bit 4:2:0 (`yuv420p`) plays everywhere. 10-bit HEVC plays on current devices and is kept when
  the source has it; 10-bit H.264 does not play and is re-encoded.
- H.264 High profile up to level 5.1 and HEVC Main and Main 10 are safe choices.

These limits are assumptions until verified on real devices (issue #21). Each claim is checked by
exporting the clip below with the app, copying it to Media Player and playing it in Safari on a
current iPhone and iPad. "Copied" means exported with the defaults, which keep video that already
fits as it is and add the silent track Media Player needs when a clip has no sound. A row is verified once it names the device, the iOS or iPadOS version
and what was seen; a claim that turns out wrong is corrected above, and in `vc-core::export`,
before its row is filled in.

| Claim | Clip to export | iPhone (model, iOS) | iPad (model, iPadOS) |
|---|---|---|---|
| `hvc1` plays | testkit `mp4-hvc1-aac`, copied | not yet verified | not yet verified |
| `hev1` does not play | testkit `mp4-hev1-aac`, unchanged (not exported) | not yet verified | not yet verified |
| 8-bit 4:2:0 H.264 plays | testkit `mp4-h264-aac`, copied | not yet verified | not yet verified |
| 10-bit HEVC (Main 10) plays | `ffmpeg -f lavfi -i testsrc2=s=1920x1080:r=30:d=5 -c:v libx265 -pix_fmt yuv420p10le -tag:v hvc1 hevc10.mp4`, copied | not yet verified | not yet verified |
| 10-bit H.264 (High 10) does not play | testkit `mkv-h264-ten-bit`, remuxed with `-c copy` to MP4 outside the app | not yet verified | not yet verified |
| 10-bit H.264 is re-encoded and then plays | testkit `mkv-h264-ten-bit`, exported with the defaults | not yet verified | not yet verified |
| H.264 High at level 5.1 plays (4K) | `ffmpeg -f lavfi -i testsrc2=s=3840x2160:r=30:d=5 -c:v libx264 -profile:v high -level 5.1 -pix_fmt yuv420p h264-4k.mp4`, copied | not yet verified | not yet verified |
| HEVC Main plays at 4K and 60 frames a second | `ffmpeg -f lavfi -i testsrc2=s=3840x2160:r=60:d=5 -c:v libx265 -pix_fmt yuv420p -tag:v hvc1 hevc-4k60.mp4`, copied | not yet verified | not yet verified |
| H.264 at 1080p and 120 frames a second plays | `ffmpeg -f lavfi -i testsrc2=s=1920x1080:r=120:d=5 -c:v libx264 -profile:v high -pix_fmt yuv420p h264-120.mp4`, copied | not yet verified | not yet verified |

## Subtitles

Subtitles never decide whether a file plays. Media Player converts text subtitles to WebVTT when
it scans the library.

- **Embedded:** `mov_text` is the natural format inside MP4 and what the converter writes. Media
  Player also reads SubRip, WebVTT, ASS/SSA and EIA-608.
- **Sidecar files:** `.srt`, `.vtt` or `.ass` next to the video, named `Film.en.srt`,
  `Film.en.forced.srt`, `Film.pt-br.srt`. One language and at most one flag (`forced`, `sdh`, `cc`).
- **Image subtitles** (PGS, DVD, DVB) are listed as unsupported. The converter cannot turn them
  into text and says so instead of dropping them silently.

## Tags

Media Player reads these iTunes-style atoms. Embedded tags win over a `.nfo` sidecar, which wins
over the file path.

| Atom | Meaning | Note |
|---|---|---|
| `©nam` | title | |
| `©day` | year | must start with four digits |
| `©gen` | genre | a list |
| `ldes`, `desc`, `©cmt` | description | first one present wins |
| `tvsh` | show name | |
| `tvsn` | season number | |
| `tves` | episode number | within the season |
| `tven` | episode ID | |
| `stik` | media kind | 9 = movie, 10 = TV show; 0 or missing = decided by the library folder; other kinds are skipped |

## File names

Used by Media Player when a file has no tags, and suggested by the converter for every export:

- Films: `Title (YYYY).mp4`
- Series: `Show/Season 01/01 - Title.mp4` (`Staffel 01` also works)

There is no `S01E01` form. A leading number like `103` means absolute episode 103.

## Chapters

**Media Player does not read chapters today.** Its server runs ffprobe without `-show_chapters`,
and its API has no chapter field. Chapters in a file do no harm, but the web player does not show
them.

The converter writes chapters anyway, in both forms MP4 knows, so they work in Apple's players,
VLC, mpv and others, and will be there when Media Player adds support:

- a QuickTime chapter track (what Apple players read), and
- a Nero `chpl` atom (what most other players read).

See [ADR 0007](decisions/0007-chapter-formats.md).

## The default export, in FFmpeg terms

For orientation only; the real arguments are built and tested in `crates/vc-ffmpeg`.

```sh
ffmpeg -i input.mkv -i chapters.ffmeta -map_metadata 1 -map_chapters 1 \
  -map 0:v:0 -c:v copy -tag:v hvc1 \
  -map 0:a -c:a aac -disposition:a:0 default -metadata:s:a:0 language=eng \
  -map 0:s? -c:s mov_text \
  -movflags +faststart \
  "Title (2020).mp4"
```
