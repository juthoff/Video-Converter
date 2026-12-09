import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { App } from "./App";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (command: string) => {
    if (command === "app_info") return { name: "Video Converter", version: "9.9.9" };
    throw new Error(`unexpected command ${command}`);
  }),
}));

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
});
