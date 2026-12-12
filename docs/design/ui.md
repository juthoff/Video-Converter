# UI design

The app has one window with a sidebar and four views. The sidebar order follows the work:
bring files in, edit them, choose the output, watch it being made.

```
┌──────────┬──────────────────────────────────────────────────────────┐
│ Library  │                                                          │
│ Editor   │                     current view                         │
│ Export   │                                                          │
│ Queue  2 │                                                          │
│          │                                                          │
│ v0.1.0   │                                                          │
└──────────┴──────────────────────────────────────────────────────────┘
```

The Queue entry shows the number of unfinished jobs, so progress is visible from every view.

## The frame around the views

### Getting around

| With | How |
|---|---|
| Mouse | click an entry in the sidebar |
| Keyboard, anywhere | **Ctrl+1** to **Ctrl+4**, or the same with **Cmd**, open Library, Editor, Export, Queue |
| Keyboard, in the sidebar | **↑ ↓ Home End** move between the entries, **Enter** or **Space** opens one |

The current view is part of the address (`#/editor`), so reloading the window keeps it. After a
switch, focus is on the view's heading: a screen reader reads the new view's name, and Tab goes
on inside the view. Whatever has keyboard focus shows the same outline everywhere.

### When something goes wrong

A command that fails shows its message in one banner above the view, the same place for every
view. **Details** opens the technical text (an OS error, FFmpeg's output) for a bug report;
**Dismiss** closes the banner. A newer error replaces the one shown.

```
┌──────────┬──────────────────────────────────────────────────────────┐
│ Library  │ ┌──────────────────────────────────────────────────────┐ │
│ Editor   │ │ The settings could not be saved. [Details] [Dismiss] │ │
│ Export   │ └──────────────────────────────────────────────────────┘ │
│ Queue    │ Library                                                  │
```

The banner is for what should not happen. A problem the user is expected to meet and can fix
gets its own notice in the same place, and stays until it is fixed.

### FFmpeg is missing

Without a usable FFmpeg the app says so above every view, with what to do, and **Check again**
repeats the search once FFmpeg is installed. The views stay usable meanwhile. The text is the
backend's message for the case at hand (not found, too old, an encoder missing, not runnable).

```
│ ┌────────────────────────────────────────────────────────────────┐ │
│ │ FFmpeg is needed                                               │ │
│ │ FFmpeg was not found. Install FFmpeg 6.0 or newer, make sure   │ │
│ │ ffmpeg and ffprobe are on your PATH, and check again. …        │ │
│ │ [Check again]                                                  │ │
│ └────────────────────────────────────────────────────────────────┘ │
```

When the notice or the banner goes away while one of its buttons has focus, focus moves to the
view's heading.

The sidebar's last lines show the app version and the FFmpeg version in use, with its path as
a tooltip.

## Library

Where files come in. Drop files or folders onto the window, whichever view is shown, or use
**Add files** or **Add folder**. A folder is searched for video files, and the files appear at
once and fill in as they are read. **Clear** empties the list, and each row has **Remove**;
neither touches the files themselves.

A file that cannot be read stays in the list with the reason in place of its contents. Select it
to see in the inspector what FFmpeg said about it. Every row has the same height, so a long name
or reason is cut off; the whole text shows when the pointer rests on it.

```
┌────────────────────────────────────────────────────────────────────┐
│ Library                              [Add files]  [Convert all (3)]│
├────────────────────────────────────────────────────────────────────┤
│ ▣ Film (2020).mkv      1:52:10  HEVC · AC-3 5.1    ● Audio convert │
│ ▣ Holiday.mov          0:04:31  ProRes · PCM       ● Full convert  │
│ ▣ Concert.mp4          1:10:02  H.264 · AAC        ● Remux         │
│ ▣ Pilot.m4v            0:43:57  H.264 · AAC        ✓ Plays as is   │
└────────────────────────────────────────────────────────────────────┘
```

Each row shows a thumbnail, duration, the main codecs and a **compatibility badge**:

| Badge | Meaning |
|---|---|
| ✓ Plays as is | Media Player plays the file unchanged |
| ● Remux | only the container, faststart or tags need fixing; takes seconds |
| ● Audio convert | video is copied, audio is converted to AAC |
| ● Full convert | video must be re-encoded |
| ✕ Cannot convert | for example, the file is DRM-protected |

Selecting a row opens an inspector with every stream, tag and chapter, and the reason behind the
badge in one sentence. Double-clicking opens the file in the Editor. **Convert all** queues every
file that needs work with the default profile, for the common case of "just make these play".

The inspector sits beside the list, or below it in a narrow window. A row is selected with a
click, or with the keyboard: Tab reaches the list, Space selects the row, and Up, Down, Home and
End move the selection. Enter opens the row's file in the Editor, as a double-click does; a file
that is still being read or could not be read is only selected. Tab goes on to the buttons of the
selected row only. To a screen reader the list is a grid, and the status line says which file was
selected.

The inspector shows the file, each stream, the tags and the chapters. A technical value is
shown as the file has it, with what it means in plain words next to it, for example
`ac3 (Dolby Digital)` or `5.1(side) (Surround 5.1)`. So that no
file can freeze the window, only the first 500 streams, chapters and tags of a list are shown,
followed by "and 1,200 more"; the tags of all streams share 2,000 rows; and a text is cut after
2,000 characters. The app does not keep more than that of a file, and the row "Left out" under
"File" says what it left out. For a file that could not be read it shows
the reason and what FFmpeg said.

Each row starts with a small picture: a frame from the video, or the cover when a file named
`cover.jpg` (or `.jpeg`, `.png`, `.webp`) lies in the same folder. The inspector names that
cover file under "File" and shows it.

## Editor

Where one file is trimmed, cut and given chapters.

```
┌────────────────────────────────────────────┬───────────────────────┐
│                                            │ Chapters          [+] │
│                                            │ 1  00:00:00  Opening  │
│               video preview                │ 2  00:04:12  Arrival  │
│                                            │ 3  00:31:40  The deal │
│                                            │                       │
│  ⏮  ◀  ▶  ▶  ⏭      00:31:40.120 / 1:52:10 │ [Import] [Every 5min] │
├────────────────────────────────────────────┴───────────────────────┤
│ ▏thumbnails ░░░░░░░░░░▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒░░░░░▒▒▒▒▒▒▒▒▒▒▒▒░░░░░░ ▕│
│ ▏waveform   ▁▂▃▅▃▂▁▂▃▅▇▅▃▂▁▁▂▃▅▃▂▁▂▃▅▇▅▃▂▁▁▂▃▅▃▂▁▂▃▅▇▅▃▂▁▁▂▃▅▃▂▁ ▕│
│ ▏chapters   ◆        ◆                    ◆                        ▕│
│ [Set in] [Set out] [Split] [Remove section]   Snap: [Keyframe ▾]   │
└────────────────────────────────────────────────────────────────────┘
```

- **Timeline.** A thumbnail strip, the audio waveform and chapter markers share one time axis.
  The mouse wheel zooms around the pointer; dragging scrolls.
- **Trim.** Drag the handles at either end, or press **I** and **O** at the playhead.
- **Cut.** **Split** at the playhead, select a section, **Remove section**. Removed sections stay
  visible, greyed out, and can be restored.
- **Snap.** *Keyframe* snaps cuts to keyframes, which keeps the export lossless and fast.
  *Exact frame* cuts anywhere; the editor then says how many seconds must be re-encoded.
- **Chapters.** **+** adds one at the playhead; click a name to rename it; drag a marker to move
  it. **Import** reads chapters from the source or a text file. **Every 5 min** creates evenly
  spaced ones. Chapters move with cuts, and a chapter inside a removed section is dropped.
- **Keyboard.** Space plays and pauses, **J K L** shuttle, arrow keys step one frame, with Shift
  one second. Undo and redo cover every edit.

What exists so far is the player: play and pause, one frame back and forward, a position
slider and the timecode `HH:MM:SS.mmm` of the frame on screen. Space, the arrow keys and Shift
with the arrow keys work when the player has focus; **J K L** come with the timeline. A file the
webview cannot play gets a smaller copy first: the Editor says why in one sentence ("This
file's audio (AC-3) cannot be played here directly."), shows the progress and offers Cancel.

Editing never writes to disk. The source file is not changed.

## Export

Where the output is defined. It opens with the **Media Player** profile selected, and for most
files nothing needs changing.

```
┌────────────────────────────────────────────────────────────────────┐
│ Export                                                             │
│ Profile   [Media Player ▾]                                         │
│                                                                    │
│ Video     ◉ Copy (H.264, no quality loss)   ○ Re-encode            │
│ Audio     1  English  AC-3 5.1 → AAC 5.1    ★ default              │
│           2  German   AAC 2.0   copy                               │
│ Subtitles 1  English  SRT → embedded text                          │
│ Chapters  3 chapters                                               │
│ Tags      Title [The Film      ] Year [2020] Kind [Movie ▾]  more… │
│                                                                    │
│ Save to   ~/Movies/The Film (2020).mp4                    [Change] │
│                                                                    │
│ ✓ Media Player will play this file.   About 40 s.  [Add to queue]  │
└────────────────────────────────────────────────────────────────────┘
```

- The planner fills in the cheapest valid choice for every stream. The user can override it, for
  example to re-encode for a smaller file.
- When re-encoding, the choices are codec (H.264 or HEVC), encoder (hardware or software) and a
  quality slider. Advanced values sit behind a disclosure.
- The line at the bottom states the result in plain words: whether Media Player will play the
  output, and roughly how long the export takes. A setting that would break compatibility turns it
  into a warning that names the setting.
- The suggested file name follows Media Player's library layout: `Title (Year).mp4` for films,
  `Show/Season 01/01 - Title.mp4` for episodes. Until tags can be edited (M6) it is the source's
  name with `.mp4`, beside it or in the folder from the settings, and numbered when taken.
- The view shows the file selected in the Library, or else the one opened in the Editor. With
  the defaults a file is exported in two clicks: select it in the Library, then "Add to queue"
  here. What the user changed stays when they switch views.
- **Change** opens the system's Save dialog. It is the only way to pick another name, and the
  only way an export replaces a file, because the dialog asks first.
- Encoders are named by what does the work: "Processor (x264)", "Graphics chip
  (VideoToolbox)". Only those that passed the test encode are offered, under "Automatic".

## Queue

Where the work is watched.

```
┌────────────────────────────────────────────────────────────────────┐
│ Queue                                                 [Pause all]  │
├────────────────────────────────────────────────────────────────────┤
│ The Film (2020).mp4   ▓▓▓▓▓▓▓▓░░░░░░  58 %  3.2× · 0:42 left    ✕  │
│ Holiday.mp4           waiting                                   ✕  │
│ Concert.mp4           ✓ done · 4.1 GB · plays in Media Player   ▸  │
│ Old tape.mp4          ✕ failed · show details                   ↻  │
└────────────────────────────────────────────────────────────────────┘
```

Each job shows progress, speed and time left. Finished jobs are checked again against the Media
Player profile, so "done" means "will play". Failed jobs keep FFmpeg's output for diagnosis. A
system notification appears when the queue is empty.

- Buttons say what they do: Cancel, Retry, Remove, Show in folder. A done job lists what the check
  still warns about and the note of its run (for example that software took over from a hardware
  encoder).
- Waiting jobs move with "Move up" and "Move down", which the keyboard reaches. There is no
  dragging: HTML5 drag and drop does not work in the Windows webview.
- The sidebar's Queue entry shows the number of exports that wait or run, only above 0.
- "Pause all" comes with pausing (#42).

## Principles

- **Say what will happen before it happens.** Badges, the export summary and the re-encode hint
  all answer "what will this cost me?" up front.
- **The fast path is the default.** Copying is preferred everywhere; encoding is a choice the user
  sees.
- **Nothing is lost.** Sources are never modified, edits can be undone, and an export never
  overwrites a file without asking.
- **Usable by keyboard**, with visible focus, and readable by screen readers.
- **Dark by default**, since video is judged against a dark surround. A light theme follows the
  system setting, and switches with it while the app is open.
