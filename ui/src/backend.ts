/**
 * The only module that talks to the Rust backend. Every Tauri command gets one typed function
 * here, so components never call `invoke` with a bare string.
 */
import { invoke, isTauri } from "@tauri-apps/api/core";

/** Mirrors `ErrorKind` in `crates/vc-core/src/error.rs`. */
export type ErrorKind =
  | "invalid_argument"
  | "io"
  | "internal"
  | "ffmpeg_not_found"
  | "ffmpeg_too_old"
  | "ffmpeg_missing_encoder"
  | "ffmpeg_unusable"
  | "media_unreadable";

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

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    throw toBackendError(error);
  }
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
  /** The default folder for exports. Not set: next to the source file. */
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
