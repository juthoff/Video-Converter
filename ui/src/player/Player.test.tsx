/**
 * Scenarios and the attributes they check (jsdom plays no media: `play` and `pause` are stubs on
 * `HTMLMediaElement.prototype`, `currentTime`, `duration` and `paused` are plain values per
 * element, and the test fires the media events a browser would):
 *
 * Structure
 * 1. A focusable region "Player" holds a `<video>` with the given `src` and without the
 *    browser's controls, the buttons Play, Previous frame and Next frame, a range input
 *    "Position" and an `<output>` "Timecode": roles and names, `src`, `controls`, `tabindex`,
 *    tag names.
 * 2. "Position" runs from 0 to the duration in any steps: `min`, `max`, `step`.
 *
 * Play and pause
 * 3. Play starts the video; the button becomes Pause only once the video says it plays, and
 *    Play again once it says it paused: calls to `play` and `pause`, button name after each
 *    event.
 *
 * Timecode
 * 4. Before anything plays the timecode is the start and the duration: output text.
 * 5. Without a known duration the duration reads "–", and the video's own duration is taken
 *    once it reports one (`loadedmetadata` or `durationchange`); a known duration wins over the
 *    video's: output text.
 * 6. On `timeupdate` and `seeked` the timecode shows the start of the frame at the current
 *    time: output text.
 * 7. The timecode is no live region: it changes several times a second and must not be read
 *    out each time: `aria-live`.
 *
 * Frame steps
 * 8. Next frame and Previous frame pause the video and seek to the middle of the next and the
 *    previous frame; once the seek is done the timecode shows that frame's start: calls to
 *    `pause`, `currentTime`, output text.
 * 9. Without a frame rate the steps are those of 25 fps; with 24000/1001 they are that rate's
 *    (two tests): `currentTime`.
 * 10. A step past the end stays on the last frame: `currentTime`.
 *
 * Keys on the player
 * 11. Space plays a paused video and pauses a playing one, and its default is prevented: calls
 *     to `play` and `pause`, return value of `dispatchEvent`.
 * 12. ArrowRight and ArrowLeft step one frame, Shift with them one second, clamped to 0 and the
 *     duration; their default is prevented: `currentTime`, return value of `dispatchEvent`.
 * 13. Other keys are left alone: `currentTime`, calls to `play`, return value of
 *     `dispatchEvent`.
 * 14. Keys pressed in "Position" are left to it: `currentTime`, return value of
 *     `dispatchEvent`.
 * 15. Space, ArrowRight and ArrowLeft with Ctrl, Meta or Alt held are left to the app and the
 *     system: return value of `dispatchEvent`, `currentTime`, calls to `play` and `pause`.
 * 16. Space on the focused Play button plays once (the button's click), not a second time
 *     through the player's own key handling, and its default is not prevented; Space on Next
 *     frame steps once and does not play: calls to `play`, return value of `dispatchEvent`,
 *     `currentTime`.
 *
 * Position
 * 17. Moving "Position" seeks the video there: `currentTime`.
 * 17a. Between pressing the pointer on "Position" and letting go of it anywhere (or the system
 *     taking it away), the thumb and the timecode follow the pointer and not the video; before
 *     and after that the video: value, output text.
 *
 * Errors
 * 18. A video that cannot be played says so in an alert: role `alert` and its text.
 */
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Rational } from "../backend";
import { Player } from "./Player";
import { seekTime, stepFrames } from "./timecode";

const SRC = "asset://localhost/%2Fcache%2Fproxies%2F0123456789abcdef.mp4";
const PAL: Rational = { num: 25, den: 1 };
const FILM: Rational = { num: 24000, den: 1001 };

/** What a media element holds that jsdom does not keep, per element. */
interface MediaState {
  currentTime: number;
  duration: number;
  paused: boolean;
}

const states = new WeakMap<HTMLMediaElement, MediaState>();

function state(element: HTMLMediaElement): MediaState {
  let found = states.get(element);
  if (found === undefined) {
    found = { currentTime: 0, duration: NaN, paused: true };
    states.set(element, found);
  }
  return found;
}

const PROPERTIES = ["currentTime", "duration", "paused"] as const;
const saved = new Map<string, PropertyDescriptor | undefined>();
let play: ReturnType<typeof vi.fn>;
let pause: ReturnType<typeof vi.fn>;

beforeEach(() => {
  const proto = HTMLMediaElement.prototype;
  for (const name of PROPERTIES) {
    saved.set(name, Object.getOwnPropertyDescriptor(proto, name));
    Object.defineProperty(proto, name, {
      configurable: true,
      get(this: HTMLMediaElement) {
        return state(this)[name];
      },
      set(this: HTMLMediaElement, value: never) {
        state(this)[name] = value;
      },
    });
  }
  play = vi.fn(() => Promise.resolve());
  pause = vi.fn();
  saved.set("play", Object.getOwnPropertyDescriptor(proto, "play"));
  saved.set("pause", Object.getOwnPropertyDescriptor(proto, "pause"));
  Object.defineProperty(proto, "play", { configurable: true, writable: true, value: play });
  Object.defineProperty(proto, "pause", { configurable: true, writable: true, value: pause });
});

afterEach(() => {
  const proto = HTMLMediaElement.prototype;
  for (const [name, descriptor] of saved) {
    if (descriptor === undefined) Reflect.deleteProperty(proto, name);
    else Object.defineProperty(proto, name, descriptor);
  }
  saved.clear();
});

function renderPlayer({
  src = SRC,
  frameRate = PAL,
  duration = 10,
}: { src?: string; frameRate?: Rational | null; duration?: number | null } = {}) {
  render(<Player src={src} frameRate={frameRate} duration={duration} />);
}

function region() {
  return screen.getByRole("region", { name: "Player" });
}

function video(): HTMLVideoElement {
  const found = region().querySelector("video");
  if (found === null) throw new Error("no video in the player");
  return found;
}

function timecode() {
  return screen.getByRole("status", { name: "Timecode" });
}

function position() {
  return screen.getByRole("slider", { name: "Position" });
}

/** The video is now at `seconds`, as after a seek, and says so with `event`. */
function arriveAt(seconds: number, event: "seeked" | "timeupdate" = "seeked") {
  state(video()).currentTime = seconds;
  fireEvent(video(), new Event(event));
}

/** The video starts playing and says so. */
function startsPlaying() {
  state(video()).paused = false;
  fireEvent(video(), new Event("play"));
}

/** Presses `key` on `element` as one keydown; true when nothing prevented its default. */
function press(element: Element, key: string, init: KeyboardEventInit = {}) {
  return fireEvent.keyDown(element, { key, ...init });
}

describe("Player structure", () => {
  it("holds a video without controls, the buttons, the position and the timecode", () => {
    renderPlayer();

    expect(region().tagName).toBe("SECTION");
    expect(region()).toHaveClass("player");
    expect(region()).toHaveAttribute("tabindex", "0");
    expect(video()).toHaveAttribute("src", SRC);
    expect(video()).not.toHaveAttribute("controls");
    for (const name of ["Play", "Previous frame", "Next frame"]) {
      expect(screen.getByRole("button", { name })).toBeInTheDocument();
    }
    expect(position()).toHaveAttribute("type", "range");
    expect(timecode().tagName).toBe("OUTPUT");
  });

  it("runs Position from 0 to the duration in any steps", () => {
    renderPlayer({ duration: 6730.48 });

    expect(position()).toHaveAttribute("min", "0");
    expect(position()).toHaveAttribute("max", "6730.48");
    expect(position()).toHaveAttribute("step", "any");
  });
});

describe("Player play and pause", () => {
  it("plays, and shows Pause only once the video plays and Play once it paused", async () => {
    renderPlayer();

    await userEvent.click(screen.getByRole("button", { name: "Play" }));

    expect(play).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Play" })).toBeInTheDocument();

    startsPlaying();

    const pauseButton = screen.getByRole("button", { name: "Pause" });
    await userEvent.click(pauseButton);

    expect(pause).toHaveBeenCalledTimes(1);

    state(video()).paused = true;
    fireEvent(video(), new Event("pause"));

    expect(screen.getByRole("button", { name: "Play" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Pause" })).not.toBeInTheDocument();
  });
});

describe("Player timecode", () => {
  it("shows the start and the duration before anything plays", () => {
    renderPlayer({ duration: 3661.5 });

    expect(timecode()).toHaveTextContent("00:00:00.000 / 01:01:01.500");
  });

  it("reads – for an unknown duration and takes the video's once it reports one", () => {
    renderPlayer({ duration: null });

    expect(timecode()).toHaveTextContent("00:00:00.000 / –");

    state(video()).duration = 12.5;
    fireEvent(video(), new Event("loadedmetadata"));

    expect(timecode()).toHaveTextContent("00:00:00.000 / 00:00:12.500");

    state(video()).duration = 14;
    fireEvent(video(), new Event("durationchange"));

    expect(timecode()).toHaveTextContent("00:00:00.000 / 00:00:14.000");
  });

  it("keeps a known duration when the video reports its own", () => {
    renderPlayer({ duration: 10 });

    state(video()).duration = 10.08;
    fireEvent(video(), new Event("durationchange"));

    expect(timecode()).toHaveTextContent("00:00:00.000 / 00:00:10.000");
  });

  it.each(["timeupdate", "seeked"] as const)(
    "shows the start of the frame at the current time on %s",
    (event) => {
      renderPlayer({ duration: 7200 });

      // 3661.53 s at 25 fps is frame 91538, which starts at 3661.52 s.
      arriveAt(3661.53, event);

      expect(timecode()).toHaveTextContent("01:01:01.520 / 02:00:00.000");
    },
  );

  it("is no live region", () => {
    renderPlayer();

    expect(timecode()).toHaveAttribute("aria-live", "off");
  });
});

describe("Player frame steps", () => {
  it("pauses and seeks to the middle of the next frame, then shows its start", async () => {
    renderPlayer();
    startsPlaying();

    await userEvent.click(screen.getByRole("button", { name: "Next frame" }));

    expect(pause).toHaveBeenCalled();
    expect(video().currentTime).toBeCloseTo(stepFrames(0, PAL, 1, 10), 9);
    expect(video().currentTime).toBeCloseTo(0.06, 9);

    arriveAt(video().currentTime);

    expect(timecode()).toHaveTextContent("00:00:00.040 / 00:00:10.000");
  });

  it("pauses and seeks to the middle of the previous frame, then shows its start", async () => {
    renderPlayer();
    arriveAt(0.5, "timeupdate");

    await userEvent.click(screen.getByRole("button", { name: "Previous frame" }));

    expect(pause).toHaveBeenCalled();
    expect(video().currentTime).toBeCloseTo(0.46, 9);

    arriveAt(video().currentTime);

    expect(timecode()).toHaveTextContent("00:00:00.440 / 00:00:10.000");
  });

  it("steps at 25 fps without a frame rate", async () => {
    renderPlayer({ frameRate: null });

    await userEvent.click(screen.getByRole("button", { name: "Next frame" }));

    expect(video().currentTime).toBeCloseTo(seekTime(1, PAL), 9);
  });

  it("steps at the frame rate it is given", async () => {
    renderPlayer({ frameRate: FILM });

    await userEvent.click(screen.getByRole("button", { name: "Next frame" }));

    expect(video().currentTime).toBeCloseTo(seekTime(1, FILM), 9);
  });

  it("stays on the last frame when stepping past the end", async () => {
    renderPlayer({ duration: 2 });
    arriveAt(1.98);

    await userEvent.click(screen.getByRole("button", { name: "Next frame" }));

    expect(video().currentTime).toBeCloseTo(1.98, 9);
  });
});

describe("Player keys", () => {
  it("plays a paused video with Space and pauses a playing one, preventing the default", () => {
    renderPlayer();

    expect(press(region(), " ")).toBe(false);
    expect(play).toHaveBeenCalledTimes(1);

    startsPlaying();

    expect(press(region(), " ")).toBe(false);
    expect(pause).toHaveBeenCalledTimes(1);
    expect(play).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["ArrowRight", {}, 0.5, 0.54],
    ["ArrowLeft", {}, 0.5, 0.46],
    ["Shift+ArrowRight", { shiftKey: true }, 2, 3],
    ["Shift+ArrowLeft", { shiftKey: true }, 2, 1],
    ["Shift+ArrowRight", { shiftKey: true }, 9.5, 10],
    ["Shift+ArrowLeft", { shiftKey: true }, 0.4, 0],
  ])("moves with %s from %s s to %s s and prevents the default", (name, init, from, to) => {
    renderPlayer();
    arriveAt(from, "timeupdate");
    const key = name.replace("Shift+", "");

    expect(press(region(), key, init)).toBe(false);
    expect(video().currentTime).toBeCloseTo(to, 9);
  });

  it.each(["a", "Enter", "ArrowUp", "Escape"])("leaves %s alone", (key) => {
    renderPlayer();
    arriveAt(0.5, "timeupdate");

    expect(press(region(), key)).toBe(true);
    expect(video().currentTime).toBe(0.5);
    expect(play).not.toHaveBeenCalled();
  });

  it.each(["ArrowRight", "ArrowLeft", " "])("leaves %j pressed in Position to it", (key) => {
    renderPlayer();
    arriveAt(0.5, "timeupdate");

    expect(press(position(), key)).toBe(true);
    expect(video().currentTime).toBe(0.5);
    expect(play).not.toHaveBeenCalled();
  });

  it.each(
    (["ctrlKey", "metaKey", "altKey"] as const).flatMap((modifier) =>
      [" ", "ArrowRight", "ArrowLeft"].map((key) => [modifier, key] as const),
    ),
  )("leaves %s with %j to the app and the system", (modifier, key) => {
    renderPlayer();
    arriveAt(0.5, "timeupdate");

    expect(press(region(), key, { [modifier]: true })).toBe(true);
    expect(video().currentTime).toBe(0.5);
    expect(play).not.toHaveBeenCalled();
    expect(pause).not.toHaveBeenCalled();
  });

  it("plays once with Space on the focused Play button, leaving its default", async () => {
    const user = userEvent.setup();
    renderPlayer();
    const button = screen.getByRole("button", { name: "Play" });
    button.focus();

    await user.keyboard(" ");

    expect(play).toHaveBeenCalledTimes(1);
    expect(press(button, " ")).toBe(true);
    expect(play).toHaveBeenCalledTimes(1);
  });

  it("steps once with Space on the focused Next frame button and does not play", async () => {
    const user = userEvent.setup();
    renderPlayer();
    screen.getByRole("button", { name: "Next frame" }).focus();

    await user.keyboard(" ");

    expect(video().currentTime).toBeCloseTo(stepFrames(0, PAL, 1, 10), 9);
    expect(play).not.toHaveBeenCalled();
  });
});

describe("Player position", () => {
  it("seeks the video to where Position is moved", () => {
    renderPlayer();

    fireEvent.change(position(), { target: { value: "4.2" } });

    expect(video().currentTime).toBeCloseTo(4.2, 9);
  });

  it.each(["pointerUp", "pointerCancel"] as const)(
    "keeps the thumb under the pointer while the video plays on, until %s",
    (letGo) => {
      renderPlayer();
      startsPlaying();
      fireEvent.pointerDown(position());
      fireEvent.change(position(), { target: { value: "4.2" } });

      arriveAt(1.4, "timeupdate");
      arriveAt(1.6, "seeked");

      expect(position()).toHaveValue("4.2");
      expect(timecode()).toHaveTextContent("00:00:04.200");

      fireEvent.change(position(), { target: { value: "5" } });

      expect(position()).toHaveValue("5");
      expect(timecode()).toHaveTextContent("00:00:05.000");

      // Outside the slider: the pointer may be anywhere by then.
      fireEvent[letGo](document.body);

      expect(position()).toHaveValue("5");

      arriveAt(5.2, "timeupdate");

      expect(position()).toHaveValue("5.2");
    },
  );

  it("follows the video when the pointer was pressed elsewhere", () => {
    renderPlayer();

    fireEvent.pointerDown(video());
    arriveAt(1.4, "timeupdate");

    expect(position()).toHaveValue("1.4");
  });
});

describe("Player errors", () => {
  it("says in an alert that a video that cannot be played cannot be played", () => {
    renderPlayer();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    fireEvent(video(), new Event("error"));

    expect(screen.getByRole("alert")).toHaveTextContent("This preview cannot be played.");
  });
});
