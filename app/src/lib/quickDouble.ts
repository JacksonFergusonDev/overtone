import { trackTitle } from "./format";
import type { DoubleEqPreset, MusicSummary, Track, TrackId } from "./types";

export const STRETCH_WARNING_PCT = 6.0;

export const EQ_PRESET_LABELS: Record<DoubleEqPreset, string> = {
  bass_swap: "Bass Swap",
  vocal_aware: "Vocal-Aware",
  drop_swap: "Drop Swap",
};

export const EQ_PRESET_DESCRIPTIONS: Record<DoubleEqPreset, string> = {
  bass_swap:
    "Deck B fades Mids and Highs in over 8 bars with Low killed; at the drop one deck owns 100% Low (press X to swap)",
  vocal_aware:
    "Bass Swap plus smoothed -3.5 dB Mid ducking on the non-vocal deck when only one track has active vocals",
  drop_swap:
    "Sequential transition: Deck A leads the buildup and cuts out on the drop downbeat as Deck B enters full-range",
};

export const EQ_PRESET_ORDER: readonly DoubleEqPreset[] = [
  "bass_swap",
  "vocal_aware",
  "drop_swap",
];

export interface ParsedCamelot {
  number: number;
  minor: boolean;
}

/** Parses a Camelot key code such as `"8A"` or `"11B"`. */
export function parseCamelot(
  value: string | null | undefined,
): ParsedCamelot | null {
  if (!value) return null;
  const match = /^0?(1[0-2]|[1-9])\s*([AaBb])$/.exec(value.trim());
  if (!match) return null;
  return {
    number: Number(match[1]),
    minor: match[2].toUpperCase() === "A",
  };
}

export interface HarmonicMatch {
  harmonic: boolean | null;
  sameKey: boolean;
  label: string;
}

/**
 * Checks Camelot wheel compatibility using the exact same rules as
 * `MusicalKey::is_camelot_adjacent` in `crates/model/src/key.rs`.
 */
export function checkCamelotCompatibility(
  camelotA: string | null | undefined,
  camelotB: string | null | undefined,
): HarmonicMatch {
  const a = parseCamelot(camelotA);
  const b = parseCamelot(camelotB);
  if (!a || !b) {
    return { harmonic: null, sameKey: false, label: "Key unknown" };
  }
  if (a.minor === b.minor) {
    const dist = (b.number + 12 - a.number) % 12;
    if (dist === 0) {
      return { harmonic: true, sameKey: true, label: "Same key" };
    }
    if (dist === 1) {
      return { harmonic: true, sameKey: false, label: "+1 fifth" };
    }
    if (dist === 11) {
      return { harmonic: true, sameKey: false, label: "-1 fifth" };
    }
  } else if (a.number === b.number) {
    return { harmonic: true, sameKey: false, label: "Relative" };
  }
  return { harmonic: false, sameKey: false, label: "Key clash" };
}

export interface FoldedTempo {
  foldedBpm: number;
  octaveFactor: number;
  stretchPct: number;
}

/** Folds `bpmB` into `bpmA`'s tempo octave (`1.0x`, `2.0x`, or `0.5x`). */
export function foldTempo(bpmA: number, bpmB: number): FoldedTempo {
  if (
    !Number.isFinite(bpmA) ||
    !Number.isFinite(bpmB) ||
    bpmA <= 0 ||
    bpmB <= 0
  ) {
    return { foldedBpm: bpmB || 128, octaveFactor: 1, stretchPct: 0 };
  }
  let bestFactor = 1;
  let bestAbsPct = Number.POSITIVE_INFINITY;
  for (const factor of [1, 2, 0.5]) {
    const folded = bpmB * factor;
    const pct = (bpmA / folded - 1) * 100;
    if (Math.abs(pct) < bestAbsPct) {
      bestAbsPct = Math.abs(pct);
      bestFactor = factor;
    }
  }
  const foldedBpm = bpmB * bestFactor;
  const stretchPct = (bpmA / foldedBpm - 1) * 100;
  return { foldedBpm, octaveFactor: bestFactor, stretchPct };
}

export interface CandidateFilters {
  harmonicOnly: boolean;
  withinSixPct: boolean;
  query: string;
}

export interface CandidateMatch {
  track: Track;
  bpm: number | null;
  foldedBpm: number | null;
  octaveFactor: number;
  stretchPct: number | null;
  stretchWarning: boolean;
  camelot: string | null;
  harmonic: boolean | null;
  sameKey: boolean;
  harmonicLabel: string;
  introBars: number | null;
  instrumental: boolean;
  variableTempo: boolean;
  gridWarning: boolean;
  score: number;
}

/**
 * Scores and ranks every playable library track as a Deck B candidate for `deckA`
 * entirely in memory with zero disk or IPC I/O.
 */
export function rankDeckBCandidates(
  deckA: Track,
  tracks: ReadonlyMap<TrackId, Track>,
  order: readonly TrackId[],
  music: ReadonlyMap<TrackId, MusicSummary>,
  filters: CandidateFilters,
): CandidateMatch[] {
  const bpmA = deckA.key_bpm.bpm;
  const camelotA = deckA.key_bpm.key?.camelot ?? null;
  const sumA = music.get(deckA.id);
  const aHasVocals = sumA ? !sumA.instrumental : false;
  const q = filters.query.trim().toLowerCase();

  const matches: CandidateMatch[] = [];
  for (const id of order) {
    if (id === deckA.id) continue;
    const track = tracks.get(id);
    if (!track || track.missing_since !== null) continue;

    if (q) {
      const title = trackTitle(track).toLowerCase();
      const artist = (track.tags.artist ?? "").toLowerCase();
      const comment = (track.tags.comment ?? "").toLowerCase();
      const cam = (track.key_bpm.key?.camelot ?? "").toLowerCase();
      if (
        !title.includes(q) &&
        !artist.includes(q) &&
        !comment.includes(q) &&
        !cam.includes(q)
      ) {
        continue;
      }
    }

    const bpmB = track.key_bpm.bpm;
    const camelotB = track.key_bpm.key?.camelot ?? null;
    const harm = checkCamelotCompatibility(camelotA, camelotB);

    if (filters.harmonicOnly && harm.harmonic !== true) {
      continue;
    }

    let foldedBpm: number | null = null;
    let octaveFactor = 1;
    let stretchPct: number | null = null;
    if (bpmA !== null && bpmB !== null && bpmA > 0 && bpmB > 0) {
      const folded = foldTempo(bpmA, bpmB);
      foldedBpm = folded.foldedBpm;
      octaveFactor = folded.octaveFactor;
      stretchPct = folded.stretchPct;
    }

    if (
      filters.withinSixPct &&
      (stretchPct === null || Math.abs(stretchPct) > STRETCH_WARNING_PCT)
    ) {
      continue;
    }

    const sumB = music.get(id);
    const introBars = sumB ? sumB.vocal_free_intro_bars : null;
    const instrumental = sumB?.instrumental ?? false;
    const variableTempo = sumB?.variable_tempo ?? false;
    const gridWarning = track.key_bpm.bpm_review !== null;

    const tempoScore =
      stretchPct === null
        ? 22
        : Math.max(0, Math.min(55, Math.round(55 - Math.abs(stretchPct) * 5)));
    const keyScore = harm.sameKey
      ? 35
      : harm.harmonic === true
        ? 28
        : harm.harmonic === null
          ? 12
          : 0;
    const vocalScore =
      !aHasVocals || instrumental || (introBars !== null && introBars >= 16)
        ? 10
        : sumB
          ? 3
          : 6;
    const penalty =
      (variableTempo || gridWarning ? 8 : 0) +
      (stretchPct !== null && Math.abs(stretchPct) > 10 ? 15 : 0);

    const score = Math.max(
      0,
      Math.min(100, tempoScore + keyScore + vocalScore - penalty),
    );

    matches.push({
      track,
      bpm: bpmB,
      foldedBpm,
      octaveFactor,
      stretchPct,
      stretchWarning:
        stretchPct !== null && Math.abs(stretchPct) > STRETCH_WARNING_PCT,
      camelot: camelotB,
      harmonic: harm.harmonic,
      sameKey: harm.sameKey,
      harmonicLabel: harm.label,
      introBars,
      instrumental,
      variableTempo,
      gridWarning,
      score,
    });
  }

  matches.sort((a, b) => {
    if (b.score !== a.score) return b.score - a.score;
    const sa = a.stretchPct === null ? 999 : Math.abs(a.stretchPct);
    const sb = b.stretchPct === null ? 999 : Math.abs(b.stretchPct);
    if (Math.abs(sa - sb) > 0.05) return sa - sb;
    return trackTitle(a.track).localeCompare(trackTitle(b.track));
  });

  return matches;
}

/**
 * Maps a shared Quick Double timeline timestamp `timelineSec` to the original
 * source track timestamp for Deck A or Deck B.
 */
export function timelineToTrackSec(
  timelineSec: number,
  dropTimelineSec: number,
  anchorSec: number,
  timelineBarSec: number,
  deckBarSec: number,
  barOffset = 0,
  nudgeMs = 0,
): number {
  const shiftSec = barOffset * timelineBarSec + nudgeMs / 1000;
  const relTimeline = timelineSec - dropTimelineSec - shiftSec;
  const tempoScale =
    timelineBarSec > 0 && deckBarSec > 0 ? deckBarSec / timelineBarSec : 1;
  return anchorSec + relTimeline * tempoScale;
}

/** Formats signed percentage stretch, e.g. `"+2.4%"` or `"0.0%"`. */
export function formatStretchPct(pct: number | null): string {
  if (pct === null || !Number.isFinite(pct)) return "—";
  if (Math.abs(pct) < 0.05) return "0.0%";
  return `${pct > 0 ? "+" : ""}${pct.toFixed(1)}%`;
}
