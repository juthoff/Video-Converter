# 0004: The Media Player profile is the default export target

Status: accepted (2026-12-09)

## Context

The app exists to prepare files for Media Player, which plays only MP4 with H.264 or HEVC video
and an AAC default audio track, and never fixes a file itself. A general converter would offer
dozens of containers and codecs and leave the user to find the combination that works.

## Decision

Exports use a profile. The built-in **Media Player** profile is the default. Its rules live in one
place, `vc-core::media_player`, and are documented with their sources in
`docs/media-player-compatibility.md`. Every finished export is checked against the profile again.

The profile goes beyond what Media Player enforces where the target devices need it: faststart is
always written, HEVC is tagged `hvc1`, and audio tracks get a language.

## Consequences

- The common case needs no settings: add a file, export, and it plays.
- The app can tell before exporting whether a file already plays and what is cheapest to fix.
- The rules duplicate logic from another repository. They can drift. The compatibility document
  records the date of the last check and the files it was checked against.
- Other targets are possible later as further profiles, without changing the pipeline.
