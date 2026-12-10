/**
 * Scenarios and the attributes they check (every function's return value):
 *
 * codecDescription
 * 1. Known video, audio, subtitle, picture and data codecs get a plain-language description;
 *    every `pcm_*` is "Uncompressed audio".
 * 2. A codec whose name says it all (av1, vp9), an unknown codec and no codec get null.
 *
 * layoutDescription
 * 3. Mono, stereo, 5.1 and 7.1 (with their variants) get a description.
 * 4. Any other layout and no layout get null.
 *
 * pixelFormatDescription
 * 5. Bit depth and chroma subsampling, with ", full range" for the JPEG (yuvj) formats.
 * 6. A format without a known subsampling is described by its bit depth alone.
 * 7. No pixel format, or neither a known subsampling nor a bit depth, gets null.
 * 8. A known subsampling without a bit depth is described by the subsampling alone, the JPEG
 *    range included.
 * 9. Formats with alpha (yuva…) are described like those without.
 * 10. Semi-planar formats (nv12, nv16, nv24, p010le) are described by bit depth and
 *     subsampling like the yuv ones; grey formats (gray, gray10le) by bit depth and "grayscale".
 *     So are the other semi-planar families (nv21, nv42, p016le, p210le, p216le, p410le,
 *     p416le); without a bit depth, a semi-planar format is its subsampling alone and a grey one
 *     "grayscale".
 *
 * codecTagDescription
 * 11. Known four-character codes get a description, hvc1 and hev1 telling Apple's view apart.
 * 12. An unknown code and no code get null.
 *
 * dispositionLabel
 * 13. Known dispositions get a label.
 * 14. An unknown disposition is its name with spaces for underscores and a capital first letter.
 *
 * languageLabel
 * 15. ISO 639-2 codes get their English name, bibliographic (ger, fre) and terminological
 *     (deu, fra) alike, and "und" is "Undetermined".
 * 16. A code without a name, malformed text and no code get null.
 * 20. A text too long for a language code gets null without being looked up: return value, calls
 *     of `Intl.DisplayNames.of`.
 * 17. Asked again, it gives the same answers.
 * 18. In a freshly loaded module, malformed text after a good code and a good code after
 *     malformed text are both answered as on their own.
 *
 * kindLabel
 * 19. Each stream kind gets a capitalised label.
 */
import { describe, expect, it, vi } from "vitest";
import type { StreamKind, VideoProps } from "../backend";
import {
  codecDescription,
  codecTagDescription,
  dispositionLabel,
  kindLabel,
  languageLabel,
  layoutDescription,
  pixelFormatDescription,
} from "./labels";

describe("codecDescription", () => {
  it.each([
    ["h264", "AVC, the most widely supported video format"],
    ["hevc", "H.265, plays in Media Player when tagged hvc1"],
    ["ac3", "Dolby Digital"],
    ["eac3", "Dolby Digital Plus"],
    ["truehd", "Dolby TrueHD"],
    ["dts", "DTS surround"],
    ["aac", "Advanced Audio Coding"],
    ["mp3", "MPEG audio layer 3"],
    ["mov_text", "MP4 timed text"],
    ["subrip", "SubRip text"],
    ["hdmv_pgs_subtitle", "Blu-ray picture subtitles"],
    ["dvd_subtitle", "DVD picture subtitles"],
    ["mjpeg", "JPEG picture"],
    ["png", "PNG picture"],
    ["bin_data", "Binary data"],
    ["pcm_s16le", "Uncompressed audio"],
    ["pcm_s24be", "Uncompressed audio"],
    ["pcm_f32le", "Uncompressed audio"],
  ])("describes %s as %s", (codec, description) => {
    expect(codecDescription(codec)).toBe(description);
  });

  it.each([["av1"], ["vp9"], ["theora"], ["ttf"], [null]])(
    "has nothing to add to the codec %s",
    (codec) => {
      expect(codecDescription(codec)).toBeNull();
    },
  );
});

describe("layoutDescription", () => {
  it.each([
    ["mono", "Mono"],
    ["stereo", "Stereo"],
    ["5.1", "Surround 5.1"],
    ["5.1(side)", "Surround 5.1"],
    ["7.1", "Surround 7.1"],
    ["7.1(wide)", "Surround 7.1"],
  ])("describes the layout %s as %s", (layout, description) => {
    expect(layoutDescription(layout)).toBe(description);
  });

  it.each([["quad"], ["6.1(back)"], [null]])("has nothing to add to the layout %s", (layout) => {
    expect(layoutDescription(layout)).toBeNull();
  });
});

function videoProps(pixelFormat: string | null, bitDepth: number | null): VideoProps {
  return {
    width: 1920,
    height: 1080,
    pixelFormat,
    frameRate: { num: 25, den: 1 },
    bitDepth,
    coverArt: false,
  };
}

describe("pixelFormatDescription", () => {
  it.each([
    ["yuv420p", 8, "8-bit 4:2:0"],
    ["yuv420p10le", 10, "10-bit 4:2:0"],
    ["yuv422p10le", 10, "10-bit 4:2:2"],
    ["yuv444p", 8, "8-bit 4:4:4"],
    ["yuvj420p", 8, "8-bit 4:2:0, full range"],
  ])("describes %s with bit depth %s as %s", (pixelFormat, bitDepth, description) => {
    expect(pixelFormatDescription(videoProps(pixelFormat, bitDepth))).toBe(description);
  });

  it("describes a format without a known subsampling by its bit depth alone", () => {
    expect(pixelFormatDescription(videoProps("rgb24", 8))).toBe("8-bit");
  });

  it.each([
    ["no pixel format", videoProps(null, 8)],
    ["neither a known subsampling nor a bit depth", videoProps("rgb24", null)],
  ])("has nothing to add for %s", (_name, video) => {
    expect(pixelFormatDescription(video)).toBeNull();
  });

  it.each([
    ["yuv420p", "4:2:0"],
    ["yuv422p10le", "4:2:2"],
    ["yuvj444p", "4:4:4, full range"],
  ])("describes %s without a bit depth as %s", (pixelFormat, description) => {
    expect(pixelFormatDescription(videoProps(pixelFormat, null))).toBe(description);
  });

  it.each([
    ["yuva420p", 8, "8-bit 4:2:0"],
    ["yuva444p10le", 10, "10-bit 4:4:4"],
  ])("describes %s, which has alpha, with bit depth %s as %s", (pixelFormat, bitDepth, text) => {
    expect(pixelFormatDescription(videoProps(pixelFormat, bitDepth))).toBe(text);
  });

  it.each([
    ["nv12", 8, "8-bit 4:2:0"],
    ["nv16", 8, "8-bit 4:2:2"],
    ["nv20le", 10, "10-bit 4:2:2"],
    ["nv24", 8, "8-bit 4:4:4"],
    ["p010le", 10, "10-bit 4:2:0"],
    ["nv21", 8, "8-bit 4:2:0"],
    ["nv42", 8, "8-bit 4:4:4"],
    ["p016le", 16, "16-bit 4:2:0"],
    ["p210le", 10, "10-bit 4:2:2"],
    ["p216le", 16, "16-bit 4:2:2"],
    ["p410le", 10, "10-bit 4:4:4"],
    ["p416le", 16, "16-bit 4:4:4"],
  ])("describes the semi-planar %s with bit depth %s as %s", (pixelFormat, bitDepth, text) => {
    expect(pixelFormatDescription(videoProps(pixelFormat, bitDepth))).toBe(text);
  });

  it.each([
    ["gray", 8, "8-bit grayscale"],
    ["gray10le", 10, "10-bit grayscale"],
  ])("describes the grey %s with bit depth %s as %s", (pixelFormat, bitDepth, text) => {
    expect(pixelFormatDescription(videoProps(pixelFormat, bitDepth))).toBe(text);
  });

  it.each([
    ["nv12", "4:2:0"],
    ["p210le", "4:2:2"],
    ["gray", "grayscale"],
  ])("describes the semi-planar or grey %s without a bit depth as %s", (pixelFormat, description) => {
    expect(pixelFormatDescription(videoProps(pixelFormat, null))).toBe(description);
  });
});

describe("codecTagDescription", () => {
  it.each([
    ["hvc1", "HEVC as Safari expects it"],
    ["hev1", "HEVC with parameter sets in the stream; Safari does not play it"],
    ["avc1", "H.264"],
    ["mp4a", "MPEG-4 audio"],
    ["ac-3", "Dolby Digital"],
    ["ec-3", "Dolby Digital Plus"],
    ["tx3g", "MP4 timed text"],
  ])("describes the tag %s as %s", (tag, description) => {
    expect(codecTagDescription(tag)).toBe(description);
  });

  it.each([["jpeg"], ["[0][0][0][0]"], [null]])("has nothing to add to the tag %s", (tag) => {
    expect(codecTagDescription(tag)).toBeNull();
  });
});

describe("dispositionLabel", () => {
  it.each([
    ["default", "Default"],
    ["forced", "Forced"],
    ["attached_pic", "Cover art"],
    ["hearing_impaired", "For the hard of hearing"],
    ["visual_impaired", "Audio description"],
    ["comment", "Commentary"],
    ["original", "Original language"],
    ["dub", "Dubbed"],
    ["captions", "Captions"],
  ])("labels %s %s", (name, label) => {
    expect(dispositionLabel(name)).toBe(label);
  });

  it.each([
    ["clean_effects", "Clean effects"],
    ["karaoke", "Karaoke"],
    ["timed_thumbnails", "Timed thumbnails"],
  ])("labels the unknown disposition %s %s", (name, label) => {
    expect(dispositionLabel(name)).toBe(label);
  });
});

describe("languageLabel", () => {
  it.each([
    ["eng", "English"],
    ["deu", "German"],
    ["ger", "German"],
    ["fra", "French"],
    ["fre", "French"],
    // Intl alone names it "root" (Node's ICU): the label must not come from there.
    ["und", "Undetermined"],
  ])("names %s %s", (code, label) => {
    expect(languageLabel(code)).toBe(label);
  });

  it.each([
    // Intl answers these with the code itself: it knows no name for them.
    ["a code Intl has no name for", "qqq"],
    ["another code Intl has no name for", "zzz"],
    // Intl throws a RangeError for these.
    ["malformed text", "xx-"],
    ["empty text", ""],
    ["no code", null],
  ])("has nothing to add for %s", (_name, code) => {
    expect(languageLabel(code)).toBeNull();
  });

  it("does not look up a text too long for a language code", () => {
    const lookUp = vi.spyOn(Intl.DisplayNames.prototype, "of");

    // Well-formed: English, with variants.
    expect(languageLabel("en-aaaaa-aaaab-aaaac-aaaad-aaaae-aaaaf-aaaag")).toBeNull();

    expect(lookUp).not.toHaveBeenCalled();
    lookUp.mockRestore();
  });

  it("gives the same answers when asked again", () => {
    const codes = ["eng", "ger", "fra", "und", "qqq", "xx-", null];

    const first = codes.map(languageLabel);
    const second = codes.map(languageLabel);

    expect(first).toEqual(["English", "German", "French", "Undetermined", null, null, null]);
    expect(second).toEqual(first);
  });

  // The names are looked up with an object made on first use and kept. A fresh copy of the
  // module starts without one, so the first code asked for is the one it is made for.

  /** `languageLabel` of a copy of the module loaded anew, with nothing made yet. */
  async function freshLanguageLabel() {
    vi.resetModules();
    const fresh = await import("./labels");
    return fresh.languageLabel;
  }

  it("still names a code after malformed text was asked for first", async () => {
    const label = await freshLanguageLabel();

    expect(label("xx-")).toBeNull();
    expect(label("eng")).toBe("English");
    expect(label("ger")).toBe("German");
  });

  it("still finds nothing for malformed text asked for after a code", async () => {
    const label = await freshLanguageLabel();

    expect(label("eng")).toBe("English");
    expect(label("xx-")).toBeNull();
    expect(label("")).toBeNull();
    expect(label("fre")).toBe("French");
  });
});

describe("kindLabel", () => {
  it.each<[StreamKind, string]>([
    ["video", "Video"],
    ["audio", "Audio"],
    ["subtitle", "Subtitle"],
    ["data", "Data"],
    ["attachment", "Attachment"],
  ])("labels %s %s", (kind, label) => {
    expect(kindLabel(kind)).toBe(label);
  });
});
