/**
 * Turns values of the media model into what the UI shows: durations, codec names, channel
 * layouts. The model keeps ffprobe's names; the words a person reads are chosen here.
 */
import type { AudioProps, MediaInfo, MediaStream } from "./backend";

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
