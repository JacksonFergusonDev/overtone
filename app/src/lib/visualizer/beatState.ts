import type { BeatStructure, SectionKind, TrackSection } from "../types";

export interface LiveBeatState {
  beatInBar: number;
  barNumber: number;
  section: TrackSection | null;
}

/** Binary search for the largest index `i` with `sorted[i] <= value`, or -1. */
export function lastIndexAtOrBefore(
  sorted: readonly number[],
  value: number,
): number {
  let lo = 0;
  let hi = sorted.length - 1;
  let ans = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >>> 1;
    if (sorted[mid] <= value) {
      ans = mid;
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }
  return ans;
}

/** The bar, the beat in it, and the section at `positionSec`, for the page. */
export function evaluateBeatState(
  structure: BeatStructure | undefined,
  positionSec: number,
): LiveBeatState {
  if (!structure) {
    return { beatInBar: 1, barNumber: 1, section: null };
  }

  const beatIdx = lastIndexAtOrBefore(structure.beats, positionSec);
  const downIdx = lastIndexAtOrBefore(structure.downbeats, positionSec);

  let beatInBar = 1;
  if (beatIdx >= 0 && downIdx >= 0) {
    const downTime = structure.downbeats[downIdx];
    const downBeatIdx = lastIndexAtOrBefore(structure.beats, downTime + 0.03);
    if (downBeatIdx >= 0 && beatIdx >= downBeatIdx) {
      beatInBar = ((beatIdx - downBeatIdx) % 4) + 1;
    }
  } else if (beatIdx >= 0) {
    beatInBar = (beatIdx % 4) + 1;
  }

  const barNumber =
    downIdx >= 0 ? downIdx + 1 : Math.floor(Math.max(0, beatIdx) / 4) + 1;

  let section: TrackSection | null = null;
  for (const s of structure.sections) {
    if (positionSec >= s.start_sec && positionSec <= s.end_sec) {
      section = s;
      break;
    }
  }

  return { beatInBar, barNumber, section };
}

/** The bar number playing at `positionSec`, counted as `evaluateBeatState` does. */
export function barNumberAt(
  structure: BeatStructure,
  positionSec: number,
): number {
  // Section starts sit on downbeats; allow for rounding in the stored times.
  const at = positionSec + 1e-3;
  const downIdx = lastIndexAtOrBefore(structure.downbeats, at);
  if (downIdx >= 0) return downIdx + 1;
  const beatIdx = lastIndexAtOrBefore(structure.beats, at);
  return Math.floor(Math.max(0, beatIdx) / 4) + 1;
}

const sectionStartBarCache = new WeakMap<BeatStructure, number[]>();

/** The first bar of each of `structure.sections`, in the same order. */
export function sectionStartBars(structure: BeatStructure): number[] {
  let bars = sectionStartBarCache.get(structure);
  if (!bars) {
    bars = structure.sections.map((section) =>
      barNumberAt(structure, section.start_sec),
    );
    sectionStartBarCache.set(structure, bars);
  }
  return bars;
}

export const SECTION_COLORS_CSS: Record<SectionKind, string> = {
  intro: "#38bdf8",
  verse: "#22d3ee",
  buildup: "#f59e0b",
  drop: "#f43f5e",
  breakdown: "#a855f7",
  outro: "#64748b",
};
