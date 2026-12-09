/**
 * Scenarios and the attributes they check:
 * 1. The provider renders its children and nothing of its own: container markup.
 * 2. The banner shows nothing until an error is reported: role `alert`.
 * 3. A reported backend error shows its message, with the detail behind "Details": role
 *    `alert`, its text, detail visibility, `aria-expanded`.
 * 4. An error without detail offers no "Details" button: buttons in the alert.
 * 5. Anything that is not a backend error is shown as `toBackendError` turns it: alert text for
 *    an `Error`, a string and a number.
 * 6. "Dismiss" removes the alert: role `alert`.
 * 7. "Dismiss" runs `onDismissed` once, and "Details" does not: calls to `onDismissed`, role
 *    `alert`.
 * 8. "Details" is closed again when another error, or the same one again, replaces an error
 *    whose detail was open: alert text, `aria-expanded`, detail visibility.
 * 9. A second report replaces the first: number of alerts, their text.
 * 10. `useReportError` outside the provider throws an error naming `ErrorProvider`: thrown
 *     message.
 */
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ErrorBanner, ErrorProvider, useReportError } from "./errors";

/** A button that reports `error` when pressed, as a component would after a failed command. */
function Reporter({ error, label = "Report" }: { error: unknown; label?: string }) {
  const report = useReportError();
  return (
    <button type="button" onClick={() => report(error)}>
      {label}
    </button>
  );
}

function renderWithBanner(error: unknown) {
  render(
    <ErrorProvider>
      <ErrorBanner />
      <Reporter error={error} />
    </ErrorProvider>,
  );
}

async function report(label = "Report") {
  await userEvent.click(screen.getByRole("button", { name: label }));
}

const IO_ERROR = {
  kind: "io",
  message: "The project could not be saved.",
  detail: "disk full (os error 28)",
};

describe("ErrorProvider", () => {
  it("renders its children and nothing of its own", () => {
    const { container } = render(
      <ErrorProvider>
        <p>child</p>
      </ErrorProvider>,
    );

    expect(container.innerHTML).toBe("<p>child</p>");
  });
});

describe("ErrorBanner", () => {
  it("shows nothing until an error is reported", () => {
    renderWithBanner(IO_ERROR);

    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("shows a reported error's message, with the detail behind Details", async () => {
    renderWithBanner(IO_ERROR);

    await report();

    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent(IO_ERROR.message);
    const details = within(alert).getByRole("button", { name: "Details" });
    expect(details).toHaveAttribute("aria-expanded", "false");
    const hiddenDetail = within(alert).queryByText(IO_ERROR.detail);
    // Not shown means either not rendered or rendered hidden.
    if (hiddenDetail !== null) expect(hiddenDetail).not.toBeVisible();

    await userEvent.click(details);

    expect(within(alert).getByText(IO_ERROR.detail)).toBeVisible();
    expect(details).toHaveAttribute("aria-expanded", "true");
  });

  it("offers no Details button for an error without detail", async () => {
    renderWithBanner({ ...IO_ERROR, detail: null });

    await report();

    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent(IO_ERROR.message);
    expect(within(alert).queryByRole("button", { name: "Details" })).not.toBeInTheDocument();
  });

  it.each([
    ["an Error", new Error("boom"), "boom"],
    ["a string", "command save_project not found", "command save_project not found"],
    ["a number", 42, "Something went wrong inside the app."],
  ])("shows %s the way toBackendError turns it", async (_name, error, message) => {
    renderWithBanner(error);

    await report();

    expect(screen.getByRole("alert")).toHaveTextContent(message);
  });

  it("removes the alert when Dismiss is pressed", async () => {
    renderWithBanner(IO_ERROR);
    await report();

    await userEvent.click(
      within(screen.getByRole("alert")).getByRole("button", { name: "Dismiss" }),
    );

    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("calls onDismissed once when Dismiss is pressed, and not for Details", async () => {
    const onDismissed = vi.fn();
    render(
      <ErrorProvider>
        <ErrorBanner onDismissed={onDismissed} />
        <Reporter error={IO_ERROR} />
      </ErrorProvider>,
    );
    await report();
    const alert = screen.getByRole("alert");

    await userEvent.click(within(alert).getByRole("button", { name: "Details" }));
    expect(onDismissed).not.toHaveBeenCalled();

    await userEvent.click(within(alert).getByRole("button", { name: "Dismiss" }));

    expect(onDismissed).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it.each([
    [
      "another error",
      { kind: "invalid_argument", message: "The name is empty.", detail: "field: name" },
    ],
    ["the same error again", IO_ERROR],
  ])("closes Details again when %s replaces an error with open detail", async (_name, second) => {
    render(
      <ErrorProvider>
        <ErrorBanner />
        <Reporter error={IO_ERROR} label="First" />
        <Reporter error={second} label="Second" />
      </ErrorProvider>,
    );
    await report("First");
    await userEvent.click(
      within(screen.getByRole("alert")).getByRole("button", { name: "Details" }),
    );
    expect(within(screen.getByRole("alert")).getByText(IO_ERROR.detail)).toBeVisible();

    await report("Second");

    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent(second.message);
    expect(within(alert).getByRole("button", { name: "Details" })).toHaveAttribute(
      "aria-expanded",
      "false",
    );
    const hiddenDetail = within(alert).queryByText(second.detail);
    // Not shown means either not rendered or rendered hidden.
    if (hiddenDetail !== null) expect(hiddenDetail).not.toBeVisible();
  });

  it("replaces the first error with the second", async () => {
    render(
      <ErrorProvider>
        <ErrorBanner />
        <Reporter error={IO_ERROR} label="First" />
        <Reporter
          error={{ kind: "invalid_argument", message: "The name is empty.", detail: null }}
          label="Second"
        />
      </ErrorProvider>,
    );

    await report("First");
    await report("Second");

    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(screen.getByRole("alert")).toHaveTextContent("The name is empty.");
    expect(screen.queryByText(IO_ERROR.message)).not.toBeInTheDocument();
  });
});

describe("useReportError", () => {
  it("throws an error naming ErrorProvider when used outside it", () => {
    // React logs the render error before it reaches the test; keep the output readable.
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => undefined);
    try {
      expect(() => render(<Reporter error={IO_ERROR} />)).toThrow(/ErrorProvider/);
    } finally {
      consoleError.mockRestore();
    }
  });
});
