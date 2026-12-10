import { useEffect, useRef, useState } from "react";
import {
  assetUrl,
  cancelPreview,
  type MediaInfo,
  onProxy,
  openPreview,
  type ProxyReason,
  toBackendError,
} from "../backend";
import { mainVideo } from "../format";
import { Player } from "./Player";
import { ProxyProgress } from "./ProxyProgress";

type State =
  | { phase: "opening" }
  | { phase: "playing"; src: string }
  | { phase: "building"; reason: ProxyReason; fraction: number | null }
  | { phase: "failed"; message: string }
  | { phase: "cancelled" };

/**
 * The preview of one file: the player once there is something to play, and before that the
 * state of the proxy the file may need.
 *
 * A file that cannot be previewed is an outcome shown here, not an error of the app, so
 * nothing goes to the error banner.
 */
export function Preview({ path, media }: { path: string; media: MediaInfo }) {
  const [state, setState] = useState<State>({ phase: "opening" });
  // Counted up by "Build preview" to run the effect below again for the same file.
  const [attempt, setAttempt] = useState(0);
  // The ticket of the proxy that the backend is making for `path` and that nobody cancelled yet.
  // A ref: the effect's cleanup needs the value of now, not the one of the render it was created
  // in.
  const building = useRef<number | null>(null);
  const stopBuilding = (at: string) => {
    const ticket = building.current;
    building.current = null;
    if (ticket !== null) cancelPreview(at, ticket).catch(() => undefined);
  };

  useEffect(() => {
    let current = true;
    let stopListening: (() => void) | undefined;
    setState({ phase: "opening" });
    // Whether "ready" or "failed" came for this opening: the proxy is then no longer in work.
    let settled = false;

    const open = () =>
      openPreview(path).then(
        (source) => {
          if (!current) {
            // Opened for a file that is no longer shown: a proxy just started is not wanted,
            // unless the file is shown again by now. The backend tells that by the ticket.
            if (source.ticket !== null) {
              cancelPreview(path, source.ticket).catch(() => undefined);
            }
            return;
          }
          if (source.path !== null) {
            setState({ phase: "playing", src: assetUrl(source.path) });
          } else if (source.reason !== null && !settled) {
            // Not over an event that came first: "ready" may have arrived already, and then
            // there is nothing left to show as building, or to cancel later.
            building.current = source.ticket;
            setState((was) =>
              was.phase === "opening"
                ? { phase: "building", reason: source.reason as ProxyReason, fraction: null }
                : was,
            );
          }
        },
        (error: unknown) => {
          if (current) setState({ phase: "failed", message: toBackendError(error).message });
        },
      );

    // INVARIANT: the preview is opened once the subscription is complete, not merely started
    // (`onProxy` listens to its three events one after the other). The backend may send
    // progress, or even "ready", before the answer to `openPreview` is back.
    onProxy((event) => {
      if (!current || event.path !== path) return;
      if (event.kind === "progress") {
        setState((was) => (was.phase === "building" ? { ...was, fraction: event.fraction } : was));
      } else if (event.kind === "ready") {
        settled = true;
        building.current = null;
        setState({ phase: "playing", src: assetUrl(event.file) });
      } else {
        settled = true;
        building.current = null;
        setState({ phase: "failed", message: event.error.message });
      }
    }).then(
      (stop) => {
        if (!current) {
          // Gone before it was subscribed (StrictMode's first run): nothing was opened.
          stop();
          return;
        }
        stopListening = stop;
        void open();
      },
      (error: unknown) => {
        if (current) setState({ phase: "failed", message: toBackendError(error).message });
      },
    );

    return () => {
      current = false;
      stopListening?.();
      stopBuilding(path);
    };
  }, [path, attempt]);

  switch (state.phase) {
    case "opening":
      return <p role="status">Opening preview…</p>;
    case "playing":
      return (
        // The source's frame rate and length hold for a proxy too: it keeps every frame of the
        // source at its own time (`proxy_args` in `crates/vc-ffmpeg/src/proxy.rs`, ADR 0009).
        <Player
          src={state.src}
          frameRate={mainVideo(media)?.video?.frameRate ?? null}
          duration={media.duration}
        />
      );
    case "building":
      return (
        <ProxyProgress
          reason={state.reason}
          fraction={state.fraction}
          onCancel={() => {
            stopBuilding(path);
            setState({ phase: "cancelled" });
          }}
        />
      );
    case "failed":
      return <p role="alert">{state.message}</p>;
    case "cancelled":
      return (
        <div className="proxy-progress">
          <p>Preview cancelled.</p>
          <button type="button" onClick={() => setAttempt((count) => count + 1)}>
            Build preview
          </button>
        </div>
      );
  }
}
