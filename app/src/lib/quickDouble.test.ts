import { describe, expect, it } from "vitest";
import { track as fixtureTrack } from "../test/fixtures";
import {
  checkCamelotCompatibility,
  foldTempo,
  rankDeckBCandidates,
  timelineToTrackSec,
} from "./quickDouble";
import type { MusicSummary, Track } from "./types";

function makeTrack(
  id: number,
  title: string,
  bpm: number | null,
  camelot: string | null,
  missing = false,
): Track {
  return fixtureTrack(id, {
    title,
    bpm,
    key: camelot,
    missing,
  });
}

describe("quickDouble helpers", () => {
  it("checks Camelot wheel adjacency across fifths and relative modes", () => {
    expect(checkCamelotCompatibility("8A", "8A")).toEqual({
      harmonic: true,
      sameKey: true,
      label: "Same key",
    });
    expect(checkCamelotCompatibility("12A", "1A").harmonic).toBe(true);
    expect(checkCamelotCompatibility("1A", "12A").harmonic).toBe(true);
    expect(checkCamelotCompatibility("8A", "8B")).toEqual({
      harmonic: true,
      sameKey: false,
      label: "Relative",
    });
    expect(checkCamelotCompatibility("8A", "3A").harmonic).toBe(false);
    expect(checkCamelotCompatibility("8A", null).harmonic).toBeNull();
  });

  it("folds half-time and double-time BPMs cleanly", () => {
    const half = foldTempo(174, 87);
    expect(half.octaveFactor).toBe(2);
    expect(half.foldedBpm).toBe(174);
    expect(half.stretchPct).toBeCloseTo(0, 4);

    const dbl = foldTempo(86, 174);
    expect(dbl.octaveFactor).toBe(0.5);
    expect(dbl.foldedBpm).toBe(87);
    expect(dbl.stretchPct).toBeCloseTo((86 / 87 - 1) * 100, 3);
  });

  it("ranks harmonic close-tempo candidates first and filters missing tracks", () => {
    const a = makeTrack(1, "Anchor", 174, "8A");
    const best = makeTrack(2, "Half-time Match", 87, "8A");
    const adjacent = makeTrack(3, "Fifth Roller", 172, "9A");
    const clash = makeTrack(4, "Far Clash", 128, "2B");
    const missing = makeTrack(5, "Missing Dub", 174, "8A", true);

    const map = new Map<number, Track>([
      [a.id, a],
      [best.id, best],
      [adjacent.id, adjacent],
      [clash.id, clash],
      [missing.id, missing],
    ]);
    const music = new Map<number, MusicSummary>();

    const all = rankDeckBCandidates(a, map, [1, 2, 3, 4, 5], music, {
      harmonicOnly: false,
      withinSixPct: false,
      query: "",
    });
    expect(all.map((c) => c.track.id)).toEqual([2, 3, 4]);

    const strict = rankDeckBCandidates(a, map, [1, 2, 3, 4, 5], music, {
      harmonicOnly: true,
      withinSixPct: true,
      query: "",
    });
    expect(strict.map((c) => c.track.id)).toEqual([2, 3]);
  });

  it("maps shared timeline timestamps to original Deck B track time with tempo scale and bar shift", () => {
    // Deck A: 120 BPM (2.0 s/bar), drop at timeline 32.0 s.
    // Deck B: 100 BPM (2.4 s/bar, sped up 1.2x), anchor at 48.0 s.
    expect(timelineToTrackSec(32, 32, 48, 2.0, 2.4, 0, 0)).toBeCloseTo(48, 5);
    // +1 timeline bar (+2.0 s) advances +1 Deck B bar (+2.4 s -> 50.4 s).
    expect(timelineToTrackSec(34, 32, 48, 2.0, 2.4, 0, 0)).toBeCloseTo(50.4, 5);
    // Shifting Deck B +1 bar later means Deck B's drop hits at timeline 34.0 s.
    expect(timelineToTrackSec(34, 32, 48, 2.0, 2.4, 1, 0)).toBeCloseTo(48, 5);
  });
});
