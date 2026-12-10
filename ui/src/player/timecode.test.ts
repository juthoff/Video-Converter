/**
 * Scenarios and the attributes they check (pure functions):
 *
 * FALLBACK_RATE
 * 1. A video whose frame rate is not known is stepped at 25 frames per second: the value.
 *
 * formatTimecode
 * 2. Seconds as `HH:MM:SS.mmm`, hours past 24 included: return value for 0, 0.04, 59.5,
 *    3661.5 and 90000.
 * 3. Parts of a millisecond are dropped, never rounded up: return value for 59.9999 and
 *    1.2345.
 * 4. NaN and negative times are shown as 0: return value.
 *
 * frameAt, frameStart, seekTime
 * 5. The frame shown at a time is the whole number of frame durations before it; never
 *    negative: return value of `frameAt` at 25 fps.
 * 6. A frame starts at `frame × den / num`: return value of `frameStart` at 25, 24000/1001 and
 *    30000/1001 fps.
 * 7. A frame is sought in its middle: return value of `seekTime`.
 * 8. For 25, 50, 60, 24000/1001 and 30000/1001 fps and every frame up to 3000, the frame shown
 *    at its middle and at its start is that frame: `frameAt(seekTime(n))`,
 *    `frameAt(frameStart(n))`.
 *
 * stepFrames
 * 9. One frame on and one back from a time is the middle of the next and the previous frame:
 *    return value.
 * 10. Stepping back from the first frame stays at frame 0: return value.
 * 11. With a known duration, stepping past the end stays at the last frame, the one that
 *     starts before the end; without one there is no end: return value.
 * 12. At 24000/1001 and 30000/1001 fps, one frame on and one back from any time lands on the
 *     frame that time showed, and one on lands on the next: `frameAt` of the results.
 */
import { describe, expect, it } from "vitest";
import type { Rational } from "../backend";
import {
  FALLBACK_RATE,
  formatTimecode,
  frameAt,
  frameStart,
  seekTime,
  stepFrames,
} from "./timecode";

const PAL: Rational = { num: 25, den: 1 };
const FILM: Rational = { num: 24000, den: 1001 };
const NTSC: Rational = { num: 30000, den: 1001 };
const RATES: [string, Rational][] = [
  ["25", PAL],
  ["50", { num: 50, den: 1 }],
  ["60", { num: 60, den: 1 }],
  ["24000/1001", FILM],
  ["30000/1001", NTSC],
];

describe("FALLBACK_RATE", () => {
  it("is 25 frames per second", () => {
    expect(FALLBACK_RATE).toEqual({ num: 25, den: 1 });
  });
});

describe("formatTimecode", () => {
  it.each([
    [0, "00:00:00.000"],
    [0.04, "00:00:00.040"],
    [59.5, "00:00:59.500"],
    [3661.5, "01:01:01.500"],
    [90000, "25:00:00.000"],
  ])("shows %s seconds as %s", (seconds, text) => {
    expect(formatTimecode(seconds)).toBe(text);
  });

  it.each([
    [59.9999, "00:00:59.999"],
    [1.2345, "00:00:01.234"],
  ])("drops the part of a millisecond of %s", (seconds, text) => {
    expect(formatTimecode(seconds)).toBe(text);
  });

  it.each([NaN, -0.5, -3661])("shows %s as 0", (seconds) => {
    expect(formatTimecode(seconds)).toBe("00:00:00.000");
  });
});

describe("frameAt", () => {
  it.each([
    [0, 0],
    [0.0399, 0],
    [0.04, 1],
    [0.06, 1],
    [1, 25],
    [3661.5, 91537],
  ])("at 25 fps shows frame %s at %s seconds", (time, frame) => {
    expect(frameAt(time, PAL)).toBe(frame);
  });

  it.each([-0.01, -5])("is never negative, also at %s seconds", (time) => {
    expect(frameAt(time, PAL)).toBe(0);
  });
});

describe("frameStart", () => {
  it.each([
    [PAL, 0, 0],
    [PAL, 1, 0.04],
    [PAL, 25, 1],
    [FILM, 1, 1001 / 24000],
    [FILM, 24, 1.001],
    [NTSC, 30, 1.001],
  ])("of %j frame %s is %s seconds", (rate, frame, seconds) => {
    expect(frameStart(frame, rate)).toBeCloseTo(seconds, 9);
  });
});

describe("seekTime", () => {
  it.each([
    [PAL, 0, 0.02],
    [PAL, 1, 0.06],
    [PAL, 49, 1.98],
    [FILM, 10, (10.5 * 1001) / 24000],
    [NTSC, 0, 1001 / 60000],
  ])("of %j frame %s is %s seconds, the middle of the frame", (rate, frame, seconds) => {
    expect(seekTime(frame, rate)).toBeCloseTo(seconds, 9);
  });
});

describe.each(RATES)("at %s fps", (_name, rate) => {
  const frames = Array.from({ length: 3001 }, (_, index) => index);

  it("shows every frame at its middle", () => {
    const wrong = frames.filter((frame) => frameAt(seekTime(frame, rate), rate) !== frame);

    expect(wrong).toEqual([]);
  });

  it("shows every frame at its start", () => {
    const wrong = frames.filter((frame) => frameAt(frameStart(frame, rate), rate) !== frame);

    expect(wrong).toEqual([]);
  });
});

describe("stepFrames", () => {
  it("goes to the middle of the next and the previous frame", () => {
    expect(stepFrames(0, PAL, 1, 10)).toBeCloseTo(0.06, 9);
    // 0.5 s shows frame 12.
    expect(stepFrames(0.5, PAL, -1, 10)).toBeCloseTo(0.46, 9);
    expect(stepFrames(0.5, PAL, 1, 10)).toBeCloseTo(0.54, 9);
    expect(stepFrames(0.5, PAL, 25, 10)).toBeCloseTo(1.5, 9);
  });

  it("stays at frame 0 when stepping back from the first frame", () => {
    expect(stepFrames(0, PAL, -1, 10)).toBeCloseTo(0.02, 9);
    expect(stepFrames(0.03, PAL, -1000, null)).toBeCloseTo(0.02, 9);
  });

  it("stays at the last frame with a known duration and has no end without one", () => {
    // Two seconds at 25 fps: frames 0 to 49; frame 50 would start at the end.
    expect(stepFrames(1.98, PAL, 1, 2)).toBeCloseTo(1.98, 9);
    expect(stepFrames(1, PAL, 1000, 2)).toBeCloseTo(1.98, 9);
    expect(stepFrames(1.98, PAL, 1, null)).toBeCloseTo(2.02, 9);
  });

  it.each([
    ["24000/1001", FILM],
    ["30000/1001", NTSC],
  ])("at %s fps returns to the frame shown after one step on and one back", (_name, rate) => {
    const duration = 120;
    const times = Array.from({ length: 2000 }, (_, index) => index * 0.0517);
    const wrong = times.filter((time) => {
      const shown = frameAt(time, rate);
      const next = stepFrames(time, rate, 1, duration);
      const back = stepFrames(next, rate, -1, duration);
      return frameAt(next, rate) !== shown + 1 || frameAt(back, rate) !== shown;
    });

    expect(wrong).toEqual([]);
  });
});
