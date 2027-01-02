import { describe, expect, it } from "vitest";
import { track as makeTrack } from "../test/fixtures";
import { energyTimeline, type PlannedTrack } from "./energy";
import type { SectionKind, TrackSection, TransitionSettings } from "./types";

const planned = (
  id: number,
  seconds: number,
  into: PlannedTrack["into"] = null,
): PlannedTrack => {
  const track = makeTrack(id);
  return {
    track: {
      ...track,
      properties: { ...track.properties, duration_ms: seconds * 1000 },
    },
    into,
  };
};

/** Only the two lined up places matter here. */
const mix = (outAt: number, inAt: number) =>
  ({
    point_a: { anchor_id: "a", label: "Drop 1", position_sec: outAt },
    point_b: { anchor_id: "b", label: "Drop 1", position_sec: inAt },
  }) as TransitionSettings;

const section = (
  kind: SectionKind,
  start_sec: number,
  end_sec: number,
  energy = 1,
): TrackSection => ({ kind, start_sec, end_sec, energy });

describe("energyTimeline", () => {
  it("counts tracks in full without saved transitions", () => {
    const line = energyTimeline(
      [planned(1, 100), planned(2, 50)],
      new Map(),
      new Map(),
    );
    expect(line).toMatchObject({ seconds: 150, trimmed: false });
    expect(line.parts.map(({ start, end }) => [start, end])).toEqual([
      [0, 100],
      [100, 150],
    ]);
    // Without a map or a level, a track is flat in the middle.
    expect(line.parts[0].slices).toEqual([
      { start: 0, end: 100, height: 3, kind: null },
    ]);
    expect(line.longestPushSec).toBeNull();
  });

  it("goes from one drop to the next where a transition lines them up", () => {
    const own = [
      section("buildup", 0, 40, 0.5),
      section("drop", 40, 70),
      section("breakdown", 70, 100, 0.2),
    ];
    const line = energyTimeline(
      [planned(1, 100, mix(60, 40)), planned(2, 100)],
      new Map([
        [1, 4],
        [2, 5],
      ]),
      new Map([
        [1, own],
        [2, own],
      ]),
    );
    expect(line.trimmed).toBe(true);
    expect(line.parts.flatMap(({ slices }) => slices)).toEqual([
      { start: 0, end: 40, height: 2, kind: "buildup" },
      { start: 40, end: 60, height: 4, kind: "drop" },
      { start: 60, end: 90, height: 5, kind: "drop" },
      { start: 90, end: 120, height: 1, kind: "breakdown" },
    ]);
    expect(line.longestPushSec).toBe(90);
  });

  it("plays a track to its end when it would go out before it came in", () => {
    const line = energyTimeline(
      [
        planned(1, 100, mix(60, 40)),
        planned(2, 100, mix(40, 0)),
        planned(3, 10),
      ],
      new Map(),
      new Map(),
    );
    expect(line.parts.map(({ start, end }) => end - start)).toEqual([
      60, 60, 10,
    ]);
  });
});
