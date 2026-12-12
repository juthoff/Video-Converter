/**
 * Scenarios and the attributes they check:
 * 1. A plan nothing breaks says Media Player will play the file; one with broken choices says it
 *    will not and names each choice: `plays`, `text`.
 * 2. Each class of plan says in plain words what is done: return value of `workText`.
 * 3. The estimate reads as seconds, minutes, or hours and minutes, and as nothing when unknown:
 *    return value of `estimateText`.
 * 4. Each action says what happens to the stream, with the source's codec: copy, encoded video
 *    (with 10-bit, tone mapping and height), encoded audio, subtitles as text, left out with the
 *    reason: return value of `actionText`.
 * 5. Encoders read as what does the work, and each has its codec: `encoderLabel`, `encoderCodec`.
 */
import { describe, expect, it } from "vitest";
import type { ExportPlan, MediaStream } from "../backend";
import { actionText, encoderCodec, encoderLabel, estimateText, summary, workText } from "./summary";

const PLAN: ExportPlan = {
  class: "remux",
  streams: [],
  addSilence: false,
  estimate: 3,
  brokenBy: [],
  reason: "Media Player does not play files in this container.",
};

function stream(codec: string, kind: MediaStream["kind"] = "video"): MediaStream {
  return {
    index: 0,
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

describe("summary", () => {
  it("says whether Media Player will play the file, and names what keeps it from playing", () => {
    expect(summary(PLAN)).toEqual({ plays: true, text: "Media Player will play this file." });
    const broken: ExportPlan = {
      ...PLAN,
      brokenBy: [
        { stream: 1, rule: "audio_codec", message: "The main audio track is copied, but Media Player plays AAC only." },
        { stream: 0, rule: null, message: "The video is scaled up." },
      ],
    };

    expect(summary(broken)).toEqual({
      plays: false,
      text:
        "Media Player will not play this file. The main audio track is copied, but Media Player " +
        "plays AAC only. The video is scaled up.",
    });
  });

  it("says what each class of plan does", () => {
    expect(workText("nothing")).toBe("Media Player plays the file as it is; the export is a copy.");
    expect(workText("remux")).toBe("Every stream is copied into a new MP4, without loss.");
    expect(workText("audio_transcode")).toBe("The video is copied; the audio is converted.");
    expect(workText("full_transcode")).toBe("The video is encoded again, which takes longest.");
  });

  it("reads the estimate as seconds, minutes, or hours and minutes", () => {
    expect(estimateText(null)).toBe("");
    expect(estimateText(0)).toBe("Under a second.");
    expect(estimateText(40)).toBe("About 40 s.");
    expect(estimateText(90)).toBe("About 2 min.");
    expect(estimateText(3600)).toBe("About 1 h.");
    expect(estimateText(5400)).toBe("About 1 h 30 min.");
  });

  it("says what happens to each stream", () => {
    expect(actionText({ type: "copy" }, stream("h264"))).toBe("H.264, copied without loss");
    expect(
      actionText(
        { type: "encode_video", codec: "hevc", encoder: "libx265", quality: 65, tenBit: true, normalColors: false, height: 720 },
        stream("prores"),
      ),
    ).toBe("ProRes → HEVC 10-bit, 720 lines");
    expect(
      actionText(
        { type: "encode_video", codec: "h264", encoder: "libx264", quality: 65, tenBit: false, normalColors: true, height: null },
        stream("hevc"),
      ),
    ).toBe("HEVC → H.264, HDR to normal colours");
    expect(actionText({ type: "encode_audio", kbps: 160, channels: 2 }, stream("ac3", "audio"))).toBe(
      "AC-3 → AAC, 2 channels, 160 kbit/s",
    );
    expect(actionText({ type: "encode_subtitle" }, stream("subrip", "subtitle"))).toBe(
      "SubRip → text in the file",
    );
    expect(actionText({ type: "drop", reason: "The subtitles are pictures." }, stream("dvd_subtitle"))).toBe(
      "Left out. The subtitles are pictures.",
    );
  });

  it("names encoders by what does the work", () => {
    expect(encoderLabel("libx264")).toBe("Processor (x264)");
    expect(encoderLabel("libx265")).toBe("Processor (x265)");
    expect(encoderLabel("hevc_videotoolbox")).toBe("Graphics chip (VideoToolbox)");
    expect(encoderLabel("h264_nvenc")).toBe("Graphics card (NVIDIA)");
    expect(encoderLabel("h264_qsv")).toBe("Graphics chip (Intel Quick Sync)");
    expect(encoderLabel("hevc_amf")).toBe("Graphics card (AMD)");
    expect(encoderLabel("h264_vaapi")).toBe("Graphics chip (VA-API)");
    expect(encoderLabel("h264_other")).toBe("h264_other");
    expect(encoderCodec("libx264")).toBe("h264");
    expect(encoderCodec("h264_videotoolbox")).toBe("h264");
    expect(encoderCodec("libx265")).toBe("hevc");
    expect(encoderCodec("hevc_nvenc")).toBe("hevc");
  });
});
