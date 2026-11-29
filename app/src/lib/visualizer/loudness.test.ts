import { describe, expect, it } from "vitest";
import { createEmptyFrame } from "./frame";
import {
  AdaptiveLevel,
  AudioLevelTracker,
  BASS_OPTIONS,
  LOUDNESS_OPTIONS,
  rmsToUnit,
} from "./loudness";

/** Alternate loud and quiet halves of a 4 s phrase around `base` RMS. */
function phraseRms(time: number, base: number): number {
  return time % 4 < 2 ? base : base * 0.25;
}

function run(
  level: AdaptiveLevel,
  seconds: number,
  dt: number,
  input: (time: number) => number,
  active = true,
): number[] {
  const values: number[] = [];
  for (let t = 0; t < seconds; t += dt) {
    values.push(level.update(dt, input(t), active));
  }
  return values;
}

describe("rmsToUnit", () => {
  it("maps decibels onto 0..1 and rejects bad input", () => {
    expect(rmsToUnit(1)).toBe(1);
    expect(rmsToUnit(0.001)).toBe(0);
    expect(rmsToUnit(0.1)).toBeCloseTo(2 / 3, 5);
    expect(rmsToUnit(0)).toBe(0);
    expect(rmsToUnit(Number.NaN)).toBe(0);
    expect(rmsToUnit(-1)).toBe(0);
  });
});

describe("AdaptiveLevel", () => {
  it("sweeps the same range for a quiet and a loud master", () => {
    const sweep = (base: number) => {
      const level = new AdaptiveLevel(LOUDNESS_OPTIONS);
      const values = run(level, 40, 1 / 60, (t) =>
        rmsToUnit(phraseRms(t, base)),
      );
      const tail = values.slice(-240);
      return [Math.min(...tail), Math.max(...tail)];
    };
    const [quietLow, quietHigh] = sweep(0.02);
    const [loudLow, loudHigh] = sweep(0.3);
    expect(quietHigh - quietLow).toBeGreaterThan(0.6);
    expect(Math.abs(quietLow - loudLow)).toBeLessThan(0.05);
    expect(Math.abs(quietHigh - loudHigh)).toBeLessThan(0.05);
  });

  it("is independent of frame rate", () => {
    const at = (fps: number) => {
      const level = new AdaptiveLevel(LOUDNESS_OPTIONS);
      run(level, 10, 1 / fps, (t) => rmsToUnit(phraseRms(t, 0.1)));
      return level.value;
    };
    expect(Math.abs(at(60) - at(120))).toBeLessThan(0.03);
  });

  it("recovers from non-finite input and frame times", () => {
    const level = new AdaptiveLevel(LOUDNESS_OPTIONS);
    run(level, 5, 1 / 60, () => rmsToUnit(0.1));
    level.update(Number.NaN, 0.5, true);
    level.update(1 / 60, Number.NaN, true);
    level.update(Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY, true);
    expect(Number.isFinite(level.value)).toBe(true);
    run(level, 5, 1 / 60, () => rmsToUnit(0.1));
    expect(level.value).toBeGreaterThan(0.2);
  });

  it("keeps its learned range through silence", () => {
    const level = new AdaptiveLevel(LOUDNESS_OPTIONS);
    run(level, 20, 1 / 60, (t) => rmsToUnit(phraseRms(t, 0.1)));
    const before = run(level, 4, 1 / 60, (t) => rmsToUnit(phraseRms(t, 0.1)));
    run(level, 10, 1 / 60, () => 0, false);
    expect(level.value).toBeLessThan(0.01);
    const after = run(level, 4, 1 / 60, (t) => rmsToUnit(phraseRms(t, 0.1)));
    expect(Math.abs(Math.max(...after) - Math.max(...before))).toBeLessThan(
      0.05,
    );
  });

  it("settles mid-range on a steady signal instead of pinning", () => {
    const level = new AdaptiveLevel(LOUDNESS_OPTIONS);
    run(level, 120, 1 / 60, () => rmsToUnit(0.1));
    expect(level.value).toBeGreaterThan(0.3);
    expect(level.value).toBeLessThan(0.7);
  });

  it("separates bass kicks from the troughs between them", () => {
    const level = new AdaptiveLevel(BASS_OPTIONS);
    const spacing = 60 / 128;
    const values = run(
      level,
      8,
      1 / 120,
      (t) => 0.3 + 0.4 * Math.exp(-14 * (t % spacing)),
    );
    const tail = values.slice(-240);
    expect(Math.max(...tail)).toBeGreaterThan(0.85);
    expect(Math.min(...tail)).toBeLessThan(0.15);
  });
});

describe("AudioLevelTracker", () => {
  it("starts each new track fresh", () => {
    const tracker = new AudioLevelTracker();
    const frame = createEmptyFrame();
    frame.playing = true;
    frame.duration = 200;
    frame.rmsLeft = frame.rmsRight = 0.3;
    for (let i = 0; i < 600; i += 1) tracker.update(1 / 60, frame);
    frame.duration = 180;
    frame.rmsLeft = frame.rmsRight = 0.02;
    tracker.update(1 / 60, frame);
    expect(tracker.loudness).toBeLessThan(0.1);
    for (let i = 0; i < 180; i += 1) tracker.update(1 / 60, frame);
    // A steady quiet track adapts within its warmup instead of reading as silence.
    expect(tracker.loudness).toBeGreaterThan(0.25);
  });
});
