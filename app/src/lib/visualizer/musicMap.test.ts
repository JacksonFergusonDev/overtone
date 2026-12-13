import { describe, expect, it } from "vitest";
import type { MusicMap, SectionKind, TrackSection } from "../types";
import { curveLevel, evaluateMusicState, instrumentLevel } from "./musicMap";

const BAR = 2; // 120 BPM

function section(start: number, end: number, kind: SectionKind): TrackSection {
  return { start_sec: start, end_sec: end, kind, energy: 0.5 };
}

function testMap(): MusicMap {
  const bars = Array.from({ length: 24 }, (_, i) => i * BAR);
  // Drums off for the first 16 s (the breakdown), then on.
  const drums = Array.from({ length: 481 }, (_, i) => (i < 160 ? 0 : 255));
  const vocal = Array.from({ length: 481 }, (_, i) => (i % 2 === 0 ? 0 : 200));
  return {
    duration_sec: 48,
    bpm: 120,
    beats: Array.from({ length: 96 }, (_, i) => i * 0.5),
    bars,
    sections: [
      section(0, 16, "breakdown"),
      section(16, 32, "drop"),
      section(32, 48, "outro"),
    ],
    segment_starts: [0, 8, 16, 24, 32, 40],
    phrase_starts: bars.filter((_, i) => i % 2 === 0),
    curve_start_sec: 0,
    curve_interval_sec: 0.1,
    instruments: [
      { instrument: "vocal", spans: [], activity: vocal },
      { instrument: "drum", spans: [], activity: drums },
      { instrument: "bass", spans: [], activity: drums },
      { instrument: "other", spans: [], activity: [128] },
    ],
    loudness: [],
    integrated_lufs: -9,
  };
}

describe("curveLevel", () => {
  it("interpolates between steps and clamps at the ends", () => {
    const map = testMap();
    const vocal = map.instruments[0].activity;
    expect(curveLevel(map, vocal, 0.05)).toBeCloseTo(100 / 255);
    expect(curveLevel(map, vocal, -3)).toBe(0);
    expect(curveLevel(map, vocal, 999)).toBe(0);
    expect(curveLevel(map, [], 1)).toBe(0);
  });

  it("reads each instrument's lane", () => {
    const map = testMap();
    expect(instrumentLevel(map, "drum", 10)).toBe(0);
    expect(instrumentLevel(map, "drum", 20)).toBe(1);
    expect(instrumentLevel(map, "other", 20)).toBeCloseTo(128 / 255);
  });
});

describe("evaluateMusicState", () => {
  it("counts bars to the next section", () => {
    const state = evaluateMusicState(testMap(), 9);
    expect(state.section?.kind).toBe("breakdown");
    expect(state.next?.kind).toBe("drop");
    expect(state.secondsToNext).toBe(7);
    expect(state.barsToNext).toBe(4);
  });

  it("builds over the last phrase before a drop", () => {
    const map = testMap();
    expect(evaluateMusicState(map, 11.9).anticipation).toBe(0);
    expect(evaluateMusicState(map, 14).anticipation).toBeCloseTo(0.25);
    expect(evaluateMusicState(map, 15.99).anticipation).toBeGreaterThan(0.99);
  });

  it("builds less into a quieter section", () => {
    const map = testMap();
    const intoDrop = evaluateMusicState(map, 15.5).anticipation;
    const intoOutro = evaluateMusicState(map, 31.5).anticipation;
    expect(intoOutro).toBeLessThan(intoDrop * 0.5);
  });

  it("releases on the downbeat where the drums return", () => {
    const map = testMap();
    expect(evaluateMusicState(map, 16).release).toBe(1);
    expect(evaluateMusicState(map, 16.5).release).toBeGreaterThan(0.2);
    expect(evaluateMusicState(map, 18).release).toBe(0);
    // The outro follows a drop, so nothing comes back.
    expect(evaluateMusicState(map, 32).release).toBe(0);
  });

  it("has nothing ahead in the last section", () => {
    const state = evaluateMusicState(testMap(), 40);
    expect(state.next).toBeNull();
    expect(state.secondsToNext).toBe(Infinity);
    expect(state.barsToNext).toBeNull();
    expect(state.anticipation).toBe(0);
  });

  it("counts bars against an explicit fused bar grid", () => {
    const map = testMap();
    // Twice as many bars (half-time Music Understanding fused to full tempo).
    const splitBars = Array.from({ length: 48 }, (_, i) => i * (BAR / 2));
    const state = evaluateMusicState(map, 12.1, splitBars);
    expect(state.barsToNext).toBe(4);
    // Anticipation covers the last 2 split bars (14 s to 16 s), not 12 s to 16 s.
    expect(evaluateMusicState(map, 13.5, splitBars).anticipation).toBe(0);
    expect(evaluateMusicState(map, 15, splitBars).anticipation).toBeCloseTo(
      0.25,
    );
  });
});
