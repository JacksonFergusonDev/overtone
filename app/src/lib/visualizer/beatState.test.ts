import { describe, expect, it } from "vitest";
import type { BeatStructure } from "../types";
import {
  evaluateBeatState,
  lastIndexAtOrBefore,
  sectionStartBars,
} from "./beatState";

describe("beat evaluation", () => {
  it("finds the bar, the beat in it, and the section", () => {
    const structure: BeatStructure = {
      bpm: 120,
      beats: [0, 0.5, 1.0, 1.5, 2.0, 2.5],
      downbeats: [0, 2.0],
      phrase_boundaries: [0],
      sections: [
        { start_sec: 0, end_sec: 2.0, kind: "intro", energy: 0.3 },
        { start_sec: 2.0, end_sec: 10.0, kind: "drop", energy: 0.95 },
      ],
      duration_sec: 10.0,
      model_used: "beat_this_small",
      grid_review: null,
    };

    const onDownbeat = evaluateBeatState(structure, 2.01);
    expect(onDownbeat.barNumber).toBe(2);
    expect(onDownbeat.beatInBar).toBe(1);
    expect(onDownbeat.section?.kind).toBe("drop");

    const onBeatTwo = evaluateBeatState(structure, 2.52);
    expect(onBeatTwo.barNumber).toBe(2);
    expect(onBeatTwo.beatInBar).toBe(2);
  });

  it("finds each section's first bar on the downbeat grid", () => {
    const downbeats = Array.from({ length: 32 }, (_, i) => 0.6 + i * 2);
    const structure: BeatStructure = {
      bpm: 120,
      beats: downbeats.flatMap((t) => [t, t + 0.5, t + 1, t + 1.5]),
      downbeats,
      phrase_boundaries: [],
      sections: [
        // The segmenter starts the first section at 0 s, before the first bar.
        { start_sec: 0, end_sec: downbeats[8], kind: "intro", energy: 0.3 },
        {
          start_sec: downbeats[8],
          end_sec: downbeats[24],
          kind: "drop",
          energy: 0.9,
        },
        { start_sec: downbeats[24], end_sec: 64, kind: "outro", energy: 0.3 },
      ],
      duration_sec: 64,
      model_used: "beat_this_small",
      grid_review: null,
    };
    expect(sectionStartBars(structure)).toEqual([1, 9, 25]);
    // Section starts agree with the bar counter at the boundary.
    expect(evaluateBeatState(structure, downbeats[8]).barNumber).toBe(9);
  });
});

it("finds the last index at or before a value", () => {
  expect(lastIndexAtOrBefore([], 1)).toBe(-1);
  expect(lastIndexAtOrBefore([2, 4, 6], 1.9)).toBe(-1);
  expect(lastIndexAtOrBefore([2, 4, 6], 2)).toBe(0);
  expect(lastIndexAtOrBefore([2, 4, 4, 6], 4)).toBe(2);
  expect(lastIndexAtOrBefore([2, 4, 6], 99)).toBe(2);
});
