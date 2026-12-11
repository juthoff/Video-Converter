/**
 * Plain-language words for the technical values of the media model. The inspector shows the
 * value as ffprobe names it, and next to it what these functions say. `null` means there is
 * nothing to add: the value is shown alone.
 */
import type { StreamKind, VideoProps } from "../backend";

/** Looks `key` up in a table of labels. A `Map`, so that a name like `constructor` finds nothing. */
function lookup(table: ReadonlyMap<string, string>, key: string | null): string | null {
  return key === null ? null : (table.get(key) ?? null);
}

const CODECS: ReadonlyMap<string, string> = new Map([
  ["h264", "AVC, the most widely supported video format"],
  // The wording follows "Video" in `docs/media-player-compatibility.md`; change the two together.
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
]);

/** What a codec is, where its ffprobe name does not already say it. */
export function codecDescription(codec: string | null): string | null {
  // FFmpeg has one PCM codec per sample format (pcm_s16le, pcm_f32be, …).
  if (codec?.startsWith("pcm_")) return "Uncompressed audio";
  return lookup(CODECS, codec);
}

const LAYOUTS: ReadonlyMap<string, string> = new Map([
  ["mono", "Mono"],
  ["stereo", "Stereo"],
  ["5.1", "Surround 5.1"],
  ["5.1(side)", "Surround 5.1"],
  ["7.1", "Surround 7.1"],
  ["7.1(wide)", "Surround 7.1"],
]);

/** What a channel layout is called. */
export function layoutDescription(layout: string | null): string | null {
  return lookup(LAYOUTS, layout);
}

/** The digits in a pixel format's name that give its colour subsampling. */
const SUBSAMPLINGS: ReadonlyMap<string, string> = new Map([
  ["420", "4:2:0"],
  ["422", "4:2:2"],
  ["444", "4:4:4"],
]);

/**
 * The subsampling digits of the semi-planar formats, by the start of their name: nv12, nv21,
 * nv16, nv20, nv24, nv42, and the high-bit-depth p010, p016, p210, p216, p410, p416.
 */
const SEMI_PLANAR: ReadonlyMap<string, string> = new Map([
  // INVARIANT: the keys are what the pattern in `pixelFormatDescription` takes from the name,
  // four characters of an `nv` format and two of a `p` one; change the two together.
  ["nv12", "420"],
  ["nv21", "420"],
  ["nv16", "422"],
  // FFmpeg's name for nv16 with 10 bits (nv20le, nv20be); the digits are no layout of their own.
  ["nv20", "422"],
  ["nv24", "444"],
  ["nv42", "444"],
  // In pXYY the X alone gives the subsampling (0, 2, 4); YY is the bit depth, as in p010, p216.
  ["p0", "420"],
  ["p2", "422"],
  ["p4", "444"],
]);

/** A pixel format in the terms people compare: bit depth and colour subsampling. */
export function pixelFormatDescription(video: VideoProps): string | null {
  const format = video.pixelFormat;
  if (format === null) return null;
  // yuv420p, yuvj420p, yuva444p10le: after an optional `a` (alpha) and `j` (JPEG range) come
  // the subsampling digits. The semi-planar formats do not spell them out, and rgb24 has none.
  const digits =
    /^yuva?j?(\d{3})p/.exec(format)?.[1] ??
    lookup(SEMI_PLANAR, /^(nv\d\d|p\d)/.exec(format)?.[1] ?? null);
  const layout = format.startsWith("gray") ? "grayscale" : lookup(SUBSAMPLINGS, digits);
  const words = [video.bitDepth === null ? null : `${video.bitDepth}-bit`, layout].filter(
    (word) => word !== null,
  );
  if (words.length === 0) return null;
  // The `yuvj` formats are the same layouts with the full value range of JPEG.
  return words.join(" ") + (format.startsWith("yuvj") ? ", full range" : "");
}

const CODEC_TAGS: ReadonlyMap<string, string> = new Map([
  // See "Video" in `docs/media-player-compatibility.md`.
  ["hvc1", "HEVC as Safari expects it"],
  ["hev1", "HEVC with parameter sets in the stream; Safari does not play it"],
  ["avc1", "H.264"],
  ["mp4a", "MPEG-4 audio"],
  ["ac-3", "Dolby Digital"],
  ["ec-3", "Dolby Digital Plus"],
  ["tx3g", "MP4 timed text"],
]);

/** What the container's four-character code for a codec means. */
export function codecTagDescription(tag: string | null): string | null {
  return lookup(CODEC_TAGS, tag);
}

const DISPOSITIONS: ReadonlyMap<string, string> = new Map([
  ["default", "Default"],
  ["forced", "Forced"],
  ["attached_pic", "Cover art"],
  ["hearing_impaired", "For the hard of hearing"],
  ["visual_impaired", "Audio description"],
  ["comment", "Commentary"],
  ["original", "Original language"],
  ["dub", "Dubbed"],
  ["captions", "Captions"],
]);

/** A disposition as words. One not known here is shown as its name, made readable. */
export function dispositionLabel(name: string): string {
  const known = DISPOSITIONS.get(name);
  if (known !== undefined) return known;
  const words = name.replaceAll("_", " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/**
 * ISO 639-2 has two codes for some languages. Files carry either; `Intl` is only sure to know
 * the second of each pair.
 */
const BIBLIOGRAPHIC_CODES: ReadonlyMap<string, string> = new Map([
  // All twenty pairs of the standard: the list is complete.
  ["ger", "deu"],
  ["fre", "fra"],
  ["dut", "nld"],
  ["gre", "ell"],
  ["chi", "zho"],
  ["cze", "ces"],
  ["ice", "isl"],
  ["rum", "ron"],
  ["slo", "slk"],
  ["per", "fas"],
  ["wel", "cym"],
  ["baq", "eus"],
  ["arm", "hye"],
  ["geo", "kat"],
  ["mac", "mkd"],
  ["may", "msa"],
  ["bur", "mya"],
  ["tib", "bod"],
  ["alb", "sqi"],
  ["mao", "mri"],
]);

/** Made on first use and kept: building one is far dearer than asking it. */
let languageNames: Intl.DisplayNames | undefined;

/** The English name of a language code as files carry it, for example `eng`. */
export function languageLabel(code: string | null): string | null {
  // Longer than any real one (RFC 5646, 4.4.1). It comes from the file, and looking up a very
  // long one can take so long that the window freezes.
  if (code === null || code.length > 35) return null;
  // `Intl` answers "root" for it.
  if (code === "und") return "Undetermined";
  const known = BIBLIOGRAPHIC_CODES.get(code) ?? code;
  try {
    languageNames ??= new Intl.DisplayNames(["en"], { type: "language", fallback: "none" });
    const name = languageNames.of(known);
    // Some engines answer an unknown code with the code itself.
    return name === undefined || name === known ? null : name;
  } catch {
    // Text that is no language code at all. It comes from the file, so it can be anything.
    return null;
  }
}

const KINDS: Record<StreamKind, string> = {
  video: "Video",
  audio: "Audio",
  subtitle: "Subtitle",
  data: "Data",
  attachment: "Attachment",
};

/** A stream kind as a word. */
export function kindLabel(kind: StreamKind): string {
  return KINDS[kind];
}
