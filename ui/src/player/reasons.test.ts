/**
 * Scenarios and the attributes they check (a pure function; `codecLabel` of `../format` is the
 * real one):
 * 1. Each of the four reasons has its own sentence: return value for audio AC-3, video ProRes,
 *    pixel format `yuv422p10le` and container `matroska,webm`.
 * 2. Audio and video codecs are named as `codecLabel` names them, a codec it does not know in
 *    capitals: return value for `pcm_s16le`, `mpeg4`, `hevc`, `truehd` and `vc1`.
 * 3. Pixel formats and containers are named as ffprobe names them: return value.
 */
import { describe, expect, it } from "vitest";
import type { ProxyReason } from "../backend";
import { proxyReasonText } from "./reasons";

describe("proxyReasonText", () => {
  it.each<[ProxyReason, string]>([
    [{ kind: "audio", value: "ac3" }, "This file's audio (AC-3) cannot be played here directly."],
    [{ kind: "video", value: "prores" }, "This file's video (ProRes) cannot be played here directly."],
    [
      { kind: "pixelFormat", value: "yuv422p10le" },
      "This file's video uses a pixel format (yuv422p10le) that cannot be played here directly.",
    ],
    [
      { kind: "container", value: "matroska,webm" },
      "This file's container (matroska,webm) cannot be played here directly.",
    ],
  ])("says why %j needs a proxy", (reason, text) => {
    expect(proxyReasonText(reason)).toBe(text);
  });

  it.each<[ProxyReason, string]>([
    [{ kind: "audio", value: "pcm_s16le" }, "This file's audio (PCM) cannot be played here directly."],
    [{ kind: "audio", value: "truehd" }, "This file's audio (TrueHD) cannot be played here directly."],
    [{ kind: "video", value: "mpeg4" }, "This file's video (MPEG-4) cannot be played here directly."],
    [{ kind: "video", value: "hevc" }, "This file's video (HEVC) cannot be played here directly."],
    [{ kind: "video", value: "vc1" }, "This file's video (VC1) cannot be played here directly."],
  ])("names the codec of %j as codecLabel does", (reason, text) => {
    expect(proxyReasonText(reason)).toBe(text);
  });

  it.each<[ProxyReason, string]>([
    [
      { kind: "pixelFormat", value: "yuv420p10le" },
      "This file's video uses a pixel format (yuv420p10le) that cannot be played here directly.",
    ],
    [{ kind: "container", value: "avi" }, "This file's container (avi) cannot be played here directly."],
  ])("names %j as ffprobe does", (reason, text) => {
    expect(proxyReasonText(reason)).toBe(text);
  });
});
