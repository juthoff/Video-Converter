import { memo, type ReactElement, type ReactNode } from "react";
import type { LeftOut, MediaInfo, MediaStream } from "../backend";
import {
  formatBitRate,
  formatDuration,
  formatFrameRate,
  formatSampleRate,
  formatSize,
} from "../format";
import {
  codecDescription,
  codecTagDescription,
  dispositionLabel,
  kindLabel,
  languageLabel,
  layoutDescription,
  pixelFormatDescription,
} from "./labels";
import { type LibraryEntry, useLibrary } from "./LibraryProvider";

/** A technical value with what it means in plain words, when there is something to say. */
function described(value: string | null, description: string | null): string | null {
  if (value === null) return null;
  return description === null ? value : `${value} (${description})`;
}

function yesNo(value: boolean): string {
  return value ? "Yes" : "No";
}

/**
 * How many streams, chapters and tags of one list are shown, and how much of one text. A file
 * can hold far more than anybody reads, and a window that renders it all would freeze. No real
 * file comes near either number.
 */
const MAX_ITEMS = 500;
const MAX_LENGTH = 2000;
/** How many tags of all streams together: each of 500 streams could have 500. */
const MAX_STREAM_TAGS = 2000;

/** Text from the file, cut when it is very long. */
function cut(text: string): string {
  if (text.length <= MAX_LENGTH) return text;
  // A character outside the basic plane is two units long: half of one is not shown.
  return `${text.slice(0, MAX_LENGTH).replace(/[\uD800-\uDBFF]$/, "")}…`;
}

/** Says how many of `count` items are not shown when `max` are. Nothing when all of them are. */
function More({ count, max = MAX_ITEMS }: { count: number; max?: number }) {
  if (count <= max) return null;
  const rest = (count - max).toLocaleString("en-US");
  return <p className="inspector-more">and {rest} more</p>;
}

/** What the backend did not keep of a file that holds very much, as in "2 streams, 1,000 tags". */
function leftOutText({ streams, chapters, tags, texts }: LeftOut): string {
  const count = (number: number, noun: string, before = "") =>
    number === 0
      ? []
      : [`${before}${number.toLocaleString("en-US")} ${noun}${number === 1 ? "" : "s"}`];
  return [
    ...count(streams, "stream"),
    ...count(chapters, "chapter"),
    ...count(tags, "tag"),
    ...count(texts, "text", "part of "),
  ].join(", ");
}

/** A label and its value. `null` is a value the file does not give: the row is left out. */
type Property = [label: string, value: string | ReactElement | null];

// Every value below comes from the file and can hold anything. It is only ever rendered as
// text, never as HTML.
function Properties({ rows }: { rows: Property[] }) {
  return (
    <dl className="inspector-properties">
      {rows.map(
        ([label, value], index) =>
          value !== null && (
            // Not the label: tags of a file may repeat a key, and one can be very long.
            <div key={index}>
              <dt>{cut(label)}</dt>
              <dd>{typeof value === "string" ? cut(value) : value}</dd>
            </div>
          ),
      )}
    </dl>
  );
}

function Group({ heading, children }: { heading: string; children: ReactNode }) {
  return (
    <>
      <h3>{heading}</h3>
      {children}
    </>
  );
}

function fileRows(media: MediaInfo): Property[] {
  return [
    // The other way round than below: the readable name leads and ffprobe's list of names
    // follows. Without a readable name the list stands alone.
    ["Container", described(media.containerName, media.container) ?? media.container],
    // Asked for `null` first, here and below: the formatters answer "–" for it, and a value the
    // file does not give gets no row.
    ["Duration", media.duration === null ? null : formatDuration(media.duration)],
    ["Size", media.size === null ? null : formatSize(media.size)],
    ["Bit rate", media.bitRate === null ? null : formatBitRate(media.bitRate)],
    ["Fast start", media.mp4Layout === null ? null : yesNo(media.mp4Layout.faststart)],
    ["Fragmented", media.mp4Layout === null ? null : yesNo(media.mp4Layout.fragmented)],
    ["Left out", media.leftOut === undefined ? null : leftOutText(media.leftOut)],
  ];
}

function tagRows(tags: MediaInfo["tags"], max: number): Property[] {
  return tags.slice(0, max).map((tag) => [tag.key, tag.value]);
}

function streamRows(stream: MediaStream, maxTags: number): Property[] {
  const { video, audio } = stream;
  const flags = stream.dispositions.map(dispositionLabel).join(", ");
  const rows: Property[] = [
    ["Codec", described(stream.codec, codecDescription(stream.codec))],
    ["Profile", stream.profile],
    ["Codec tag", described(stream.codecTag, codecTagDescription(stream.codecTag))],
    ["Language", described(stream.language, languageLabel(stream.language))],
    ["Title", stream.title],
    ["Duration", stream.duration === null ? null : formatDuration(stream.duration)],
    ["Bit rate", stream.bitRate === null ? null : formatBitRate(stream.bitRate)],
    ["Flags", flags === "" ? null : flags],
    ["Encrypted", yesNo(stream.encrypted)],
  ];
  if (video !== null) {
    rows.push(
      ["Picture size", `${video.width} × ${video.height}`],
      ["Pixel format", described(video.pixelFormat, pixelFormatDescription(video))],
      ["Bit depth", video.bitDepth === null ? null : `${video.bitDepth}-bit`],
      ["Frame rate", video.frameRate === null ? null : formatFrameRate(video.frameRate)],
      ["Cover art", yesNo(video.coverArt)],
    );
  }
  if (audio !== null) {
    rows.push(
      ["Channels", audio.channels === null ? null : String(audio.channels)],
      ["Channel layout", described(audio.channelLayout, layoutDescription(audio.channelLayout))],
      ["Sample rate", audio.sampleRate === null ? null : formatSampleRate(audio.sampleRate)],
    );
  }
  return [...rows, ...tagRows(stream.tags, maxTags)];
}

/**
 * The cover picture that lies beside the file. A cover inside the file is one of its streams
 * and shown there, marked "Cover art".
 */
function Cover({ cover }: { cover: NonNullable<LibraryEntry["cover"]> }) {
  return (
    <>
      {/* The name comes from the folder and is only ever rendered as text. */}
      {cover.name}, beside the file
      {/* Decoration: the words before it say what this is. */}
      <img className="inspector-cover" src={cover.url} alt="" decoding="async" />
    </>
  );
}

/** Everything the media model holds about a file. A new field of the model gets a row here. */
function Contents({ media, cover }: { media: MediaInfo; cover: LibraryEntry["cover"] }) {
  const streams = media.streams.slice(0, MAX_ITEMS);
  const maxStreamTags = Math.min(MAX_ITEMS, Math.floor(MAX_STREAM_TAGS / streams.length));
  return (
    <>
      <Group heading="File">
        <Properties rows={[...fileRows(media), ["Cover", cover && <Cover cover={cover} />]]} />
      </Group>
      {streams.map((stream) => (
        <Group key={stream.index} heading={`Stream ${stream.index}: ${kindLabel(stream.kind)}`}>
          <Properties rows={streamRows(stream, maxStreamTags)} />
          <More count={stream.tags.length} max={maxStreamTags} />
        </Group>
      ))}
      <More count={media.streams.length} />
      {media.tags.length > 0 && (
        <Group heading="Tags">
          <Properties rows={tagRows(media.tags, MAX_ITEMS)} />
          <More count={media.tags.length} />
        </Group>
      )}
      {media.chapters.length > 0 && (
        <Group heading="Chapters">
          <ol className="inspector-chapters">
            {media.chapters.slice(0, MAX_ITEMS).map((chapter, index) => (
              <li key={index}>
                {formatDuration(chapter.start)} – {formatDuration(chapter.end)}
                {chapter.title !== null && ` ${cut(chapter.title)}`}
              </li>
            ))}
          </ol>
          <More count={media.chapters.length} />
        </Group>
      )}
    </>
  );
}

// Memoised: every answer for another file changes the entry list, and the selected file can
// hold thousands of tags. An entry that did not change keeps its object, so it is not redrawn.
const Selected = memo(function Selected({ entry }: { entry: LibraryEntry }) {
  return (
    <>
      <h2>{entry.name}</h2>
      <p className="inspector-path">{entry.path}</p>
      {entry.status === "probing" && <p>Reading…</p>}
      {entry.error !== null && (
        <>
          <p>{entry.error.message}</p>
          {entry.error.detail !== null && <pre className="error-detail">{entry.error.detail}</pre>}
        </>
      )}
      {entry.assessment !== null && (
        <Group heading="Media Player">
          <p>
            {"cannot" in entry.assessment ? entry.assessment.cannot : entry.assessment.reason}
          </p>
        </Group>
      )}
      {entry.media !== null && <Contents media={entry.media} cover={entry.cover} />}
      {entry.thumbnails !== null && entry.thumbnails.strip.length > 0 && (
        <Group heading="Frames">
          {/* Decoration: the frames carry nothing a reader of the rows above would miss. */}
          <div className="inspector-strip">
            {entry.thumbnails.strip.map((frame) => (
              <img key={frame} src={frame} alt="" decoding="async" />
            ))}
          </div>
        </Group>
      )}
    </>
  );
});

/** Shows what the selected file of the library contains: every stream, tag and chapter. */
export function Inspector() {
  const { entries, selected } = useLibrary();
  const entry = entries.find((candidate) => candidate.path === selected);
  return (
    <section className="inspector" aria-label="Inspector">
      {entry === undefined ? (
        <p className="placeholder">Select a file to see what it contains.</p>
      ) : (
        <Selected entry={entry} />
      )}
    </section>
  );
}
