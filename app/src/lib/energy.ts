/**
 * Energy over time in a block or planned set. How high a track reaches is the
 * level the DJ gave it. Its sections only shape the line below that, because
 * their measured energy is relative to the track's own loudest part.
 */
import type { SectionKind, Track, TrackId, TrackSection } from "./types";

export const ENERGY_LEVELS = [1, 2, 3, 4, 5] as const;
export const MAX_ENERGY = 5;
/** Where a track without a level is drawn. */
export const UNRATED_ENERGY = 3;

/** What the timeline needs to know about a track. */
export interface TimedTrack {
  id: TrackId;
  properties: { duration_ms: number | null };
}

/** The two places a saved transition lines up. */
type LinedUp = Record<"point_a" | "point_b", { position_sec: number }>;

export interface PlannedTrack<T extends TimedTrack = Track> {
  track: T;
  /** The saved setup for the mix into the next track, if there is one. */
  into: LinedUp | null;
}

export interface EnergySlice {
  /** Seconds from the start of the set. */
  start: number;
  end: number;
  /** From 0 to `MAX_ENERGY`. */
  height: number;
  /** `null` for a track without a map. */
  kind: SectionKind | null;
}

export interface EnergyPart<T extends TimedTrack = Track> {
  track: T;
  start: number;
  end: number;
  /** Where in the track it comes in and goes out, in seconds. */
  from: number;
  to: number;
  level: number | null;
  mapped: boolean;
  slices: EnergySlice[];
}

export interface EnergyTimeline<T extends TimedTrack = Track> {
  parts: EnergyPart<T>[];
  seconds: number;
  /** Whether a saved transition shortened a track. */
  trimmed: boolean;
  /**
   * The longest time without an intro, breakdown, or outro. `null` while any
   * track has no map, since it could hold one.
   */
  longestPushSec: number | null;
}

const isBreather = (kind: SectionKind | null) =>
  kind === "intro" || kind === "breakdown" || kind === "outro";

/**
 * Lines tracks up end to end. A saved transition lines up a place in one track
 * with a place in the next, so that is where the set moves from one to the
 * other. Without one, a track counts in full.
 */
export function energyTimeline<T extends TimedTrack = Track>(
  tracks: readonly PlannedTrack<T>[],
  levels: ReadonlyMap<TrackId, number>,
  sections: ReadonlyMap<TrackId, readonly TrackSection[]>,
): EnergyTimeline<T> {
  const parts: EnergyPart<T>[] = [];
  let at = 0;
  let trimmed = false;
  tracks.forEach(({ track, into }, index) => {
    const length = (track.properties.duration_ms ?? 0) / 1000;
    const clamp = (sec: number) => Math.min(Math.max(sec, 0), length);
    const from = clamp(tracks[index - 1]?.into?.point_b.position_sec ?? 0);
    const leave = clamp(into?.point_a.position_sec ?? length);
    // A track can't go out before it came in: then how long it plays isn't
    // known, so it counts to its end.
    const to = leave > from ? leave : length;
    if (from > 0 || to < length) trimmed = true;

    const level = levels.get(track.id) ?? null;
    const top = level ?? UNRATED_ENERGY;
    const start = at;
    at += to - from;
    const own = sections.get(track.id) ?? [];
    const slices: EnergySlice[] = own.flatMap((section) => {
      const first = Math.max(section.start_sec, from);
      const last = Math.min(section.end_sec, to);
      if (last <= first) return [];
      return {
        start: start + first - from,
        end: start + last - from,
        height: top * Math.min(Math.max(section.energy, 0), 1),
        kind: section.kind,
      };
    });
    if (own.length === 0 && to > from)
      slices.push({ start, end: at, height: top, kind: null });
    parts.push({
      track,
      start,
      end: at,
      from,
      to,
      level,
      mapped: own.length > 0,
      slices,
    });
  });

  let longest = 0;
  let pushing = 0;
  for (const { start, end, kind } of parts.flatMap((part) => part.slices)) {
    pushing = isBreather(kind) ? 0 : pushing + end - start;
    longest = Math.max(longest, pushing);
  }
  return {
    parts,
    seconds: at,
    trimmed,
    longestPushSec:
      parts.length > 0 && parts.every(({ mapped }) => mapped) ? longest : null,
  };
}
