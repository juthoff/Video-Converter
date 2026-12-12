/**
 * Turns values of the media model into what the UI shows: durations, codec names, channel
 * layouts. The model keeps ffprobe's names; the words a person reads are chosen here.
 */
import type { AudioProps, MediaInfo, MediaStream, Rational } from "./backend";

/** Shown where a value is not known. */
const UNKNOWN = "–";

/** Seconds as `m:ss`, or `h:mm:ss` from one hour on. Fractions of a second are dropped. */
export function formatDuration(seconds: number | null): string {
  if (seconds === null || !Number.isFinite(seconds) || seconds < 0) return UNKNOWN;
  const whole = Math.floor(seconds);
  const hours = Math.floor(whole / 3600);
  const minutes = Math.floor((whole % 3600) / 60);
  const two = (value: number) => String(value).padStart(2, "0");
  const tail = two(whole % 60);
  return hours > 0 ? `${hours}:${two(minutes)}:${tail}` : `${minutes}:${tail}`;
}

/** ffprobe codec names and how they are usually written. */
const CODEC_LABELS: Record<string, string> = {
  h264: "H.264",
  hevc: "HEVC",
  av1: "AV1",
  vp9: "VP9",
  mpeg4: "MPEG-4",
  mpeg2video: "MPEG-2",
  prores: "ProRes",
  aac: "AAC",
  ac3: "AC-3",
  eac3: "E-AC-3",
  dts: "DTS",
  mp3: "MP3",
  mp2: "MP2",
  opus: "Opus",
  flac: "FLAC",
  truehd: "TrueHD",
  subrip: "SubRip",
};

/** A codec as people write it. A name not known here is shown in capitals. */
export function codecLabel(codec: string | null): string {
  if (codec === null) return "Unknown";
  // FFmpeg has one PCM codec per sample format (pcm_s16le, pcm_f32be, …).
  if (codec.startsWith("pcm_")) return "PCM";
  return CODEC_LABELS[codec] ?? codec.toUpperCase();
}

/** ffprobe layout names and what they are called. Variants of one layout share a label. */
const LAYOUT_LABELS: Record<string, string> = {
  mono: "Mono",
  stereo: "Stereo",
  "5.1": "5.1",
  "5.1(side)": "5.1",
  "7.1": "7.1",
  "7.1(wide)": "7.1",
};

/** The channels of an audio stream in a word, or nothing when the file does not say. */
export function channelLabel(audio: AudioProps | null): string {
  if (audio === null) return "";
  if (audio.channelLayout !== null) {
    return LAYOUT_LABELS[audio.channelLayout] ?? audio.channelLayout;
  }
  return audio.channels === null ? "" : `${audio.channels} ch`;
}

/** The last part of a path, whichever separator the system uses. */
export function fileName(path: string): string {
  return path.slice(Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1);
}

/** The folder a path lies in, as the path spells it. */
export function folderOf(path: string): string {
  return path.slice(0, path.length - fileName(path).length);
}

/** The stream a player picks among `streams`: the one marked default, else the first. */
function mainOf(streams: MediaStream[]): MediaStream | undefined {
  return streams.find((stream) => stream.dispositions.includes("default")) ?? streams[0];
}

/**
 * The video stream a player shows. Cover art is a video stream for ffprobe and never it.
 * Same rule as `MediaInfo::main_video` in `crates/vc-core/src/media.rs`.
 */
export function mainVideo(media: MediaInfo): MediaStream | undefined {
  return mainOf(
    media.streams.filter((stream) => stream.kind === "video" && stream.video?.coverArt !== true),
  );
}

/** The audio stream a player picks. Same rule as `MediaInfo::main_audio`. */
export function mainAudio(media: MediaInfo): MediaStream | undefined {
  return mainOf(media.streams.filter((stream) => stream.kind === "audio"));
}

/** A file's contents in a few words, for example `HEVC · AC-3 5.1`. */
export function mainCodecs(media: MediaInfo): string {
  const video = mainVideo(media);
  const audio = mainAudio(media);
  const parts: string[] = [];
  if (video !== undefined) parts.push(codecLabel(video.codec));
  if (audio !== undefined) {
    parts.push([codecLabel(audio.codec), channelLabel(audio.audio)].filter(Boolean).join(" "));
  }
  return parts.length > 0 ? parts.join(" · ") : "No video or audio";
}

/** A number that is no usable measure: not known, not finite, or below zero. */
function unusable(value: number | null): value is null {
  // The type says `null` for NaN and negatives too: fit for an early return, not for a branch
  // that goes on with the value.
  return value === null || !Number.isFinite(value) || value < 0;
}

/** Size units in steps of 1024, and how many decimals a value below ten gets in each. */
const SIZE_UNITS = [
  { name: "KB", decimals: 1 },
  { name: "MB", decimals: 1 },
  { name: "GB", decimals: 2 },
  { name: "TB", decimals: 2 },
] as const;

/** Bytes as a size with about three digits, for example `4.50 GB`. */
export function formatSize(bytes: number | null): string {
  if (unusable(bytes)) return UNKNOWN;
  if (bytes < 1024) return `${bytes} B`;
  let value = bytes;
  let text = "";
  for (const { name, decimals } of SIZE_UNITS) {
    value /= 1024;
    const digitsFor = (shown: number) => (shown < 10 ? decimals : shown < 100 ? 1 : 0);
    // Chosen a second time from the rounded value: 9.996 rounds to 10, which takes the digits
    // of 10 ("10.0", not "10.00").
    const digits = digitsFor(Number(value.toFixed(digitsFor(value))));
    const shown = value.toFixed(digits);
    text = `${shown} ${name}`;
    // The last unit takes whatever is left, however large. A value that rounds up to 1024 is
    // shown in the next unit, not as "1024 KB".
    if (Number(shown) < 1024) break;
  }
  return text;
}

/** Bits per second in the unit people quote: `128 kbit/s`, `1.5 Mbit/s`. */
export function formatBitRate(bitsPerSecond: number | null): string {
  if (unusable(bitsPerSecond)) return UNKNOWN;
  // 999.5 and up would round to "1000 bit/s".
  if (bitsPerSecond < 999.5) return `${Math.round(bitsPerSecond)} bit/s`;
  // 999,500 and up would round to "1000 kbit/s".
  if (bitsPerSecond < 999_500) return `${Math.round(bitsPerSecond / 1000)} kbit/s`;
  return `${(bitsPerSecond / 1_000_000).toFixed(1)} Mbit/s`;
}

/** A frame rate with at most three decimals: 24000/1001 is `23.976 fps`. */
export function formatFrameRate(rate: Rational | null): string {
  if (rate === null || unusable(rate.num) || unusable(rate.den) || rate.den === 0) return UNKNOWN;
  return `${Number((rate.num / rate.den).toFixed(3))} fps`;
}

/** Hertz as kilohertz: `48 kHz`, `44.1 kHz`. */
export function formatSampleRate(hertz: number | null): string {
  if (unusable(hertz)) return UNKNOWN;
  return `${Number((hertz / 1000).toFixed(1))} kHz`;
}
