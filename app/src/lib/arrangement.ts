/**
 * Reading a track's music map for the scrubber, the phrase and section
 * shortcuts, and track details.
 */
import type { Instrument, MusicMap, SectionKind, TrackSection } from "./types";
import { instrumentLevel } from "./visualizer/musicMap";

/** Activity above this counts as playing, as the framework's own ranges do. */
export const PLAYING_LEVEL = 0.25;

/**
 * Pressing "previous" this close after a boundary goes to the one before,
 * so repeated presses keep moving back.
 */
const BACK_GRACE_SEC = 0.75;

export type Boundary = "phrase" | "section";

const sectionStartCache = new WeakMap<MusicMap, number[]>();

function sectionStarts(map: MusicMap): number[] {
  let starts = sectionStartCache.get(map);
  if (!starts) {
    starts = map.sections.map((s) => s.start_sec);
    sectionStartCache.set(map, starts);
  }
  return starts;
}

export function boundaries(map: MusicMap, level: Boundary): readonly number[] {
  return level === "phrase" ? map.phrase_starts : sectionStarts(map);
}

/** The next (`dir` 1) or previous (-1) start from `now`, or null at an end. */
export function nextBoundary(
  starts: readonly number[],
  now: number,
  dir: 1 | -1,
): number | null {
  if (dir === 1) {
    return starts.find((t) => t > now + 0.05) ?? null;
  }
  for (let i = starts.length - 1; i >= 0; i -= 1) {
    if (starts[i] < now - BACK_GRACE_SEC) return starts[i];
  }
  return null;
}

export function sectionAt(map: MusicMap, sec: number): TrackSection | null {
  return (
    map.sections.find((s) => sec >= s.start_sec && sec < s.end_sec) ?? null
  );
}

/** The bar playing at `sec`, counting from 1, or null before the first. */
export function barAt(map: MusicMap, sec: number): number | null {
  let count = 0;
  for (const start of map.bars) {
    if (start > sec + 1e-3) break;
    count += 1;
  }
  return count > 0 ? count : null;
}

const INSTRUMENT_NAMES: Record<Instrument, string> = {
  vocal: "vocals",
  drum: "drums",
  bass: "bass",
  other: "other",
};

export const INSTRUMENTS: readonly Instrument[] = [
  "vocal",
  "drum",
  "bass",
  "other",
];

export function instrumentName(instrument: Instrument): string {
  return INSTRUMENT_NAMES[instrument];
}

/** Instruments playing at `sec`. */
export function playingAt(map: MusicMap, sec: number): Instrument[] {
  return INSTRUMENTS.filter(
    (i) => instrumentLevel(map, i, sec) >= PLAYING_LEVEL,
  );
}

const KIND_NAMES: Record<SectionKind, string> = {
  intro: "Intro",
  verse: "Verse",
  buildup: "Buildup",
  drop: "Drop",
  breakdown: "Breakdown",
  outro: "Outro",
};

export function kindName(kind: SectionKind): string {
  return KIND_NAMES[kind];
}

/** One line for the scrubber's hover: section, bar, and what's playing. */
export function describeMoment(map: MusicMap, sec: number): string {
  const parts: string[] = [];
  const section = sectionAt(map, sec);
  if (section) parts.push(kindName(section.kind));
  const bar = barAt(map, sec);
  if (bar !== null) parts.push(`bar ${bar}`);
  const playing = playingAt(map, sec).map(instrumentName);
  parts.push(playing.length > 0 ? playing.join(", ") : "nothing playing");
  return parts.join(" · ");
}

/** Bars that start before `sec`. */
function barsBefore(map: MusicMap, sec: number): number {
  return map.bars.filter((b) => b < sec - 0.01).length;
}

/** Bars from `start` (inclusive) to `end` (exclusive) seconds. */
function barsBetween(map: MusicMap, start: number, end: number): number {
  return map.bars.filter((b) => b >= start - 0.01 && b < end - 0.01).length;
}

export interface SectionRun {
  kind: SectionKind;
  bars: number;
  startBar: number;
}

/** The arrangement as consecutive sections with their lengths in bars. */
export function sectionRuns(map: MusicMap): SectionRun[] {
  return map.sections.map((s) => ({
    kind: s.kind,
    bars: barsBetween(map, s.start_sec, s.end_sec),
    startBar: (barAt(map, s.start_sec) ?? 0) || 1,
  }));
}

export interface BarSpan {
  /** First bar, counting from 1. */
  from: number;
  /** Last bar, inclusive. */
  to: number;
}

/**
 * Stretches between the drums' first and last notes where they stop for at
 * least `minBars`: the breakdowns a DJ mixes through.
 */
export function drumBreaks(map: MusicMap, minBars = 4): BarSpan[] {
  const spans = map.instruments.find((l) => l.instrument === "drum")?.spans;
  if (!spans || spans.length < 2) return [];
  const sorted = [...spans].sort((a, b) => a.start_sec - b.start_sec);
  const breaks: BarSpan[] = [];
  for (let i = 1; i < sorted.length; i += 1) {
    const gapStart = sorted[i - 1].end_sec;
    const gapEnd = sorted[i].start_sec;
    if (barsBetween(map, gapStart, gapEnd) < minBars) continue;
    // The first bar starting once the drums stop, to the last bar that
    // starts before they return.
    const from = barsBefore(map, gapStart) + 1;
    const to = barsBefore(map, gapEnd);
    if (to >= from) breaks.push({ from, to });
  }
  return breaks;
}
