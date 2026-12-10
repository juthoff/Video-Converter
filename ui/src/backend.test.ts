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
 * 15. `expandPaths` sends the paths to `expand_paths` and resolves with what the backend found
 *     (files, `leftOut`, `skippedDeep`, `maxFiles`, `maxDepth`): arguments passed to `invoke`,
 *     resolved value.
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
 * 31. `assetUrl` is Tauri's `convertFileSrc` of the path: argument passed to `convertFileSrc`,
 *     return value.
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
 * 39. `cancelPreview` sends the path to `cancel_preview` and resolves: arguments passed to
 *     `invoke`, resolution.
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
 *     backend sent it (not an asset URL), or with null when there is none: arguments passed to
 *     `invoke`, resolved value.
 * 47. A rejected `find_cover` rejects with the normalised error, a backend error as is:
 *     rejection value.
 *
 * Failures thrown at once
 * 48. A Tauri function that throws instead of rejecting still makes the call reject (not throw)
 *     with a `BackendError`, for a command (`getAppInfo`), both pickers and `onFilesDropped`:
 *     whether the call throws, rejection value.
 */
import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  type DropEvent,
  type ErrorKind,
  type ExpandedPaths,
  type FfmpegStatus,
  type MediaInfo,
  type PreviewSource,
  type ProxyEvent,
  type Settings,
  type ThumbnailEvent,
  VIDEO_EXTENSIONS,
  assetUrl,
  cancelPreview,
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
  toBackendError,
  updateSettings,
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
      leftOut: "entries",
      skippedDeep: true,
      maxFiles: 10000,
      maxDepth: 16,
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

describe("ErrorKind", () => {
  it("includes ffmpeg_failed, and a backend error of that kind passes through", () => {
    const kind: ErrorKind = "ffmpeg_failed";

    expect(
      toBackendError({ kind, message: "FFmpeg could not finish the work.", detail: "x" }).kind,
    ).toBe("ffmpeg_failed");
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

    expect(vi.mocked(convertFileSrc).mock.lastCall?.[0]).toBe(poster);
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
    ["direct", { kind: "direct", path: "/Users/me/Movies/Holiday.mp4", reason: null }],
    [
      "a proxy in the cache",
      { kind: "proxy", path: PROXY_FILE, reason: { kind: "audio", value: "ac3" } },
    ],
    [
      "a proxy still to build",
      { kind: "proxy", path: null, reason: { kind: "container", value: "matroska,webm" } },
    ],
  ];

  it.each(sources)("sends the path to open_preview and resolves with %s", async (_name, source) => {
    vi.mocked(invoke).mockResolvedValueOnce(source);

    await expect(openPreview(FILM)).resolves.toEqual(source);
    expect(vi.mocked(invoke).mock.lastCall).toEqual(["open_preview", { path: FILM }]);
  });
});

describe("cancelPreview", () => {
  it("sends the path to cancel_preview and resolves", async () => {
    vi.mocked(invoke).mockResolvedValueOnce(null);

    await expect(cancelPreview(FILM)).resolves.toBeFalsy();
    expect(vi.mocked(invoke).mock.lastCall).toEqual(["cancel_preview", { path: FILM }]);
  });
});

describe.each([
  ["openPreview", () => openPreview("Movies/film.mkv")],
  ["cancelPreview", () => cancelPreview("Movies/film.mkv")],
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
    ["pickFiles", () => vi.mocked(open).mockImplementationOnce(thrown), () => pickFiles()],
    ["pickFolders", () => vi.mocked(open).mockImplementationOnce(thrown), () => pickFolders()],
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
