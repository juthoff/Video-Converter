import { useEffect, useState } from "react";
import { type AppInfo, getAppInfo } from "./backend";
import { VIEWS, type ViewId } from "./views/views";

export function App() {
  const [current, setCurrent] = useState<ViewId>("library");
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);

  useEffect(() => {
    let cancelled = false;
    getAppInfo()
      .then((info) => {
        if (!cancelled) setAppInfo(info);
      })
      // Outside Tauri (plain `npm run dev` in a browser) there is no backend; the footer stays empty.
      .catch(() => undefined);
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
        <footer className="app-info">{appInfo && `${appInfo.name} ${appInfo.version}`}</footer>
      </nav>
      <main className="view">
        <h1>{view.title}</h1>
        <p className="placeholder">{view.summary}</p>
      </main>
    </div>
  );
}
