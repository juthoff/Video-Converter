/**
 * Scenarios and the attributes they check:
 * 1. The reason is given in the sentence `proxyReasonText` makes of it: text.
 * 2. A known fraction fills a `<progress>` "Building preview" up to 1 and is written as a
 *    percentage: role `progressbar` and its name, tag, `value`, `max`, text "42 %", "0 %",
 *    "100 %".
 * 3. An unknown fraction leaves the bar without a value (the browser shows it as busy) and
 *    writes no percentage: `value` attribute, `max`, text with "%".
 * 4. Cancel calls `onCancel` once: calls of the callback.
 */
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { ProxyReason } from "../backend";
import { ProxyProgress } from "./ProxyProgress";

const AC3: ProxyReason = { kind: "audio", value: "ac3" };

function bar() {
  return screen.getByRole("progressbar", { name: "Building preview" });
}

describe("ProxyProgress", () => {
  it("gives the reason in words", () => {
    render(<ProxyProgress reason={AC3} fraction={null} onCancel={() => undefined} />);

    expect(
      screen.getByText("This file's audio (AC-3) cannot be played here directly."),
    ).toBeInTheDocument();
  });

  it.each([
    [0.42, "0.42", "42 %"],
    [0, "0", "0 %"],
    [1, "1", "100 %"],
  ])("fills the bar to %s of 1 and writes it as a percentage", (fraction, value, text) => {
    render(<ProxyProgress reason={AC3} fraction={fraction} onCancel={() => undefined} />);

    expect(bar().tagName).toBe("PROGRESS");
    expect(bar()).toHaveAttribute("value", value);
    expect(bar()).toHaveAttribute("max", "1");
    expect(screen.getByText(text)).toBeInTheDocument();
  });

  it("leaves the bar without a value and writes no percentage while the fraction is unknown", () => {
    render(<ProxyProgress reason={AC3} fraction={null} onCancel={() => undefined} />);

    expect(bar()).not.toHaveAttribute("value");
    expect(bar()).toHaveAttribute("max", "1");
    expect(screen.queryByText(/%/)).not.toBeInTheDocument();
  });

  it("calls onCancel once when Cancel is pressed", async () => {
    const onCancel = vi.fn();
    render(<ProxyProgress reason={AC3} fraction={0.42} onCancel={onCancel} />);

    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));

    expect(onCancel).toHaveBeenCalledTimes(1);
  });
});
