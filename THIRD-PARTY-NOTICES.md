# Third-party notices

## FFmpeg

Video Converter runs the `ffmpeg` and `ffprobe` programs from the [FFmpeg project](https://ffmpeg.org)
as separate processes. It does not link against FFmpeg's libraries.

FFmpeg is licensed under the LGPL v2.1 or later. Builds that include the x264 and x265 encoders,
which Video Converter needs for software encoding, are licensed under the GPL v2 or later.

Until the app bundles FFmpeg (milestone M1), it uses the copy installed on your system, under
that copy's own license. Once release builds ship an FFmpeg binary, this file will name the exact
version, its build configuration and where to get the corresponding source code.

## Rust crates and npm packages

The licenses of the Rust crates and npm packages the app is built from are listed in `Cargo.lock`
and `package-lock.json` through their package metadata. A generated license report will be added
with the release workflow (milestone M8).
