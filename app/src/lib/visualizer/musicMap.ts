import type {
  Instrument,
  InstrumentLane,
  MusicMap,
  TrackSection,
} from "../types";

const laneCache = new WeakMap<MusicMap, Map<Instrument, InstrumentLane>>();

function lanes(map: MusicMap): Map<Instrument, InstrumentLane> {
  let byInstrument = laneCache.get(map);
  if (!byInstrument) {
    byInstrument = new Map(map.instruments.map((l) => [l.instrument, l]));
    laneCache.set(map, byInstrument);
  }
  return byInstrument;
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

/** The section after the one at the playhead, for the on-screen countdown. */
export interface NextSection {
  next: TrackSection | null;
  /** Bars left before it, counting the one playing now. */
  barsToNext: number | null;
}

/** The largest index `i` with `at(i) <= value`, or -1, in a sorted list. */
function lastAtOrBefore(
  length: number,
  at: (index: number) => number,
  value: number,
): number {
  let lo = 0;
  let hi = length - 1;
  let ans = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >>> 1;
    if (at(mid) <= value) {
      ans = mid;
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }
  return ans;
}

/**
 * Reads the next section from the track's music map. Rust reads the rest of
 * the map for the visualizers (`crates/visualizer/src/music.rs`).
 */
export function nextSection(
  map: MusicMap,
  positionSec: number,
  bars: readonly number[] = map.bars,
): NextSection {
  const { sections } = map;
  const index = lastAtOrBefore(
    sections.length,
    (i) => sections[i].start_sec,
    positionSec,
  );
  const next = sections[index + 1] ?? null;
  if (!next) return { next, barsToNext: null };
  // Section starts sit on bars; allow for rounding in the stored times.
  const barAt = (sec: number) =>
    lastAtOrBefore(bars.length, (i) => bars[i], sec + 1e-3);
  const nextBar = barAt(next.start_sec);
  const currentBar = barAt(positionSec);
  const known = nextBar >= 0 && currentBar >= 0;
  return { next, barsToNext: known ? nextBar - currentBar : null };
}
