import type {
  Instrument,
  InstrumentLane,
  MusicMap,
  SectionKind,
  TrackSection,
} from "../types";

/** What the track's music map says about the moment at the playhead. */
export interface MusicState {
  /** Activity at the playhead, 0 (silent) to 1, between curve steps. */
  vocal: number;
  drums: number;
  bass: number;
  other: number;
  /** The section playing now, and the one after it. */
  section: TrackSection | null;
  next: TrackSection | null;
  /** Seconds until the next section starts, or `Infinity` with none. */
  secondsToNext: number;
  /** Bars left before the next section, counting the one playing now. */
  barsToNext: number | null;
  /**
   * 0 to 1 over the last phrase (2 bars) before the next section, scaled
   * by how much that section lifts the track.
   */
  anticipation: number;
  /**
   * 1 on the downbeat where the drums and bass come back after a section
   * without them, fading over about a second and a half.
   */
  release: number;
}

/** Bars in the run-up that `anticipation` covers: one phrase. */
export const ANTICIPATION_BARS = 2;
const RELEASE_SECONDS = 1.6;

/** How strongly the run-up into each kind of section builds. */
const LIFT: Record<SectionKind, number> = {
  drop: 1,
  verse: 0.7,
  buildup: 0.5,
  breakdown: 0.3,
  intro: 0.2,
  outro: 0.25,
};

/** Sections where the drums and bass play: what a release lands on. */
function isFull(kind: SectionKind): boolean {
  return kind === "drop" || kind === "verse";
}

const laneCache = new WeakMap<MusicMap, Map<Instrument, InstrumentLane>>();

function lanes(map: MusicMap): Map<Instrument, InstrumentLane> {
  let byInstrument = laneCache.get(map);
  if (!byInstrument) {
    byInstrument = new Map(map.instruments.map((l) => [l.instrument, l]));
    laneCache.set(map, byInstrument);
  }
  return byInstrument;
}

/** Binary search for the largest index `i` with `sorted[i] <= value`, or -1. */
function lastAtOrBefore(sorted: readonly number[], value: number): number {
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

/** A byte curve at `positionSec`, linearly interpolated, as 0 to 1. */
export function curveLevel(
  map: MusicMap,
  curve: readonly number[],
  positionSec: number,
): number {
  if (curve.length === 0 || map.curve_interval_sec <= 0) return 0;
  const at = (positionSec - map.curve_start_sec) / map.curve_interval_sec;
  if (at <= 0) return curve[0] / 255;
  const last = curve.length - 1;
  if (at >= last) return curve[last] / 255;
  const i = Math.floor(at);
  const frac = at - i;
  return (curve[i] + (curve[i + 1] - curve[i]) * frac) / 255;
}

export function instrumentLevel(
  map: MusicMap,
  instrument: Instrument,
  positionSec: number,
): number {
  const lane = lanes(map).get(instrument);
  return lane ? curveLevel(map, lane.activity, positionSec) : 0;
}

function sectionIndexAt(map: MusicMap, positionSec: number): number {
  let lo = 0;
  let hi = map.sections.length - 1;
  let ans = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >>> 1;
    if (map.sections[mid].start_sec <= positionSec) {
      ans = mid;
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }
  return ans;
}

/** Start of the run-up to a section starting at `startSec`. */
function runUpStart(
  map: MusicMap,
  bars: readonly number[],
  startSec: number,
): number {
  const barIdx = lastAtOrBefore(bars, startSec + 1e-3);
  if (barIdx >= ANTICIPATION_BARS) return bars[barIdx - ANTICIPATION_BARS];
  const bpm = map.bpm ?? 0;
  const barSec = bpm > 0 ? 240 / bpm : 4;
  return startSec - ANTICIPATION_BARS * barSec;
}

export function evaluateMusicState(
  map: MusicMap,
  positionSec: number,
  bars: readonly number[] = map.bars,
): MusicState {
  const idx = sectionIndexAt(map, positionSec);
  const section =
    idx >= 0 && positionSec < map.sections[idx].end_sec
      ? map.sections[idx]
      : null;
  const next = map.sections[idx + 1] ?? null;
  const secondsToNext = next ? next.start_sec - positionSec : Infinity;

  let barsToNext: number | null = null;
  let anticipation = 0;
  if (next) {
    const nextBar = lastAtOrBefore(bars, next.start_sec + 1e-3);
    const currentBar = lastAtOrBefore(bars, positionSec + 1e-3);
    if (nextBar >= 0 && currentBar >= 0) barsToNext = nextBar - currentBar;
    const start = runUpStart(map, bars, next.start_sec);
    const span = next.start_sec - start;
    if (span > 0 && positionSec >= start) {
      const t = Math.min(1, (positionSec - start) / span);
      anticipation = t * t * LIFT[next.kind];
    }
  }

  let release = 0;
  if (section && idx > 0 && isFull(section.kind)) {
    const previous = map.sections[idx - 1];
    const since = positionSec - section.start_sec;
    if (!isFull(previous.kind) && since < RELEASE_SECONDS) {
      release = Math.exp(-since * 2.2);
    }
  }

  return {
    vocal: instrumentLevel(map, "vocal", positionSec),
    drums: instrumentLevel(map, "drum", positionSec),
    bass: instrumentLevel(map, "bass", positionSec),
    other: instrumentLevel(map, "other", positionSec),
    section,
    next,
    secondsToNext,
    barsToNext,
    anticipation,
    release,
  };
}
