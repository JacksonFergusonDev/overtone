import { describe, expect, it } from "vitest";
import { freePointId, freePointSec, snapPoint, stepPoint } from "./pointGrid";

// Two bars of 2 s, then the track slows to 2.5 s bars.
const grid = {
  downbeats: [0.5, 2.5, 4.5, 7, 9.5],
  barSec: 2,
  durationSec: 30,
};

describe("pointGrid", () => {
  it("snaps to bars and beats along a grid that moves, or not at all", () => {
    expect(snapPoint(grid, 3.9, "bar")).toBe(4.5);
    expect(snapPoint(grid, 3.9, "beat")).toBe(4);
    expect(snapPoint(grid, 5.2, "beat")).toBeCloseTo(5.125);
    expect(snapPoint(grid, 3.912, "off")).toBe(3.912);
  });

  it("steps by beats and bars, past the last downbeat and inside the track", () => {
    expect(stepPoint(grid, 4.5, 0.25)).toBeCloseTo(5.125);
    expect(stepPoint(grid, 4.5, -1)).toBe(2.5);
    expect(stepPoint(grid, 2.5, 8)).toBeCloseTo(19.5);
    expect(stepPoint(grid, 2.5, -8)).toBe(0);
    expect(stepPoint(grid, 29, 8)).toBe(30);
  });

  it("steps by the tempo where a track has no grid", () => {
    expect(stepPoint({ ...grid, downbeats: [] }, 10, 1)).toBe(12);
  });

  it("carries a free point's time in its id, to the millisecond", () => {
    expect(freePointId(61.2341)).toBe("at:61234");
    expect(freePointSec("at:61234")).toBe(61.234);
    expect(freePointSec("drop-1")).toBeNull();
  });
});
