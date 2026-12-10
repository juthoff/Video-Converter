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
 * 11. The settings come from the `get_settings` command: arguments passed to `invoke`, resolved
 *     value of `getSettings()`.
 * 12. An update sends the settings to `update_settings` and resolves with what the backend
 *     stored: arguments passed to `invoke`, resolved value of `updateSettings()`.
 * 13. A rejected update rejects with the backend error as is: rejection value of
 *     `updateSettings()`.
 * 14. There is a backend exactly when the app runs inside Tauri: return value of `hasBackend()`
 *     for both answers of `isTauri()`.
 *
 * Library import
 * 15. `expandPaths` sends the paths to `expand_paths` and resolves with what the backend found:
 *     arguments passed to `invoke`, resolved value.
 * 16. A rejected `expand_paths` rejects with the normalised error: rejection value.
 * 17. `probeFile` sends the path to `probe_file` and resolves with the media: arguments passed
 *     to `invoke`, resolved value.
 * 18. A file the backend cannot read rejects with the backend error as is: rejection value.
 * 19. The UI's video extensions are the 17 of `vc-core`, in the same order: `VIDEO_EXTENSIONS`.
 * 20. `pickFiles` opens a multiple-file dialog titled "Add files" with a video filter and an
 *     all-files filter: options passed to `open`, resolved value.
 * 21. `pickFolders` opens a multiple-folder dialog titled "Add folder": options passed to
 *     `open`, resolved value.
 * 22. A cancelled dialog resolves with no paths, and a single path with a list of one, for
 *     both pickers: resolved value.
 * 23. A dialog that fails rejects with a `BackendError`, for both pickers: rejection value.
 * 24. `onFilesDropped` forwards enter, drop (with its paths) and leave, but not over, without
 *     Tauri's positions: events the handler receives.
 * 25. `onFilesDropped` resolves with Tauri's own unlisten function: resolved value.
 * 26. A subscription that fails rejects with a `BackendError`: rejection value.
 */
import { invoke, isTauri } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { describe, expect, it, vi } from "vitest";
import {
  type DropEvent,
  type ExpandedPaths,
  type FfmpegStatus,
  type MediaInfo,
  type Settings,
  VIDEO_EXTENSIONS,
  expandPaths,
  getAppInfo,
  getFfmpegStatus,
  getSettings,
  hasBackend,
  onFilesDropped,
  pickFiles,
  pickFolders,
  probeFile,
  toBackendError,
  updateSettings,
} from "./backend";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  isTauri: vi.fn(),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(),
}));

/** The webview `getCurrentWebview()` returns; each test sets what `onDragDropEvent` does. */
const webview = vi.hoisted(() => ({ onDragDropEvent: vi.fn() }));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => webview,
}));

describe("hasBackend", () => {
  it.each([true, false])("returns %s when isTauri() does", (inTauri) => {
    vi.mocked(isTauri).mockReturnValueOnce(inTauri);

    expect(hasBackend()).toBe(inTauri);
  });
});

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

const storedSettings: Settings = {
  version: 1,
  ffmpegDir: "/opt/homebrew/bin",
  outputDir: null,
  preferredVideoEncoder: "h264_videotoolbox",
  cacheLimitMb: 4096,
};

describe("getSettings", () => {
  it("returns what the get_settings command reports", async () => {
    vi.mocked(invoke).mockResolvedValueOnce(storedSettings);

    await expect(getSettings()).resolves.toEqual(storedSettings);
    expect(vi.mocked(invoke).mock.lastCall?.[0]).toBe("get_settings");
  });
});

describe("updateSettings", () => {
  it("sends the settings to update_settings and resolves with what the backend stored", async () => {
    const sent: Settings = { ...storedSettings, ffmpegDir: " /opt/homebrew/bin ", version: 0 };
    vi.mocked(invoke).mockResolvedValueOnce(storedSettings);

    await expect(updateSettings(sent)).resolves.toEqual(storedSettings);
    expect(vi.mocked(invoke).mock.lastCall).toEqual(["update_settings", { settings: sent }]);
  });

  it("rejects with the backend error when the settings are not valid", async () => {
    vi.mocked(invoke).mockRejectedValueOnce({
      kind: "invalid_argument",
      message: "The FFmpeg folder must be an absolute path: videos",
      detail: null,
    });

    await expect(updateSettings({ ...storedSettings, ffmpegDir: "videos" })).rejects.toEqual({
      kind: "invalid_argument",
      message: "The FFmpeg folder must be an absolute path: videos",
      detail: null,
    });
  });
});

const PROBED: MediaInfo = {
  container: "mov,mp4,m4a,3gp,3g2,mj2",
  containerName: "QuickTime / MOV",
  duration: 2,
  size: 169753,
  bitRate: 679012,
  streams: [
    {
      index: 0,
      kind: "video",
      codec: "h264",
      profile: "High",
      codecTag: "avc1",
      language: null,
      title: null,
      duration: 2,
      bitRate: 599040,
      dispositions: ["default"],
      tags: [{ key: "handler_name", value: "VideoHandler" }],
      encrypted: false,
      video: {
        width: 320,
        height: 180,
        pixelFormat: "yuv420p",
        frameRate: { num: 25, den: 1 },
        bitDepth: 8,
        coverArt: false,
      },
      audio: null,
    },
  ],
  tags: [{ key: "major_brand", value: "isom" }],
  chapters: [{ start: 0, end: 1.5, title: "Opening" }],
  mp4Layout: { faststart: true, fragmented: false },
};

describe("expandPaths", () => {
  it("sends the paths to expand_paths and resolves with what the backend found", async () => {
    const found: ExpandedPaths = {
      files: ["/Users/me/Movies/a.mp4", "/Users/me/Movies/b.mkv"],
      truncated: false,
    };
    vi.mocked(invoke).mockResolvedValueOnce(found);

    await expect(expandPaths(["/Users/me/Movies"])).resolves.toEqual(found);
    expect(vi.mocked(invoke).mock.lastCall).toEqual([
      "expand_paths",
      { paths: ["/Users/me/Movies"] },
    ]);
  });

  it("rejects with the normalised error when the command fails", async () => {
    vi.mocked(invoke).mockRejectedValueOnce("command expand_paths not found");

    await expect(expandPaths(["/x"])).rejects.toEqual({
      kind: "internal",
      message: "command expand_paths not found",
      detail: null,
    });
  });
});

describe("probeFile", () => {
  it("sends the path to probe_file and resolves with the media", async () => {
    vi.mocked(invoke).mockResolvedValueOnce(PROBED);

    await expect(probeFile("/Users/me/Movies/a.mp4")).resolves.toEqual(PROBED);
    expect(vi.mocked(invoke).mock.lastCall).toEqual([
      "probe_file",
      { path: "/Users/me/Movies/a.mp4" },
    ]);
  });

  it("rejects with the backend error as is when the file cannot be read", async () => {
    const unreadable = {
      kind: "media_unreadable",
      message: "/Users/me/notes.txt is not a video or audio file that Video Converter can read.",
      detail: "Invalid data found when processing input",
    };
    vi.mocked(invoke).mockRejectedValueOnce(unreadable);

    await expect(probeFile("/Users/me/notes.txt")).rejects.toEqual(unreadable);
  });
});

describe("VIDEO_EXTENSIONS", () => {
  it("lists the 17 extensions of vc-core in the same order", () => {
    expect(VIDEO_EXTENSIONS).toEqual([
      "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "flv", "mpg", "mpeg", "ts", "m2ts", "mts",
      "vob", "3gp", "ogv", "mxf",
    ]);
  });
});

describe("pickFiles", () => {
  it("opens a multiple-file dialog with a video filter and an all-files filter", async () => {
    vi.mocked(open).mockResolvedValueOnce(["/Users/me/a.mp4", "/Users/me/b.txt"]);

    await expect(pickFiles()).resolves.toEqual(["/Users/me/a.mp4", "/Users/me/b.txt"]);
    expect(vi.mocked(open).mock.lastCall).toEqual([
      {
        multiple: true,
        directory: false,
        title: "Add files",
        filters: [
          { name: "Video", extensions: [...VIDEO_EXTENSIONS] },
          { name: "All files", extensions: ["*"] },
        ],
      },
    ]);
  });
});

describe("pickFolders", () => {
  it("opens a multiple-folder dialog titled Add folder", async () => {
    vi.mocked(open).mockResolvedValueOnce(["/Users/me/Movies", "/Volumes/Camera"]);

    await expect(pickFolders()).resolves.toEqual(["/Users/me/Movies", "/Volumes/Camera"]);
    expect(vi.mocked(open).mock.lastCall).toEqual([
      { multiple: true, directory: true, title: "Add folder" },
    ]);
  });
});

describe.each([
  ["pickFiles", () => pickFiles()],
  ["pickFolders", () => pickFolders()],
])("%s answers", (_name, pick) => {
  it("resolves with no paths when the dialog is cancelled", async () => {
    vi.mocked(open).mockResolvedValueOnce(null);

    await expect(pick()).resolves.toEqual([]);
  });

  it("resolves with a list of one when the dialog returns a single path", async () => {
    // The dialog's type allows a single string; a platform may return one.
    vi.mocked(open).mockResolvedValueOnce("/Users/me/only.mov" as unknown as string[]);

    await expect(pick()).resolves.toEqual(["/Users/me/only.mov"]);
  });

  it("rejects with a BackendError when the dialog fails", async () => {
    vi.mocked(open).mockRejectedValueOnce("dialog.open not allowed");

    await expect(pick()).rejects.toEqual({
      kind: "internal",
      message: "dialog.open not allowed",
      detail: null,
    });
  });
});

describe("onFilesDropped", () => {
  /** Subscribes, and returns what Tauri's handler would be called with and the handler's log. */
  async function subscribe() {
    const unlisten = vi.fn();
    let tauriHandler: ((event: { event: string; id: number; payload: unknown }) => void) | null =
      null;
    webview.onDragDropEvent.mockImplementationOnce((handler) => {
      tauriHandler = handler;
      return Promise.resolve(unlisten);
    });
    const received: DropEvent[] = [];
    const resolved = await onFilesDropped((event) => received.push(event));
    const emit = (payload: unknown) =>
      tauriHandler?.({ event: "tauri://drag-drop", id: 1, payload });
    return { unlisten, resolved, received, emit };
  }

  it("forwards enter, drop with its paths and leave, but not over", async () => {
    const { received, emit } = await subscribe();
    const position = { type: "Physical", x: 10, y: 20 };

    emit({ type: "enter", paths: ["/Users/me/a.mp4"], position });
    emit({ type: "over", position });
    emit({ type: "leave" });
    emit({ type: "enter", paths: ["/Users/me/a.mp4", "/Users/me/Movies"], position });
    emit({ type: "drop", paths: ["/Users/me/a.mp4", "/Users/me/Movies"], position });

    expect(received).toEqual([
      { type: "enter" },
      { type: "leave" },
      { type: "enter" },
      { type: "drop", paths: ["/Users/me/a.mp4", "/Users/me/Movies"] },
    ]);
  });

  it("resolves with Tauri's unlisten function", async () => {
    const { unlisten, resolved } = await subscribe();

    expect(resolved).toBe(unlisten);
  });

  it("rejects with a BackendError when the subscription fails", async () => {
    webview.onDragDropEvent.mockRejectedValueOnce("event.listen not allowed");

    await expect(onFilesDropped(() => undefined)).rejects.toEqual({
      kind: "internal",
      message: "event.listen not allowed",
      detail: null,
    });
  });
});
