# scripts

Build helpers that run with plain Node, without dependencies.

- `fetch-ffmpeg.mjs`: downloads the FFmpeg that release builds bundle.
- `ffmpeg-builds.json`: which FFmpeg build each platform gets, pinned by URL and SHA-256.
- `lib/ffmpeg-builds.mjs`: the logic behind the command.
- `fetch-ffmpeg.test.mjs`: its tests (`node --test`, part of `npm test`). They also check files
  of the repository that must agree with each other, such as the Tauri configs, the window's
  permissions and the list of video extensions in Rust and TypeScript.

## Fetching FFmpeg

```sh
npm run fetch-ffmpeg                 # this machine's platform, into src-tauri/binaries/
node scripts/fetch-ffmpeg.mjs --target x86_64-pc-windows-msvc --out some/dir
```

The script downloads each archive, compares its SHA-256 with the one in `ffmpeg-builds.json`,
and only then unpacks it. On a mismatch it prints both digests, installs nothing and exits with
1. `ffmpeg` and `ffprobe` end up as `ffmpeg-<target triple>` and `ffprobe-<target triple>`
(`.exe` on Windows), the names Tauri expects of sidecar binaries.

The manifest also pins the SHA-256 of the two unpacked programs (`installed`). They are checked
after unpacking and again on every later run. A second run with an unchanged manifest downloads
nothing, but a program that was replaced in the folder, or in a CI cache of it, is noticed and
fetched again.

`npm run build:release` fetches for the machine it runs on. To build for another target, fetch
with `--target <triple>` first and pass the same `--target` to `tauri build`.

`src-tauri/binaries/` is ignored by git. Only builds made with
`src-tauri/tauri.release.conf.json` need it (`npm run build:release`); `npm run tauri dev` and
the tests use the FFmpeg on `PATH`.

## Updating the pinned FFmpeg

Why these sources, and what to check in a new build: [ADR 0008](../docs/decisions/0008-ffmpeg-build-source.md).

1. Pick the new build for all four targets, the same FFmpeg version for each.
2. Put the URL, the SHA-256 and the paths inside the archive into `ffmpeg-builds.json`. Use the
   versioned URL, never one that says "latest". Take the SHA-256 from the publisher (a `.sha256`
   file, or `digest` in `gh api repos/BtbN/FFmpeg-Builds/releases/tags/<tag>`).
3. Remove `installed` from the entries, fetch every target (`--target`, `--out` a scratch
   folder) and read the `configuration:` line of `ffmpeg -version`: `--enable-gpl` and
   `--enable-version3` must be there, `--enable-nonfree` must not, and `--enable-libx264` and
   `--enable-libx265` must be.
4. Put the SHA-256 of each fetched program (`shasum -a 256`) into `installed`. The tests refuse
   a manifest without it.
5. Update `THIRD-PARTY-NOTICES.md` with the version, the configuration and the source location.
6. Update the pinned build in `.github/workflows/ci.yml` (the Linux test FFmpeg) if it is the
   same one, and `PINNED_VERSION` in `crates/vc-ffmpeg/tests/bundled_ffmpeg.rs`.
