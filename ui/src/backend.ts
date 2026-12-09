/**
 * The only module that talks to the Rust backend. Every Tauri command gets one typed function
 * here, so components never call `invoke` with a bare string.
 */
import { invoke } from "@tauri-apps/api/core";

/** Mirrors `ErrorKind` in `crates/vc-core/src/error.rs`. */
export type ErrorKind = "invalid_argument" | "io" | "internal";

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
