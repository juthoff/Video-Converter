import { useEffect, useState } from "react";
import {
  type AppInfo,
  type BackendError,
  type FfmpegStatus,
  getAppInfo,
  getFfmpegStatus,
} from "./backend";
import { VIEWS, type ViewId } from "./views/views";

/** The outcome of the FFmpeg check, once it is in. */
type FfmpegCheck = { status: FfmpegStatus } | { error: BackendError };

/** One line for the sidebar: the version in use, or that there is none. Details on hover. */
function FfmpegLine({ check }: { check: FfmpegCheck }) {
  if ("status" in check) {
    const { path, version } = check.status.ffmpeg;
    return <div title={path}>FFmpeg {version}</div>;
  }
  const label = check.error.kind === "ffmpeg_not_found" ? "FFmpeg not found" : "FFmpeg not usable";
  return <div title={check.error.message}>{label}</div>;
}

export function App() {
  const [current, setCurrent] = useState<ViewId>("library");
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [ffmpeg, setFfmpeg] = useState<FfmpegCheck | null>(null);

  useEffect(() => {
    let cancelled = false;
    getAppInfo()
      .then((info) => {
        if (!cancelled) setAppInfo(info);
      })
      // Outside Tauri (plain `npm run dev` in a browser) there is no backend; this line stays
      // empty, and the FFmpeg line below says "not usable".
      .catch(() => undefined);
    getFfmpegStatus().then(
      (status) => {
        if (!cancelled) setFfmpeg({ status });
      },
      (error: BackendError) => {
        if (!cancelled) setFfmpeg({ error });
      },
    );
    return () => {
      cancelled = true;
    };
  }, []);

  const view = VIEWS.find((candidate) => candidate.id === current) ?? VIEWS[0];

  return (
    <div className="app">
      <nav className="sidebar" aria-label="Views">
        {VIEWS.map(({ id, title }) => (
          <button
            key={id}
            type="button"
            className="nav-button"
            aria-current={id === current ? "page" : undefined}
            onClick={() => setCurrent(id)}
          >
            {title}
          </button>
        ))}
        <footer className="app-info">
          {appInfo && (
            <div>
              {appInfo.name} {appInfo.version}
            </div>
          )}
          {ffmpeg && <FfmpegLine check={ffmpeg} />}
        </footer>
      </nav>
      <main className="view">
        <h1>{view.title}</h1>
        <p className="placeholder">{view.summary}</p>
      </main>
    </div>
  );
}
