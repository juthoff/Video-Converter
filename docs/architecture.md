# Architecture

Video Converter is a [Tauri 2](https://tauri.app) desktop app. A Rust core plans and supervises
the work, a React UI shows it, and FFmpeg does it.

```mermaid
flowchart LR
    subgraph app["Video Converter process"]
        ui["ui/<br/>React + TypeScript"]
        shell["src-tauri/<br/>commands and events"]
        core["crates/vc-core<br/>projects, edit lists, chapters,<br/>compatibility, export plans"]
        ff["crates/vc-ffmpeg<br/>arguments, progress,<br/>encoder detection"]
        ui <-->|"invoke / events"| shell
        shell --> core
        shell --> ff
        ff --> core
    end
    ff -->|"spawns"| ffprobe["ffprobe"]
    ff -->|"spawns"| ffmpeg["ffmpeg"]
    ffmpeg --> out[("output .mp4")]
```

## Components

### `crates/vc-core`: the domain

Pure Rust with no I/O. It holds:

- the **media model**: containers, streams, tags and chapters as ffprobe reports them;
- the **project**: a source file plus an edit list, chapters, tag changes and export settings;
- the **compatibility verdict**: whether Media Player plays a file, and if not, why;
- the **export plan**: for each stream, whether to copy or encode it, and how.

Because it never touches a file or a process, every rule in it is covered by fast unit tests.

### `crates/vc-ffmpeg`: the FFmpeg layer

Everything that knows how FFmpeg is called:

- finds `ffmpeg` and `ffprobe` and checks that the app can use them (see
  [The FFmpeg the app uses](#the-ffmpeg-the-app-uses));
- turns an export plan into an argument list;
- runs the process, parses `-progress` output into progress events, and kills it on cancel;
- detects which hardware encoders work on this machine by test-encoding one frame.

Argument lists are built as data and tested as data. No test needs to encode a film.

### `src-tauri`: the shell

Creates the window and exposes commands and events to the UI. It contains no domain logic: a
command reads its arguments, calls `vc-core` or `vc-ffmpeg`, and returns the result. It also owns
the job queue, because jobs outlive any single command.

It also keeps the webview from sending data out, in case it is ever taken over (the paths it may
name are limited too, see [Importing files](#importing-files)):

- The content security policy in `tauri.conf.json` lets a page load and connect to nothing but the
  app itself. It also forbids what `default-src` does not cover: sending a form (`form-action`),
  another base URL (`base-uri`) and being framed (`frame-ancestors`).
- The policy does not say where the window may go, and an address can carry data too. The shell
  therefore opens the window itself (`"create": false` in `tauri.conf.json`), refuses every
  address that is not the app's own (`src-tauri/src/guard.rs`) and opens no further window. It
  refuses downloads as well.
- Neither of the two covers WebRTC, nor a host name that is looked up (`dns-prefetch`, or a
  download on Windows). A script that runs in every frame before the page takes
  `RTCPeerConnection` away and turns DNS prefetching off. On Windows, WebView2 also gets browser
  arguments: WebRTC sends nothing past a proxy, and host names resolve to nothing apart from the
  app's and the development server's (`guard.rs`). A new, empty frame a page makes starts
  without that script, so the script also closes the window of every frame of the same origin:
  when the frame fires `load`, which an empty one does while it is inserted, and whenever its
  `contentWindow` or `contentDocument` is read (#148).
- Measured in a WKWebView on macOS 26 with the script loaded as Tauri loads it (every frame):
  WebRTC is gone in the page, in frames added through the DOM or through HTML, reached through
  `frames[n]` or `contentWindow`, in their own frames, in frames of a shadow root, after
  `document.open()`, and after a frame moves to `about:blank` or a `srcdoc`. Two ways no script
  closes; on macOS WebKit's own switches close them, set by `crates/vc-webkit` right after the
  window is built. They are private API and need `unsafe`, allowed in that crate only
  ([ADR 0010](decisions/0010-webkit-switches-with-unsafe.md)):
  - A frame with a `src` that has not loaded yet (or never loads) shows its first, empty window
    through `frames[n]`, and a TURN connection made from there goes out (#148):
    `PeerConnectionEnabled` is off.
  - `<link rel=preconnect>` opens a connection to its host, whatever the policy says and also
    when `rel` is set after the link was inserted (#149): `LinkPreconnect`,
    `LinkPreconnectEarlyHintsEnabled` and `LinkDNSPrefetchEnabled` are off.
  - WebTransport would be a third way: it is on by default (macOS 26.6.2) and
    `WebTransportEnabled` is off. `LinkPrefetchEnabled` and `SpeculationRulesPrefetchEnabled` are
    off by default and are switched off too, in case a later WebKit turns them on. WebKit's
    anchor DNS prefetching preference is off by default; `crates/vc-webkit/tests/switches.rs`
    pins it in a fresh view (#178). Whether a page's own `x-dns-prefetch-control` meta turns it
    back on in a frame no script reaches is still a hand check.

  On Windows the browser arguments above are to stop both. That no traffic leaves is still to be
  checked in a running app on Windows and Linux; the steps are in [hand-checks.md](hand-checks.md).

### `ui`: the interface

A React single-page app with four views: Library, Editor, Export and Queue (see
[design/ui.md](design/ui.md)). It calls the backend only through `ui/src/backend.ts` and gets
progress through Tauri events. It never reads media data itself, except to play a preview through
a `<video>` element.

## How it stays fast

Video work is limited by encoding speed and disk throughput. The design avoids both where it can.

1. **FFmpeg is a separate process.** The UI stays responsive whatever FFmpeg does. A crash or a
   hang in FFmpeg cannot take the app down, and a job is cancelled by ending its process.
   ([ADR 0002](decisions/0002-ffmpeg-as-sidecar.md))

2. **Copy before encode.** The export planner picks the cheapest path that gives a correct file:

   | Path | When | Cost |
   |---|---|---|
   | Remux | codecs are fine, only the container, faststart, tags or chapters change | disk speed |
   | Audio transcode | video is fine, an audio track that is kept is not AAC, or there is none | minutes at most |
   | Full transcode | the video codec is not H.264 or HEVC, devices do not decode its pixels, or the user asks for it | encoder speed |

   A file that plays well as it is needs no export at all. `vc_core::export::plan` makes the plan
   from the media model and the user's choices; it is plain data that the UI shows and
   `vc-ffmpeg` turns into arguments. Some rules:

   - H.264 is copied as 8-bit 4:2:0 and HEVC as 8- or 10-bit 4:2:0, which is what devices decode.
     Other H.264 and HEVC is encoded. Pixels of unknown format are copied.
   - Encoded video becomes 8-bit H.264. HDR becomes 10-bit HEVC, or normal colours in H.264 where
     no HEVC encoder works.
   - Every audio track that is kept becomes AAC. A film without sound gets a silent track, since
     Media Player refuses a file without one.
   - Text subtitles become `mov_text`. Picture subtitles, data and attached files are left out,
     each with a reason that the user sees.
   - Tags, chapters, languages and dispositions are kept; HEVC is marked `hvc1`; the index goes
     first.

   `vc_ffmpeg::export` writes the file under a hidden part name beside the target and gives it
   its name only when it is whole. A name that is taken gets a number (`Film (2).mp4`); a file is
   replaced only when the user said so in the system's Save dialog, and the source never is.

   Cuts follow the same rule. A cut on a keyframe is a stream copy. A frame-accurate cut
   re-encodes only the group of pictures at each cut edge and copies everything between
   ("smart cut"). ([ADR 0005](decisions/0005-copy-before-encode.md))

3. **Hardware encoders first.** VideoToolbox on macOS; NVENC, Quick Sync and AMF on Windows;
   NVENC, Quick Sync and VAAPI on Linux. Each is verified once with a one-frame test encode.
   Software x264/x265 is the fallback and the choice when quality per bit matters most.

4. **Non-destructive editing.** Trimming, cutting and chapter edits only change the project's
   edit list. Nothing is written until export, so editing is instant at any file size, and the
   source is never modified. ([ADR 0006](decisions/0006-non-destructive-projects.md))
   `vc_core::project` keeps the edit list as sections that cover the whole source without gaps,
   each kept or removed, so removed time stays visible and can be restored. Every edit returns a
   new project, and `History` keeps earlier ones for undo.

5. **Cheap previews.** Thumbnail strips and audio waveforms are generated in the background at low
   resolution and cached on disk, keyed by the source file's path, size and modification time.
   Sources the webview cannot decode get a low-resolution proxy instead of blocking the editor.

6. **A bounded job queue.** One encode uses all cores already, so encodes run one at a time by
   default while remux jobs may run in parallel. Jobs report progress, speed and remaining time,
   and can be cancelled, tried again and reordered (pausing comes later, #42).

   `vc_core::queue` is the queue as plain state: lanes (encode 1, remux 2), order, and which job
   may start. `src-tauri/src/exports.rs` runs each started job on a thread of its own and tells
   the UI the whole list after every change (`export://changed`) and the progress of each
   running job at least once a second (`export://progress`). `add_export` reads and plans the
   file again: the queue never takes a plan from the UI. A failed job keeps what FFmpeg said, in
   the job and in `<log folder>/jobs/export-<id>.log`.

   The same queue runs the background work: thumbnails and small covers in one lane, proxies
   in another (`exports::Background`, #98). Each lane runs one piece at a time, on a thread of
   its own, beside the other lane and the exports, first in first out; a piece is keyed (a
   file's path) and can be cancelled by its key. Background pieces are no jobs: they are not in
   the list, its events or the quit question. Stopping the queue as the app exits stops them too.

   The Export view asks `plan_export` for the plan and the suggested target whenever a choice
   changes; that adds nothing. An export goes to the suggested target (numbered when the name is
   taken) unless the user names another in the Save dialog, which `pick_output` opens from Rust.
   That name is kept for that file in `src-tauri/src/picked.rs`, and `add_export` takes it once
   under the lock, replacing a file there because the dialog asked. A target the webview makes
   up, or one picked for another file, is refused. The export checks once more that it does not
   replace its source, by file identity.

   "Done" means "will play" (ADR 0004). Before a finished file gets its name, ffprobe reads it
   and `vc_core::export::check_export` checks it: Media Player's verdict, faststart, and its
   length against the film's (within a second, or a thousandth of a long film, at most 5 s). A file that fails
   is not kept, and the job fails with `export_check_failed` and the reason. A job that is done
   carries what the verdict still warns about, such as a track without a language.

   While exports wait or run, closing the window and Cmd+Q ask first. On macOS the app has its
   own Quit item for that: Tauri's ends the app without a word. The Dock's Quit and logging out
   cannot be asked about; they still stop every export and leave no part file, as every exit
   does.

   The Queue view follows the two events through `ui/src/queue/store.ts`, which hands progress
   on once per frame and lets each row read only its own job's. `show_export` shows a done job's
   file in the file manager (`tauri-plugin-opener`); the webview names the job, never a path.
   When the last waiting or running job ends, the shell shows a system notification with how
   the jobs ended (`tauri-plugin-notification`). Both plugins are called from Rust only; the
   webview has no permission for either.

7. **Nothing large crosses the bridge.** Video frames never pass through Tauri's command channel.
   The UI gets file URLs (the app's `media` scheme) for previews and thumbnails, and small JSON for
   everything else.

8. **A long list costs no more than a short one.** Of the Library's rows only those on screen and
   a few around them are in the document (`ui/src/library/rowWindow.ts`), and what becomes known
   of the files is shown once per animation frame, however many answers came in since the last.

## The Media Player profile

The default export target. `vc-core` holds the rules, taken from Media-Player's own playability
check, so the app can say before exporting whether a file will play and what it will cost to make
it play. Details and sources: [media-player-compatibility.md](media-player-compatibility.md).

## The FFmpeg the app uses

`vc_ffmpeg::locate` looks for `ffmpeg` and `ffprobe` in this order:

1. **the bundled copy**, next to the app's executable. Builds made with
   `src-tauri/tauri.release.conf.json` have one: a pinned FFmpeg that
   `scripts/fetch-ffmpeg.mjs` downloads and checks (ADR 0008);
2. **the folder from the settings**, if the user set one;
3. **`PATH`**. On macOS the Homebrew folders `/opt/homebrew/bin` and `/usr/local/bin` are searched
   after it, because an app started from the Finder does not get the shell's `PATH`.

The first place that has both programs is used. `PATH` counts as one place: as in a shell, each
program is its first hit there, so the two may come from different folders. The copy is then
checked, and a failed check is reported to the user with what to do about it. The search does not
move on to the next place: nobody should run a different FFmpeg than the one they chose without
knowing it.

| Check | Requirement | Error kind when it fails |
|---|---|---|
| found at all | both programs exist in one of the places | `ffmpeg_not_found` |
| runs | `-version` and `-encoders` answer as FFmpeg does, within ten seconds each | `ffmpeg_unusable` |
| version | **6.0 or newer** for both programs; builds from FFmpeg's development branch count as newer | `ffmpeg_too_old` |
| encoders | `aac` and `libx264`, which the Media Player profile is encoded with | `ffmpeg_missing_encoder` |

The minimum is a support decision, not a limit found by testing: 6.0 (2023) keeps long-term
distributions such as Ubuntu 24.04, which ships 6.1, usable, and nothing older is tested. It is
`MIN_VERSION` in `vc_ffmpeg::version`; raise it there and here together. The UI
asks for the result with the `ffmpeg_status` command.

### Hardware encoders

FFmpeg lists the hardware encoders it was built with, also where the chip or its driver is
missing. So each candidate of the system is tested with a one-frame encode, at most ten seconds
each, when the app starts, in the background (`vc_ffmpeg::encoders::working`). HEVC encoders
are tested in 8 and in 10 bits. The answer is kept per FFmpeg while the app runs
(`src-tauri/src/encoders.rs`), and `available_encoders` gives it to the UI.

| System | Candidates, best first |
|---|---|
| macOS | VideoToolbox |
| Windows | NVENC, Quick Sync, AMF |
| Linux | NVENC, Quick Sync, VAAPI (`/dev/dri/renderD128`) |

An export uses the encoder the user chose, else the one the settings name if it works here,
else the first hardware encoder of the codec that passed its test, else `libx264` or `libx265`
(ADR 0005). One quality value from 0 to 100 becomes each encoder's own rate control
(`vc_ffmpeg::encoders::setup`). When FFmpeg fails with a hardware encoder, the export starts
again in software, and the finished job says so in its `note`.

## Reading a file

Every feature starts from knowing what a file holds. `vc_ffmpeg::probe::probe` answers that with
one `vc_core::media::MediaInfo`:

| Part | Holds |
|---|---|
| container | ffprobe's format name and long name, duration, size, bit rate, tags |
| streams | per stream: kind, codec, profile, codec tag, language, title, dispositions, tags, and for video the size, pixel format, frame rate and bit depth, for audio the channels, layout and sample rate |
| chapters | start, end and title |
| MP4 layout | for MP4-family files: whether the index comes first (faststart) and whether the file is fragmented |

Most of it comes from `ffprobe -of json -show_format -show_streams -show_chapters`. Three things
do not, and are worked out by the app:

- **Faststart and fragmentation** are not in ffprobe's output. The app reads the box headers at
  the top level of the file (`moov`, `mdat`, `moof`) and an `mvex` inside `moov`. A seek skips
  each box, so the cost does not grow with the size of the file; the walk reads at most 16,384
  headers.
- **Encryption.** ffprobe names the codec inside an encrypted track as if it were a normal one.
  The sample entry type in the file (`encv`, `enca`, …) is the sign, read from each track of the
  first `moov` (`trak/mdia/minf/stbl/stsd`) in the same walk.
- **Cover art** is a video stream for ffprobe. The model marks it, and it is never taken for the
  video to play.

A file can be made to hold any number of these, and the Library keeps the description of
thousands of files. So only the first 500 streams, chapters and tags are kept, 2,000 tags of all
streams together, and the first 2,000 characters of a text, 200,000 of all texts together;
`leftOut` says what that cost. It is the description that is bounded: an export copies a file's
tags and chapters from the file.

The file is always handed to FFmpeg as `-protocol_whitelist file -i file:<absolute path>`, here
and wherever else FFmpeg reads one (`vc_ffmpeg::input`). `file:` keeps a file name from being read
as an option or as a network address. The whitelist does the same for what is in the file: a
playlist named like a video lists addresses to open, and FFmpeg refuses any that needs the
network. Its defaults refuse most of them too, but they are not the app's to rely on. What the
playlist lists as files is still opened. A file ffprobe cannot read gives `media_unreadable`,
with ffprobe's own words as the detail; a file that is not there gives `io`. ffprobe gets 30
seconds, which a sleeping disk or a slow network share may use up. That gives `media_timed_out`
and not `media_unreadable`, since it says nothing about the file. Adding a file again that could
not be read reads it again.

## Importing files

The user drops files or folders on the window or picks them with the system dialog, which the
shell opens (`tauri-plugin-dialog`, called from Rust; the webview has no permission for it).
Either way the UI holds a list of paths, and these commands turn it into the library:

| Command | Does |
|---|---|
| `pick_files`, `pick_folders` | show the dialog and return what was picked |
| `expand_paths` | turns files and folders into the files to read (`src-tauri/src/import.rs`) |
| `stop_search` | stops the `expand_paths` call with the UI's id; it returns what it found by then |
| `probe_file` | reads one file as described under [Reading a file](#reading-a-file) |

`expand_paths` keeps a file that was given by itself whatever its name, so that reading it can
say why it is no video. A folder is searched for the extensions in
`vc_core::media::VIDEO_EXTENSIONS`, and the search is bounded so that a dropped home folder or
disk cannot run away:

| Rule | Value |
|---|---|
| folder levels searched below a given folder | 16 |
| files returned by one call | 10,000 |
| directory entries looked at by one call | 200,000 |
| time one call may take | 60 seconds |
| hidden entries (name starts with `.`) | skipped |
| links to folders | not followed, since one could lead back up the tree; a link the user names is searched |
| `.ts` files found in a folder | kept only if they start as an MPEG transport stream does (sync byte `0x47` at 0 and, if the file is that long, at 188), since TypeScript files have the same extension; one the user names is always kept |
| the same file under two paths | listed once, under the path met first (within one folder, the one that sorts first): files are compared by what they are on disk (links followed, `.` removed, case as stored) |
| names that are not valid text | skipped, since they cannot be sent to the UI or to FFmpeg |

When more files are found than one call returns, the first in the order of the list are kept.
At the entry limit, at the time limit or when the user stops it (`stop_search`), the search stops
and keeps what it found by then. The walk runs on a thread of its own, and the command waits for
it no longer than the time limit and two seconds more: a folder listing on a network share that
went away can hang in the system, where no check reaches it. Such a walk returns nothing.
The answer says which limit cut it short (`leftOut`), whether folders below the depth limit were
passed over (`skippedDeep`), how many folders could not be read to their end (`unreadable`), and
what the limits are, so that the UI can say what is missing without a copy of the numbers.

**Only what the user chose.** The webview sends paths as text, and one that was taken over could
send any. The shell therefore keeps what the user dropped or picked (`ChosenPaths` in
`src-tauri/src/chosen.rs`), fed only by the window's own drop event and the dialogs opened from
Rust. Every command that uses a file (`expand_paths`, `probe_file`, `request_thumbnails`,
`open_preview`, `find_cover`, `small_cover`) refuses a path that is neither one of those nor inside a chosen
folder, and any path with `..` in it. Network paths the user chose are accepted, since films on a
NAS are a normal source; Windows device paths (`\\.\`) never are. A choice counts until the app
ends.

A drop counts only when the drag began outside the page. On Linux, wry takes any `text/uri-list`
dropped on the window for paths, also one a page put on an element of its own. So the shell
notes the drags GTK reports as beginning on the webview (`PageDrag`), and their drops choose
nothing until a second after the drag ended. A drag whose end never comes stops counting after a
minute. Whether macOS needs the same is still to be tried in a running app (#120).

The UI reads at most four files at a time (`PROBE_CONCURRENCY` in
`ui/src/library/LibraryProvider.tsx`). Each read is one ffprobe process on a blocking thread, so
a hundred dropped files neither flood the machine nor block a command. The shell finds FFmpeg
once and keeps it (`ToolchainCache`); `ffmpeg_status` always searches again and replaces what
is kept, and saving the settings makes the next use search again. A search that fails is kept
too, for five seconds (`FAILURE_MEMORY`): an import of many files without FFmpeg searches, and
logs its warning, once and not once per file.

When the app exits, an ffprobe that is still running is stopped (`vc_ffmpeg::run::Questions`):
its time limit is kept by a thread of the app, so on a network drive that stalls it would outlive
the app.

A file that cannot be read is not an error of the app. It stays in the list with the reason.

## Thumbnails

Each video in the Library gets a poster frame, and a strip of 20 frames spread over its length
for the timeline. Where the frames are taken is arithmetic in `vc_core::preview`; the pictures
are made by `vc_ffmpeg::thumbnail`.

Every picture is one short FFmpeg run: `-ss` before `-i` jumps to the keyframe before the time,
`-skip_frame nokey` decodes keyframes only, and one frame is written as a small JPEG (poster
180 pixels high, strip frames 90). The picture is the first keyframe from the time on; where
there is none, FFmpeg fails. A strip frame that fails is left out of the strip, and a poster
that fails is tried again at the start of the file, which a clip with a single keyframe needs.
The cost of a strip therefore does not grow with the length of the file: 21 runs, whether the
film runs for two minutes or two hours.

| Rule | How |
|---|---|
| never slows an export or the window | one lane of the export queue for all thumbnails (`Background::Thumbnails` in the shell), one FFmpeg at a time, at low priority (`nice` on macOS and Linux, by its full path and left out where there is none; a priority class on Windows), one decoder thread |
| can be cancelled | `cancel_thumbnails` drops a waiting file and stops the FFmpeg of the one in work; removing a file from the Library does that, and so does the exit of the app, which waits up to two seconds for it |
| a flood stays cheap | at most 10,000 files wait, as many as one import takes in; a request past that is dropped, and its file keeps the placeholder |
| made once | the pictures live in `<cache>/thumbs/<key>/`, the key a hash of the file's path, size and modification time; a `complete` file marks a folder as finished and names the file, so that one with the same hash does not get its pictures |
| never half a picture | the app writes `<name>.part`, which is renamed when it is whole |
| never written through a planted link | FFmpeg prints the picture (at most 8 MiB) and is given no file to write. The app makes `<name>.part` as a new file, which fails where something is in its place, and the renaming replaces a link. A `thumbs/` or key folder that is a link is refused, and so is a cache entry with links in it. Not covered: another program that swaps a folder for a link between that check and the write |

`request_thumbnails` returns at once. The answer is an event, `thumbnails://ready` with the
paths of the picture files or `thumbnails://failed` with the error, and the UI loads the files
through the app's own `media` scheme (`src-tauri/src/media_scheme.rs`, in place of Tauri's
asset protocol, #119). It serves only the names the cache writes (`thumbs/<key>/poster.jpg`,
`cover.jpg` and `strip-<n>.jpg`, `proxies/<key>.mp4`, with hexadecimal keys) and the single
covers and videos the shell lets in. It compares the
path as text first and opens only a path that passes, so an address naming a network share or
a device makes no connection. It answers range requests, in parts of at most 4 MiB.

One picture gets 30 seconds. A poster that takes longer fails the file with `ffmpeg_failed`; a
strip frame that takes longer ends the strip there, so that one odd file cannot hold up the
thumbnails of all the others.

Nothing removes old thumbnails yet, and the `cacheLimitMb` setting is not enforced (#41).

## Cover files

A cover can be inside the file, as a stream the probe marks as cover art, or beside it as a
file of its own. For the second kind the UI asks `find_cover(path)` when a file was read, once
for all files of a folder.

- A cover file is named `cover` with the ending `jpg`, `jpeg`, `png` or `webp`, in the usual
  spellings (`cover.jpg`, `Cover.jpg`, `COVER.JPG`, …; `vc_core::media::cover_file_names`).
  With several, JPEG wins over PNG and PNG over WebP. It counts for every file in its folder.
- The names are tried one by one. The folder is not listed: it may hold thousands of files.
- The inspector shows the picture as it is, under "File": the shell lets that one file into
  the `media` scheme.
- The Library row shows a small copy in place of the frame from the video, since a cover may
  have megabytes. `small_cover(path)` makes it in the lane of the thumbnails, in the folder that the
  cover's own key names (`<cache>/thumbs/<key>/cover.jpg`), at most 128 pixels wide and high.
  Beside it, `cover.jpg.source` names the cover it was made from, as a proxy's mark does: a
  copy whose mark names another cover is made again (#128). Until it is made, and where the
  file named like a cover is no picture, the row shows the frame. Removing a file from the
  Library does not stop the copy of its cover, which is the work of a moment.
- Any file may be named like a cover. FFmpeg gets only one that starts like a JPEG, PNG or WebP
  picture, is told which of them it is, and may open files only: a playlist by that name cannot
  make it load something else.

## Preview

The Editor plays the file that was opened from the Library. Why it works this way is
[ADR 0009](decisions/0009-preview-playback.md).

| Step | Where | What happens |
|---|---|---|
| Open | `open_preview(path)` in the shell | The file is read again with ffprobe, and `vc_core::preview::playback` decides: play it as it is, or through a proxy |
| Direct | shell | That one file is let into the `media` scheme; the answer is `{ kind: "direct", path }` |
| Proxy in the cache | shell | The answer is `{ kind: "proxy", path, reason }` with the proxy file |
| Proxy to make | lane of the proxies | The answer has no path, and a `ticket`. `vc_ffmpeg::proxy::build` runs FFmpeg at low priority; the UI gets `proxy://progress`, then `proxy://ready` or `proxy://failed` |
| Cancel | `cancel_preview(path, ticket)` | FFmpeg is stopped and the unfinished file removed, unless the file was opened again since: that opening has a newer ticket and waits for the same proxy. No event follows |

- A file is played directly only when it is in the MP4 family with 8-bit 4:2:0 H.264 and AAC
  or MP3. The reason for a proxy (video codec, pixel format, audio codec or container) goes to
  the UI, which says it in a sentence.
- A proxy is `<app cache>/proxies/<key>.mp4`, with the key the thumbnails use. It is written as
  `<key>.mp4.part` and renamed when whole, so a file with the final name can always be played.
  `<key>.mp4.source`, written last, names the file it was made from: one with the same key does
  not get that proxy, and a proxy without it is made again.
- Links planted in the cache are dealt with as for the thumbnails: a link in the place of the
  proxy's files is replaced, and a `proxies/` folder that is a link is refused. FFmpeg opens the
  part file itself, so a program that swaps that file for a link in the moment between is not
  covered either.
- Where the sound of the source stops for a while, the proxy has silence, so that no player has
  to keep the sound after it in sync by itself. FFmpeg may ask for 256 MiB at once for that, which
  is about ten minutes of silence; after a longer gap the sound comes too early.
- A proxy has normal colours (BT.709). HDR video (PQ or HLG) is tone-mapped if FFmpeg has the
  filters `zscale` and `tonemap`, which is looked up with its version; Homebrew's has no `zscale`.
  Without them, HDR gets the right colours but stays flat and dim, and BT.2020 video that is not
  HDR needs no more than that. Such video is read with the matrix the file names (#130): BT.709,
  the usual BT.2020 one, or RGB, which tone mapping reads as such and which keeps its colours
  without it (the `colorspace` filter takes no RGB). FFmpeg's filters cannot read constant
  luminance (`bt2020c`) with HDR, so such a file is read as the usual BT.2020 and is a little
  off; any other matrix is taken for the usual one too. Dolby Vision profile 5 and Display-P3
  are not recognised and are left as they are.
- A file may hold far more than it says. A proxy may take 4 MiB for every second of the file's
  length, at least 64 MiB and at most 4 GiB (`vc_core::preview::proxy_max_bytes`), and may be a
  tenth and five seconds longer than the file says, up to a day (`proxy_max_duration`). One that
  goes past either ends as `ffmpeg_failed` and leaves nothing behind. Its picture takes 4 Mbit/s
  at most, since FFmpeg keeps it in memory until the first sound comes.
- The proxy keeps every frame of the source, in order and with the same distances in time,
  counted from zero, also where the sound starts before the picture: both are then moved by the
  same time, and the sound before the first picture is left out. The player shows the start time
  of the frame on screen and steps by seeking to the middle of a frame
  (`ui/src/player/timecode.ts`).
- Proxies are made in a lane of the export queue of their own (`Background::Proxies`), apart
  from the thumbnails': a proxy takes minutes for a film and must not keep the Library's
  pictures waiting. `src-tauri/src/proxy_queue.rs` adds the tickets on top of that lane.
- Not done yet: the cache is never emptied (#41).

## Errors and logging

Each crate has one error type: `vc_core::error::CoreError`, `vc_ffmpeg::error::FfmpegError` and,
in the shell, `CommandError`. All of them name what went wrong with an `ErrorKind` from
`vc_core::error`, the one list of kinds the whole app shares.

A command that fails rejects with a `CommandError`, which reaches the UI as:

```json
{ "kind": "io", "message": "Could not create the job log …", "detail": "Permission denied (os error 13)" }
```

| Field | Holds |
|---|---|
| `kind` | a stable snake_case name the UI can switch on. Kinds are added, never renamed. |
| `message` | one or two sentences for the user, saying what failed and, where possible, what to do |
| `detail` | technical text for diagnosis (an OS error, FFmpeg's output), or `null` |

`ui/src/backend.ts` mirrors the shape as `BackendError` and turns anything else a failed call
throws into one with the kind `internal`, so the UI handles a single shape. Raw FFmpeg text only
ever appears in `detail`.

| Kind | Meaning |
|---|---|
| `invalid_argument` | the caller passed something the app cannot work with |
| `io` | reading or writing a file failed |
| `internal` | a bug or an unexpected state; nothing the user can fix |
| `ffmpeg_not_found`, `ffmpeg_unusable`, `ffmpeg_too_old`, `ffmpeg_missing_encoder` | see [The FFmpeg the app uses](#the-ffmpeg-the-app-uses) |
| `media_unreadable` | the file is not media the app can read; see [Reading a file](#reading-a-file) |
| `media_timed_out` | reading the file took too long; it may be a good file |
| `cannot_convert` | no export makes the file play in Media Player: it holds no video, or is copy-protected |
| `ffmpeg_failed` | FFmpeg started on a piece of work and ended with an error; the detail holds the end of what it printed |
| `export_check_failed` | an export finished, but the file would not play as planned; the message says why, and the file is not kept |

The app logs through `tracing`. The shell writes the events as JSON lines to
`video-converter.<date>.log` in the OS log directory, starts a new file each day and keeps the
newest seven. FFmpeg's stderr is not mixed into that log: each job gets its own file,
`jobs/<job id>.log` in the same directory (`vc_ffmpeg::job_log`).

Logs get attached to bug reports, and a path usually holds the account name. So the app log names
no file and no folder: a failure is logged with its error kind, and an FFmpeg that was found with
where it came from (bundled, settings or `PATH`) and its version.

## Settings

What the app remembers between runs is one struct, `vc_core::settings::Settings`:

| Field (JSON key) | Meaning | When not set |
|---|---|---|
| `ffmpegDir` | the folder that holds ffmpeg and ffprobe | the app searches for them |
| `outputDir` | the folder exports go to by default | next to the source file |
| `preferredVideoEncoder` | the FFmpeg encoder for video, for example `h264_videotoolbox` | the app chooses |
| `cacheLimitMb` | how large the cache may grow, 100 to 1,000,000 | 2048 |
| `version` | the format version, currently 1 | read as the oldest format |

The shell stores it as `settings.json` in the OS config directory (`settings_store`), writing a
new file beside it and renaming that over the old one, so a crash never leaves half a file. The
UI reads and changes it with the `get_settings` and `update_settings` commands.

Two rules keep a bad file from costing the user their settings:

- **Reading never fails.** A missing field takes its default. A field of the wrong kind does
  too, and is logged; the rest is kept. Only a file that is not a JSON object at all, or not
  text, gives the defaults throughout. That file is renamed to `settings.invalid.json` (replacing
  an older one) so that the next save does not overwrite it. A file from a newer app version is
  read for the fields this version knows.
- **Writing is checked.** `update_settings` rejects with `invalid_argument` when a folder is not
  a full path or is longer than 4096 bytes, the encoder is not an encoder name, or the cache
  limit is out of range. Nothing is stored then. A value in the file that breaks one of these
  rules is treated like a field of the wrong kind, so the rest of the app can rely on them
  however the settings came in.
- **The webview cannot name the folder for exports.** `update_settings` keeps or clears
  `outputDir` but rejects another one with `invalid_argument`; only `pick_output_folder`, which
  opens the folder dialog from Rust, sets it (#59). Otherwise a taken-over webview could make
  the app write wherever it likes. The FFmpeg folder is still taken from the settings (#59).

On Windows the FFmpeg folder must be on a drive letter (`C:\…`). A network path
(`\\server\share`) is refused there, because the app starts programs from that folder and such a
path can name any server. The output folder may be a network path.

The FFmpeg folder only matters when the app has no bundled copy: see
[The FFmpeg the app uses](#the-ffmpeg-the-app-uses).

A format change that renames a field or changes its meaning raises `SETTINGS_VERSION` and adds a
step to `MIGRATIONS` in the same module, which carries older files over when they are read.

## Data the app keeps

| Data | Where | Lifetime |
|---|---|---|
| Project (edit list, chapters, settings) | a `.vcproj` JSON file the user saves | until deleted |
| Thumbnail, waveform and proxy cache | the OS cache directory | rebuilt on demand, size-limited |
| Settings | `settings.json` in the OS config directory | until changed |
| App log and one stderr log per job | the OS log directory | seven daily files; job logs until deleted |
| Job history | memory | until the app closes |

## Testing

- **Unit tests** in `vc-core` and `vc-ffmpeg` cover rules, plans and argument lists.
- **Integration tests** run real FFmpeg on clips of a few seconds that the tests generate with
  FFmpeg's `lavfi` sources (`crates/vc-testkit`). No media file is committed.
- **UI tests** use Vitest and Testing Library with the backend module mocked.
- **CI** runs all of it on macOS, Windows and Linux and builds the app on each.
