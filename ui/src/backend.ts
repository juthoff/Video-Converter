/**
 * The only module that talks to the Rust backend. Every Tauri command gets one typed function
 * here, so components never call `invoke` with a bare string.
 */
import { invoke } from "@tauri-apps/api/core";

/** Mirrors `ErrorKind` in `crates/vc-core/src/error.rs`. */
export type ErrorKind =
  | "invalid_argument"
  | "io"
  | "internal"
  | "ffmpeg_not_found"
  | "ffmpeg_too_old"
  | "ffmpeg_missing_encoder"
  | "ffmpeg_unusable";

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
