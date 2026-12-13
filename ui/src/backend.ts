/**
 * The only module that talks to the Rust backend. Every Tauri command gets one typed function
 * here, so components never call `invoke` with a bare string.
 */
import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";

/** Mirrors `ErrorKind` in `crates/vc-core/src/error.rs`. */
export type ErrorKind =
  | "invalid_argument"
  | "io"
  | "internal"
  | "ffmpeg_not_found"
  | "ffmpeg_too_old"
  | "ffmpeg_missing_encoder"
  | "ffmpeg_unusable"
  | "media_unreadable"
  | "media_timed_out"
  | "cannot_convert"
  | "ffmpeg_failed"
  | "export_check_failed";

/**
 * What every function of this module rejects with. Mirrors `CommandError` in
 * `src-tauri/src/error.rs`.
 */
export interface BackendError {
  /** An `ErrorKind`. Typed as `string` because an older UI may meet a kind it does not know. */
  kind: string;
  /** One or two sentences for the user. */
  message: string;
  /** Technical text for diagnosis, shown on request. */
  detail: string | null;
}

function internalError(message: string): BackendError {
  return { kind: "internal" satisfies ErrorKind, message, detail: null };
}

/**
 * Turns whatever a failed `invoke` threw into a `BackendError`. Commands reject with one
 * already; Tauri itself rejects with a string (unknown command, bad arguments), and outside
 * Tauri `invoke` throws an `Error`.
 */
export function toBackendError(error: unknown): BackendError {
  if (typeof error === "string") return internalError(error);
  if (error instanceof Error) return internalError(error.message);
  if (typeof error === "object" && error !== null) {
    const { kind, message, detail } = error as Record<string, unknown>;
    if (typeof kind === "string" && typeof message === "string") {
      return { kind, message, detail: typeof detail === "string" ? detail : null };
    }
  }
  return internalError("Something went wrong inside the app.");
}

/**
 * Whether the UI runs inside the app. In a plain browser (`npm run dev`) there is no backend and
 * every command would fail, so callers skip them.
 */
export function hasBackend(): boolean {
  return isTauri();
}

/** Runs `work` and throws whatever goes wrong in it as a `BackendError`. */
async function asBackend<T>(work: () => Promise<T>): Promise<T> {
  try {
    // INVARIANT: the Tauri function is called in here, not by the caller: outside the app it
    // throws at once instead of rejecting, and only a throw in here becomes a rejection.
    return await work();
  } catch (error) {
    throw toBackendError(error);
  }
}

function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  return asBackend(() => invoke<T>(command, args));
}

/** Mirrors `AppInfo` in `src-tauri/src/lib.rs`. */
export interface AppInfo {
  name: string;
  version: string;
}

export function getAppInfo(): Promise<AppInfo> {
  return call<AppInfo>("app_info");
}

/** One of the two FFmpeg programs. Mirrors `ToolInfo` in `src-tauri/src/lib.rs`. */
export interface ToolInfo {
  path: string;
  /** As the program prints it, for example `9.1` or `N-118193-gabc1234`. */
  version: string;
}

/** The FFmpeg the app uses. Mirrors `FfmpegStatus` in `src-tauri/src/lib.rs`. */
export interface FfmpegStatus {
  /** Where it was found: shipped with the app, the folder from the settings, or `PATH`. */
  source: "bundled" | "settings" | "path";
  ffmpeg: ToolInfo;
  ffprobe: ToolInfo;
}

/**
 * Finds FFmpeg and checks it. Rejects with one of the `ffmpeg_*` kinds when there is none the
 * app can use; the message says how to fix that.
 */
export function getFfmpegStatus(): Promise<FfmpegStatus> {
  return call<FfmpegStatus>("ffmpeg_status");
}

/** Mirrors `Settings` in `crates/vc-core/src/settings.rs`. `null` means "not set". */
export interface Settings {
  /** The format version. The backend sets it; send back what you got. */
  version: number;
  /**
   * The folder that holds ffmpeg and ffprobe. Not set: the app searches for them. A build that
   * carries its own FFmpeg ignores it; `FfmpegStatus.source` says which copy is in use.
   */
  ffmpegDir: string | null;
  /**
   * The default folder for exports. Not set: next to the source file. `updateSettings` keeps or
   * clears it but cannot name another; `pickOutputFolder` does that.
   */
  outputDir: string | null;
  /** An FFmpeg encoder name such as `h264_videotoolbox`. Not set: the app chooses. */
  preferredVideoEncoder: string | null;
  /** How large the cache may grow, in megabytes. */
  cacheLimitMb: number;
}

export function getSettings(): Promise<Settings> {
  return call<Settings>("get_settings");
}

/**
 * Checks and saves the settings. Resolves with what was stored, which can differ from what was
 * sent (text is trimmed, empty text becomes `null`). Rejects with `invalid_argument` and a
 * message naming the field when a value is not acceptable.
 *
 * Send every field, and `cacheLimitMb` as a whole number that is not negative: anything else
 * does not reach the check and rejects with the kind `internal` and no usable message.
 */
export function updateSettings(settings: Settings): Promise<Settings> {
  return call<Settings>("update_settings", { settings });
}

/** One tag of a container or stream. Mirrors `Tag` in `crates/vc-core/src/media.rs`. */
export interface Tag {
  key: string;
  value: string;
}

/** Mirrors `StreamKind` in `crates/vc-core/src/media.rs`. */
export type StreamKind = "video" | "audio" | "subtitle" | "data" | "attachment";

/** A fraction, as FFmpeg writes frame rates. Mirrors `Rational` in `crates/vc-core/src/media.rs`. */
export interface Rational {
  num: number;
  den: number;
}

/** Mirrors `VideoProps` in `crates/vc-core/src/media.rs`. */
export interface VideoProps {
  width: number;
  height: number;
  /** ffprobe's pixel format name, for example `yuv420p10le`. */
  pixelFormat: string | null;
  frameRate: Rational | null;
  /** Bits per colour component. */
  bitDepth: number | null;
  /** The stream is a cover picture, not video to play. */
  coverArt: boolean;
}

/** Mirrors `AudioProps` in `crates/vc-core/src/media.rs`. */
export interface AudioProps {
  channels: number | null;
  /** ffprobe's layout name, for example `stereo` or `5.1(side)`. */
  channelLayout: string | null;
  /** In hertz. */
  sampleRate: number | null;
}

/**
 * One stream of a file. Mirrors `Stream` in `crates/vc-core/src/media.rs`; named `MediaStream`
 * here because `Stream` would read as the browser's.
 */
export interface MediaStream {
  index: number;
  kind: StreamKind;
  /** ffprobe's codec name, for example `h264`. */
  codec: string | null;
  profile: string | null;
  /** The four-character code the container stores for the codec, for example `hvc1`. */
  codecTag: string | null;
  language: string | null;
  title: string | null;
  /** In seconds. */
  duration: number | null;
  /** In bits per second. */
  bitRate: number | null;
  /** The dispositions that are set, by ffprobe's names, for example `default`. */
  dispositions: string[];
  tags: Tag[];
  encrypted: boolean;
  /** Set for video streams only. */
  video: VideoProps | null;
  /** Set for audio streams only. */
  audio: AudioProps | null;
}

/** A named section of the timeline, in seconds. Mirrors `Chapter` in `crates/vc-core/src/media.rs`. */
export interface Chapter {
  start: number;
  end: number;
  title: string | null;
}

/** Mirrors `Mp4Layout` in `crates/vc-core/src/media.rs`. */
export interface Mp4Layout {
  /** The index comes before the media data. */
  faststart: boolean;
  fragmented: boolean;
}

/** Everything the app knows about one media file. Mirrors `MediaInfo` in `crates/vc-core/src/media.rs`. */
export interface MediaInfo {
  /** ffprobe's format name, a list such as `mov,mp4,m4a,3gp,3g2,mj2`. */
  container: string;
  containerName: string | null;
  /** In seconds. */
  duration: number | null;
  /** In bytes. */
  size: number | null;
  /** In bits per second. */
  bitRate: number | null;
  streams: MediaStream[];
  tags: Tag[];
  chapters: Chapter[];
  /** For MP4-family files only. */
  mp4Layout: Mp4Layout | null;
  /** What the file holds beyond what is here. Not there for a normal file. */
  leftOut?: LeftOut;
}

/** How much of a file is not in its `MediaInfo`. Mirrors `LeftOut` in `crates/vc-core/src/media.rs`. */
export interface LeftOut {
  streams: number;
  chapters: number;
  /** Of the container and of the streams that are kept. */
  tags: number;
  /** The texts that are kept in part. */
  texts: number;
}

/** Mirrors `Expanded` in `src-tauri/src/import.rs`. */
export interface ExpandedPaths {
  files: string[];
  /**
   * Why files are missing from `files`, if any are: more were found than one call returns
   * ("files"; the ones returned are the first), the search looked at as many directory
   * entries as it may and stopped ("entries"), the user stopped it ("stopped"), or it took
   * longer than it may ("timed_out"). All but "files" mean the search is incomplete.
   */
  leftOut: "files" | "entries" | "stopped" | "timed_out" | null;
  /** A folder below the depth limit was not searched. */
  skippedDeep: boolean;
  /** The most files one call returns. */
  maxFiles: number;
  /** How many folder levels below a given folder are searched. */
  maxDepth: number;
  /** How many folders could not be read to their end. */
  unreadable: number;
}

/** What an import did not take in, and the limits that say why. */
export type ImportLimits = Omit<ExpandedPaths, "files">;

/**
 * Turns the files and folders the user dropped or picked into the files to read. Folders are
 * searched for video files; a file given by itself is kept whatever it is. `search` is a new id
 * for this search, with which `stopSearch` stops it.
 */
export function expandPaths(paths: string[], search: number): Promise<ExpandedPaths> {
  return call<ExpandedPaths>("expand_paths", { paths, search });
}

/** Stops the search with this id. Its `expandPaths` then resolves with what it found. */
export function stopSearch(search: number): Promise<void> {
  return call<void>("stop_search", { search });
}

/**
 * Reads what a file holds. Rejects with `media_unreadable` when it is no media, which is an
 * outcome to show next to the file, not an error of the app.
 */
export function probeFile(path: string): Promise<MediaInfo> {
  return call<MediaInfo>("probe_file", { path });
}

/**
 * Lets the user choose files with the system dialog. Resolves with none when they cancel.
 *
 * The backend opens the dialog, so that it knows the answer is the user's: the commands that
 * take a path take only what was picked here or dropped on the window.
 */
export function pickFiles(): Promise<string[]> {
  return call<string[]>("pick_files");
}

/** Lets the user choose folders, as `pickFiles` does files. */
export function pickFolders(): Promise<string[]> {
  return call<string[]>("pick_folders");
}

/** What happens while the user drags files over the window. */
export type DropEvent = { type: "enter" } | { type: "leave" } | { type: "drop"; paths: string[] };

/**
 * Calls `handler` when files are dragged into the window, out of it, or dropped on it.
 * Resolves with the function that ends the subscription.
 */
export function onFilesDropped(handler: (event: DropEvent) => void): Promise<() => void> {
  // Needs the window's `dragDropEnabled` in `src-tauri/tauri.conf.json`, which is on when
  // not set. Switched off there, these events never arrive.
  return asBackend(() =>
    getCurrentWebview().onDragDropEvent(({ payload }) => {
      // "over" arrives for every mouse movement and says nothing new.
      if (payload.type === "enter") handler({ type: "enter" });
      else if (payload.type === "leave") handler({ type: "leave" });
      else if (payload.type === "drop") handler({ type: "drop", paths: payload.paths });
    }),
  );
}

/** The small pictures that stand for a file, as URLs an `<img>` can load. */
export interface Thumbnails {
  /** One frame from a little into the video. */
  poster: string;
  /** Frames spread over the length of the video, in order. */
  strip: string[];
}

/**
 * The URL under which the webview can load the file at `path`, through the app's own `media`
 * scheme. Only the cache's pictures and proxies and the files the backend let in are served
 * (`src-tauri/src/media_scheme.rs`).
 */
export function assetUrl(path: string): string {
  return convertFileSrc(path, "media");
}

/**
 * Asks for the thumbnails of the file at `path`. `duration` is its length in seconds, as the
 * probe reported it. Resolves at once; the pictures arrive through `onThumbnails`.
 */
export function requestThumbnails(path: string, duration: number | null): Promise<void> {
  return call<void>("request_thumbnails", { path, duration });
}

/** Says that the thumbnails of the file at `path` are no longer wanted. No event follows. */
export function cancelThumbnails(path: string): Promise<void> {
  return call<void>("cancel_thumbnails", { path });
}

/**
 * Looks for a cover picture beside the file at `path`: a file named `cover` with a picture's
 * ending in the same folder. Resolves with its path, for `assetUrl`, or `null` when there is
 * none. A cover inside the file is a stream of its `MediaInfo` and not found here.
 */
export function findCover(path: string): Promise<string | null> {
  return call<string | null>("find_cover", { path });
}

/**
 * Makes a small copy of the cover picture beside the file at `path`, for a row of the Library.
 * Resolves with the copy's path, for `assetUrl`, or `null` when there is no cover or it is no
 * picture. The answer waits for its turn among the thumbnails, which may take a while.
 */
export function smallCover(path: string): Promise<string | null> {
  return call<string | null>("small_cover", { path });
}

/** The answer to `requestThumbnails`, for the file at `path`. */
export type ThumbnailEvent =
  | { type: "ready"; path: string; thumbnails: Thumbnails }
  | { type: "failed"; path: string; error: BackendError };

/** Mirrors `ThumbnailsReady` in `src-tauri/src/thumbnails.rs`. The pictures are file paths. */
interface ThumbnailsReadyPayload {
  path: string;
  poster: string;
  strip: string[];
}

/** Mirrors `ThumbnailsFailed` in `src-tauri/src/thumbnails.rs`. */
interface ThumbnailsFailedPayload {
  path: string;
  error: unknown;
}

/**
 * Calls `handler` when thumbnails are ready or could not be made. Resolves with the function
 * that ends the subscription.
 */
export async function onThumbnails(handler: (event: ThumbnailEvent) => void): Promise<() => void> {
  let stopReady: (() => void) | undefined;
  try {
    // The event names are `READY_EVENT` and `FAILED_EVENT` in `src-tauri/src/thumbnails.rs`.
    stopReady = await listen<ThumbnailsReadyPayload>("thumbnails://ready", ({ payload }) => {
      handler({
        type: "ready",
        path: payload.path,
        thumbnails: { poster: assetUrl(payload.poster), strip: payload.strip.map(assetUrl) },
      });
    });
    const stopFailed = await listen<ThumbnailsFailedPayload>(
      "thumbnails://failed",
      ({ payload }) => {
        handler({ type: "failed", path: payload.path, error: toBackendError(payload.error) });
      },
    );
    const stop = stopReady;
    return () => {
      stop();
      stopFailed();
    };
  } catch (error) {
    // Half a subscription is none: nobody would ever end the first one.
    stopReady?.();
    throw toBackendError(error);
  }
}

/**
 * Asks for the keyframes of the file at `path`: the times, in seconds of the file, where a cut
 * can start without encoding. Resolves at once; the times arrive through `onKeyframes`.
 */
export function requestKeyframes(path: string): Promise<void> {
  return call<void>("request_keyframes", { path });
}

/** Says that the keyframes of the file at `path` are no longer wanted. No event follows. */
export function cancelKeyframes(path: string): Promise<void> {
  return call<void>("cancel_keyframes", { path });
}

/** The answer to `requestKeyframes`, for the file at `path`. `times` are sorted. */
export type KeyframeEvent =
  | { type: "ready"; path: string; times: number[] }
  | { type: "failed"; path: string; error: BackendError };

/** Mirrors `KeyframesReady` in `src-tauri/src/keyframes.rs`. */
interface KeyframesReadyPayload {
  path: string;
  times: number[];
}

/** Mirrors `KeyframesFailed` in `src-tauri/src/keyframes.rs`. */
interface KeyframesFailedPayload {
  path: string;
  error: unknown;
}

/**
 * Calls `handler` when keyframes are known or could not be read. Resolves with the function
 * that ends the subscription.
 */
export async function onKeyframes(handler: (event: KeyframeEvent) => void): Promise<() => void> {
  let stopReady: (() => void) | undefined;
  try {
    // The event names are `READY_EVENT` and `FAILED_EVENT` in `src-tauri/src/keyframes.rs`.
    stopReady = await listen<KeyframesReadyPayload>("keyframes://ready", ({ payload }) => {
      handler({ type: "ready", path: payload.path, times: payload.times });
    });
    const stopFailed = await listen<KeyframesFailedPayload>(
      "keyframes://failed",
      ({ payload }) => {
        handler({ type: "failed", path: payload.path, error: toBackendError(payload.error) });
      },
    );
    const stop = stopReady;
    return () => {
      stop();
      stopFailed();
    };
  } catch (error) {
    // Half a subscription is none: nobody would ever end the first one.
    stopReady?.();
    throw toBackendError(error);
  }
}

/**
 * What keeps the webview from playing a file as it is; `value` is FFmpeg's name for it.
 * Mirrors `ProxyReason` in `crates/vc-core/src/preview.rs`.
 */
export interface ProxyReason {
  kind: "video" | "pixelFormat" | "audio" | "container";
  value: string;
}

/** What the player is given for a file. Mirrors `PreviewSource` in `src-tauri/src/preview.rs`. */
export interface PreviewSource {
  /** `direct`: the file itself is played. `proxy`: a smaller copy made for the preview. */
  kind: "direct" | "proxy";
  /** The file to play, for `assetUrl`. `null` while the proxy is being made. */
  path: string | null;
  /** Why a proxy is needed; `null` for `direct`. */
  reason: ProxyReason | null;
  /** Names this opening to `cancelPreview`; `null` when there is nothing to cancel. */
  ticket: number | null;
}

/**
 * Asks what to play for the file at `path`. When the answer has no path, a proxy is being
 * made and `onProxy` reports on it; subscribe before calling this, since the first report may
 * come before the answer.
 */
export function openPreview(path: string): Promise<PreviewSource> {
  return call<PreviewSource>("open_preview", { path });
}

/**
 * Says that the opening of `path` that got `ticket` no longer wants the proxy. No event follows.
 * Nothing happens when the file was opened again since: the newer opening still wants it.
 */
export function cancelPreview(path: string, ticket: number): Promise<void> {
  return call<void>("cancel_preview", { path, ticket });
}

/** News about the proxy of the file at `path`. `file` is the finished proxy, for `assetUrl`. */
export type ProxyEvent =
  | { kind: "progress"; path: string; fraction: number }
  | { kind: "ready"; path: string; file: string }
  | { kind: "failed"; path: string; error: BackendError };

/**
 * Calls `handler` while proxies are made: how far one is, that it is ready, or that it could
 * not be made. Resolves with the function that ends the subscription.
 */
export async function onProxy(handler: (event: ProxyEvent) => void): Promise<() => void> {
  const stops: (() => void)[] = [];
  try {
    // The event names are `PROGRESS_EVENT`, `READY_EVENT` and `FAILED_EVENT`, and the
    // payloads `ProxyProgress`, `ProxyReady` and `ProxyFailed`, in `src-tauri/src/preview.rs`.
    stops.push(
      await listen<{ path: string; fraction: number }>("proxy://progress", ({ payload }) => {
        handler({ kind: "progress", path: payload.path, fraction: payload.fraction });
      }),
    );
    stops.push(
      await listen<{ path: string; file: string }>("proxy://ready", ({ payload }) => {
        handler({ kind: "ready", path: payload.path, file: payload.file });
      }),
    );
    stops.push(
      await listen<{ path: string; error: unknown }>("proxy://failed", ({ payload }) => {
        handler({ kind: "failed", path: payload.path, error: toBackendError(payload.error) });
      }),
    );
    return () => stops.forEach((stop) => stop());
  } catch (error) {
    // Part of a subscription is none: nobody would ever end what was started.
    stops.forEach((stop) => stop());
    throw toBackendError(error);
  }
}

/** What to do with one stream. Mirrors `StreamChoice` in `crates/vc-core/src/export.rs`. */
export type StreamChoice = "copy" | "encode" | "drop";

/**
 * What the user wants other than the planner; everything left out is the planner's choice.
 * Mirrors `Choices` in `crates/vc-core/src/export.rs`. Keys are stream numbers.
 */
export interface Choices {
  streams?: Record<number, StreamChoice>;
  defaultAudio?: number | null;
  languages?: Record<number, string>;
  videoCodec?: "h264" | "hevc" | null;
  encoder?: string | null;
  /** From 0 to 100. */
  quality?: number | null;
  maxHeight?: number | null;
  audioKbps?: number | null;
}

/** How much work an export is. Mirrors `Class` in `crates/vc-core/src/export.rs`. */
export type ExportClass = "nothing" | "remux" | "audio_transcode" | "full_transcode";

/** How a video stream is encoded. Mirrors `VideoEncode` in `crates/vc-core/src/export.rs`. */
export interface VideoEncode {
  codec: "h264" | "hevc";
  /** The FFmpeg name of the encoder. */
  encoder: string;
  /** From 0 to 100. */
  quality: number;
  tenBit: boolean;
  /** HDR is tone-mapped to normal colours. */
  normalColors: boolean;
  /** Scaled down to this height, if set. */
  height: number | null;
}

/** What an export does with one stream. Mirrors `Action` in `crates/vc-core/src/export.rs`. */
export type ExportAction =
  | { type: "copy" }
  | ({ type: "encode_video" } & VideoEncode)
  | { type: "encode_audio"; kbps: number; channels: number }
  | { type: "encode_subtitle" }
  | { type: "drop"; reason: string };

/** Mirrors `StreamPlan` in `crates/vc-core/src/export.rs`. */
export interface StreamPlan {
  /** The stream's number in the file. */
  stream: number;
  action: ExportAction;
  isDefault: boolean;
  language: string | null;
}

/** A choice of the user that keeps the result from playing. Mirrors `Broken`. */
export interface Broken {
  /** The stream the choice is about. */
  stream: number;
  /**
   * The rule of Media Player's `verdict.go` it breaks. `null` when Media Player lists the file
   * but the devices it plays on cannot decode it.
   */
  rule: string | null;
  /** A sentence for the user that names the choice. */
  message: string;
}

/** Mirrors `ExportPlan` in `crates/vc-core/src/export.rs`. */
export interface ExportPlan {
  class: ExportClass;
  /** One for each stream of the file, in its order. */
  streams: StreamPlan[];
  /** A silent audio track is added, because Media Player plays no file without one. */
  addSilence: boolean;
  /** Roughly how long it takes, in seconds. `null` when the length of the file is not known. */
  estimate: number | null;
  /** Empty when Media Player will play the result. */
  brokenBy: Broken[];
  /** One sentence on why the export has its class. */
  reason: string;
}

/** What the export of a file would do. Mirrors `ExportPreview` in `src-tauri/src/lib.rs`. */
export interface ExportPreview {
  plan: ExportPlan;
  /** Where it goes unless a name is picked. A number is added when the name is taken. */
  target: string;
}

/** Plans the export of the file at `path` as `choices` say, without adding it to the queue. */
export function planExport(path: string, choices: Choices): Promise<ExportPreview> {
  return call<ExportPreview>("plan_export", { path, choices });
}

/**
 * Lets the user name the export of the file at `path` in the system's Save dialog, which asks
 * before it replaces a file. Resolves with the name, which `addExport` then takes once, or with
 * `null` when the user cancelled.
 */
export function pickOutput(path: string): Promise<string | null> {
  return call<string | null>("pick_output", { path });
}

/**
 * Lets the user choose the folder exports go to in the system's dialog. Resolves with the
 * stored settings, or `null` when the user cancelled. `updateSettings` cannot set that folder.
 */
export function pickOutputFolder(): Promise<Settings | null> {
  return call<Settings | null>("pick_output_folder");
}

/** Where an export is. Mirrors `JobState` in `crates/vc-core/src/queue.rs`. */
export type JobState =
  | { state: "waiting" }
  | { state: "running" }
  /** Done means the file passed its check: Media Player plays it. `warnings` is what it still says. */
  | { state: "done"; path: string; note: string | null; warnings: string[] }
  | { state: "failed"; kind: ErrorKind; message: string; detail: string | null }
  | { state: "cancelled" };

/** One export. Mirrors `Job` in `crates/vc-core/src/queue.rs`. */
export type ExportJob = {
  id: number;
  source: string;
  target: string;
  replace: boolean;
  class: ExportClass;
  lane: "encode" | "remux";
} & JobState;

/** How far a running export is. Mirrors `ExportProgress` in `src-tauri/src/exports.rs`. */
export interface ExportProgress {
  id: number;
  /** From 0 to 1, while it is known. */
  fraction: number | null;
  /** How many times as fast as the film plays. */
  speed: number | null;
  secondsLeft: number | null;
}

/**
 * Adds the export of the file at `path` to the queue. The backend reads and plans the file
 * again. The export goes to `target`, a name from `pickOutput`, or else beside the file (or into
 * the folder from the settings) as `<name>.mp4`, with a number when that is taken.
 */
export function addExport(
  path: string,
  choices: Choices = {},
  target: string | null = null,
): Promise<ExportJob> {
  return call<ExportJob>("add_export", { path, choices, target });
}

/**
 * Adds the export of the open project to the queue: the parts it keeps, each cut moved to the
 * keyframe before it. The backend holds the project, so nothing is sent.
 */
export function addProjectExport(): Promise<ExportJob> {
  return call<ExportJob>("add_project_export");
}

/**
 * The FFmpeg names of the video encoders that work on this computer: `libx264` always, `libx265`
 * when FFmpeg has it, and the hardware encoders that passed a test encode. The first call after
 * the start may wait for that test.
 */
export function availableEncoders(): Promise<string[]> {
  return call<string[]>("available_encoders");
}

export function listExports(): Promise<ExportJob[]> {
  return call<ExportJob[]>("list_exports");
}

/** Stops an export; one that runs leaves nothing behind. */
export function cancelExport(id: number): Promise<void> {
  return call<void>("cancel_export", { id });
}

/** Lets an export that failed or was cancelled wait again, at the end. */
export function retryExport(id: number): Promise<void> {
  return call<void>("retry_export", { id });
}

/** Moves an export to place `to` of the queue, counted from 0. */
export function moveExport(id: number, to: number): Promise<void> {
  return call<void>("move_export", { id, to });
}

/** Takes an export off the list, unless it runs. */
export function removeExport(id: number): Promise<void> {
  return call<void>("remove_export", { id });
}

/** Shows the file of export `id`, which is done, in the system's file manager. */
export function showExport(id: number): Promise<void> {
  return call<void>("show_export", { id });
}

/** News about the exports: the whole list after a change, or how far one is. */
export type ExportEvent =
  | { kind: "changed"; jobs: ExportJob[] }
  | { kind: "progress"; progress: ExportProgress };

/**
 * Calls `handler` with the list of exports after every change, and with the progress of each
 * running one at least once a second. Resolves with the function that ends the subscription.
 */
export async function onExports(handler: (event: ExportEvent) => void): Promise<() => void> {
  const stops: (() => void)[] = [];
  try {
    // The event names are `CHANGED_EVENT` and `PROGRESS_EVENT` in `src-tauri/src/exports.rs`.
    stops.push(
      await listen<ExportJob[]>("export://changed", ({ payload }) => {
        handler({ kind: "changed", jobs: payload });
      }),
    );
    stops.push(
      await listen<ExportProgress>("export://progress", ({ payload }) => {
        handler({ kind: "progress", progress: payload });
      }),
    );
    return () => stops.forEach((stop) => stop());
  } catch (error) {
    stops.forEach((stop) => stop());
    throw toBackendError(error);
  }
}

/* Projects (`src-tauri/src/projects.rs`, `vc_core::project`) */

/** The file a project edits, as it was when the project saw it. */
export interface SourceRef {
  path: string;
  size: number;
  /** Milliseconds since the Unix epoch. */
  modifiedMs: number;
}

/** A stretch of the source, kept in the result or removed from it. Times are in seconds. */
export interface Section {
  start: number;
  end: number;
  kept: boolean;
}

/** A stretch of time, in seconds. */
export interface TimeRange {
  start: number;
  end: number;
}

/** Where cuts may land: on keyframes (copied), or on any frame (edges encoded again). */
export type Snap = "keyframe" | "exact_frame";

/** A change to a tag of the result. `value: null` removes the tag. */
export interface TagChange {
  key: string;
  value: string | null;
}

/** A source file plus everything that describes the result (`vc_core::project::Project`). */
export interface Project {
  source: SourceRef;
  /** Sections that cover the whole source without gaps, in order. */
  edits: { sections: Section[] };
  chapters: Chapter[];
  tags: TagChange[];
  choices: Choices;
  snap: Snap;
}

/** An edit of the project (`vc_core::project::Edit`). Times are seconds of the source. */
export type ProjectEdit =
  | { type: "split"; time: number }
  | { type: "trim_start"; time: number }
  | { type: "trim_end"; time: number }
  | { type: "remove"; start: number; end: number }
  | { type: "restore"; start: number; end: number }
  | { type: "set_snap"; snap: Snap };

/** The open project, as every project command returns it. */
export interface ProjectState {
  project: Project;
  /** The project file, `null` until it is first saved. */
  file: string | null;
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
  /** The kept time, with kept neighbours joined. */
  kept: TimeRange[];
  /** The length of the result, in seconds. */
  outputDuration: number;
}

/** Whether the source of an opened project is the file it was made from. */
export type SourceState = "same" | "changed" | "missing";

/** A project read from a file. Anything but `same` asks the user to locate the source. */
export interface OpenedProject {
  state: ProjectState;
  source: SourceState;
  warnings: string[];
}

/**
 * Starts a project for the file at `path`. Resolves with `null` when the user kept the unsaved
 * changes of the open project instead.
 */
export function newProject(path: string): Promise<ProjectState | null> {
  return call<ProjectState | null>("project_new", { path });
}

/** The open project, `null` when there is none. */
export function currentProject(): Promise<ProjectState | null> {
  return call<ProjectState | null>("project_current");
}

/** Applies `edit` to the open project. */
export function editProject(edit: ProjectEdit): Promise<ProjectState> {
  return call<ProjectState>("project_edit", { edit });
}

export function undoProject(): Promise<ProjectState> {
  return call<ProjectState>("project_undo");
}

export function redoProject(): Promise<ProjectState> {
  return call<ProjectState>("project_redo");
}

/** Saves the open project, asking for a file the first time. `null` when the user cancelled. */
export function saveProject(): Promise<ProjectState | null> {
  return call<ProjectState | null>("project_save");
}

/** Saves the open project to a file the user names. `null` when they cancelled. */
export function saveProjectAs(): Promise<ProjectState | null> {
  return call<ProjectState | null>("project_save_as");
}

/** Opens a project file the user picks. `null` when they cancelled. */
export function openProject(): Promise<OpenedProject | null> {
  return call<OpenedProject | null>("project_open");
}

/** Opens the recent project at `index` of `recentProjects()`. `null` when the user cancelled. */
export function openRecentProject(index: number): Promise<OpenedProject | null> {
  return call<OpenedProject | null>("project_open_recent", { index });
}

/** The recent project files, the most recent first. */
export function recentProjects(): Promise<string[]> {
  return call<string[]>("project_recent");
}

/** Lets the user locate the moved or changed source of the open project. `null`: cancelled. */
export function locateProjectSource(): Promise<ProjectState | null> {
  return call<ProjectState | null>("project_locate_source");
}

/** A project item of the app menu (macOS only). */
export type ProjectMenuAction = "open" | "save" | "save_as";

/**
 * Calls `handler` when the user chooses a project item of the app menu. Resolves with the
 * function that ends the subscription.
 */
export async function onProjectMenu(
  handler: (action: ProjectMenuAction) => void,
): Promise<() => void> {
  try {
    // The event name is `PROJECT_MENU_EVENT` and the payloads are what `project_menu_action`
    // returns, both in `src-tauri/src/lib.rs`.
    return await listen<ProjectMenuAction>("menu://project", ({ payload }) => handler(payload));
  } catch (error) {
    throw toBackendError(error);
  }
}
