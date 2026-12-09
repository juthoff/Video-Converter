/**
 * The only module that talks to the Rust backend. Every Tauri command gets one typed function
 * here, so components never call `invoke` with a bare string.
 */
import { invoke } from "@tauri-apps/api/core";

/** Mirrors `AppInfo` in `src-tauri/src/lib.rs`. */
export interface AppInfo {
  name: string;
  version: string;
}

export function getAppInfo(): Promise<AppInfo> {
  return invoke<AppInfo>("app_info");
}
