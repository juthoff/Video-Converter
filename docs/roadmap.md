# Roadmap

Each milestone ends with something a user can do that they could not do before. The issues behind
each one are on the [milestones page](https://github.com/juthoff/Video-Converter/milestones).

| Milestone | After it, you can |
|---|---|
| **M1 - Foundation** | start the app on all three platforms; it finds FFmpeg and remembers settings |
| **M2 - Import and inspect** | drop in a video, see its streams and tags, and play a preview |
| **M3 - Convert for Media Player** | turn any video into one Media Player plays, with the least work possible |
| **M4 - Cut and trim** | trim the ends and remove sections, losslessly where possible |
| **M5 - Chapters** | create, name, move and import chapters |
| **M6 - Metadata, tracks and subtitles** | set tags, the default audio track, languages and subtitles |
| **M7 - Performance and batch** | convert whole folders and work smoothly with very large files |
| **M8 - Packaging and release** | download a signed installer that updates itself |

M3 comes before M4 and M5 on purpose: conversion is the reason the app exists, and it builds the
export pipeline that cutting and chapters reuse.
