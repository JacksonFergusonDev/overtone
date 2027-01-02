/** What a planned set on a phone adds up to. */
import { energyTimeline, type EnergyPart } from "./energy";
import {
  checkCamelotCompatibility,
  foldTempo,
  STRETCH_WARNING_PCT,
} from "./quickDouble";
import type { SetSheet, SheetMix, SheetTrack } from "./types";

/** A track's place in the whole set stands in for its ID. */
interface PlacedTrack {
  id: number;
  properties: { duration_ms: number | null };
}

export interface SheetRow {
  track: SheetTrack;
  part: EnergyPart<PlacedTrack>;
  /** What to know about the mix into the next track, if anything. */
  mix: SheetMix | null;
  /** Problems with the tempo or key of that mix, such as "Key clash". */
  warnings: string[];
}

export interface SheetSection {
  name: string;
  notes: string;
  start: number;
  end: number;
  rows: SheetRow[];
}

export interface SheetSummary {
  blocks: SheetSection[];
  parts: EnergyPart<PlacedTrack>[];
  seconds: number;
  /**
   * The slowest and fastest tempo, or `null` if none is known. Half and double
   * time count as the same tempo, as they do when you mix.
   */
  tempo: [number, number] | null;
  mixes: number;
  practiced: number;
}

/** How the tempo and key of two tracks clash. Says nothing if they don't. */
export function mixWarnings(a: SheetTrack, b: SheetTrack): string[] {
  const warnings: string[] = [];
  if (a.bpm && b.bpm) {
    const { stretchPct } = foldTempo(a.bpm, b.bpm);
    if (Math.abs(stretchPct) > STRETCH_WARNING_PCT)
      warnings.push(`Tempo ${Math.abs(stretchPct).toFixed(0)}% apart`);
  }
  const key = checkCamelotCompatibility(a.camelot, b.camelot);
  if (key.harmonic === false) warnings.push(key.label);
  return warnings;
}

export function summarizeSheet(sheet: SetSheet): SheetSummary {
  const tracks = sheet.blocks.flatMap((block) => block.tracks);
  const { parts, seconds } = energyTimeline(
    tracks.map(({ duration_ms, mix }, id) => ({
      track: { id, properties: { duration_ms } },
      into: mix?.setup ?? null,
    })),
    new Map(
      tracks.flatMap(({ energy }, id) =>
        energy === null ? [] : [[id, energy]],
      ),
    ),
    new Map(tracks.map(({ sections }, id) => [id, sections])),
  );
  const rows = tracks.map((track, index): SheetRow => {
    const next = tracks.at(index + 1);
    return {
      track,
      part: parts[index],
      mix: next ? track.mix : null,
      warnings: next ? mixWarnings(track, next) : [],
    };
  });
  let first = 0;
  const blocks = sheet.blocks.map((block): SheetSection => {
    const own = rows.slice(first, first + block.tracks.length);
    first += block.tracks.length;
    const start =
      own.at(0)?.part.start ?? rows.at(first)?.part.start ?? seconds;
    return {
      name: block.name,
      notes: block.notes,
      start,
      end: own.at(-1)?.part.end ?? start,
      rows: own,
    };
  });
  const known = tracks.flatMap(({ bpm }) => bpm || []);
  const tempos = known.map((bpm) => foldTempo(known[0], bpm).foldedBpm);
  return {
    blocks,
    parts,
    seconds,
    tempo:
      tempos.length > 0 ? [Math.min(...tempos), Math.max(...tempos)] : null,
    mixes: Math.max(tracks.length - 1, 0),
    practiced: rows.filter(({ mix }) => mix?.practiced).length,
  };
}
