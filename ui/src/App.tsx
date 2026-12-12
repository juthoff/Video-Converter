import { type ComponentType, useCallback, useEffect, useRef, useState } from "react";
import {
  type AppInfo,
  type BackendError,
  type FfmpegStatus,
  getAppInfo,
  getFfmpegStatus,
  hasBackend,
  toBackendError,
} from "./backend";
import { ErrorBanner, ErrorProvider, useReportError } from "./errors";
import { ExportProvider } from "./export/ExportProvider";
import { QueueProvider, useUnfinished } from "./queue/QueueProvider";
import { FfmpegNotice } from "./FfmpegNotice";
import { DropZone } from "./library/DropZone";
import { LibraryProvider } from "./library/LibraryProvider";
import { useRoute } from "./route";
import { Sidebar } from "./Sidebar";
import { Editor } from "./views/Editor";
import { Export } from "./views/Export";
import { Library } from "./views/Library";
import { Queue } from "./views/Queue";
import { VIEWS, type ViewId } from "./views/views";

const VIEW_COMPONENTS: Record<ViewId, ComponentType> = {
  library: Library,
  editor: Editor,
  export: Export,
  queue: Queue,
};

/** The outcome of the FFmpeg check, once it is in. */
type FfmpegCheck = { status: FfmpegStatus } | { error: BackendError };

/**
 * Whether the check failed for a reason the user can fix by installing or choosing an FFmpeg.
 * Those failures get the notice; anything else is a fault of the app and goes to the banner.
 */
function isFfmpegSetupProblem(error: BackendError): boolean {
  return error.kind.startsWith("ffmpeg_");
}

/** One line for the sidebar: the version in use, or that there is none. Details on hover. */
function FfmpegLine({ check }: { check: FfmpegCheck }) {
  if ("status" in check) {
    const { path, version } = check.status.ffmpeg;
    return <div title={path}>FFmpeg {version}</div>;
  }
  const label = check.error.kind === "ffmpeg_not_found" ? "FFmpeg not found" : "FFmpeg not usable";
  return <div title={check.error.message}>{label}</div>;
}

/** The FFmpeg check: its latest outcome, whether one is running, and how to run it again. */
function useFfmpegCheck(enabled: boolean) {
  const reportError = useReportError();
  const [check, setCheck] = useState<FfmpegCheck | null>(null);
  const [checking, setChecking] = useState(false);
  // Counts the checks, so that an answer overtaken by a newer check is dropped.
  const latest = useRef(0);

  const run = useCallback(() => {
    const serial = ++latest.current;
    setChecking(true);
    getFfmpegStatus()
      .then(
        (status): FfmpegCheck => ({ status }),
        (error: unknown): FfmpegCheck => ({ error: toBackendError(error) }),
      )
      .then((outcome) => {
        if (serial !== latest.current) return;
        setCheck(outcome);
        setChecking(false);
        if ("error" in outcome && !isFfmpegSetupProblem(outcome.error)) reportError(outcome.error);
      });
  }, [reportError]);

  useEffect(() => {
    if (!enabled) return;
    run();
    // Drops the answer of a check that is still running.
    return () => {
      latest.current += 1;
    };
  }, [enabled, run]);

  // Whether the user asked for another check, as opposed to the one at the start.
  const [checkedAgain, setCheckedAgain] = useState(false);
  const checkAgain = useCallback(() => {
    setCheckedAgain(true);
    run();
  }, [run]);

  return { check, checking, checkedAgain, checkAgain };
}

function Shell() {
  const reportError = useReportError();
  const [current, navigate] = useRoute();
  const unfinished = useUnfinished();
  // Read once: the backend does not come or go while the window is open.
  const [backend] = useState(hasBackend);
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const ffmpeg = useFfmpegCheck(backend);

  useEffect(() => {
    if (!backend) return;
    let cancelled = false;
    getAppInfo().then(
      (info) => {
        if (!cancelled) setAppInfo(info);
      },
      (error: unknown) => {
        if (!cancelled) reportError(error);
      },
    );
    return () => {
      cancelled = true;
    };
  }, [backend, reportError]);

  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      // Ctrl is the habit on Windows and Linux, Cmd on macOS; both work everywhere, because
      // either can be taken by the system (Ctrl+1 switches desktops on some Macs).
      if (!(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey) return;
      if (event.repeat) return;
      // The physical key, not the character: on a French keyboard the digit row types `&é"'`
      // without Shift.
      const digit = /^(?:Digit|Numpad)([1-9])$/.exec(event.code)?.[1];
      const view = digit === undefined ? undefined : VIEWS[Number(digit) - 1];
      if (view === undefined) return;
      event.preventDefault();
      navigate(view.id);
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [navigate]);

  // After a switch the heading takes focus: a screen reader announces the new view, and Tab
  // continues inside it. Not on the first render, where nothing was switched.
  const heading = useRef<HTMLHeadingElement>(null);
  const shown = useRef(current);
  useEffect(() => {
    if (shown.current === current) return;
    shown.current = current;
    heading.current?.focus();
  }, [current]);

  // Files can be dropped on any view; they arrive in the Library, so that is what is shown.
  const showLibrary = useCallback(() => navigate("library"), [navigate]);

  const view = VIEWS.find((candidate) => candidate.id === current) ?? VIEWS[0];
  const View = VIEW_COMPONENTS[current];
  const ffmpegProblem =
    ffmpeg.check !== null && "error" in ffmpeg.check && isFfmpegSetupProblem(ffmpeg.check.error)
      ? ffmpeg.check.error
      : null;

  // The banner and the notice take their buttons with them when they go. Focus would fall
  // back to the top of the window; the heading keeps the user where they were.
  const focusHeading = useCallback(() => heading.current?.focus(), []);
  const hadFfmpegProblem = useRef(false);
  useEffect(() => {
    // Only when focus went with the notice. Elsewhere the user has moved on and keeps it.
    const focusLost = document.activeElement === document.body;
    if (hadFfmpegProblem.current && ffmpegProblem === null && focusLost) focusHeading();
    hadFfmpegProblem.current = ffmpegProblem !== null;
  }, [ffmpegProblem, focusHeading]);

  return (
    <div className="app">
      <DropZone onDropped={showLibrary} />
      <Sidebar current={current} onSelect={navigate} badges={{ queue: unfinished }}>
        {!backend && <div>Browser preview, no backend</div>}
        {appInfo && (
          <div>
            {appInfo.name} {appInfo.version}
          </div>
        )}
        {ffmpeg.check && <FfmpegLine check={ffmpeg.check} />}
      </Sidebar>
      <div className="content">
        <ErrorBanner onDismissed={focusHeading} />
        {ffmpegProblem && (
          <FfmpegNotice
            message={ffmpegProblem.message}
            checking={ffmpeg.checking}
            checkedAgain={ffmpeg.checkedAgain}
            onCheckAgain={ffmpeg.checkAgain}
          />
        )}
        <main className="view">
          <h1 ref={heading} tabIndex={-1}>
            {view.title}
          </h1>
          <View />
        </main>
      </div>
    </div>
  );
}

export function App() {
  return (
    <ErrorProvider>
      {/* Above the views, so that the list and the export choices outlive a switch between them. */}
      <LibraryProvider>
        <ExportProvider>
          <QueueProvider>
            <Shell />
          </QueueProvider>
        </ExportProvider>
      </LibraryProvider>
    </ErrorProvider>
  );
}
