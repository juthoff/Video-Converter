# 0008: Bundled FFmpeg comes from pinned third-party builds

Status: accepted (2026-12-09)

## Context

Release builds bundle `ffmpeg` and `ffprobe` (ADR 0002), so users do not have to install them.
The app needs builds with x264, x265 and each platform's hardware encoders, for macOS (arm64 and
x64), Windows x64 and Linux x64. Such builds are GPL-licensed (ADR 0003).

FFmpeg publishes source only. The binaries have to come from somewhere:

- **Build them ourselves** in CI. Full control, and the source we must offer is exactly what we
  built. But a static FFmpeg with two dozen libraries is a build system of its own, per platform,
  and somebody has to maintain it.
- **Use builds others publish.** No build system to maintain, but we ship what somebody else
  compiled.

## Decision

The app bundles builds that others publish, pinned by URL and SHA-256 in
`scripts/ffmpeg-builds.json`. `scripts/fetch-ffmpeg.mjs` downloads them and refuses anything
whose checksum differs.

| Platform | Source | Why this one |
|---|---|---|
| Windows x64, Linux x64 | [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds), the `gpl` variant of a release branch | linked from ffmpeg.org; built in public by GitHub Actions from public scripts; GitHub publishes a SHA-256 for every file |
| macOS arm64, macOS x64 | [ffmpeg.martin-riedl.de](https://ffmpeg.martin-riedl.de), release builds | the only source of static arm64 builds with a published checksum per file; signed with a Developer ID; build script is public |

All four are the same FFmpeg release. A build is only pinned after its `configuration:` line was
read: `--enable-gpl` and `--enable-version3` present, `--enable-nonfree` absent,
`--enable-libx264` and `--enable-libx265` present. `scripts/README.md` has the steps.

The manifest pins the two unpacked programs by SHA-256 as well, and the script checks them on
every run. A copy that was changed after the download check, in the folder or in a CI cache,
is therefore not built into the app.

The sidecars are configured in a separate `src-tauri/tauri.release.conf.json`. Development
builds and tests do not need the download and keep using the FFmpeg on `PATH`.

## Consequences

- We trust two publishers with code that runs on users' machines. The checksum guarantees that
  every release build contains the bytes that were inspected when the build was pinned. It does
  not say those bytes are harmless.
- **BtbN removes old builds.** Month-end builds are kept for about two years, daily ones for two
  weeks. A pinned URL will stop working one day, and the fetch then fails loudly. Pin month-end
  builds, and expect to move the pin at least every two years.
- **The macOS x64 source is ending.** The publisher has announced no more Intel release builds
  from January 2027. The pinned 9.1 build stays, but a later FFmpeg for Intel Macs needs another
  source (evermeet.cx publishes signed x64 builds), or the app stops bundling for Intel Macs.
- The macOS builds are code-signed by their publisher, not by us. Signing and notarising the app
  (#45) has to re-sign them.
- GPL duties: every release must name the exact FFmpeg build and where its source is
  (`THIRD-PARTY-NOTICES.md`), and that source must stay available for as long as we distribute
  the build. Today the notices point at the publishers and at FFmpeg's own repository. Before the
  first public release the source archives must be mirrored next to our release files, because we
  cannot promise that somebody else keeps theirs online.
- Hardware encoders differ per platform (VideoToolbox on macOS; NVENC, AMF, Quick Sync and VAAPI
  in the BtbN builds). What a given machine can use is found at run time, not assumed.
- Moving to our own builds later changes the manifest and the notices, nothing in the app: it
  only ever sees two programs next to its executable.
