/**
 * Scenarios and the attributes they check:
 * 1. A backend error object passes through unchanged: `kind`, `message`, `detail`.
 * 2. A backend error without detail gets `detail: null`: `kind`, `message`, `detail`.
 * 3. An `Error` becomes an internal error with its message: `kind`, `message`.
 * 4. A string becomes an internal error with that message: `kind`, `message`, `detail`.
 * 5. Anything else becomes an internal error with a generic message: `kind`, `message`.
 * 6. An object whose `kind` or `message` is not a string gets the same generic internal error:
 *    `kind`, `message`, `detail`.
 * 7. A backend error whose `detail` is not a string gets `detail: null`: `kind`, `message`,
 *    `detail`.
 * 8. A rejected command rejects with the normalised error: rejection value of `getAppInfo()`.
 * 9. The FFmpeg status comes from the `ffmpeg_status` command: command name passed to
 *    `invoke`, resolved value of `getFfmpegStatus()`.
 * 10. A failed FFmpeg check rejects with the backend error as is: rejection value of
 *     `getFfmpegStatus()`.
 */
import { invoke } from "@tauri-apps/api/core";
import { describe, expect, it, vi } from "vitest";
import { type FfmpegStatus, getAppInfo, getFfmpegStatus, toBackendError } from "./backend";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

describe("toBackendError", () => {
  it("passes a backend error object through unchanged", () => {
    const error = { kind: "io", message: "Could not read the project.", detail: "os error 2" };

    expect(toBackendError(error)).toEqual({
      kind: "io",
      message: "Could not read the project.",
      detail: "os error 2",
    });
  });

  it("adds a null detail to a backend error without one", () => {
    expect(toBackendError({ kind: "invalid_argument", message: "Bad job id." })).toEqual({
      kind: "invalid_argument",
      message: "Bad job id.",
      detail: null,
    });
  });

  it("turns an Error into an internal error with its message", () => {
    // The detail of an Error is left open (a stack trace would be fine there).
    expect(toBackendError(new Error("boom"))).toMatchObject({
      kind: "internal",
      message: "boom",
    });
  });

  it("turns a string into an internal error with that message", () => {
    expect(toBackendError("command app_info not found")).toEqual({
      kind: "internal",
      message: "command app_info not found",
      detail: null,
    });
  });

  it.each([null, undefined, 42])("turns %s into an internal error with a generic message", (value) => {
    const error = toBackendError(value);

    expect(error.kind).toBe("internal");
    expect(typeof error.message).toBe("string");
    expect(error.message.trim()).not.toBe("");
  });

  it.each([
    { kind: 1, message: "x" },
    { kind: "io", message: 2 },
    { kind: "io" },
    { message: "x" },
    {},
  ])("turns %j into the generic internal error", (value) => {
    expect(toBackendError(value)).toEqual({
      kind: "internal",
      message: toBackendError(undefined).message,
      detail: null,
    });
  });

  it.each([42, { code: 2 }])("turns a detail of %j into null", (detail) => {
    expect(toBackendError({ kind: "io", message: "Could not read the project.", detail })).toEqual({
      kind: "io",
      message: "Could not read the project.",
      detail: null,
    });
  });
});

describe("getAppInfo", () => {
  it("rejects with the normalised error when the command fails", async () => {
    vi.mocked(invoke).mockRejectedValueOnce("command app_info not found");

    await expect(getAppInfo()).rejects.toEqual({
      kind: "internal",
      message: "command app_info not found",
      detail: null,
    });
  });
});

describe("getFfmpegStatus", () => {
  it("returns what the ffmpeg_status command reports", async () => {
    const status: FfmpegStatus = {
      source: "path",
      ffmpeg: { path: "/opt/homebrew/bin/ffmpeg", version: "9.1" },
      ffprobe: { path: "/opt/homebrew/bin/ffprobe", version: "9.1" },
    };
    vi.mocked(invoke).mockResolvedValueOnce(status);

    await expect(getFfmpegStatus()).resolves.toEqual(status);
    expect(vi.mocked(invoke).mock.lastCall?.[0]).toBe("ffmpeg_status");
  });

  it("rejects with the backend error when FFmpeg is not usable", async () => {
    vi.mocked(invoke).mockRejectedValueOnce({
      kind: "ffmpeg_not_found",
      message: "FFmpeg was not found.",
      detail: "/usr/bin\n/opt/homebrew/bin",
    });

    await expect(getFfmpegStatus()).rejects.toEqual({
      kind: "ffmpeg_not_found",
      message: "FFmpeg was not found.",
      detail: "/usr/bin\n/opt/homebrew/bin",
    });
  });
});
