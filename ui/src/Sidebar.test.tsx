/**
 * Scenarios and the attributes they check:
 * 1. A badge above 0 shows its number on its view's entry, and the entry's name says what it
 *    counts: text of the badge, accessible name of the button.
 * 2. A badge of 0, or none, shows nothing: the buttons' names, no badge.
 */
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Sidebar } from "./Sidebar";

describe("Sidebar", () => {
  it("shows a badge above 0 on its view's entry", () => {
    render(<Sidebar current="library" onSelect={() => undefined} badges={{ queue: 3 }} />);

    const queue = screen.getByRole("button", { name: "Queue, 3 unfinished" });
    expect(queue).toHaveTextContent("Queue3");
    expect(screen.getByRole("button", { name: "Library" })).toBeInTheDocument();
  });

  it("shows no badge of 0", () => {
    render(<Sidebar current="library" onSelect={() => undefined} badges={{ queue: 0 }} />);

    expect(screen.getByRole("button", { name: "Queue" })).toHaveTextContent(/^Queue$/);
  });
});
