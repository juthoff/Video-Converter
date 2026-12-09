# 0007: Chapters are written as a QuickTime track and a Nero atom

Status: accepted (2026-12-09)

## Context

MP4 has two ways to store chapters, and players disagree on which they read. Apple's players
(QuickTime, the TV app, AVPlayer) read a QuickTime chapter track: a text track referenced from the
video track. Most other players, such as VLC and mpv, read the Nero `chpl` atom.

Media Player reads neither at the moment (see `docs/media-player-compatibility.md`).

## Decision

The app writes both forms, from one chapter list, on every export. This is what FFmpeg's MP4 muxer
does when given chapters. Internally a chapter is a start time and a title; its end is the start of
the next chapter or the end of the video.

Chapters follow the edit list: their times are shifted by removed sections, and a chapter that
starts inside a removed section is dropped.

## Consequences

- Chapters work in every common player today.
- When Media Player adds chapter support, files converted earlier already have them, whichever
  form it reads.
- The QuickTime chapter track appears as an extra text stream in tools like ffprobe. Media Player
  must not list it as a subtitle; this is to be verified against Media Player (tracked in M5).
- Chapter titles are limited by the Nero atom to 255 bytes of UTF-8. The app validates this.
