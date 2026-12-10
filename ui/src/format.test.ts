/**
 * Scenarios and the attributes they check:
 *
 * formatDuration
 * 1. Seconds become m:ss below an hour and h:mm:ss from an hour on: return value.
 * 2. Parts of a second are dropped, never rounded up: return value.
 * 3. An unknown, negative or not-a-number duration is an en dash: return value.
 *
 * codecLabel
 * 4. Known codecs get the name people know them by, every `pcm_*` is "PCM": return value.
 * 5. An unknown codec is its name in capitals; no codec is "Unknown": return value.
 *
 * channelLabel
 * 6. Mono, stereo, 5.1 and 7.1 layouts (with their variants) get a short name; any other layout
 *    is shown as it is: return value.
 * 7. Without a layout the channel count is shown; with neither, nothing: return value.
 *
 * fileName
 * 8. The last part of a path, with / or \ (or both) as separator; a bare name is itself, spaces
 *    and non-ASCII letters included: return value.
 *
 * mainCodecs
 * 9. The main video and the main audio with its channels, joined by " · ": return value.
 * 10. A stream marked default wins over an earlier one, for video and for audio: return value.
 * 11. Cover art is never the main video: return value.
 * 12. Audio only, video only, and neither: return value.
 * 13. Audio without channel information shows its codec alone: return value.
 *
 * mainVideo and mainAudio
 * 14. The first stream of the kind, or the one marked default when there is one: returned stream
 *     (same object).
 * 15. Cover art is never the main video, even marked default, and only cover art is none:
 *     returned stream.
 * 16. No stream of the kind is `undefined`, other kinds are passed over: return value.
 */
import { describe, expect, it } from "vitest";
import type { AudioProps, MediaInfo, MediaStream } from "./backend";
import {
  channelLabel,
  codecLabel,
  fileName,
  formatDuration,
  mainAudio,
  mainCodecs,
  mainVideo,
} from "./format";

describe("formatDuration", () => {
  it.each([
    [0, "0:00"],
    [2, "0:02"],
    [59, "0:59"],
    [60, "1:00"],
    [125.4, "2:05"],
    [600, "10:00"],
    [3599, "59:59"],
    [3600, "1:00:00"],
    [6730, "1:52:10"],
    [36000, "10:00:00"],
  ])("formats %s seconds as %s", (seconds, text) => {
    expect(formatDuration(seconds)).toBe(text);
  });

  it.each([
    [59.999, "0:59"],
    [3599.9, "59:59"],
    [0.5, "0:00"],
  ])("drops the parts of a second of %s", (seconds, text) => {
    expect(formatDuration(seconds)).toBe(text);
  });

  it.each([null, -1, -0.5, Number.NaN])("shows %s as an en dash", (seconds) => {
    expect(formatDuration(seconds)).toBe("–");
  });
});

describe("codecLabel", () => {
  it.each([
    ["h264", "H.264"],
    ["hevc", "HEVC"],
    ["av1", "AV1"],
    ["vp9", "VP9"],
    ["mpeg4", "MPEG-4"],
    ["mpeg2video", "MPEG-2"],
    ["prores", "ProRes"],
    ["aac", "AAC"],
    ["ac3", "AC-3"],
    ["eac3", "E-AC-3"],
    ["dts", "DTS"],
    ["mp3", "MP3"],
    ["mp2", "MP2"],
    ["opus", "Opus"],
    ["flac", "FLAC"],
    ["truehd", "TrueHD"],
    ["pcm_s16le", "PCM"],
    ["pcm_s24be", "PCM"],
    ["pcm_f32le", "PCM"],
  ])("names %s %s", (codec, label) => {
    expect(codecLabel(codec)).toBe(label);
  });

  it.each([
    ["theora", "THEORA"],
    ["dvvideo", "DVVIDEO"],
    ["vorbis", "VORBIS"],
  ])("shows the unknown codec %s in capitals", (codec, label) => {
    expect(codecLabel(codec)).toBe(label);
  });

  it("names a missing codec Unknown", () => {
    expect(codecLabel(null)).toBe("Unknown");
  });
});

function audioProps(channels: number | null, channelLayout: string | null): AudioProps {
  return { channels, channelLayout, sampleRate: 48000 };
}

describe("channelLabel", () => {
  it.each([
    ["mono", 1, "Mono"],
    ["stereo", 2, "Stereo"],
    ["5.1", 6, "5.1"],
    ["5.1(side)", 6, "5.1"],
    ["7.1", 8, "7.1"],
    ["7.1(wide)", 8, "7.1"],
    ["quad", 4, "quad"],
    ["2.1", 3, "2.1"],
    ["6.1(back)", 7, "6.1(back)"],
  ])("shows the layout %s as %s", (layout, channels, label) => {
    expect(channelLabel(audioProps(channels, layout))).toBe(label);
  });

  it("shows the channel count when there is no layout", () => {
    expect(channelLabel(audioProps(6, null))).toBe("6 ch");
  });

  it.each([
    ["no audio properties", null],
    ["neither layout nor channels", audioProps(null, null)],
  ])("shows nothing for %s", (_name, audio) => {
    expect(channelLabel(audio)).toBe("");
  });
});

describe("fileName", () => {
  it.each([
    ["/Users/me/Movies/Film (2020).mkv", "Film (2020).mkv"],
    ["C:\\Videos\\Holiday.mov", "Holiday.mov"],
    ["C:\\Videos/Mixed\\Concert.mp4", "Concert.mp4"],
    ["\\\\server\\share\\Pilot.m4v", "Pilot.m4v"],
    ["/Volumes/Kamera/Ünïcødé 🎬.mp4", "Ünïcødé 🎬.mp4"],
    ["Pilot.m4v", "Pilot.m4v"],
  ])("takes %s to %s", (path, name) => {
    expect(fileName(path)).toBe(name);
  });
});

function stream(index: number, kind: MediaStream["kind"], codec: string | null): MediaStream {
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

function video(index: number, codec: string, coverArt = false): MediaStream {
  return {
    ...stream(index, "video", codec),
    dispositions: coverArt ? ["attached_pic"] : [],
    video: {
      width: coverArt ? 600 : 1920,
      height: coverArt ? 600 : 1080,
      pixelFormat: "yuv420p",
      frameRate: coverArt ? null : { num: 25, den: 1 },
      bitDepth: 8,
      coverArt,
    },
  };
}

function audio(index: number, codec: string, layout: string | null, channels: number | null) {
  return { ...stream(index, "audio", codec), audio: audioProps(channels, layout) };
}

function markedDefault(marked: MediaStream): MediaStream {
  return { ...marked, dispositions: ["default", ...marked.dispositions] };
}

function media(streams: MediaStream[]): MediaInfo {
  return {
    container: "matroska,webm",
    containerName: "Matroska / WebM",
    duration: 6730,
    size: null,
    bitRate: null,
    streams,
    tags: [],
    chapters: [],
    mp4Layout: null,
  };
}

describe("mainCodecs", () => {
  it.each([
    ["HEVC · AC-3 5.1", [video(0, "hevc"), audio(1, "ac3", "5.1(side)", 6)]],
    ["H.264 · AAC Stereo", [video(0, "h264"), audio(1, "aac", "stereo", 2)]],
    ["ProRes · PCM Stereo", [video(0, "prores"), audio(1, "pcm_s24le", "stereo", 2)]],
  ])("shows %s for the main video and audio", (text, streams) => {
    expect(mainCodecs(media(streams))).toBe(text);
  });

  it("prefers a video stream marked default over an earlier one", () => {
    const streams = [video(0, "h264"), markedDefault(video(1, "hevc"))];

    expect(mainCodecs(media(streams))).toBe("HEVC");
  });

  it("prefers an audio stream marked default over an earlier one", () => {
    const streams = [
      video(0, "h264"),
      audio(1, "aac", "stereo", 2),
      markedDefault(audio(2, "ac3", "5.1", 6)),
    ];

    expect(mainCodecs(media(streams))).toBe("H.264 · AC-3 5.1");
  });

  it("never takes cover art for the main video, even when it is marked default", () => {
    const streams = [markedDefault(video(0, "mjpeg", true)), video(1, "h264")];

    expect(mainCodecs(media(streams))).toBe("H.264");
  });

  it.each([
    ["AAC Mono", "audio only", [audio(0, "aac", "mono", 1)]],
    ["AAC Stereo", "audio and cover art", [video(0, "png", true), audio(1, "aac", "stereo", 2)]],
    ["H.264", "video only", [video(0, "h264")]],
    ["No video or audio", "a subtitle only", [stream(0, "subtitle", "subrip")]],
    ["No video or audio", "no streams", []],
  ])("shows %s for %s", (text, _name, streams) => {
    expect(mainCodecs(media(streams))).toBe(text);
  });

  it("shows the audio codec alone when nothing is known about its channels", () => {
    const streams = [video(0, "h264"), audio(1, "aac", null, null)];

    expect(mainCodecs(media(streams))).toBe("H.264 · AAC");
  });
});

describe("mainVideo", () => {
  it("is the first video stream when none is marked default", () => {
    const first = video(1, "h264");
    const streams = [audio(0, "aac", "stereo", 2), first, video(2, "hevc")];

    expect(mainVideo(media(streams))).toBe(first);
  });

  it("is the video stream marked default, also after an earlier one", () => {
    const marked = markedDefault(video(2, "hevc"));
    const streams = [video(0, "h264"), audio(1, "aac", "stereo", 2), marked];

    expect(mainVideo(media(streams))).toBe(marked);
  });

  it("is never cover art, even when it is marked default", () => {
    const film = video(1, "h264");
    const streams = [markedDefault(video(0, "mjpeg", true)), film];

    expect(mainVideo(media(streams))).toBe(film);
  });

  it.each([
    ["cover art only", [markedDefault(video(0, "png", true))]],
    ["audio and subtitles only", [audio(0, "aac", "stereo", 2), stream(1, "subtitle", "subrip")]],
    ["no streams", []],
  ])("is undefined for %s", (_name, streams) => {
    expect(mainVideo(media(streams))).toBeUndefined();
  });
});

describe("mainAudio", () => {
  it("is the first audio stream when none is marked default", () => {
    const first = audio(1, "aac", "stereo", 2);
    const streams = [video(0, "h264"), first, audio(2, "ac3", "5.1", 6)];

    expect(mainAudio(media(streams))).toBe(first);
  });

  it("is the audio stream marked default, also after an earlier one", () => {
    const marked = markedDefault(audio(2, "ac3", "5.1", 6));
    // The video is marked default too: only audio streams count.
    const streams = [markedDefault(video(0, "h264")), audio(1, "aac", "stereo", 2), marked];

    expect(mainAudio(media(streams))).toBe(marked);
  });

  it.each([
    ["video only", [video(0, "h264")]],
    ["video and subtitles only", [video(0, "h264"), stream(1, "subtitle", "subrip")]],
    ["no streams", []],
  ])("is undefined for %s", (_name, streams) => {
    expect(mainAudio(media(streams))).toBeUndefined();
  });
});
