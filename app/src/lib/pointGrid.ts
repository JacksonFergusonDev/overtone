/** Where a free point in a track can go: its bar grid, and the id it is saved as. */

export type Snap = "bar" | "beat" | "off";

export interface BarGrid {
  /** In seconds, ascending. Empty when the track has no grid. */
  downbeats: readonly number[];
  /** Length of a bar, used beyond the downbeats. */
  barSec: number;
  durationSec: number;
}

/** Bars from the first downbeat, following the grid through tempo changes. */
function barAt({ downbeats, barSec }: BarGrid, sec: number): number {
  if (downbeats.length === 0) return sec / barSec;
  const last = downbeats.length - 1;
  if (sec <= downbeats[0]) return (sec - downbeats[0]) / barSec;
  if (sec >= downbeats[last]) return last + (sec - downbeats[last]) / barSec;
  const next = downbeats.findIndex((downbeat) => downbeat > sec);
  const from = downbeats[next - 1];
  return next - 1 + (sec - from) / (downbeats[next] - from);
}

function secAt({ downbeats, barSec }: BarGrid, bar: number): number {
  if (downbeats.length === 0) return bar * barSec;
  const last = downbeats.length - 1;
  if (bar <= 0) return downbeats[0] + bar * barSec;
  if (bar >= last) return downbeats[last] + (bar - last) * barSec;
  const index = Math.floor(bar);
  const from = downbeats[index];
  return from + (bar - index) * (downbeats[index + 1] - from);
}

const inTrack = (grid: BarGrid, sec: number) =>
  Math.max(0, Math.min(grid.durationSec, sec));

/** The point nearest `sec` that `snap` allows. */
export function snapPoint(grid: BarGrid, sec: number, snap: Snap): number {
  if (snap === "off") return inTrack(grid, sec);
  const per = snap === "bar" ? 1 : 4;
  return inTrack(grid, secAt(grid, Math.round(barAt(grid, sec) * per) / per));
}

/** `sec` moved by `bars`, which can be a beat (`0.25`). */
export function stepPoint(grid: BarGrid, sec: number, bars: number): number {
  return inTrack(grid, secAt(grid, barAt(grid, sec) + bars));
}

/** The anchor id of a free point, which carries its time. */
export function freePointId(sec: number): string {
  return `at:${Math.round(sec * 1000)}`;
}

/** The time a free point's id carries, or null for a drop, section or cue. */
export function freePointSec(id: string): number | null {
  const match = /^at:(\d+)$/.exec(id);
  return match ? Number(match[1]) / 1000 : null;
}
