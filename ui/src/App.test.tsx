/**
 * Scenarios and the attributes they check:
 * 1. The app starts on the library view and offers all four views: heading, nav buttons,
 *    `aria-current`.
 * 2. A navigation button switches the view: heading, `aria-current`.
 * 3. The footer shows the app version the backend reports: footer text.
 * 4. The sidebar shows the FFmpeg version in use, with its path on hover: text `FFmpeg 9.1`,
 *    its `title`.
 * 5. FFmpeg not found is shown in the sidebar with the reason on hover, and the views still
 *    work: text `FFmpeg not found`, its `title`, heading, nav buttons.
 * 6. Any other FFmpeg failure is shown as not usable: text `FFmpeg not usable`.
 */
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";

/** What the fake backend answers to `ffmpeg_status`; each test may replace it. */
const backend = vi.hoisted(() => ({
  ffmpegStatus: (): Promise<unknown> => Promise.resolve(null),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (command: string) => {
    if (command === "app_info") return { name: "Video Converter", version: "9.9.9" };
    if (command === "ffmpeg_status") return backend.ffmpegStatus();
    throw new Error(`unexpected command ${command}`);
  }),
}));

const FFMPEG_STATUS = {
  source: "path",
  ffmpeg: { path: "/opt/homebrew/bin/ffmpeg", version: "9.1" },
  ffprobe: { path: "/opt/homebrew/bin/ffprobe", version: "9.1" },
};

const NOT_FOUND_MESSAGE =
  "FFmpeg was not found. Install FFmpeg 6.0 or newer and make sure it is on your PATH.";

function sidebar() {
  return within(screen.getByRole("navigation", { name: "Views" }));
}

beforeEach(() => {
  backend.ffmpegStatus = () => Promise.resolve(FFMPEG_STATUS);
});

describe("App", () => {
  it("starts on the library view and offers all four views", () => {
    render(<App />);

    expect(screen.getByRole("heading", { level: 1, name: "Library" })).toBeInTheDocument();
    for (const name of ["Library", "Editor", "Export", "Queue"]) {
      expect(screen.getByRole("button", { name })).toBeInTheDocument();
    }
    expect(screen.getByRole("button", { name: "Library" })).toHaveAttribute("aria-current", "page");
  });

  it("switches the view when a navigation button is pressed", async () => {
    render(<App />);

    await userEvent.click(screen.getByRole("button", { name: "Editor" }));

    expect(screen.getByRole("heading", { level: 1, name: "Editor" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Editor" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("button", { name: "Library" })).not.toHaveAttribute("aria-current");
  });

  it("shows the version the backend reports", async () => {
    render(<App />);

    expect(await screen.findByText("Video Converter 9.9.9")).toBeInTheDocument();
  });

  it("shows the FFmpeg version in the sidebar with its path on hover", async () => {
    render(<App />);

    const ffmpeg = await sidebar().findByText("FFmpeg 9.1");

    expect(ffmpeg).toHaveAttribute("title", "/opt/homebrew/bin/ffmpeg");
  });

  it("shows FFmpeg not found with the reason on hover and keeps the views working", async () => {
    backend.ffmpegStatus = () =>
      Promise.reject({ kind: "ffmpeg_not_found", message: NOT_FOUND_MESSAGE, detail: null });

    render(<App />);

    const ffmpeg = await sidebar().findByText("FFmpeg not found");
    expect(ffmpeg).toHaveAttribute("title", NOT_FOUND_MESSAGE);
    expect(screen.getByRole("heading", { level: 1, name: "Library" })).toBeInTheDocument();
    for (const name of ["Library", "Editor", "Export", "Queue"]) {
      expect(screen.getByRole("button", { name })).toBeInTheDocument();
    }
  });

  it.each(["ffmpeg_too_old", "ffmpeg_missing_encoder", "ffmpeg_unusable", "internal"])(
    "shows FFmpeg not usable when the check fails with %s",
    async (kind) => {
      backend.ffmpegStatus = () =>
        Promise.reject({ kind, message: "FFmpeg cannot be used.", detail: null });

      render(<App />);

      expect(await sidebar().findByText("FFmpeg not usable")).toBeInTheDocument();
    },
  );
});
