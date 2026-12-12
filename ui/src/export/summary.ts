/**
 * The words of the Export view: what a plan does, whether Media Player will play the result, and
 * how long it takes. The plan comes from the backend; nothing here decides anything.
 */
import type { ExportAction, ExportClass, ExportPlan, MediaStream } from "../backend";
import { codecLabel } from "../format";

/** The line at the bottom of the Export view, as a sentence. */
export function summary(plan: ExportPlan): { plays: boolean; text: string } {
  if (plan.brokenBy.length === 0) return { plays: true, text: "Media Player will play this file." };
  const reasons = plan.brokenBy.map((broken) => broken.message).join(" ");
  return { plays: false, text: `Media Player will not play this file. ${reasons}` };
}

const WORK: Record<ExportClass, string> = {
  nothing: "Media Player plays the file as it is; the export is a copy.",
  remux: "Every stream is copied into a new MP4, without loss.",
  audio_transcode: "The video is copied; the audio is converted.",
  full_transcode: "The video is encoded again, which takes longest.",
};

/** What an export of this class does, in a sentence. */
export function workText(work: ExportClass): string {
  return WORK[work];
}

/** Roughly how long the export takes, as a sentence; nothing when that is not known. */
export function estimateText(seconds: number | null): string {
  if (seconds === null) return "";
  if (seconds < 1) return "Under a second.";
  if (seconds < 60) return `About ${Math.round(seconds)} s.`;
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `About ${minutes} min.`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest === 0 ? `About ${hours} h.` : `About ${hours} h ${rest} min.`;
}

const VIDEO_CODECS = { h264: "H.264", hevc: "HEVC" } as const;

/** What happens to `stream`, which the plan's `action` is for. */
export function actionText(action: ExportAction, stream: MediaStream | undefined): string {
  const from = codecLabel(stream?.codec ?? null);
  switch (action.type) {
    case "copy":
      return `${from}, copied without loss`;
    case "encode_video": {
      const details = [
        action.height === null ? null : `${action.height} lines`,
        action.normalColors ? "HDR to normal colours" : null,
      ].filter((detail) => detail !== null);
      const to = `${VIDEO_CODECS[action.codec]}${action.tenBit ? " 10-bit" : ""}`;
      return [`${from} → ${to}`, ...details].join(", ");
    }
    case "encode_audio":
      return `${from} → AAC, ${action.channels} channels, ${action.kbps} kbit/s`;
    case "encode_subtitle":
      return `${from} → text in the file`;
    case "drop":
      return `Left out. ${action.reason}`;
  }
}

/** The families of FFmpeg's video encoders, by the end of their names, and what they run on. */
const HARDWARE: [suffix: string, label: string][] = [
  ["_videotoolbox", "Graphics chip (VideoToolbox)"],
  ["_nvenc", "Graphics card (NVIDIA)"],
  ["_qsv", "Graphics chip (Intel Quick Sync)"],
  ["_amf", "Graphics card (AMD)"],
  ["_vaapi", "Graphics chip (VA-API)"],
];

/** An encoder as the user knows it: what does the work. An unknown one keeps FFmpeg's name. */
export function encoderLabel(encoder: string): string {
  if (encoder === "libx264") return "Processor (x264)";
  if (encoder === "libx265") return "Processor (x265)";
  return HARDWARE.find(([suffix]) => encoder.endsWith(suffix))?.[1] ?? encoder;
}

/** The codec an encoder makes, by its FFmpeg name. */
export function encoderCodec(encoder: string): "h264" | "hevc" {
  return encoder === "libx265" || encoder.startsWith("hevc_") ? "hevc" : "h264";
}
