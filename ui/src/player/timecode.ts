/**
 * The arithmetic between seconds and frames. The player shows and steps whole frames, while
 * the `<video>` element only knows seconds.
 */
import type { Rational } from "../backend";

/** The frame rate assumed for a file that does not say its own, and for audio. */
export const FALLBACK_RATE: Rational = { num: 25, den: 1 };

/**
 * How far into a frame a time may fall short of its start and still count as that frame.
 * Seconds are floating-point numbers: frame 3 of 29.97 fps starts at 0.1001, which may arrive
 * as 0.10009999.
 */
// A fraction of a frame, not of a second: `frameAt` adds it to the frame count.
const FRAME_SLACK = 1e-6;

/** `seconds` as `HH:MM:SS.mmm`, rounded down to the millisecond. */
export function formatTimecode(seconds: number): string {
  // Also catches NaN, which is not above zero.
  const ms = seconds > 0 ? Math.floor(seconds * 1000) : 0;
  const two = (value: number) => String(value).padStart(2, "0");
  const hours = Math.floor(ms / 3_600_000);
  const minutes = Math.floor((ms % 3_600_000) / 60_000);
  const wholeSeconds = Math.floor((ms % 60_000) / 1000);
  const rest = String(ms % 1000).padStart(3, "0");
  return `${two(hours)}:${two(minutes)}:${two(wholeSeconds)}.${rest}`;
}

/** The number of the frame shown at `time`, counted from 0. */
export function frameAt(time: number, rate: Rational): number {
  return Math.max(0, Math.floor((time * rate.num) / rate.den + FRAME_SLACK));
}

/** When `frame` starts, in seconds. This is the time the timecode shows for it. */
export function frameStart(frame: number, rate: Rational): number {
  return (frame * rate.den) / rate.num;
}

/**
 * The time to send the video to so that it shows `frame`: the middle of the frame. Its start
 * would be at the mercy of rounding, and a hair too early shows the frame before.
 */
export function seekTime(frame: number, rate: Rational): number {
  return ((frame + 0.5) * rate.den) / rate.num;
}

/**
 * The time to seek to for the frame `delta` frames away from the one shown at `time`. It
 * stops at the first frame, and at the last one when the duration is known.
 */
export function stepFrames(
  time: number,
  rate: Rational,
  delta: number,
  duration: number | null,
): number {
  let frame = Math.max(0, frameAt(time, rate) + delta);
  if (duration !== null && Number.isFinite(duration) && duration > 0) {
    // A little before the end: the end itself is where a frame after the last would start.
    frame = Math.min(frame, frameAt(duration - 1e-4, rate));
  }
  return seekTime(frame, rate);
}
