/**
 * Scenarios and the attributes they check (the Inspector inside ErrorProvider and
 * LibraryProvider, with the backend faked; files are added and selected through `useLibrary()`):
 *
 * Every field of the media model
 * 1. A file whose probe result sets every field of the model shows its name as the level-2
 *    heading and its full path, then one level-3 heading per group (File, each stream, Tags,
 *    Chapters, in that order), each group's properties as `<dt>` label and `<dd>` value in the
 *    contract's order, technical values with their description in parentheses, and the chapters
 *    as items of an `<ol>`: region "Inspector", headings, path text, label and value pairs per
 *    group, list items and the element that holds them.
 * 2. Completeness guard: every leaf of that probe result is shown where its field path says,
 *    every field path that holds a value has a rendering decided here, and every rendering is
 *    used: field paths without a rendering, leaves not shown, renderings never used. Together
 *    with `satisfies Filled<…>` on the fixture (a compile error when the model gains a field), a
 *    new field cannot go unshown.
 *
 * States of the selected file
 * 3. Nothing selected: the hint text, no level-2 heading.
 * 4. A file being read: level-2 heading, path, "Reading…", no group headings.
 * 5. A file that failed with a detail: message, the detail in a `<pre>` that is visible without
 *    any button: texts, element, visibility, buttons in the region.
 * 6. A file that failed without a detail: message, no `<pre>`.
 *
 * Left out
 * 7. A file with little known: a null value leaves its row out, booleans still show Yes or No, a
 *    value without description is shown raw, and there is no Tags or Chapters group and no Fast
 *    start or Fragmented row: groups and their label and value pairs.
 *
 * Safety and selection
 * 8. Text from the file (name, stream title, tag value, chapter title) is rendered as text, never
 *    as markup: level-2 heading, values, list item, number of `img` elements.
 * 9. Selecting another file replaces everything shown: level-2 heading, groups.
 * 10. Removing the selected file shows the hint again: hint text, level-2 heading.
 *
 * Details of the rendering (`../format` is the real module, its functions wrapped in spies)
 * 11. Tags that repeat a key, of the file and of a stream, are each shown, without a React key
 *     warning: label and value pairs of Tags and of the stream, calls to `console.error`.
 * 12. A chapter without title is its time span and nothing after it: exact `textContent` of each
 *     list item (not trimmed).
 * 13. While a read file is selected, the answer for another file does not render it again:
 *     calls to `formatSize` and `formatDuration`.
 *
 * A stream that is neither video nor audio shows only the rows every stream has: pinned by 1
 * (subtitle) and 7 (attachment).
 *
 * Frames (Tauri's `listen` is faked; thumbnails arrive as a "thumbnails://ready" event)
 * 14. With a strip, the last group is "Frames": one `<img alt="">` per strip URL, in order,
 *     after its level-3 heading and outside any `dl`, `ol` or `li`, each decoded off the main
 *     thread: group headings, `src`, `alt` and `decoding` of every `img`, their document
 *     position, their ancestors.
 * 15. Without thumbnails, or with an empty strip, there is no "Frames" group and no picture:
 *     level-3 headings, number of `img` elements.
 *
 * Cover (`find_cover` answers a picture beside the file; the cover belongs to the library
 * entry, not to the media model, so the completeness guard of 2 does not see it)
 * 16. For a file with a cover, the File group has a "Cover" row, besides its other seven, whose
 *     value is the cover's file name (not its path) followed by "beside the file", and whose
 *     `<dd>` holds an `<img class="inspector-cover" alt="">` with the cover's asset URL, decoded
 *     off the main thread; selecting a file without a cover shows no Cover row and no such
 *     picture: labels and value of the File group's rows, `src`, `alt`, class, `decoding` and
 *     the `dd` that holds the `img`, number of `.inspector-cover` elements. (That a file
 *     without a cover has no Cover row is also pinned by the File group of 1 and 7.)
 *
 * Bounds (a file can hold any number of tags, chapters and streams, and values of any length)
 * 17. Of 500 tags of the file, chapters, streams, or tags of one stream, all are shown and
 *     nothing says that there are more: labels or texts of the items, number of `.inspector-more`
 *     elements.
 * 18. Of 501, the first 500 are shown in order, and a paragraph of class `inspector-more` right
 *     after that list says "and 1 more": labels or texts of the items, document order of group
 *     headings, lists and such paragraphs, the paragraphs' text, tag name and ancestors.
 * 19. Each stream's tags are counted for themselves, after its own rows: labels and values of
 *     two streams, document order as in 18.
 * 24. The tags of all streams together make 2,000 rows at most: of 500 streams each shows 4 of
 *     its 12 tags and "and 8 more": labels of a stream's rows, number and text of the
 *     `.inspector-more` elements.
 * 20. The number of what is left out is written in US English: "and 1,000 more".
 * 21. A text of 2,000 characters is shown whole, and of one of 2,001 the first 2,000 followed by
 *     "…": exact text of a value of the file, of a stream, of the value and the key of a tag of
 *     either, and of a chapter's title.
 * 22. The cut never leaves half of an emoji: one across it is left out whole, one that ends at
 *     it is kept: exact text of a tag's value.
 * 25. The File group says what the backend left out of the file, each kind only when there is
 *     some, in the singular for one, and has no such row when nothing was left out: value of
 *     the "Left out" row.
 * 23. A file with 100,000 tags and one tag value of 1 MB shows 500 tags, the value cut off and
 *     "and 99,500 more": number of `dt` elements in the Tags group, length of the value, text of
 *     the paragraph.
 *
 * Media Player (issue #20; `plan_export` answers only when a test says so)
 * 26. For a selected file whose plan answered, a part labelled "Media Player" (a group heading or
 *     a row) shows the plan's reason; for one that cannot be converted, why: the label (`h3` or
 *     `dt`) and the text that belongs to it.
 * 27. While the file's plan has not answered, there is no such part: elements labelled "Media
 *     Player".
 */
import { act, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";
import type {
  AudioProps,
  Chapter,
  MediaInfo,
  MediaStream,
  Rational,
  StreamKind,
  Tag,
  VideoProps,
} from "../backend";
import { ErrorProvider } from "../errors";
import {
  formatBitRate,
  formatDuration,
  formatFrameRate,
  formatSampleRate,
  formatSize,
} from "../format";
import { Inspector } from "./Inspector";
import { dispositionLabel } from "./labels";
import { type Library, LibraryProvider, useLibrary } from "./LibraryProvider";

/** What the fake backend answers; each test may replace it. */
const backend = vi.hoisted(() => ({
  probeFile: (path: string): Promise<unknown> =>
    Promise.reject(new Error(`unexpected probe of ${path}`)),
  /** The cover found beside the file at `path`: none. */
  findCover: (() => Promise.resolve(null)) as (path: string) => Promise<unknown>,
  /** The plan the library asks for to assess a read file: none comes unless a test answers. */
  planExport: ((): Promise<unknown> => new Promise(() => undefined)) as (
    path: string,
  ) => Promise<unknown>,
}));

vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => true,
  invoke: vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === "expand_paths") {
      return {
        files: args.paths,
        leftOut: null,
        skippedDeep: false,
        maxFiles: 10000,
        maxDepth: 16,
        unreadable: 0,
      };
    }
    if (command === "probe_file") return backend.probeFile(args.path as string);
    if (command === "find_cover") return backend.findCover(args.path as string);
    // Thumbnails are asked for and cancelled without an answer; they arrive as events.
    if (command === "request_thumbnails" || command === "cancel_thumbnails") return null;
    if (command === "plan_export") return backend.planExport(args.path as string);
    throw new Error(`unexpected command ${command}`);
  }),
  // What Tauri does on macOS and Linux.
  convertFileSrc: (path: string) => `asset://localhost/${encodeURIComponent(path)}`,
}));

/** Tauri's event subscriptions: the handlers subscribed right now, by event name. */
const events = vi.hoisted(() => ({
  handlers: new Map<string, Set<(event: { event: string; id: number; payload: unknown }) => void>>(),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(
    async (event: string, handler: (event: { event: string; id: number; payload: unknown }) => void) => {
      const handlers = events.handlers.get(event) ?? new Set();
      handlers.add(handler);
      events.handlers.set(event, handlers);
      return () => {
        handlers.delete(handler);
      };
    },
  ),
}));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: vi.fn() }),
}));

// The real functions, watched: the inspector calls them while it renders a file's contents.
vi.mock("../format", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../format")>();
  return {
    ...actual,
    formatDuration: vi.fn(actual.formatDuration),
    formatSize: vi.fn(actual.formatSize),
  };
});

/** A promise the test settles by hand, to observe what happens while a file is read. */
function pending() {
  let resolve!: (value: unknown) => void;
  const promise = new Promise<unknown>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

/** `T` with every field present and not null. A field the model gains must be filled in. */
type Filled<T> = { [K in keyof T]-?: NonNullable<T[K]> };

/** A stream with every field of its own set; `video` and `audio` belong to one kind each. */
type FilledStream = Filled<Omit<MediaStream, "video" | "audio">> &
  Pick<MediaStream, "video" | "audio">;

// The full probe result. Every leaf value is distinct, so each can only be shown by its field.

const VIDEO = {
  index: 0,
  kind: "video",
  codec: "hevc",
  profile: "Main 10",
  codecTag: "hvc1",
  language: "eng",
  title: "Main feature",
  duration: 6729,
  bitRate: 25_000_000,
  dispositions: ["default", "original"],
  tags: [
    { key: "handler_name", value: "VideoHandler" },
    { key: "timecode", value: "01:00:00:00" },
  ],
  encrypted: false,
  video: {
    width: 3840,
    height: 2160,
    pixelFormat: "yuv420p10le",
    frameRate: { num: 24000, den: 1001 },
    bitDepth: 10,
    coverArt: false,
  } satisfies Filled<VideoProps>,
  audio: null,
} satisfies FilledStream;

const AUDIO = {
  index: 1,
  kind: "audio",
  codec: "aac",
  profile: "LC",
  codecTag: "mp4a",
  language: "deu",
  title: "Deutsch 5.1",
  duration: 6728,
  bitRate: 384_000,
  dispositions: ["default", "dub"],
  tags: [{ key: "handler_name", value: "SoundHandler" }],
  encrypted: false,
  video: null,
  audio: {
    channels: 6,
    channelLayout: "5.1(side)",
    sampleRate: 48000,
  } satisfies Filled<AudioProps>,
} satisfies FilledStream;

const SUBTITLE = {
  index: 2,
  kind: "subtitle",
  codec: "mov_text",
  profile: "3GPP timed text",
  codecTag: "tx3g",
  language: "fra",
  title: "Sous-titres forcés",
  duration: 6726,
  bitRate: 96,
  dispositions: ["forced", "hearing_impaired"],
  tags: [{ key: "handler_name", value: "SubtitleHandler" }],
  encrypted: false,
  video: null,
  audio: null,
} satisfies FilledStream;

const COVER_ART = {
  index: 3,
  kind: "video",
  codec: "mjpeg",
  profile: "Baseline",
  codecTag: "jpeg",
  language: "und",
  title: "Front cover",
  duration: 6727,
  bitRate: 83_000,
  dispositions: ["attached_pic"],
  tags: [{ key: "comment", value: "Cover (front)" }],
  encrypted: false,
  video: {
    width: 1000,
    height: 1500,
    pixelFormat: "yuvj420p",
    frameRate: { num: 90000, den: 1 },
    bitDepth: 8,
    coverArt: true,
  } satisfies Filled<VideoProps>,
  audio: null,
} satisfies FilledStream;

const ENCRYPTED = {
  index: 4,
  kind: "audio",
  codec: "eac3",
  profile: "Dolby Digital Plus + Dolby Atmos",
  codecTag: "ec-3",
  language: "ger",
  title: "Encrypted Atmos",
  duration: 6725,
  bitRate: 768_000,
  dispositions: ["visual_impaired", "clean_effects"],
  tags: [{ key: "vendor_id", value: "[0][0][0][0]" }],
  encrypted: true,
  video: null,
  audio: {
    channels: 8,
    channelLayout: "7.1",
    sampleRate: 44100,
  } satisfies Filled<AudioProps>,
} satisfies FilledStream;

const OPENING = { start: 0, end: 300, title: "Opening" } satisfies Filled<Chapter>;

const FULL: MediaInfo = {
  container: "mov,mp4,m4a,3gp,3g2,mj2",
  containerName: "QuickTime / MOV",
  duration: 6730.48,
  size: 4.5 * 1024 ** 3,
  bitRate: 5_743_210,
  streams: [VIDEO, AUDIO, SUBTITLE, COVER_ART, ENCRYPTED],
  // Not in alphabetical order: the inspector keeps the model's.
  tags: [
    { key: "major_brand", value: "isom" },
    { key: "title", value: "Big Buck Bunny" },
    { key: "encoder", value: "Lavf61.7.100" },
  ],
  chapters: [OPENING, { start: 300, end: 6730.48, title: null }],
  mp4Layout: { faststart: true, fragmented: false },
  leftOut: { streams: 1, chapters: 2, tags: 99_500, texts: 3 },
} satisfies Filled<MediaInfo>;

function bareStream(index: number, kind: StreamKind, codec: string | null): MediaStream {
  return {
    index,
    kind,
    codec,
    profile: null,
    codecTag: null,
    language: null,
    title: null,
    duration: null,
    bitRate: null,
    dispositions: [],
    tags: [],
    encrypted: false,
    video: null,
    audio: null,
  };
}

/** A probe result with as little known as the model allows. */
const MINIMAL: MediaInfo = {
  container: "matroska,webm",
  containerName: null,
  duration: null,
  size: null,
  bitRate: null,
  streams: [
    {
      ...bareStream(0, "video", null),
      video: {
        width: 1280,
        height: 720,
        pixelFormat: null,
        frameRate: null,
        bitDepth: null,
        coverArt: false,
      },
    },
    {
      ...bareStream(1, "audio", "opus"),
      audio: { channels: null, channelLayout: null, sampleRate: null },
    },
    bareStream(2, "attachment", "ttf"),
  ],
  tags: [],
  chapters: [],
  mp4Layout: null,
};

const MOVIE = "/Users/me/Movies/Big Buck Bunny (2008).mp4";
// In a folder of its own: the files of one folder share its cover.
const CLIP = "/Users/me/Clips/Clip.mkv";
const NOTES = "/Users/me/Movies/notes.txt";

const UNREADABLE = {
  kind: "media_unreadable",
  message: "notes.txt is not a video or audio file that Video Converter can read.",
  detail: "Invalid data found when processing input",
};

const HINT = "Select a file to see what it contains.";

/** The library as the handle component saw it on its latest render. */
let latest: Library | null = null;

function LibraryHandle() {
  latest = useLibrary();
  return null;
}

function library(): Library {
  if (latest === null) throw new Error("the handle component has not rendered");
  return latest;
}

function renderInspector() {
  render(
    <ErrorProvider>
      <LibraryProvider>
        <LibraryHandle />
        <Inspector />
      </LibraryProvider>
    </ErrorProvider>,
  );
}

/** Lets every pending promise callback and the React updates they cause run. */
async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
}

/** Adds the files and lets their probes answer. */
async function addFiles(paths: string[]) {
  await act(async () => {
    await library().add(paths);
  });
  await settle();
}

function select(path: string | null) {
  act(() => library().select(path));
}

function inspector() {
  return screen.getByRole("region", { name: "Inspector" });
}

/** Renders the inspector with `paths` in the library and `path` selected. */
async function inspect(path: string, paths: string[] = [path]) {
  renderInspector();
  await addFiles(paths);
  select(path);
  return inspector();
}

/** An element's text with runs of white space as one space. */
function textOf(element: Element) {
  return (element.textContent ?? "").replace(/\s+/g, " ").trim();
}

/** One group of the inspector: its level-3 heading and what follows it up to the next one. */
interface Group {
  heading: string;
  /** `<dt>` and `<dd>` texts, pair by pair. */
  rows: [string, string][];
  /** Texts of list items. */
  items: string[];
}

/** The inspector's groups, read in document order: whatever the markup around them. */
function groups(region: HTMLElement): Group[] {
  const found: Group[] = [];
  let label: string | null = null;
  for (const element of region.querySelectorAll("h3, dt, dd, li")) {
    const text = textOf(element);
    if (element.tagName === "H3") {
      found.push({ heading: text, rows: [], items: [] });
      continue;
    }
    const group = found.at(-1);
    if (group === undefined) throw new Error(`"${text}" comes before any group heading`);
    if (element.tagName === "DT") {
      label = text;
    } else if (element.tagName === "DD") {
      group.rows.push([label ?? "(no dt)", text]);
      label = null;
    } else {
      group.items.push(text);
    }
  }
  return found;
}

function group(heading: string, rows: [string, string][]): Group {
  return { heading, rows, items: [] };
}

function list(heading: string, items: string[]): Group {
  return { heading, rows: [], items };
}

beforeEach(() => {
  latest = null;
  events.handlers.clear();
  const media: Record<string, MediaInfo> = { [MOVIE]: FULL, [CLIP]: MINIMAL };
  backend.probeFile = (path) =>
    path in media ? Promise.resolve(media[path]) : Promise.reject(UNREADABLE);
  backend.findCover = () => Promise.resolve(null);
  backend.planExport = () => new Promise(() => undefined);
});

describe("Inspector with every field of the media model", () => {
  it("shows every field of a file, with plain-language labels next to technical values", async () => {
    const region = await inspect(MOVIE);

    expect(
      within(region).getByRole("heading", { level: 2, name: "Big Buck Bunny (2008).mp4" }),
    ).toBeInTheDocument();
    expect(within(region).getByText(MOVIE)).toBeInTheDocument();
    expect(groups(region)).toEqual([
      group("File", [
        ["Container", "QuickTime / MOV (mov,mp4,m4a,3gp,3g2,mj2)"],
        ["Duration", "1:52:10"],
        ["Size", "4.50 GB"],
        ["Bit rate", "5.7 Mbit/s"],
        ["Fast start", "Yes"],
        ["Fragmented", "No"],
        ["Left out", "1 stream, 2 chapters, 99,500 tags, part of 3 texts"],
      ]),
      group("Stream 0: Video", [
        ["Codec", "hevc (H.265, plays in Media Player when tagged hvc1)"],
        ["Profile", "Main 10"],
        ["Codec tag", "hvc1 (HEVC as Safari expects it)"],
        ["Language", "eng (English)"],
        ["Title", "Main feature"],
        ["Duration", "1:52:09"],
        ["Bit rate", "25.0 Mbit/s"],
        ["Flags", "Default, Original language"],
        ["Encrypted", "No"],
        ["Picture size", "3840 × 2160"],
        ["Pixel format", "yuv420p10le (10-bit 4:2:0)"],
        ["Bit depth", "10-bit"],
        ["Frame rate", "23.976 fps"],
        ["Cover art", "No"],
        ["handler_name", "VideoHandler"],
        ["timecode", "01:00:00:00"],
      ]),
      group("Stream 1: Audio", [
        ["Codec", "aac (Advanced Audio Coding)"],
        ["Profile", "LC"],
        ["Codec tag", "mp4a (MPEG-4 audio)"],
        ["Language", "deu (German)"],
        ["Title", "Deutsch 5.1"],
        ["Duration", "1:52:08"],
        ["Bit rate", "384 kbit/s"],
        ["Flags", "Default, Dubbed"],
        ["Encrypted", "No"],
        ["Channels", "6"],
        ["Channel layout", "5.1(side) (Surround 5.1)"],
        ["Sample rate", "48 kHz"],
        ["handler_name", "SoundHandler"],
      ]),
      group("Stream 2: Subtitle", [
        ["Codec", "mov_text (MP4 timed text)"],
        ["Profile", "3GPP timed text"],
        ["Codec tag", "tx3g (MP4 timed text)"],
        ["Language", "fra (French)"],
        ["Title", "Sous-titres forcés"],
        ["Duration", "1:52:06"],
        ["Bit rate", "96 bit/s"],
        ["Flags", "Forced, For the hard of hearing"],
        ["Encrypted", "No"],
        ["handler_name", "SubtitleHandler"],
      ]),
      group("Stream 3: Video", [
        ["Codec", "mjpeg (JPEG picture)"],
        ["Profile", "Baseline"],
        // A tag without description is shown as it is.
        ["Codec tag", "jpeg"],
        ["Language", "und (Undetermined)"],
        ["Title", "Front cover"],
        ["Duration", "1:52:07"],
        ["Bit rate", "83 kbit/s"],
        ["Flags", "Cover art"],
        ["Encrypted", "No"],
        ["Picture size", "1000 × 1500"],
        ["Pixel format", "yuvj420p (8-bit 4:2:0, full range)"],
        ["Bit depth", "8-bit"],
        ["Frame rate", "90000 fps"],
        ["Cover art", "Yes"],
        ["comment", "Cover (front)"],
      ]),
      group("Stream 4: Audio", [
        ["Codec", "eac3 (Dolby Digital Plus)"],
        ["Profile", "Dolby Digital Plus + Dolby Atmos"],
        ["Codec tag", "ec-3 (Dolby Digital Plus)"],
        ["Language", "ger (German)"],
        ["Title", "Encrypted Atmos"],
        ["Duration", "1:52:05"],
        ["Bit rate", "768 kbit/s"],
        ["Flags", "Audio description, Clean effects"],
        ["Encrypted", "Yes"],
        ["Channels", "8"],
        ["Channel layout", "7.1 (Surround 7.1)"],
        ["Sample rate", "44.1 kHz"],
        ["vendor_id", "[0][0][0][0]"],
      ]),
      group("Tags", [
        ["major_brand", "isom"],
        ["title", "Big Buck Bunny"],
        ["encoder", "Lavf61.7.100"],
      ]),
      list("Chapters", ["0:00 – 5:00 Opening", "5:00 – 1:52:10"]),
    ]);
    // Properties are a description list; chapters an ordered one.
    const terms = Array.from(region.querySelectorAll("dt, dd"));
    expect(terms.filter((term) => term.closest("dl") === null)).toEqual([]);
    const chapters = within(region).getAllByRole("listitem");
    expect(chapters.map((item) => item.parentElement?.tagName)).toEqual(["OL", "OL"]);
  });

  // The guard. When the model gains a field, the fixtures above stop compiling until it is set;
  // then this test fails for its field path until RENDERINGS says how the inspector shows it.

  /** Where a leaf is: the stream it belongs to, if any, and the object that holds it. */
  interface Place {
    stream: MediaStream | null;
    owner: object;
  }

  /** Where the inspector shows a leaf: a row, a list item, or (for index and kind) a heading. */
  type Expected =
    | { group: string; row: [string, string] }
    | { group: string; item: string }
    | { group: string; heading: true };

  type Rendering = (value: unknown, place: Place) => Expected;

  const KINDS: Record<StreamKind, string> = {
    video: "Video",
    audio: "Audio",
    subtitle: "Subtitle",
    data: "Data",
    attachment: "Attachment",
  };

  function streamOf(place: Place): MediaStream {
    if (place.stream === null) throw new Error("a stream field outside a stream");
    return place.stream;
  }

  function streamHeading(place: Place) {
    const stream = streamOf(place);
    return `Stream ${stream.index}: ${KINDS[stream.kind]}`;
  }

  const raw = (value: unknown) => String(value);
  const yesNo = (value: unknown) => (value === true ? "Yes" : "No");

  /** A row of the File group, its value made by `show`. */
  function fileRow(label: string, show: (value: unknown, owner: object) => string): Rendering {
    return (value, place) => ({ group: "File", row: [label, show(value, place.owner)] });
  }

  /** A row of the leaf's stream group, its value made by `show`. */
  function streamRow(label: string, show: (value: unknown, owner: object) => string): Rendering {
    return (value, place) => ({
      group: streamHeading(place),
      row: [label, show(value, place.owner)],
    });
  }

  const container = (_value: unknown, owner: object) => {
    const media = owner as MediaInfo;
    return media.containerName === null
      ? media.container
      : `${media.containerName} (${media.container})`;
  };

  const leftOut = () => "1 stream, 2 chapters, 99,500 tags, part of 3 texts";

  const pictureSize = (_value: unknown, owner: object) => {
    const video = owner as VideoProps;
    return `${video.width} × ${video.height}`;
  };

  const flags: Rendering = (_value, place) => ({
    group: streamHeading(place),
    row: ["Flags", streamOf(place).dispositions.map(dispositionLabel).join(", ")],
  });

  const streamTag: Rendering = (_value, place) => {
    const tag = place.owner as Tag;
    return { group: streamHeading(place), row: [tag.key, tag.value] };
  };

  const containerTag: Rendering = (_value, place) => {
    const tag = place.owner as Tag;
    return { group: "Tags", row: [tag.key, tag.value] };
  };

  const chapter: Rendering = (_value, place) => {
    const { start, end, title } = place.owner as Chapter;
    const span = `${formatDuration(start)} – ${formatDuration(end)}`;
    return { group: "Chapters", item: title === null ? span : `${span} ${title}` };
  };

  const heading: Rendering = (_value, place) => ({ group: streamHeading(place), heading: true });

  /** How the inspector shows each field of the model, by field path (`[]` for any element). */
  const RENDERINGS = new Map<string, Rendering>([
    ["container", fileRow("Container", container)],
    ["containerName", fileRow("Container", container)],
    ["duration", fileRow("Duration", (value) => formatDuration(value as number))],
    ["size", fileRow("Size", (value) => formatSize(value as number))],
    ["bitRate", fileRow("Bit rate", (value) => formatBitRate(value as number))],
    ["mp4Layout.faststart", fileRow("Fast start", yesNo)],
    ["mp4Layout.fragmented", fileRow("Fragmented", yesNo)],
    ["leftOut.streams", fileRow("Left out", leftOut)],
    ["leftOut.chapters", fileRow("Left out", leftOut)],
    ["leftOut.tags", fileRow("Left out", leftOut)],
    ["leftOut.texts", fileRow("Left out", leftOut)],
    ["streams[].index", heading],
    ["streams[].kind", heading],
    ["streams[].codec", streamRow("Codec", raw)],
    ["streams[].profile", streamRow("Profile", raw)],
    ["streams[].codecTag", streamRow("Codec tag", raw)],
    ["streams[].language", streamRow("Language", raw)],
    ["streams[].title", streamRow("Title", raw)],
    ["streams[].duration", streamRow("Duration", (value) => formatDuration(value as number))],
    ["streams[].bitRate", streamRow("Bit rate", (value) => formatBitRate(value as number))],
    ["streams[].dispositions[]", flags],
    ["streams[].tags[].key", streamTag],
    ["streams[].tags[].value", streamTag],
    ["streams[].encrypted", streamRow("Encrypted", yesNo)],
    ["streams[].video.width", streamRow("Picture size", pictureSize)],
    ["streams[].video.height", streamRow("Picture size", pictureSize)],
    ["streams[].video.pixelFormat", streamRow("Pixel format", raw)],
    [
      "streams[].video.frameRate",
      streamRow("Frame rate", (value) => formatFrameRate(value as Rational)),
    ],
    ["streams[].video.bitDepth", streamRow("Bit depth", (value) => `${String(value)}-bit`)],
    ["streams[].video.coverArt", streamRow("Cover art", yesNo)],
    ["streams[].audio.channels", streamRow("Channels", raw)],
    ["streams[].audio.channelLayout", streamRow("Channel layout", raw)],
    [
      "streams[].audio.sampleRate",
      streamRow("Sample rate", (value) => formatSampleRate(value as number)),
    ],
    ["tags[].key", containerTag],
    ["tags[].value", containerTag],
    ["chapters[].start", chapter],
    ["chapters[].end", chapter],
    ["chapters[].title", chapter],
  ]);

  interface Leaf {
    path: string;
    value: unknown;
    place: Place;
  }

  /**
   * Every leaf under `value`: a value that is not an object, or one whose path has a rendering
   * of its own (a frame rate is shown as one value, not as its numerator and denominator).
   */
  function leavesOf(value: unknown, path: string, place: Place, into: Leaf[] = []): Leaf[] {
    if (RENDERINGS.has(path) || value === null || typeof value !== "object") {
      into.push({ path, value, place });
    } else if (Array.isArray(value)) {
      for (const item of value) leavesOf(item, `${path}[]`, place, into);
    } else {
      const inner: Place =
        path === "streams[]"
          ? { stream: value as MediaStream, owner: value }
          : { ...place, owner: value };
      for (const [key, child] of Object.entries(value)) {
        leavesOf(child, path === "" ? key : `${path}.${key}`, inner, into);
      }
    }
    return into;
  }

  /**
   * Whether the inspector shows what is expected. A row's value matches as it is or followed by
   * a description in parentheses, so a raw value counts as shown whether it has one or not.
   */
  function shown(found: Group[], expected: Expected): boolean {
    const target = found.find((candidate) => candidate.heading === expected.group);
    if (target === undefined) return false;
    if ("row" in expected) {
      const [label, value] = expected.row;
      return target.rows.some(
        ([rowLabel, rowValue]) =>
          rowLabel === label && (rowValue === value || rowValue.startsWith(`${value} (`)),
      );
    }
    if ("item" in expected) return target.items.includes(expected.item);
    return true;
  }

  it("shows every leaf of the media model, and has decided how to show each field", async () => {
    const found = groups(await inspect(MOVIE));
    // A null value is left out of the inspector; leaving out is tested on its own below.
    const leaves = leavesOf(FULL, "", { stream: null, owner: FULL }).filter(
      (leaf) => leaf.value !== null,
    );

    const undecided = leaves.filter((leaf) => !RENDERINGS.has(leaf.path));
    expect(
      [...new Set(undecided.map((leaf) => leaf.path))],
      "field paths without a rendering: add each to RENDERINGS and show it in the inspector",
    ).toEqual([]);

    const missing = leaves.flatMap((leaf) => {
      const expected = RENDERINGS.get(leaf.path)?.(leaf.value, leaf.place);
      if (expected === undefined || shown(found, expected)) return [];
      return [`${leaf.path} = ${JSON.stringify(leaf.value)}: ${JSON.stringify(expected)}`];
    });
    expect(missing, "leaves the inspector does not show").toEqual([]);

    const unused = [...RENDERINGS.keys()].filter(
      (path) => !leaves.some((leaf) => leaf.path === path),
    );
    expect(unused, "renderings no leaf of the fixture uses: fill the field in").toEqual([]);
  });
});

describe("Inspector states", () => {
  it("asks to select a file while none is selected", async () => {
    renderInspector();
    await addFiles([MOVIE]);

    const region = inspector();
    expect(within(region).getByText(HINT)).toBeInTheDocument();
    expect(within(region).queryByRole("heading", { level: 2 })).not.toBeInTheDocument();
  });

  it("shows the name, the path and Reading… while the file is read", async () => {
    backend.probeFile = () => new Promise<unknown>(() => undefined);

    const region = await inspect(MOVIE);

    expect(
      within(region).getByRole("heading", { level: 2, name: "Big Buck Bunny (2008).mp4" }),
    ).toBeInTheDocument();
    expect(within(region).getByText(MOVIE)).toBeInTheDocument();
    expect(within(region).getByText("Reading…")).toBeInTheDocument();
    expect(within(region).queryAllByRole("heading", { level: 3 })).toEqual([]);
  });

  it("shows why a file could not be read, with the detail in a pre and no button", async () => {
    const region = await inspect(NOTES);

    expect(
      within(region).getByRole("heading", { level: 2, name: "notes.txt" }),
    ).toBeInTheDocument();
    expect(within(region).getByText(UNREADABLE.message)).toBeInTheDocument();
    const detail = within(region).getByText(UNREADABLE.detail);
    expect(detail.tagName).toBe("PRE");
    expect(detail).toBeVisible();
    expect(within(region).queryAllByRole("button")).toEqual([]);
  });

  it("shows the message alone for a failure without detail", async () => {
    backend.probeFile = () => Promise.reject({ ...UNREADABLE, detail: null });

    const region = await inspect(NOTES);

    expect(within(region).getByText(UNREADABLE.message)).toBeInTheDocument();
    expect(region.querySelector("pre")).toBeNull();
  });
});

describe("Inspector leaving out", () => {
  it.each([
    [{ streams: 0, chapters: 0, tags: 1, texts: 0 }, "1 tag"],
    [{ streams: 2, chapters: 1, tags: 0, texts: 1 }, "2 streams, 1 chapter, part of 1 text"],
    [{ streams: 0, chapters: 0, tags: 1000, texts: 0 }, "1,000 tags"],
  ])("says what was left out of a file: %j", async (leftOut, text) => {
    backend.probeFile = () => Promise.resolve({ ...MINIMAL, leftOut });

    const rows = groups(await inspect(CLIP))[0]?.rows ?? [];

    expect(rows.find(([label]) => label === "Left out")?.[1]).toBe(text);
  });

  it("leaves out unknown values, Tags, Chapters and the MP4 layout, but never a yes or no", async () => {
    const region = await inspect(CLIP);

    expect(groups(region)).toEqual([
      group("File", [["Container", "matroska,webm"]]),
      group("Stream 0: Video", [
        ["Encrypted", "No"],
        ["Picture size", "1280 × 720"],
        ["Cover art", "No"],
      ]),
      // Codecs without a description are shown as they are.
      group("Stream 1: Audio", [
        ["Codec", "opus"],
        ["Encrypted", "No"],
      ]),
      group("Stream 2: Attachment", [
        ["Codec", "ttf"],
        ["Encrypted", "No"],
      ]),
    ]);
  });
});

describe("Inspector safety and selection", () => {
  it("shows text from the file as text, never as markup", async () => {
    const path = "/Users/me/Movies/<img src=w onerror=alert(4)>.mp4";
    const hostile: MediaInfo = {
      ...MINIMAL,
      streams: [{ ...bareStream(0, "audio", "aac"), title: "<img src=y onerror=alert(2)>" }],
      tags: [{ key: "comment", value: "<img src=x onerror=alert(1)>" }],
      chapters: [{ start: 0, end: 10, title: "<img src=z onerror=alert(3)>" }],
    };
    backend.probeFile = () => Promise.resolve(hostile);

    const region = await inspect(path);

    expect(
      within(region).getByRole("heading", { level: 2, name: "<img src=w onerror=alert(4)>.mp4" }),
    ).toBeInTheDocument();
    const found = groups(region);
    expect(found.find((each) => each.heading === "Stream 0: Audio")?.rows).toContainEqual([
      "Title",
      "<img src=y onerror=alert(2)>",
    ]);
    expect(found.find((each) => each.heading === "Tags")?.rows).toEqual([
      ["comment", "<img src=x onerror=alert(1)>"],
    ]);
    expect(found.find((each) => each.heading === "Chapters")?.items).toEqual([
      "0:00 – 0:10 <img src=z onerror=alert(3)>",
    ]);
    expect(document.querySelectorAll("img")).toHaveLength(0);
  });

  it("replaces what it shows when another file is selected", async () => {
    const region = await inspect(MOVIE, [MOVIE, CLIP]);
    expect(within(region).getByRole("heading", { level: 2 })).toHaveTextContent(
      "Big Buck Bunny (2008).mp4",
    );

    select(CLIP);

    expect(within(inspector()).getByRole("heading", { level: 2 })).toHaveTextContent("Clip.mkv");
    expect(groups(inspector()).map((each) => each.heading)).toEqual([
      "File",
      "Stream 0: Video",
      "Stream 1: Audio",
      "Stream 2: Attachment",
    ]);
    expect(within(inspector()).queryByText(MOVIE)).not.toBeInTheDocument();
  });

  it("asks to select a file again once the selected one is removed", async () => {
    await inspect(MOVIE, [MOVIE, CLIP]);

    act(() => library().remove(MOVIE));

    expect(within(inspector()).getByText(HINT)).toBeInTheDocument();
    expect(within(inspector()).queryByRole("heading", { level: 2 })).not.toBeInTheDocument();
  });
});

describe("Inspector frames", () => {
  const THUMBS = "/cache/thumbs/0123456789abcdef";
  const STRIP = [0, 1, 2].map((index) => `${THUMBS}/strip-0${index}.jpg`);

  function asset(path: string) {
    return `asset://localhost/${encodeURIComponent(path)}`;
  }

  /** Delivers thumbnails of `path` with `strip` as the backend would. */
  async function thumbnailsReady(path: string, strip: string[]) {
    act(() => {
      for (const handler of [...(events.handlers.get("thumbnails://ready") ?? [])]) {
        handler({
          event: "thumbnails://ready",
          id: 1,
          payload: { path, poster: `${THUMBS}/poster.jpg`, strip },
        });
      }
    });
    await settle();
  }

  function headings(region: HTMLElement) {
    return within(region)
      .queryAllByRole("heading", { level: 3 })
      .map((heading) => heading.textContent);
  }

  it("shows the strip as the last group, Frames, one picture per frame in order", async () => {
    const region = await inspect(MOVIE);

    await thumbnailsReady(MOVIE, STRIP);

    expect(headings(region)).toEqual([
      "File",
      "Stream 0: Video",
      "Stream 1: Audio",
      "Stream 2: Subtitle",
      "Stream 3: Video",
      "Stream 4: Audio",
      "Tags",
      "Chapters",
      "Frames",
    ]);
    const frames = within(region).getByRole("heading", { level: 3, name: "Frames" });
    const pictures = Array.from(region.querySelectorAll("img"));
    expect(pictures.map((picture) => picture.getAttribute("src"))).toEqual(STRIP.map(asset));
    for (const picture of pictures) {
      expect(picture).toHaveAttribute("alt", "");
      expect(picture).toHaveAttribute("decoding", "async");
      expect(frames.compareDocumentPosition(picture) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
      expect(picture.closest("dl, ol, li")).toBeNull();
    }
  });

  it("has no Frames group without thumbnails or with an empty strip", async () => {
    const region = await inspect(MOVIE);

    expect(headings(region)).not.toContain("Frames");
    expect(region.querySelectorAll("img")).toHaveLength(0);

    await thumbnailsReady(MOVIE, []);

    expect(headings(region)).not.toContain("Frames");
    expect(region.querySelectorAll("img")).toHaveLength(0);
  });
});

describe("Inspector cover", () => {
  const COVER = "/Users/me/Movies/cover.webp";
  const asset = (path: string) => `asset://localhost/${encodeURIComponent(path)}`;

  function fileGroup(region: HTMLElement) {
    const found = groups(region).find((each) => each.heading === "File");
    if (found === undefined) throw new Error("there is no File group");
    return found;
  }

  it("shows a Cover row with the file name and the picture for a file with one, and none without", async () => {
    backend.findCover = (path) => Promise.resolve(path === MOVIE ? COVER : null);

    const region = await inspect(MOVIE, [MOVIE, CLIP]);

    const rows = fileGroup(region).rows;
    expect(rows.map(([label]) => label).sort()).toEqual(
      ["Container", "Duration", "Size", "Bit rate", "Fast start", "Fragmented", "Left out", "Cover"].sort(),
    );
    const value = rows.find(([label]) => label === "Cover")?.[1];
    expect(value).toMatch(/cover\.webp.*beside the file/);
    expect(value).not.toContain("/Users/me/Movies");
    const pictures = region.querySelectorAll(".inspector-cover");
    expect(pictures).toHaveLength(1);
    const picture = pictures[0]!;
    expect(picture.tagName).toBe("IMG");
    expect(picture).toHaveAttribute("src", asset(COVER));
    expect(picture).toHaveAttribute("alt", "");
    expect(picture).toHaveAttribute("decoding", "async");
    const term = Array.from(region.querySelectorAll("dt")).find((dt) => textOf(dt) === "Cover");
    expect(picture.closest("dd")).toBe(term?.nextElementSibling);

    select(CLIP);

    expect(fileGroup(inspector()).rows.map(([label]) => label)).not.toContain("Cover");
    expect(inspector().querySelectorAll(".inspector-cover")).toHaveLength(0);
  });
});

describe("Inspector bounds", () => {
  /** `count` of what `make` makes of 1, 2, 3 … */
  function many<T>(count: number, make: (number: number) => T): T[] {
    return Array.from({ length: count }, (_, index) => make(index + 1));
  }

  const tag = (number: number): Tag => ({ key: `key ${number}`, value: `value ${number}` });

  /** Shows a file with as little known as the model allows, and `known`. */
  function inspectMedia(known: Partial<MediaInfo>) {
    backend.probeFile = () => Promise.resolve({ ...MINIMAL, streams: [], ...known });
    return inspect(CLIP);
  }

  /** The group headings, the lists (as "list") and the texts about more, in document order. */
  function outline(region: HTMLElement) {
    return Array.from(region.querySelectorAll("h3, dl, ol, .inspector-more"), (element) =>
      element.matches("dl, ol") ? "list" : element.textContent,
    );
  }

  /** The paragraphs that say there is more. */
  function mores(region: HTMLElement) {
    return Array.from(region.querySelectorAll(".inspector-more"));
  }

  /** `text` with a long run of "a" as its length, so that a failure can be read: "a×1999 b". */
  function compact(text: string | null | undefined) {
    return text?.replace(/a{100,}/g, (run) => `a×${run.length} `);
  }

  /** The exact text of the `dd` behind the `dt` labelled `label`. */
  function valueOf(region: HTMLElement, label: string) {
    const term = Array.from(region.querySelectorAll("dt")).find(
      (candidate) => candidate.textContent === label,
    );
    if (term === undefined) throw new Error(`there is no row "${label.slice(0, 40)}"`);
    return term.nextElementSibling?.textContent;
  }

  /** What can be more than is shown: how a file gets `count` of it, and what is then read. */
  const LISTS: {
    name: string;
    media: (count: number) => Partial<MediaInfo>;
    /** The items shown, in document order. */
    shown: (region: HTMLElement) => (string | null | undefined)[];
    /** The text of item `number`. */
    item: (number: number) => string;
    /** What the region's outline ends with when there is one item more than is shown. */
    end: string[];
  }[] = [
    {
      name: "tags of the file",
      media: (count) => ({ tags: many(count, tag) }),
      shown: (region) =>
        groups(region)
          .find((each) => each.heading === "Tags")!
          .rows.map(([label]) => label),
      item: (number) => `key ${number}`,
      end: ["Tags", "list", "and 1 more"],
    },
    {
      name: "chapters",
      media: (count) => ({
        chapters: many(count, (number) => ({ start: 0, end: 1, title: `Chapter ${number}` })),
      }),
      shown: (region) =>
        within(region)
          .getAllByRole("listitem")
          .map((item) => item.textContent),
      item: (number) => `0:00 – 0:01 Chapter ${number}`,
      end: ["Chapters", "list", "and 1 more"],
    },
    {
      name: "streams",
      media: (count) => ({
        streams: many(count, (number) => bareStream(number, "subtitle", "subrip")),
      }),
      shown: (region) =>
        groups(region)
          .map((each) => each.heading)
          .filter((heading) => heading.startsWith("Stream ")),
      item: (number) => `Stream ${number}: Subtitle`,
      end: ["Stream 500: Subtitle", "list", "and 1 more"],
    },
    {
      name: "tags of a stream",
      media: (count) => ({
        streams: [{ ...bareStream(0, "subtitle", null), tags: many(count, tag) }],
      }),
      shown: (region) =>
        groups(region)
          .find((each) => each.heading === "Stream 0: Subtitle")!
          // Without "Encrypted", the one row of the stream itself.
          .rows.slice(1)
          .map(([label]) => label),
      item: (number) => `key ${number}`,
      end: ["Stream 0: Subtitle", "list", "and 1 more"],
    },
  ];

  it.each(LISTS)("shows all of 500 $name", async ({ media, shown, item }) => {
    const region = await inspectMedia(media(500));

    expect(shown(region)).toEqual(many(500, item));
    expect(mores(region)).toEqual([]);
  });

  it.each(LISTS)(
    "shows the first 500 of 501 $name and says that there is 1 more",
    async ({ media, shown, item, end }) => {
      const region = await inspectMedia(media(501));

      expect(shown(region)).toEqual(many(500, item));
      expect(outline(region).slice(-3)).toEqual(end);
      expect(mores(region)).toHaveLength(1);
      expect(mores(region)[0]?.tagName).toBe("P");
      expect(mores(region)[0]?.closest("dl, ol")).toBeNull();
    },
  );

  it("counts the tags of each stream for themselves", async () => {
    const region = await inspectMedia({
      streams: [
        { ...bareStream(0, "audio", "opus"), title: "Long", tags: many(502, tag) },
        { ...bareStream(1, "audio", "opus"), title: "Short", tags: many(2, tag) },
      ],
      tags: many(1, tag),
    });

    expect(outline(region)).toEqual([
      "File",
      "list",
      "Stream 0: Audio",
      "list",
      "and 2 more",
      "Stream 1: Audio",
      "list",
      "Tags",
      "list",
    ]);
    const [, long, short] = groups(region);
    // The stream's own rows do not count: Codec, Title and Encrypted.
    expect(long?.rows).toHaveLength(3 + 500);
    expect(long?.rows.slice(0, 3).map(([label]) => label)).toEqual(["Codec", "Title", "Encrypted"]);
    expect(long?.rows.at(-1)).toEqual(["key 500", "value 500"]);
    expect(short?.rows.slice(3)).toEqual([
      ["key 1", "value 1"],
      ["key 2", "value 2"],
    ]);
  });

  it("shows 4 tags of each of 500 streams at most, so that they make no more than 2,000 rows", async () => {
    const region = await inspectMedia({
      streams: many(500, (number) => ({
        ...bareStream(number, "subtitle", null),
        tags: many(12, tag),
      })),
    });

    const first = groups(region).find((each) => each.heading === "Stream 1: Subtitle")!;
    // Without "Encrypted", the one row of the stream itself.
    expect(first.rows.slice(1).map(([label]) => label)).toEqual(["key 1", "key 2", "key 3", "key 4"]);
    expect(mores(region)).toHaveLength(500);
    expect(mores(region)[0]).toHaveTextContent("and 8 more");
  });

  it("writes the number of what is left out in US English", async () => {
    const region = await inspectMedia({ tags: many(1500, tag) });

    expect(mores(region).map((more) => more.textContent)).toEqual(["and 1,000 more"]);
  });

  /** Where a text of any length can come from, and where its exact text is then read. */
  const TEXTS: {
    name: string;
    media: (text: string) => Partial<MediaInfo>;
    read: (region: HTMLElement) => string | null | undefined;
  }[] = [
    {
      name: "a value of the file",
      media: (container) => ({ container }),
      read: (region) => valueOf(region, "Container"),
    },
    {
      name: "a stream's value",
      media: (title) => ({ streams: [{ ...bareStream(0, "audio", "opus"), title }] }),
      read: (region) => valueOf(region, "Title"),
    },
    {
      name: "the value of a file's tag",
      media: (value) => ({ tags: [{ key: "comment", value }] }),
      read: (region) => valueOf(region, "comment"),
    },
    {
      name: "the key of a file's tag",
      media: (key) => ({ tags: [{ key, value: "its value" }] }),
      read: (region) => Array.from(region.querySelectorAll("dt")).at(-1)?.textContent,
    },
    {
      name: "the value of a stream's tag",
      media: (value) => ({
        streams: [{ ...bareStream(0, "audio", "opus"), tags: [{ key: "comment", value }] }],
      }),
      read: (region) => valueOf(region, "comment"),
    },
    {
      name: "the key of a stream's tag",
      media: (key) => ({
        streams: [{ ...bareStream(0, "audio", "opus"), tags: [{ key, value: "its value" }] }],
      }),
      read: (region) => Array.from(region.querySelectorAll("dt")).at(-1)?.textContent,
    },
    {
      name: "a chapter's title",
      media: (title) => ({ chapters: [{ start: 0, end: 1, title }] }),
      read: (region) =>
        within(region)
          .getByRole("listitem")
          .textContent?.replace(/^0:00 – 0:01 /, ""),
    },
  ];

  it.each(TEXTS)("shows $name whole up to 2,000 characters and cut off beyond", async ({ media, read }) => {
    // Ends unlike it begins, so that a cut at the wrong end would show.
    const longest = `${"a".repeat(1999)}b`;
    backend.probeFile = (path) =>
      Promise.resolve({
        ...MINIMAL,
        streams: [],
        ...media(path === CLIP ? longest : `${longest}c`),
      });

    const whole = await inspect(CLIP, [CLIP, MOVIE]);
    expect(compact(read(whole))).toBe("a×1999 b");

    select(MOVIE);
    expect(compact(read(inspector()))).toBe("a×1999 b…");
  });

  // An emoji is two of the 2,000 characters, as JavaScript counts them.
  it.each([
    ["leaves out an emoji that the cut would split", `${"a".repeat(1999)}😀bc`, "a×1999 …"],
    ["keeps an emoji that ends at the cut", `${"a".repeat(1998)}😀bc`, "a×1998 😀…"],
  ])("%s", async (_name, value, expected) => {
    const region = await inspectMedia({ tags: [{ key: "comment", value }] });

    expect(compact(valueOf(region, "comment"))).toBe(expected);
  });

  it("shows 500 of 100,000 tags, and the start of one that is 1 MB long", { timeout: 60_000 }, async () => {
    const tags = [{ key: "lyrics", value: "a".repeat(1024 ** 2) }, ...many(99_999, tag)];

    const region = await inspectMedia({ tags });

    // This file has no streams, and its File group only this one row: all others are tags.
    const terms = Array.from(region.querySelectorAll("dt")).filter(
      (term) => term.textContent !== "Container",
    );
    expect(terms.length).toBe(500);
    expect(compact(valueOf(region, "lyrics"))).toBe("a×2000 …");
    expect(mores(region).map((more) => more.textContent)).toEqual(["and 99,500 more"]);
  });
});

describe("Inspector Media Player", () => {
  const REASON = "Media Player does not play Matroska files.";
  const CANNOT = "The video is copy-protected (DRM) and cannot be converted.";

  /**
   * The text of the part labelled "Media Player": the `dd` of such a `dt`, or what follows such
   * an `h3` up to the next one. `null` when there is no such label.
   */
  function mediaPlayerPart(region: HTMLElement): string | null {
    const label = Array.from(region.querySelectorAll("h3, dt")).find(
      (element) => textOf(element) === "Media Player",
    );
    if (label === undefined) return null;
    if (label.tagName === "DT") return label.nextElementSibling ? textOf(label.nextElementSibling) : "";
    const texts: string[] = [];
    for (
      let next = label.nextElementSibling;
      next !== null && next.tagName !== "H3";
      next = next.nextElementSibling
    ) {
      texts.push(textOf(next));
    }
    return texts.join(" ");
  }

  it("shows the plan's reason for a file that was planned, and why for one that cannot be converted", async () => {
    backend.planExport = (path) =>
      path === MOVIE
        ? Promise.resolve({
            plan: {
              class: "remux",
              reason: REASON,
              streams: [],
              addSilence: false,
              estimate: 1,
              brokenBy: [],
            },
            target: "/Users/me/Movies/Big Buck Bunny (2008) (2).mp4",
          })
        : Promise.reject({ kind: "cannot_convert", message: CANNOT, detail: null });

    const region = await inspect(MOVIE, [MOVIE, CLIP]);

    const none = "(no part labelled Media Player)";
    expect(mediaPlayerPart(region) ?? none).toContain(REASON);

    select(CLIP);

    expect(mediaPlayerPart(inspector()) ?? none).toContain(CANNOT);
    expect(mediaPlayerPart(inspector()) ?? none).not.toContain(REASON);
  });

  it("has no Media Player part while the file's plan has not answered", async () => {
    const region = await inspect(MOVIE);

    // The premise: the file was read.
    expect(within(region).getByRole("heading", { level: 3, name: "File" })).toBeInTheDocument();
    expect(mediaPlayerPart(region)).toBeNull();
  });
});

describe("Inspector details of the rendering", () => {
  it("shows every tag that repeats a key, of the file and of a stream, without a key warning", async () => {
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => undefined);
    onTestFinished(() => consoleError.mockRestore());
    const repeated: MediaInfo = {
      ...MINIMAL,
      streams: [
        {
          ...bareStream(0, "audio", "aac"),
          title: "Commentary",
          // The second key is also a label of the stream's own rows.
          tags: [
            { key: "handler_name", value: "SoundHandler" },
            { key: "handler_name", value: "Core Media Audio" },
            { key: "Title", value: "Kommentar" },
          ],
        },
      ],
      tags: [
        { key: "comment", value: "First" },
        { key: "comment", value: "Second" },
        { key: "comment", value: "First" },
      ],
    };
    backend.probeFile = () => Promise.resolve(repeated);

    const found = groups(await inspect(CLIP));

    expect(found.find((each) => each.heading === "Tags")?.rows).toEqual([
      ["comment", "First"],
      ["comment", "Second"],
      ["comment", "First"],
    ]);
    expect(found.find((each) => each.heading === "Stream 0: Audio")?.rows).toEqual([
      ["Codec", "aac (Advanced Audio Coding)"],
      ["Title", "Commentary"],
      ["Encrypted", "No"],
      ["handler_name", "SoundHandler"],
      ["handler_name", "Core Media Audio"],
      ["Title", "Kommentar"],
    ]);
    expect(consoleError).not.toHaveBeenCalled();
  });

  it("shows a chapter without title as its time span and nothing after it", async () => {
    const region = await inspect(MOVIE);

    // Not `textOf`: that trims, and would hide a trailing space.
    expect(within(region).getAllByRole("listitem").map((item) => item.textContent)).toEqual([
      "0:00 – 5:00 Opening",
      "5:00 – 1:52:10",
    ]);
  });

  it("does not render the selected file again when another file's probe answers", async () => {
    const clip = pending();
    backend.probeFile = (path) => (path === MOVIE ? Promise.resolve(FULL) : clip.promise);
    const region = await inspect(MOVIE, [MOVIE, CLIP]);
    expect(within(region).getByRole("heading", { level: 2 })).toHaveTextContent(
      "Big Buck Bunny (2008).mp4",
    );
    // The premise: the spies see the inspector render the selected file.
    expect(formatSize).toHaveBeenCalledWith(FULL.size);
    expect(formatDuration).toHaveBeenCalledWith(FULL.duration);
    vi.mocked(formatSize).mockClear();
    vi.mocked(formatDuration).mockClear();

    await act(async () => {
      clip.resolve(MINIMAL);
    });
    await settle();

    // The answer arrived and changed the entry list the inspector reads.
    expect(library().entries.find((entry) => entry.path === CLIP)?.status).toBe("ready");
    expect(formatSize).not.toHaveBeenCalled();
    expect(formatDuration).not.toHaveBeenCalled();
    expect(within(inspector()).getByRole("heading", { level: 2 })).toHaveTextContent(
      "Big Buck Bunny (2008).mp4",
    );
  });
});
