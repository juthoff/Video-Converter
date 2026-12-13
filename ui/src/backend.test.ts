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
 * 15. `expandPaths` sends the paths and the search's id to `expand_paths` and resolves with what
 *     the backend found (files, `leftOut`, `skippedDeep`, `maxFiles`, `maxDepth`, `unreadable`),
 *     also for a search that was stopped or took too long: arguments passed to `invoke`,
 *     resolved value.
 * 16. A rejected `expand_paths` rejects with the normalised error: rejection value.
 * 17. `probeFile` sends the path to `probe_file` and resolves with the media: arguments passed
 *     to `invoke`, resolved value.
 * 18. A file the backend cannot read rejects with the backend error as is: rejection value.
 * 19. `pickFiles` runs `pick_files` and resolves with the files picked: arguments passed to
 *     `invoke` (the command, and nothing else: the dialog is the backend's), resolved value.
 * 20. `pickFolders` runs `pick_folders` and resolves with the folders picked: arguments passed
 *     to `invoke`, resolved value.
 * 21. A cancelled dialog resolves with no paths, for both pickers: command passed to `invoke`,
 *     resolved value.
 * 22. A dialog that fails rejects with the backend error as is, for both pickers: command
 *     passed to `invoke`, rejection value.
 * 23. A picker that Tauri fails rejects with the normalised error, for both pickers: command
 *     passed to `invoke`, rejection value.
 * 24. `onFilesDropped` forwards enter, drop (with its paths) and leave, but not over, without
 *     Tauri's positions: events the handler receives.
 * 25. `onFilesDropped` resolves with Tauri's own unlisten function: resolved value.
 * 26. A subscription that fails rejects with a `BackendError`: rejection value.
 *
 * Error kinds
 * 27. `ffmpeg_failed` is an `ErrorKind` (checked by the type checker), and a backend error of
 *     that kind passes through: `kind`.
 *
 * Thumbnails
 * 28. `requestThumbnails` sends the path and the duration, known or not, to
 *     `request_thumbnails` and resolves: arguments passed to `invoke`, resolution.
 * 29. `cancelThumbnails` sends the path to `cancel_thumbnails` and resolves: arguments passed to
 *     `invoke`, resolution.
 * 30. Both reject with the normalised error, a backend error as is: rejection value.
 * 31. `assetUrl` is Tauri's `convertFileSrc` of the path for the app's `media` scheme (issue
 *     #119): arguments passed to `convertFileSrc`, return value.
 * 32. `onThumbnails` listens to `thumbnails://ready` and `thumbnails://failed`: event names
 *     passed to `listen`.
 * 33. "Ready" reaches the handler with the poster and the strip as asset URLs, an empty strip
 *     as an empty list: events the handler receives.
 * 34. "Failed" reaches the handler with the error as a `BackendError`, also when Tauri sends a
 *     bare string: events the handler receives.
 * 35. `onThumbnails` resolves with one function that ends both subscriptions: calls to each
 *     unlisten function before and after it is called.
 * 36. When the second subscription fails, the first is ended and the promise rejects with a
 *     `BackendError`: calls to the first unlisten function, rejection value.
 * 37. When the first subscription fails, the promise rejects with a `BackendError`: rejection
 *     value.
 *
 * Preview
 * 38. `openPreview` sends the path to `open_preview` and resolves with the preview source as the
 *     backend sent it, direct or proxy, with or without a path: arguments passed to `invoke`,
 *     resolved value.
 * 39. `cancelPreview` sends the path and the ticket to `cancel_preview` and resolves: arguments
 *     passed to `invoke`, resolution.
 * 40. Both reject with the normalised error, a backend error as is: rejection value.
 * 41. `onProxy` listens to `proxy://progress`, `proxy://ready` and `proxy://failed`: event names
 *     passed to `listen`.
 * 42. "Progress" reaches the handler with its path and fraction, "ready" with its path and the
 *     proxy file's path as it came (not an asset URL): events the handler receives.
 * 43. "Failed" reaches the handler with the error as a `BackendError`, also when Tauri sends a
 *     bare string: events the handler receives.
 * 44. `onProxy` resolves with one function that ends all three subscriptions: calls to each
 *     unlisten function before and after it is called.
 * 45. When a later subscription fails, the earlier ones are ended and the promise rejects with a
 *     `BackendError`; when the first fails, it rejects too: calls to the earlier unlisten
 *     functions, rejection value.
 *
 * Cover
 * 46. `findCover` sends the path to `find_cover` and resolves with the cover's path as the
 *     backend sent it (not an asset URL), or with null when there is none, and `smallCover` does
 *     the same with `small_cover`: arguments passed to `invoke`, resolved value.
 * 47. A rejected `find_cover` rejects with the normalised error, a backend error as is:
 *     rejection value.
 *
 * Failures thrown at once
 * 48. A Tauri function that throws instead of rejecting still makes the call reject (not throw)
 *     with a `BackendError`, for a command (`getAppInfo`), both pickers and `onFilesDropped`:
 *     whether the call throws, rejection value.
 *
 * Exports
 * 49. `addExport` sends the path, the choices (none by default) and the picked target (`null`
 *     by default) to `add_export` and resolves with the job; `planExport` sends the path and the
 *     choices and resolves with the preview; `pickOutput` sends the path and `pickOutputFolder`
 *     nothing, and both resolve with the answer or `null`; the other export commands send the job's id, and `moveExport` its place;
 *     `availableEncoders` sends nothing and resolves with the names: arguments passed to
 *     `invoke`, resolved value.
 * 50. `onExports` hands on the list after a change and the progress of a job, and resolves with
 *     one function that ends both subscriptions: events the handler receives, unlisten calls.
 * 51. When the second subscription fails, the first is ended and the promise rejects with a
 *     `BackendError`: unlisten calls, rejection value.
 *
 * Stopping a folder search (issue #115)
 * 52. `stopSearch` sends the search's id to `stop_search` and resolves; a failed stop rejects
 *     with the normalised error: arguments passed to `invoke`, resolution, rejection value.
 *
 * Projects (issue #27)
 * 53. Each project wrapper sends its command and arguments (path, edit, index, or none) to
 *     `invoke` and resolves with what the backend sent: arguments passed to `invoke`, resolved
 *     value.
 * 54. Those that open a dialog resolve with `null` when the user cancelled: resolved value.
 * 55. A rejected project command rejects with the normalised error: rejection value.
 * 56. `onProjectMenu` listens to `menu://project`, hands on the payload and resolves with Tauri's
 *     unlisten function: event name passed to `listen`, actions the handler receives, resolved
 *     value.
 * 57. When the subscription fails, `onProjectMenu` rejects with a `BackendError`: rejection
 *     value.
 * 58. `requestKeyframes` and `cancelKeyframes` send the path to their commands, and reject with
 *     the normalised error: arguments passed to `invoke`, rejection value.
 * 59. `onKeyframes` hands on `keyframes://ready` with the times and `keyframes://failed` with a
 *     `BackendError`; its stop ends both subscriptions, and a failed second subscription ends
 *     the first: events received, unlisten calls, rejection value.
 * 60. `addProjectExport` calls `add_project_export` with nothing (the backend holds the
 *     project), resolves with the job and rejects with the normalised error.
 */
import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  type DropEvent,
  type ExportEvent,
  type ExportJob,
  type ExportPreview,
  type ErrorKind,
  type ExpandedPaths,
  type FfmpegStatus,
  type MediaInfo,
  type OpenedProject,
  type PreviewSource,
  type ProjectMenuAction,
  type ProjectState,
  type ProxyEvent,
  type Settings,
  type KeyframeEvent,
  type ThumbnailEvent,
  assetUrl,
  addExport,
  availableEncoders,
  cancelExport,
  cancelPreview,
  listExports,
  moveExport,
  onExports,
  pickOutput,
  pickOutputFolder,
  planExport,
  removeExport,
  retryExport,
  showExport,
  cancelThumbnails,
  expandPaths,
  findCover,
  getAppInfo,
  getFfmpegStatus,
  getSettings,
  hasBackend,
  onFilesDropped,
  onProxy,
  onThumbnails,
  openPreview,
  pickFiles,
  pickFolders,
  probeFile,
  requestThumbnails,
  smallCover,
  stopSearch,
  toBackendError,
  updateSettings,
  currentProject,
  editProject,
  locateProjectSource,
  newProject,
  onProjectMenu,
  openProject,
  openRecentProject,
  recentProjects,
  redoProject,
  saveProject,
  saveProjectAs,
  undoProject,
  cancelKeyframes,
  onKeyframes,
  requestKeyframes,
  addProjectExport,
} from "./backend";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  isTauri: vi.fn(),
  // What Tauri does on macOS and Linux; Windows uses `http://asset.localhost/`.
  convertFileSrc: vi.fn((path: string) => `asset://localhost/${encodeURIComponent(path)}`),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(),
}));

/** The asset URL the faked `convertFileSrc` makes of `path`. */
function asset(path: string) {
  return `asset://localhost/${encodeURIComponent(path)}`;
}

/** The webview `getCurrentWebview()` returns; each test sets what `onDragDropEvent` does. */
const webview = vi.hoisted(() => ({ onDragDropEvent: vi.fn() }));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => webview,
}));

// So that an answer a failing test did not use up does not reach the next one.
beforeEach(() => {
  vi.mocked(invoke).mockReset();
});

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
      leftOut: "entries",
      skippedDeep: true,
      maxFiles: 10000,
      maxDepth: 16,
      unreadable: 2,
    };
    vi.mocked(invoke).mockResolvedValueOnce(found);

    await expect(expandPaths(["/Users/me/Movies"], 7)).resolves.toEqual(found);
    expect(vi.mocked(invoke).mock.lastCall).toEqual([
      "expand_paths",
      { paths: ["/Users/me/Movies"], search: 7 },
    ]);
  });

  it.each(["stopped", "timed_out"] as const)(
    "resolves with a search that ended %s as the backend found it",
    async (leftOut) => {
      const found: ExpandedPaths = {
        files: ["/Users/me/Movies/a.mp4"],
        leftOut,
        skippedDeep: false,
        maxFiles: 10000,
        maxDepth: 16,
        unreadable: 0,
      };
      vi.mocked(invoke).mockResolvedValueOnce(found);

      await expect(expandPaths(["/Users/me/Movies"], 3)).resolves.toEqual(found);
      expect(vi.mocked(invoke).mock.lastCall).toEqual([
        "expand_paths",
        { paths: ["/Users/me/Movies"], search: 3 },
      ]);
    },
  );

  it("rejects with the normalised error when the command fails", async () => {
    vi.mocked(invoke).mockRejectedValueOnce("command expand_paths not found");

    await expect(expandPaths(["/x"], 1)).rejects.toEqual({
      kind: "internal",
      message: "command expand_paths not found",
      detail: null,
    });
  });
});

describe("stopSearch", () => {
  it("sends the search's id to stop_search and resolves", async () => {
    vi.mocked(invoke).mockResolvedValueOnce(undefined);

    await expect(stopSearch(7)).resolves.toBeUndefined();
    expect(vi.mocked(invoke).mock.lastCall).toEqual(["stop_search", { search: 7 }]);
  });

  it("rejects with the normalised error when the command fails", async () => {
    vi.mocked(invoke).mockRejectedValueOnce("command stop_search not found");

    await expect(stopSearch(7)).rejects.toEqual({
      kind: "internal",
      message: "command stop_search not found",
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

describe.each([
  ["pickFiles", "pick_files", () => pickFiles()],
  ["pickFolders", "pick_folders", () => pickFolders()],
])("%s", (_name, command, pick) => {
  it(`runs ${command} without arguments and resolves with what the user picked`, async () => {
    vi.mocked(invoke).mockResolvedValueOnce(["/Users/me/a.mp4", "/Volumes/Camera"]);

    await expect(pick()).resolves.toEqual(["/Users/me/a.mp4", "/Volumes/Camera"]);
    const [invoked, args] = vi.mocked(invoke).mock.lastCall ?? [];
    expect(invoked).toBe(command);
    expect(args).toBeUndefined();
  });

  it("resolves with no paths when the dialog is cancelled", async () => {
    vi.mocked(invoke).mockResolvedValueOnce([]);

    await expect(pick()).resolves.toEqual([]);
    expect(vi.mocked(invoke).mock.lastCall?.[0]).toBe(command);
  });

  it("rejects with the backend error as is when the dialog fails", async () => {
    const failure = {
      kind: "internal",
      message: "The dialog could not be opened.",
      detail: "no portal found",
    };
    vi.mocked(invoke).mockRejectedValueOnce(failure);

    await expect(pick()).rejects.toEqual(failure);
    expect(vi.mocked(invoke).mock.lastCall?.[0]).toBe(command);
  });

  it("rejects with the normalised error when Tauri fails", async () => {
    vi.mocked(invoke).mockRejectedValueOnce(`command ${command} not found`);

    await expect(pick()).rejects.toEqual({
      kind: "internal",
      message: `command ${command} not found`,
      detail: null,
    });
    expect(vi.mocked(invoke).mock.lastCall?.[0]).toBe(command);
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

describe("ErrorKind", () => {
  it("includes ffmpeg_failed, and a backend error of that kind passes through", () => {
    const kind: ErrorKind = "ffmpeg_failed";

    expect(
      toBackendError({ kind, message: "FFmpeg could not finish the work.", detail: "x" }).kind,
    ).toBe("ffmpeg_failed");
  });

  it("includes media_timed_out, and a backend error of that kind passes through", () => {
    const kind: ErrorKind = "media_timed_out";

    expect(toBackendError({ kind, message: "Reading took too long.", detail: null }).kind).toBe(
      "media_timed_out",
    );
  });
});

const FILM = "/Users/me/Movies/Film (2020).mkv";
const THUMBS = "/Users/me/Library/Caches/io.github.juthoff.video-converter/thumbs/0123456789abcdef";

describe("requestThumbnails", () => {
  it.each([[6730.48], [null]])(
    "sends the path and the duration %s to request_thumbnails and resolves",
    async (duration) => {
      vi.mocked(invoke).mockResolvedValueOnce(null);

      await requestThumbnails(FILM, duration);

      expect(vi.mocked(invoke).mock.lastCall).toEqual([
        "request_thumbnails",
        { path: FILM, duration },
      ]);
    },
  );
});

describe("cancelThumbnails", () => {
  it("sends the path to cancel_thumbnails and resolves", async () => {
    vi.mocked(invoke).mockResolvedValueOnce(null);

    await cancelThumbnails(FILM);

    expect(vi.mocked(invoke).mock.lastCall).toEqual(["cancel_thumbnails", { path: FILM }]);
  });
});

describe.each([
  ["requestThumbnails", () => requestThumbnails("Movies/film.mkv", 10)],
  ["cancelThumbnails", () => cancelThumbnails("Movies/film.mkv")],
])("%s failing", (_name, command) => {
  it("rejects with the backend error as is", async () => {
    const refused = {
      kind: "invalid_argument",
      message: '"Movies/film.mkv" cannot be used: a full path is needed.',
      detail: null,
    };
    vi.mocked(invoke).mockRejectedValueOnce(refused);

    await expect(command()).rejects.toEqual(refused);
  });

  it("rejects with the normalised error when Tauri fails", async () => {
    vi.mocked(invoke).mockRejectedValueOnce("command not found");

    await expect(command()).rejects.toEqual({
      kind: "internal",
      message: "command not found",
      detail: null,
    });
  });
});

describe("assetUrl", () => {
  it("is Tauri's convertFileSrc of the path", () => {
    const poster = `${THUMBS}/poster.jpg`;

    const url = assetUrl(poster);

    expect(vi.mocked(convertFileSrc).mock.lastCall).toEqual([poster, "media"]);
    expect(url).toBe(asset(poster));
  });
});

describe("onThumbnails", () => {
  type TauriHandler = (event: { event: string; id: number; payload: unknown }) => void;

  beforeEach(() => {
    vi.mocked(listen).mockReset();
  });

  /** Subscribes with every `listen` succeeding; returns the handles the test needs. */
  async function subscribe() {
    const handlers = new Map<string, TauriHandler>();
    const unlistens = new Map<string, ReturnType<typeof vi.fn>>();
    vi.mocked(listen).mockImplementation(async (event, handler) => {
      const unlisten = vi.fn();
      handlers.set(String(event), handler as unknown as TauriHandler);
      unlistens.set(String(event), unlisten);
      return unlisten;
    });
    const received: ThumbnailEvent[] = [];
    const stop = await onThumbnails((event) => received.push(event));
    const emit = (event: string, payload: unknown) => {
      const handler = handlers.get(event);
      if (handler === undefined) throw new Error(`nothing listens to ${event}`);
      handler({ event, id: 1, payload });
    };
    return { stop, received, emit, unlistens };
  }

  it("listens to thumbnails://ready and thumbnails://failed", async () => {
    await subscribe();

    expect(vi.mocked(listen).mock.calls.map(([event]) => event).sort()).toEqual([
      "thumbnails://failed",
      "thumbnails://ready",
    ]);
  });

  it("hands on ready with the poster and the strip as asset URLs", async () => {
    const { received, emit } = await subscribe();
    const strip = [`${THUMBS}/strip-00.jpg`, `${THUMBS}/strip-01.jpg`];

    emit("thumbnails://ready", { path: FILM, poster: `${THUMBS}/poster.jpg`, strip });
    emit("thumbnails://ready", { path: "/videos/a.mp4", poster: `${THUMBS}/poster.jpg`, strip: [] });

    expect(received).toEqual([
      {
        type: "ready",
        path: FILM,
        thumbnails: { poster: asset(`${THUMBS}/poster.jpg`), strip: strip.map(asset) },
      },
      {
        type: "ready",
        path: "/videos/a.mp4",
        thumbnails: { poster: asset(`${THUMBS}/poster.jpg`), strip: [] },
      },
    ]);
  });

  it("hands on failed with the error as a BackendError", async () => {
    const { received, emit } = await subscribe();
    const failure = {
      kind: "ffmpeg_failed",
      message: "FFmpeg could not finish the work.",
      detail: "Invalid data found when processing input",
    };

    emit("thumbnails://failed", { path: FILM, error: failure });
    emit("thumbnails://failed", { path: "/videos/a.mp4", error: "worker gone" });

    expect(received).toEqual([
      { type: "failed", path: FILM, error: failure },
      {
        type: "failed",
        path: "/videos/a.mp4",
        error: { kind: "internal", message: "worker gone", detail: null },
      },
    ]);
  });

  it("resolves with one function that ends both subscriptions", async () => {
    const { stop, unlistens } = await subscribe();
    const ready = unlistens.get("thumbnails://ready");
    const failed = unlistens.get("thumbnails://failed");
    expect(ready).not.toHaveBeenCalled();
    expect(failed).not.toHaveBeenCalled();

    stop();

    expect(ready).toHaveBeenCalledTimes(1);
    expect(failed).toHaveBeenCalledTimes(1);
  });

  it("ends the first subscription and rejects with a BackendError when the second fails", async () => {
    const first = vi.fn();
    vi.mocked(listen)
      .mockResolvedValueOnce(first)
      .mockRejectedValueOnce("event.listen not allowed");

    await expect(onThumbnails(() => undefined)).rejects.toEqual({
      kind: "internal",
      message: "event.listen not allowed",
      detail: null,
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(first).toHaveBeenCalledTimes(1);
  });

  it("rejects with a BackendError when the first subscription fails", async () => {
    vi.mocked(listen)
      .mockRejectedValueOnce("event.listen not allowed")
      .mockResolvedValueOnce(vi.fn());

    await expect(onThumbnails(() => undefined)).rejects.toEqual({
      kind: "internal",
      message: "event.listen not allowed",
      detail: null,
    });
  });
});

const PROXY_FILE =
  "/Users/me/Library/Caches/io.github.juthoff.video-converter/proxies/0123456789abcdef.mp4";

describe("openPreview", () => {
  const sources: [string, PreviewSource][] = [
    ["direct", { kind: "direct", path: "/Users/me/Movies/Holiday.mp4", reason: null, ticket: null }],
    [
      "a proxy in the cache",
      { kind: "proxy", path: PROXY_FILE, reason: { kind: "audio", value: "ac3" }, ticket: null },
    ],
    [
      "a proxy still to build",
      { kind: "proxy", path: null, reason: { kind: "container", value: "matroska,webm" }, ticket: 3 },
    ],
  ];

  it.each(sources)("sends the path to open_preview and resolves with %s", async (_name, source) => {
    vi.mocked(invoke).mockResolvedValueOnce(source);

    await expect(openPreview(FILM)).resolves.toEqual(source);
    expect(vi.mocked(invoke).mock.lastCall).toEqual(["open_preview", { path: FILM }]);
  });
});

describe("cancelPreview", () => {
  it("sends the path and the ticket to cancel_preview and resolves", async () => {
    vi.mocked(invoke).mockResolvedValueOnce(null);

    await expect(cancelPreview(FILM, 3)).resolves.toBeFalsy();
    expect(vi.mocked(invoke).mock.lastCall).toEqual(["cancel_preview", { path: FILM, ticket: 3 }]);
  });
});

describe.each([
  ["openPreview", () => openPreview("Movies/film.mkv")],
  ["cancelPreview", () => cancelPreview("Movies/film.mkv", 3)],
])("%s failing", (_name, command) => {
  it("rejects with the backend error as is", async () => {
    const refused = {
      kind: "invalid_argument",
      message: '"Movies/film.mkv" cannot be used: a full path is needed.',
      detail: null,
    };
    vi.mocked(invoke).mockRejectedValueOnce(refused);

    await expect(command()).rejects.toEqual(refused);
  });

  it("rejects with the normalised error when Tauri fails", async () => {
    vi.mocked(invoke).mockRejectedValueOnce("command not found");

    await expect(command()).rejects.toEqual({
      kind: "internal",
      message: "command not found",
      detail: null,
    });
  });
});

describe("onProxy", () => {
  type TauriHandler = (event: { event: string; id: number; payload: unknown }) => void;

  const EVENTS = ["proxy://progress", "proxy://ready", "proxy://failed"];

  beforeEach(() => {
    vi.mocked(listen).mockReset();
  });

  /** Subscribes with every `listen` succeeding; returns the handles the test needs. */
  async function subscribe() {
    const handlers = new Map<string, TauriHandler>();
    const unlistens = new Map<string, ReturnType<typeof vi.fn>>();
    vi.mocked(listen).mockImplementation(async (event, handler) => {
      const unlisten = vi.fn();
      handlers.set(String(event), handler as unknown as TauriHandler);
      unlistens.set(String(event), unlisten);
      return unlisten;
    });
    const received: ProxyEvent[] = [];
    const stop = await onProxy((event) => received.push(event));
    const emit = (event: string, payload: unknown) => {
      const handler = handlers.get(event);
      if (handler === undefined) throw new Error(`nothing listens to ${event}`);
      handler({ event, id: 1, payload });
    };
    return { stop, received, emit, unlistens };
  }

  it("listens to proxy://progress, proxy://ready and proxy://failed", async () => {
    await subscribe();

    expect(vi.mocked(listen).mock.calls.map(([event]) => event).sort()).toEqual([...EVENTS].sort());
  });

  it("hands on progress with its fraction and ready with the proxy file's path", async () => {
    const { received, emit } = await subscribe();

    emit("proxy://progress", { path: FILM, fraction: 0.42 });
    emit("proxy://progress", { path: "/videos/a.mkv", fraction: 0 });
    emit("proxy://ready", { path: FILM, file: PROXY_FILE });

    expect(received).toEqual([
      { kind: "progress", path: FILM, fraction: 0.42 },
      { kind: "progress", path: "/videos/a.mkv", fraction: 0 },
      { kind: "ready", path: FILM, file: PROXY_FILE },
    ]);
  });

  it("hands on failed with the error as a BackendError", async () => {
    const { received, emit } = await subscribe();
    const failure = {
      kind: "ffmpeg_failed",
      message: "FFmpeg could not finish the work.",
      detail: "Conversion failed!",
    };

    emit("proxy://failed", { path: FILM, error: failure });
    emit("proxy://failed", { path: "/videos/a.mkv", error: "worker gone" });

    expect(received).toEqual([
      { kind: "failed", path: FILM, error: failure },
      {
        kind: "failed",
        path: "/videos/a.mkv",
        error: { kind: "internal", message: "worker gone", detail: null },
      },
    ]);
  });

  it("resolves with one function that ends all three subscriptions", async () => {
    const { stop, unlistens } = await subscribe();
    for (const event of EVENTS) expect(unlistens.get(event)).not.toHaveBeenCalled();

    stop();

    for (const event of EVENTS) expect(unlistens.get(event)).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["the second", 1],
    ["the third", 2],
  ])("ends the earlier subscriptions and rejects with a BackendError when %s fails", async (_name, failing) => {
    const earlier = Array.from({ length: failing }, () => vi.fn());
    for (const unlisten of earlier) vi.mocked(listen).mockResolvedValueOnce(unlisten);
    vi.mocked(listen)
      .mockRejectedValueOnce("event.listen not allowed")
      .mockResolvedValue(vi.fn());

    await expect(onProxy(() => undefined)).rejects.toEqual({
      kind: "internal",
      message: "event.listen not allowed",
      detail: null,
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    for (const unlisten of earlier) expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("rejects with a BackendError when the first subscription fails", async () => {
    vi.mocked(listen).mockRejectedValueOnce("event.listen not allowed").mockResolvedValue(vi.fn());

    await expect(onProxy(() => undefined)).rejects.toEqual({
      kind: "internal",
      message: "event.listen not allowed",
      detail: null,
    });
  });
});

describe("smallCover", () => {
  it.each([["/cache/thumbs/0123456789abcdef/cover.jpg"], [null]])(
    "sends the path to small_cover and resolves with %s",
    async (answer) => {
      vi.mocked(invoke).mockResolvedValueOnce(answer);

      await expect(smallCover(FILM)).resolves.toBe(answer);
      expect(vi.mocked(invoke).mock.lastCall).toEqual(["small_cover", { path: FILM }]);
    },
  );
});

describe("findCover", () => {
  it.each([
    ["the cover's path", "/Users/me/Movies/cover.jpg"],
    ["null for no cover", null],
  ])("sends the path to find_cover and resolves with %s", async (_name, answer) => {
    vi.mocked(invoke).mockResolvedValueOnce(answer);

    await expect(findCover(FILM)).resolves.toBe(answer);
    expect(vi.mocked(invoke).mock.lastCall).toEqual(["find_cover", { path: FILM }]);
  });

  it("rejects with the backend error as is", async () => {
    const refused = {
      kind: "io",
      message: "The folder of Film (2020).mkv could not be read.",
      detail: "os error 13",
    };
    vi.mocked(invoke).mockRejectedValueOnce(refused);

    await expect(findCover(FILM)).rejects.toEqual(refused);
  });

  it("rejects with the normalised error when Tauri fails", async () => {
    vi.mocked(invoke).mockRejectedValueOnce("command find_cover not found");

    await expect(findCover(FILM)).rejects.toEqual({
      kind: "internal",
      message: "command find_cover not found",
      detail: null,
    });
  });
});

describe("a Tauri function that throws at once", () => {
  /** What Tauri's functions throw outside the app, where its internals are missing. */
  function thrown(): never {
    throw new TypeError("window.__TAURI_INTERNALS__ is undefined");
  }

  it.each<[string, () => void, () => Promise<unknown>]>([
    ["getAppInfo", () => vi.mocked(invoke).mockImplementationOnce(thrown), () => getAppInfo()],
    ["pickFiles", () => vi.mocked(invoke).mockImplementationOnce(thrown), () => pickFiles()],
    ["pickFolders", () => vi.mocked(invoke).mockImplementationOnce(thrown), () => pickFolders()],
    [
      "onFilesDropped",
      () => webview.onDragDropEvent.mockImplementationOnce(thrown),
      () => onFilesDropped(() => undefined),
    ],
  ])("makes %s reject with a BackendError instead of throwing", async (_name, fail, call) => {
    fail();

    let pending: Promise<unknown> | undefined;
    expect(() => {
      pending = call();
    }).not.toThrow();
    await expect(pending).rejects.toEqual({
      kind: "internal",
      message: "window.__TAURI_INTERNALS__ is undefined",
      detail: null,
    });
  });
});

describe("export commands", () => {
  const JOB: ExportJob = {
    id: 7,
    source: FILM,
    target: "/videos/film.mp4",
    replace: false,
    class: "remux",
    lane: "remux",
    state: "waiting",
  };

  it("sends the path and the choices to add_export and resolves with the job", async () => {
    vi.mocked(invoke).mockResolvedValue(JOB);

    await expect(addExport(FILM)).resolves.toEqual(JOB);
    await addExport(FILM, { quality: 80, streams: { 1: "drop" } });
    await addExport(FILM, {}, "/videos/Picked.mp4");

    expect(vi.mocked(invoke).mock.calls).toEqual([
      ["add_export", { path: FILM, choices: {}, target: null }],
      ["add_export", { path: FILM, choices: { quality: 80, streams: { 1: "drop" } }, target: null }],
      ["add_export", { path: FILM, choices: {}, target: "/videos/Picked.mp4" }],
    ]);
  });

  it("plans without adding, and picks a name or the folder in Rust's dialogs", async () => {
    const preview: ExportPreview = {
      plan: {
        class: "remux",
        streams: [{ stream: 0, action: { type: "copy" }, isDefault: true, language: null }],
        addSilence: false,
        estimate: 3,
        brokenBy: [],
        reason: "Media Player does not play files in this container.",
      },
      target: "/videos/film.mp4",
    };
    vi.mocked(invoke).mockResolvedValueOnce(preview);
    vi.mocked(invoke).mockResolvedValueOnce("/videos/Picked.mp4");
    vi.mocked(invoke).mockResolvedValueOnce(null);
    vi.mocked(invoke).mockResolvedValueOnce(null);

    await expect(planExport(FILM, { quality: 80 })).resolves.toEqual(preview);
    await expect(pickOutput(FILM)).resolves.toBe("/videos/Picked.mp4");
    await expect(pickOutput(FILM)).resolves.toBeNull();
    await expect(pickOutputFolder()).resolves.toBeNull();

    expect(vi.mocked(invoke).mock.calls).toEqual([
      ["plan_export", { path: FILM, choices: { quality: 80 } }],
      ["pick_output", { path: FILM }],
      ["pick_output", { path: FILM }],
      ["pick_output_folder", undefined],
    ]);
  });

  it("sends the id of the job to the other commands", async () => {
    vi.mocked(invoke).mockResolvedValue(undefined);

    await cancelExport(7);
    await retryExport(7);
    await moveExport(7, 0);
    await removeExport(7);
    await showExport(7);
    vi.mocked(invoke).mockResolvedValue([JOB]);
    await expect(listExports()).resolves.toEqual([JOB]);
    vi.mocked(invoke).mockResolvedValue(["libx264", "h264_videotoolbox"]);
    await expect(availableEncoders()).resolves.toEqual(["libx264", "h264_videotoolbox"]);

    expect(vi.mocked(invoke).mock.calls).toEqual([
      ["cancel_export", { id: 7 }],
      ["retry_export", { id: 7 }],
      ["move_export", { id: 7, to: 0 }],
      ["remove_export", { id: 7 }],
      ["show_export", { id: 7 }],
      ["list_exports", undefined],
      ["available_encoders", undefined],
    ]);
  });
});

describe("onExports", () => {
  type TauriHandler = (event: { event: string; id: number; payload: unknown }) => void;

  beforeEach(() => {
    vi.mocked(listen).mockReset();
  });

  it("hands on the list and the progress, and ends both subscriptions", async () => {
    const handlers = new Map<string, TauriHandler>();
    const unlisten = vi.fn();
    vi.mocked(listen).mockImplementation(async (event, handler) => {
      handlers.set(String(event), handler as unknown as TauriHandler);
      return unlisten;
    });
    const received: ExportEvent[] = [];

    const stop = await onExports((event) => received.push(event));
    const progress = { id: 7, fraction: 0.5, speed: 2, secondsLeft: 30 };
    handlers.get("export://changed")?.({ event: "export://changed", id: 1, payload: [] });
    handlers.get("export://progress")?.({ event: "export://progress", id: 2, payload: progress });
    stop();

    expect(received).toEqual([
      { kind: "changed", jobs: [] },
      { kind: "progress", progress },
    ]);
    expect(unlisten).toHaveBeenCalledTimes(2);
  });

  it("ends the first subscription and rejects when the second fails", async () => {
    const unlisten = vi.fn();
    vi.mocked(listen).mockResolvedValueOnce(unlisten).mockRejectedValueOnce("no events");

    await expect(onExports(() => undefined)).rejects.toEqual({
      kind: "internal",
      message: "no events",
      detail: null,
    });
    expect(unlisten).toHaveBeenCalledTimes(1);
  });
});

describe("project commands", () => {
  const STATE: ProjectState = {
    project: {
      source: { path: FILM, size: 1234567, modifiedMs: 1700000000000 },
      edits: {
        sections: [
          { start: 0, end: 2, kept: true },
          { start: 2, end: 5, kept: false },
          { start: 5, end: 10, kept: true },
        ],
      },
      chapters: [],
      tags: [],
      choices: {},
      snap: "keyframe",
    },
    file: "/Users/me/Projects/film.vcproj",
    dirty: true,
    canUndo: true,
    canRedo: false,
    kept: [
      { start: 0, end: 2 },
      { start: 5, end: 10 },
    ],
    outputDuration: 7,
  };
  const OPENED: OpenedProject = { state: STATE, source: "changed", warnings: ["newer"] };
  const RECENT = ["/Users/me/Projects/film.vcproj", "/Users/me/Projects/other.vcproj"];

  it.each<[string, () => Promise<unknown>, string, unknown, unknown]>([
    ["newProject", () => newProject(FILM), "project_new", { path: FILM }, STATE],
    ["currentProject", () => currentProject(), "project_current", undefined, STATE],
    [
      "editProject",
      () => editProject({ type: "remove", start: 2, end: 5 }),
      "project_edit",
      { edit: { type: "remove", start: 2, end: 5 } },
      STATE,
    ],
    ["undoProject", () => undoProject(), "project_undo", undefined, STATE],
    ["redoProject", () => redoProject(), "project_redo", undefined, STATE],
    ["saveProject", () => saveProject(), "project_save", undefined, STATE],
    ["saveProjectAs", () => saveProjectAs(), "project_save_as", undefined, STATE],
    ["openProject", () => openProject(), "project_open", undefined, OPENED],
    ["openRecentProject", () => openRecentProject(1), "project_open_recent", { index: 1 }, OPENED],
    ["recentProjects", () => recentProjects(), "project_recent", undefined, RECENT],
    ["locateProjectSource", () => locateProjectSource(), "project_locate_source", undefined, STATE],
  ])("%s sends %s and resolves with the backend's answer", async (_name, call, command, args, answer) => {
    vi.mocked(invoke).mockResolvedValueOnce(answer);

    await expect(call()).resolves.toEqual(answer);
    expect(vi.mocked(invoke).mock.lastCall).toEqual([command, args]);
  });

  it.each<[string, () => Promise<unknown>]>([
    ["newProject", () => newProject(FILM)],
    ["currentProject", () => currentProject()],
    ["saveProject", () => saveProject()],
    ["saveProjectAs", () => saveProjectAs()],
    ["openProject", () => openProject()],
    ["openRecentProject", () => openRecentProject(0)],
    ["locateProjectSource", () => locateProjectSource()],
  ])("%s resolves with null when the user cancelled or nothing is open", async (_name, call) => {
    vi.mocked(invoke).mockResolvedValueOnce(null);

    await expect(call()).resolves.toBeNull();
  });

  it("rejects with the normalised error when a project command fails", async () => {
    vi.mocked(invoke).mockRejectedValueOnce("command project_save not found");

    await expect(saveProject()).rejects.toEqual({
      kind: "internal",
      message: "command project_save not found",
      detail: null,
    });
  });
});

describe("onProjectMenu", () => {
  type TauriHandler = (event: { event: string; id: number; payload: unknown }) => void;

  beforeEach(() => {
    vi.mocked(listen).mockReset();
  });

  it("listens to menu://project, hands on the action and resolves with Tauri's unlisten", async () => {
    const unlisten = vi.fn();
    let tauriHandler: TauriHandler | undefined;
    vi.mocked(listen).mockImplementationOnce(async (_event, handler) => {
      tauriHandler = handler as unknown as TauriHandler;
      return unlisten;
    });
    const received: ProjectMenuAction[] = [];

    const stop = await onProjectMenu((action) => received.push(action));
    for (const payload of ["open", "save", "save_as"]) {
      tauriHandler?.({ event: "menu://project", id: 1, payload });
    }

    expect(vi.mocked(listen).mock.calls.map(([event]) => event)).toEqual(["menu://project"]);
    expect(received).toEqual(["open", "save", "save_as"]);
    expect(stop).toBe(unlisten);
  });

  it("rejects with a BackendError when the subscription fails", async () => {
    vi.mocked(listen).mockRejectedValueOnce("event.listen not allowed");

    await expect(onProjectMenu(() => undefined)).rejects.toEqual({
      kind: "internal",
      message: "event.listen not allowed",
      detail: null,
    });
  });
});

describe("addProjectExport", () => {
  it("calls add_project_export without arguments and resolves with the job", async () => {
    const job = { id: 7, source: FILM, target: "/Users/me/Movies/Film (2020).mp4" };
    vi.mocked(invoke).mockResolvedValueOnce(job);

    await expect(addProjectExport()).resolves.toEqual(job);

    expect(vi.mocked(invoke).mock.lastCall).toEqual(["add_project_export", undefined]);
  });

  it("rejects with the normalised error", async () => {
    vi.mocked(invoke).mockRejectedValueOnce({
      kind: "invalid_argument",
      message: "There is no project to export.",
      detail: null,
    });

    await expect(addProjectExport()).rejects.toEqual({
      kind: "invalid_argument",
      message: "There is no project to export.",
      detail: null,
    });
  });
});

describe("requestKeyframes and cancelKeyframes", () => {
  it("send the path to request_keyframes and cancel_keyframes", async () => {
    vi.mocked(invoke).mockResolvedValue(null);

    await requestKeyframes(FILM);
    expect(vi.mocked(invoke).mock.lastCall).toEqual(["request_keyframes", { path: FILM }]);

    await cancelKeyframes(FILM);
    expect(vi.mocked(invoke).mock.lastCall).toEqual(["cancel_keyframes", { path: FILM }]);
  });

  it("reject with the normalised error", async () => {
    vi.mocked(invoke).mockRejectedValueOnce("command not found");

    await expect(requestKeyframes(FILM)).rejects.toEqual({
      kind: "internal",
      message: "command not found",
      detail: null,
    });
  });
});

describe("onKeyframes", () => {
  type TauriHandler = (event: { event: string; id: number; payload: unknown }) => void;

  beforeEach(() => {
    vi.mocked(listen).mockReset();
  });

  it("hands on ready and failed events, and its stop ends both subscriptions", async () => {
    const handlers = new Map<string, TauriHandler>();
    const unlistens: ReturnType<typeof vi.fn>[] = [];
    vi.mocked(listen).mockImplementation(async (event, handler) => {
      const unlisten = vi.fn();
      handlers.set(String(event), handler as unknown as TauriHandler);
      unlistens.push(unlisten);
      return unlisten;
    });
    const received: KeyframeEvent[] = [];

    const stop = await onKeyframes((event) => received.push(event));
    handlers.get("keyframes://ready")?.({
      event: "keyframes://ready",
      id: 1,
      payload: { path: FILM, times: [0, 1, 2.5] },
    });
    handlers.get("keyframes://failed")?.({
      event: "keyframes://failed",
      id: 2,
      payload: { path: FILM, error: "worker gone" },
    });
    stop();

    expect([...handlers.keys()].sort()).toEqual(["keyframes://failed", "keyframes://ready"]);
    expect(received).toEqual([
      { type: "ready", path: FILM, times: [0, 1, 2.5] },
      {
        type: "failed",
        path: FILM,
        error: { kind: "internal", message: "worker gone", detail: null },
      },
    ]);
    for (const unlisten of unlistens) expect(unlisten).toHaveBeenCalledOnce();
  });

  it("ends the first subscription and rejects when the second cannot start", async () => {
    const first = vi.fn();
    vi.mocked(listen).mockResolvedValueOnce(first).mockRejectedValueOnce("no events");

    await expect(onKeyframes(() => {})).rejects.toEqual({
      kind: "internal",
      message: "no events",
      detail: null,
    });
    expect(first).toHaveBeenCalledOnce();
  });
});
