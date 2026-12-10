import { describe, expect, it } from "vitest";
import {
  barAt,
  boundaries,
  describeMoment,
  drumBreaks,
  nextBoundary,
  sectionRuns,
} from "./arrangement";
import type { MusicMap, SectionKind } from "./types";

const BAR = 2; // 120 BPM

function section(start: number, end: number, kind: SectionKind) {
  return { start_sec: start, end_sec: end, kind, energy: 0.5 };
}

/** 32 bars: intro 8, drop 8, breakdown 8 (no drums), drop 8. */
function map(): MusicMap {
  const bars = Array.from({ length: 32 }, (_, i) => i * BAR);
  const at = (from: number, to: number) => (i: number) =>
    i >= from * 10 && i < to * 10 ? 255 : 0;
  const curve = (on: (i: number) => number) =>
    Array.from({ length: 640 }, (_, i) => on(i));
  return {
    duration_sec: 64,
    bpm: 120,
    beats: Array.from({ length: 128 }, (_, i) => i * 0.5),
    bars,
    sections: [
      section(0, 16, "intro"),
      section(16, 32, "drop"),
      section(32, 48, "breakdown"),
      section(48, 64, "drop"),
    ],
    segment_starts: bars.filter((_, i) => i % 4 === 0),
    phrase_starts: bars.filter((_, i) => i % 2 === 0),
    curve_start_sec: 0,
    curve_interval_sec: 0.1,
    instruments: [
      {
        instrument: "vocal",
        spans: [{ start_sec: 20, end_sec: 30 }],
        activity: curve(at(20, 30)),
      },
      {
        instrument: "drum",
        spans: [
          { start_sec: 4, end_sec: 32 },
          { start_sec: 48, end_sec: 64 },
        ],
        activity: curve((i) => ((i >= 40 && i < 320) || i >= 480 ? 255 : 0)),
      },
      { instrument: "bass", spans: [], activity: [] },
      { instrument: "other", spans: [], activity: [] },
    ],
    loudness: [],
    integrated_lufs: -9,
  };
}

describe("nextBoundary", () => {
  const starts = boundaries(map(), "section");

  it("finds the next section start", () => {
    expect(nextBoundary(starts, 0, 1)).toBe(16);
    expect(nextBoundary(starts, 16, 1)).toBe(32);
    expect(nextBoundary(starts, 60, 1)).toBeNull();
  });

  it("goes back to the current start, then the one before when just past it", () => {
    expect(nextBoundary(starts, 40, -1)).toBe(32);
    expect(nextBoundary(starts, 32.3, -1)).toBe(16);
    expect(nextBoundary(starts, 0.2, -1)).toBeNull();
  });

  it("steps by phrase", () => {
    expect(nextBoundary(boundaries(map(), "phrase"), 9, 1)).toBe(12);
  });
});

describe("reading a map", () => {
  it("counts bars from 1", () => {
    expect(barAt(map(), 0)).toBe(1);
    expect(barAt(map(), 17)).toBe(9);
    expect(barAt(map(), -1)).toBeNull();
  });

  it("describes the moment under the pointer", () => {
    expect(describeMoment(map(), 25)).toBe("Drop · bar 13 · vocals, drums");
    expect(describeMoment(map(), 40)).toBe(
      "Breakdown · bar 21 · nothing playing",
    );
  });

  it("lists sections with their lengths in bars", () => {
    expect(sectionRuns(map())).toEqual([
      { kind: "intro", bars: 8, startBar: 1 },
      { kind: "drop", bars: 8, startBar: 9 },
      { kind: "breakdown", bars: 8, startBar: 17 },
      { kind: "drop", bars: 8, startBar: 25 },
    ]);
  });

  it("finds where the drums stop between their first and last notes", () => {
    expect(drumBreaks(map())).toEqual([{ from: 17, to: 24 }]);
    expect(drumBreaks(map(), 9)).toEqual([]);
  });
});
