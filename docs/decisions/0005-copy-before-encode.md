# 0005: Copy streams before encoding them

Status: accepted (2026-12-09)

## Context

Encoding video is slow, uses the whole machine and loses quality each time. Many files that Media
Player rejects have perfectly good video: the container is wrong, the default audio is AC-3, or
`moov` sits at the end. Cutting has the same shape: most of a trimmed file is unchanged.

## Decision

The export planner decides per stream and always picks the cheapest path that yields a correct
file:

1. **Remux**: copy every stream, fix the container, faststart, tags and chapters.
2. **Audio transcode**: copy video, convert audio to AAC.
3. **Full transcode**: encode video only when its codec is not allowed or the user asks for it.

Cuts on keyframes are stream copies. Frame-accurate cuts re-encode only the group of pictures at
each cut edge and copy the rest ("smart cut"). The UI shows which path applies before the export
starts.

## Consequences

- Most conversions finish in seconds to minutes and lose no video quality.
- Keyframe-snapped cuts may be off by up to one keyframe interval, typically a few seconds. The
  editor shows where the cut will really land.
- Smart cut must encode the edge segments with parameters matching the source stream, which is
  delicate and not possible for every source. When it is not, the app falls back to a full
  transcode and says so.
- When encoding is needed, hardware encoders are tried first; they are much faster at somewhat
  larger file sizes. The user can choose software encoding for the best quality per bit.
