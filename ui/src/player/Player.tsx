import { type KeyboardEvent, useRef, useState } from "react";
import type { Rational } from "../backend";
import { FALLBACK_RATE, formatTimecode, frameAt, frameStart, stepFrames } from "./timecode";

/**
 * Plays one file: play and pause, one frame back and forward, a position slider and the
 * timecode of the frame that is shown.
 *
 * The `<video>` element is the only holder of the truth. What is shown here follows its
 * events, so that the buttons never claim a state the video is not in.
 */
export function Player({
  src,
  frameRate,
  duration,
}: {
  /** A URL the webview can load; see `assetUrl` in `backend.ts`. */
  src: string;
  /** Of the source, as the probe reported it. `null` for audio and for files that do not say. */
  frameRate: Rational | null;
  /** In seconds, as the probe reported it. `null` asks the video itself. */
  duration: number | null;
}) {
  const rate = frameRate ?? FALLBACK_RATE;
  const video = useRef<HTMLVideoElement>(null);
  const [playing, setPlaying] = useState(false);
  const [time, setTime] = useState(0);
  const [ownDuration, setOwnDuration] = useState<number | null>(null);
  const [failed, setFailed] = useState(false);
  const total = duration ?? ownDuration;

  // While the pointer holds the slider, the thumb follows the pointer. The video comes after it,
  // and its times, which are behind, would pull the thumb back.
  const held = useRef(false);
  const readTime = () => {
    if (!held.current) setTime(video.current?.currentTime ?? 0);
  };
  const hold = () => {
    held.current = true;
    // On the window: the pointer may be off the slider when it is let go.
    const letGo = () => {
      held.current = false;
      window.removeEventListener("pointerup", letGo);
      window.removeEventListener("pointercancel", letGo);
    };
    window.addEventListener("pointerup", letGo);
    window.addEventListener("pointercancel", letGo);
  };
  const readDuration = () => {
    const seconds = video.current?.duration;
    // A stream without a known end reports NaN or Infinity.
    setOwnDuration(seconds !== undefined && Number.isFinite(seconds) && seconds > 0 ? seconds : null);
  };

  const toggle = () => {
    const element = video.current;
    if (element === null) return;
    if (element.paused) {
      // A refused start (no data yet, a broken file) shows through the `error` event.
      void element.play()?.catch(() => undefined);
    } else {
      element.pause();
    }
  };
  const step = (frames: number) => {
    const element = video.current;
    if (element === null) return;
    element.pause();
    element.currentTime = stepFrames(element.currentTime, rate, frames, total);
  };
  const jump = (seconds: number) => {
    const element = video.current;
    if (element === null) return;
    const to = element.currentTime + seconds;
    element.currentTime = Math.max(0, total === null ? to : Math.min(to, total));
  };

  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    const target = event.target as Element;
    // The slider has arrow keys of its own, and Space on a button presses that button: the
    // section must not act a second time.
    if (target.closest("input, button") !== null) return;
    // Cmd, Ctrl and Alt belong to the app's and the system's shortcuts, not to the player.
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const direction = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
    if (event.key === " ") toggle();
    else if (direction === 0) return;
    // With Shift an arrow moves one second, not one frame.
    else if (event.shiftKey) jump(direction);
    else step(direction);
    // Only for a key that was used: Space and the arrows would also scroll the view.
    event.preventDefault();
  };

  return (
    // Focusable so that the keys work once the player was clicked or tabbed to.
    <section className="player" aria-label="Player" tabIndex={0} onKeyDown={onKeyDown}>
      {/* No `controls`: the webview's own bar cannot step frames and shows no timecode. */}
      <video
        ref={video}
        src={src}
        preload="auto"
        onPlay={() => setPlaying(true)}
        onPause={() => setPlaying(false)}
        onTimeUpdate={readTime}
        onSeeked={readTime}
        onLoadedMetadata={readDuration}
        onDurationChange={readDuration}
        onError={() => setFailed(true)}
      />
      {failed && <p role="alert">This preview cannot be played.</p>}
      <div className="player-controls">
        <button type="button" onClick={toggle}>
          {playing ? "Pause" : "Play"}
        </button>
        <button type="button" onClick={() => step(-1)}>
          Previous frame
        </button>
        <button type="button" onClick={() => step(1)}>
          Next frame
        </button>
        <input
          type="range"
          aria-label="Position"
          min={0}
          max={total ?? 0}
          step="any"
          value={time}
          onPointerDown={hold}
          onChange={(event) => {
            const seconds = Number(event.target.value);
            setTime(seconds);
            if (video.current !== null) video.current.currentTime = seconds;
          }}
        />
        {/* `<output>` is a polite live region; the time changes several times a second. */}
        <output aria-label="Timecode" aria-live="off">
          {/* The start of the frame, not the raw time: the number names the picture. */}
          {formatTimecode(frameStart(frameAt(time, rate), rate))} /{" "}
          {total === null ? "–" : formatTimecode(total)}
        </output>
      </div>
    </section>
  );
}
