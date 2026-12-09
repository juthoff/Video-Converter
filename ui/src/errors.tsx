/**
 * The one place where the app shows that a command failed. A component reports the error with
 * `useReportError()`; `ErrorBanner` shows the latest one until it is dismissed.
 *
 * Problems the user is expected to run into and fix, such as a missing FFmpeg, get their own
 * notice instead. The banner is for what should not happen.
 */
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useMemo,
  useState,
} from "react";
import { type BackendError, toBackendError } from "./backend";

interface Reported {
  error: BackendError;
  /**
   * Differs between two errors shown one after the other, so the banner starts fresh for each.
   * It starts again at 1 after a dismiss: a key for the banner, not an id for a report.
   */
  serial: number;
}

interface Errors {
  current: Reported | null;
  report: (error: unknown) => void;
  dismiss: () => void;
}

const ErrorContext = createContext<Errors | null>(null);

function useErrors(): Errors {
  const errors = useContext(ErrorContext);
  if (errors === null) {
    throw new Error("Errors can only be reported and shown inside an ErrorProvider.");
  }
  return errors;
}

/** Holds the error the banner shows. Wrap the app in it once. */
export function ErrorProvider({ children }: { children: ReactNode }) {
  const [current, setCurrent] = useState<Reported | null>(null);

  const report = useCallback((error: unknown) => {
    setCurrent((previous) => ({
      error: toBackendError(error),
      serial: (previous?.serial ?? 0) + 1,
    }));
  }, []);
  const dismiss = useCallback(() => setCurrent(null), []);

  const errors = useMemo(() => ({ current, report, dismiss }), [current, report, dismiss]);
  return <ErrorContext value={errors}>{children}</ErrorContext>;
}

/**
 * Returns the function that shows an error to the user. It takes whatever a failed call threw.
 * A newer error replaces the one on screen.
 */
export function useReportError(): (error: unknown) => void {
  return useErrors().report;
}

/**
 * The error on screen, or nothing when there is none.
 *
 * `onDismissed` runs after "Dismiss" removed the banner, and with it the button that had focus:
 * the caller uses it to put focus somewhere sensible.
 */
export function ErrorBanner({ onDismissed }: { onDismissed?: () => void }) {
  const { current, dismiss } = useErrors();
  if (current === null) return null;
  const onDismiss = () => {
    dismiss();
    onDismissed?.();
  };
  // The key resets "Details" to closed when another error arrives.
  return <Banner key={current.serial} error={current.error} onDismiss={onDismiss} />;
}

function Banner({ error, onDismiss }: { error: BackendError; onDismiss: () => void }) {
  const [detailShown, setDetailShown] = useState(false);

  // Message and detail can hold text from outside the app, FFmpeg's output or a file name for
  // example. They are only ever rendered as text.
  return (
    <div className="error-banner" role="alert">
      <p className="error-message">{error.message}</p>
      <div className="error-actions">
        {error.detail !== null && (
          <button
            type="button"
            aria-expanded={detailShown}
            onClick={() => setDetailShown((shown) => !shown)}
          >
            Details
          </button>
        )}
        <button type="button" onClick={onDismiss}>
          Dismiss
        </button>
      </div>
      {error.detail !== null && detailShown && (
        <pre className="error-detail">{error.detail}</pre>
      )}
    </div>
  );
}
