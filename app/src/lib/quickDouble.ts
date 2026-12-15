import { trackTitle } from "./format";
import type {
  DeckSide,
  DoubleTransitionConfig,
  DoubleTransitionPreset,
  EchoDivision,
  MusicSummary,
  Track,
  TrackId,
  TransitionAnchor,
  TransitionCurve,
} from "./types";

export const STRETCH_WARNING_PCT = 6.0;

export const TRANSITION_PRESET_ORDER: readonly DoubleTransitionPreset[] = [
  "breakdown_blend",
  "drop_switchup",
  "double_drop",
  "extended_phrase",
  "filter_sweep",
  "echo_out_wash",
];

export const TRANSITION_PRESET_LABELS: Record<DoubleTransitionPreset, string> =
  {
    breakdown_blend: "Breakdown",
    drop_switchup: "Switchup",
    double_drop: "Double Drop",
    extended_phrase: "Ext. Phrase",
    filter_sweep: "Filter Sweep",
    echo_out_wash: "Echo Wash",
  };

export const TRANSITION_PRESET_DESCRIPTIONS: Record<
  DoubleTransitionPreset,
  string
> = {
  breakdown_blend:
    "Smooth 16-bar pre-drop equal-power blend with gradual low handoff, gentle HPF on Deck A, and subtle reverb glue",
  drop_switchup:
    "4-bar Deck B tease with light HPF buildup and brief echo kiss on Deck A, then a crisp cut to Deck B on Drop 0",
  double_drop:
    "8-bar pre-drop blend into a full layered double drop where the bass owner holds 100% Low (press X to swap)",
  extended_phrase:
    "16-bar S-curve blend straddling Drop 0 (-8b to +8b) with LPF entry on Deck B, bass swap at Drop 0, and Deck A easing out",
  filter_sweep:
    "8-bar exponential HPF sweep out on Deck A paired with an LPF sweep in on Deck B into Drop 0",
  echo_out_wash:
    "4-bar dotted 3/4 beat-synced stereo echo and plate reverb wash on Deck A whose wet tail rings over Deck B's drop",
};

export const DURATION_OPTIONS: readonly { value: number; label: string }[] = [
  { value: 0, label: "Cut" },
  { value: 0.25, label: "1b" },
  { value: 4, label: "4b" },
  { value: 8, label: "8b" },
  { value: 16, label: "16b" },
  { value: 32, label: "32b" },
];

export const CURVE_OPTIONS: readonly {
  value: TransitionCurve;
  label: string;
}[] = [
  { value: "equal_power", label: "Equal-Power" },
  { value: "s_curve", label: "S-Curve" },
  { value: "linear", label: "Linear" },
  { value: "exponential", label: "Exp" },
  { value: "step_cut", label: "Cut" },
];

export const ANCHOR_OPTIONS: readonly {
  value: TransitionAnchor;
  label: string;
}[] = [
  { value: "pre_drop", label: "Pre-drop" },
  { value: "straddle_drop", label: "Straddle" },
  { value: "post_drop", label: "Post-drop" },
];

export const ECHO_DIVISION_OPTIONS: readonly {
  value: EchoDivision;
  label: string;
  barFraction: number;
}[] = [
  { value: "quarter", label: "1/4", barFraction: 1 / 16 },
  { value: "dotted_eighth", label: "3/8", barFraction: 3 / 32 },
  { value: "half", label: "1/2", barFraction: 1 / 8 },
  { value: "three_quarter", label: "3/4", barFraction: 3 / 16 },
  { value: "one_bar", label: "1b", barFraction: 1 },
];

/** Returns the fraction of one 4-beat bar corresponding to `division`. */
export function echoDivisionBarFraction(division: EchoDivision): number {
  switch (division) {
    case "quarter":
      return 1 / 16;
    case "dotted_eighth":
      return 3 / 32;
    case "half":
      return 1 / 8;
    case "three_quarter":
      return 3 / 16;
    case "one_bar":
      return 1;
  }
}

/**
 * Returns the default transition configuration for `preset`, matching
 * `DoubleTransitionConfig::for_preset` in `crates/model/src/double.rs` exactly.
 */
export function defaultTransitionConfig(
  preset: DoubleTransitionPreset,
): DoubleTransitionConfig {
  switch (preset) {
    case "breakdown_blend":
      return {
        preset,
        anchor: "pre_drop",
        duration_bars: 16,
        curve: "equal_power",
        filter_sweep: 0.35,
        filter_resonance: 0.15,
        echo_division: "half",
        echo_wet: 0,
        echo_feedback: 0.4,
        reverb_wet: 0.18,
        reverb_decay: 0.55,
        vocal_ducking: false,
      };
    case "drop_switchup":
      return {
        preset,
        anchor: "pre_drop",
        duration_bars: 4,
        curve: "step_cut",
        filter_sweep: 0.25,
        filter_resonance: 0.25,
        echo_division: "half",
        echo_wet: 0.18,
        echo_feedback: 0.42,
        reverb_wet: 0,
        reverb_decay: 0.45,
        vocal_ducking: false,
      };
    case "double_drop":
      return {
        preset,
        anchor: "pre_drop",
        duration_bars: 8,
        curve: "linear",
        filter_sweep: 0,
        filter_resonance: 0,
        echo_division: "three_quarter",
        echo_wet: 0,
        echo_feedback: 0.45,
        reverb_wet: 0,
        reverb_decay: 0.5,
        vocal_ducking: false,
      };
    case "extended_phrase":
      return {
        preset,
        anchor: "straddle_drop",
        duration_bars: 16,
        curve: "s_curve",
        filter_sweep: 0.45,
        filter_resonance: 0.2,
        echo_division: "half",
        echo_wet: 0,
        echo_feedback: 0.4,
        reverb_wet: 0,
        reverb_decay: 0.5,
        vocal_ducking: false,
      };
    case "filter_sweep":
      return {
        preset,
        anchor: "pre_drop",
        duration_bars: 8,
        curve: "exponential",
        filter_sweep: 0.78,
        filter_resonance: 0.42,
        echo_division: "three_quarter",
        echo_wet: 0,
        echo_feedback: 0.45,
        reverb_wet: 0,
        reverb_decay: 0.5,
        vocal_ducking: false,
      };
    case "echo_out_wash":
      return {
        preset,
        anchor: "pre_drop",
        duration_bars: 4,
        curve: "exponential",
        filter_sweep: 0.3,
        filter_resonance: 0.2,
        echo_division: "three_quarter",
        echo_wet: 0.65,
        echo_feedback: 0.58,
        reverb_wet: 0.48,
        reverb_decay: 0.72,
        vocal_ducking: false,
      };
  }
}

/** True when any Fine-Tune parameter differs from the active preset's defaults. */
export function isTransitionCustomized(
  config: DoubleTransitionConfig,
): boolean {
  const def = defaultTransitionConfig(config.preset);
  const diff = (a: number, b: number) => Math.abs(a - b) > 1e-4;
  return (
    config.anchor !== def.anchor ||
    config.curve !== def.curve ||
    config.echo_division !== def.echo_division ||
    diff(config.duration_bars, def.duration_bars) ||
    diff(config.filter_sweep, def.filter_sweep) ||
    diff(config.filter_resonance, def.filter_resonance) ||
    diff(config.echo_wet, def.echo_wet) ||
    diff(config.echo_feedback, def.echo_feedback) ||
    diff(config.reverb_wet, def.reverb_wet) ||
    diff(config.reverb_decay, def.reverb_decay)
  );
}

/** Compact duration label for waveform pills, e.g. `"8b"`, `"1b"`, or `"Cut"`. */
export function formatTransitionDuration(durationBars: number): string {
  if (durationBars <= 0.001) return "Cut";
  if (Math.abs(durationBars - 0.25) < 0.01) return "1b";
  return `${Math.round(durationBars)}b`;
}

/** Returns `[startBar, endBar]` of the transition window relative to Drop 0. */
export function transitionWindowBars(
  config: DoubleTransitionConfig,
): [number, number] {
  const dur = Math.max(0, config.duration_bars);
  switch (config.anchor) {
    case "pre_drop":
      return [-dur, 0];
    case "straddle_drop":
      return [-dur / 2, dur / 2];
    case "post_drop":
      return [0, dur];
  }
}

export interface DeckTransitionState {
  fader: number;
  low: number;
  mid: number;
  high: number;
  /** Bipolar DJ filter: `-1..0` = LPF, `0` = bypass, `0..+1` = HPF. */
  filter: number;
  echoSend: number;
  reverbSend: number;
}

export interface TransitionEvaluation {
  a: DeckTransitionState;
  b: DeckTransitionState;
}

const FULL_DECK: DeckTransitionState = {
  fader: 1,
  low: 1,
  mid: 1,
  high: 1,
  filter: 0,
  echoSend: 0,
  reverbSend: 0,
};

const SILENT_DECK: DeckTransitionState = {
  fader: 0,
  low: 0,
  mid: 0,
  high: 0,
  filter: 0,
  echoSend: 0,
  reverbSend: 0,
};

function clamp01(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.max(0, Math.min(1, value));
}

function smoothstep(u: number): number {
  const t = clamp01(u);
  return t * t * (3 - 2 * t);
}

function shapeCurve(u: number, curve: TransitionCurve): number {
  const t = clamp01(u);
  switch (curve) {
    case "linear":
      return t;
    case "equal_power":
      return Math.sin(t * Math.PI * 0.5);
    case "s_curve":
      return smoothstep(t);
    case "exponential":
      return t * t;
    case "step_cut":
      return t >= 1 ? 1 : 0;
  }
}

function crossfadePair(u: number, curve: TransitionCurve): [number, number] {
  const t = clamp01(u);
  switch (curve) {
    case "equal_power":
      return [Math.cos(t * Math.PI * 0.5), Math.sin(t * Math.PI * 0.5)];
    case "linear":
      return [1 - t, t];
    case "s_curve": {
      const s = smoothstep(t);
      return [1 - s, s];
    }
    case "exponential": {
      const e = t * t;
      return [1 - e, e];
    }
    case "step_cut":
      return t >= 1 ? [0, 1] : [1, 0];
  }
}

/**
 * Evaluates both decks' fader, 3-band EQ, bipolar filter, and FX send levels
 * at `barRel` (bars relative to Drop 0), matching the Rust mixer presets.
 */
export function evaluateTransition(
  config: DoubleTransitionConfig,
  barRel: number,
  barSec: number,
  bassOwner: DeckSide,
  solo: DeckSide | null,
): TransitionEvaluation {
  if (solo === "a") return { a: { ...FULL_DECK }, b: { ...SILENT_DECK } };
  if (solo === "b") return { a: { ...SILENT_DECK }, b: { ...FULL_DECK } };

  const [startBar, endBar] = transitionWindowBars(config);
  const span = endBar - startBar;
  const cutBars = barSec > 0 ? 0.03 / barSec : 0.015;

  // Before transition window: Deck A plays full, Deck B is silent.
  if (span > 0 ? barRel <= startBar : barRel <= endBar - cutBars) {
    return { a: { ...FULL_DECK }, b: { ...SILENT_DECK } };
  }

  // After transition window:
  if (barRel >= endBar) {
    if (config.preset === "double_drop") {
      return {
        a: {
          fader: 1,
          low: bassOwner === "a" ? 1 : 0,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0,
        },
        b: {
          fader: 1,
          low: bassOwner === "b" ? 1 : 0,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0,
        },
      };
    }
    return { a: { ...SILENT_DECK }, b: { ...FULL_DECK } };
  }

  const u =
    span > 0
      ? clamp01((barRel - startBar) / span)
      : clamp01((barRel - (endBar - cutBars)) / Math.max(cutBars, 1e-4));

  switch (config.preset) {
    case "breakdown_blend": {
      const [faderA, faderB] = crossfadePair(u, config.curve);
      const lowMix = smoothstep((u - 0.25) / 0.5);
      const hpfDepth = clamp01((u - 0.75) / 0.25) * config.filter_sweep;
      const bell = Math.sin(u * Math.PI);
      return {
        a: {
          fader: faderA,
          low: 1 - lowMix,
          mid: 1,
          high: 1,
          filter: hpfDepth,
          echoSend: bell * config.echo_wet,
          reverbSend: bell * config.reverb_wet,
        },
        b: {
          fader: faderB,
          low: lowMix,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: bell * config.reverb_wet * 0.5,
        },
      };
    }

    case "drop_switchup": {
      const rampCurve =
        config.curve === "step_cut" ? "exponential" : config.curve;
      const s = shapeCurve(u, rampCurve);
      const cutRamp =
        cutBars > 0 && endBar - barRel < cutBars
          ? clamp01((endBar - barRel) / cutBars)
          : 1;
      const kiss = clamp01((u - 0.75) / 0.25);
      const tease = 0.55 * u;
      return {
        a: {
          fader: cutRamp,
          low: cutRamp,
          mid: 1,
          high: 1,
          filter: s * config.filter_sweep,
          echoSend: kiss * config.echo_wet,
          reverbSend: kiss * config.reverb_wet,
        },
        b: {
          fader: tease + (1 - cutRamp) * (1 - tease),
          low: 1 - cutRamp,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0,
        },
      };
    }

    case "double_drop": {
      const s = shapeCurve(u, config.curve);
      return {
        a: {
          fader: 1,
          low: 1,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: s * config.echo_wet,
          reverbSend: s * config.reverb_wet,
        },
        b: {
          fader: s,
          low: 0,
          mid: 1,
          high: 1,
          filter: -(1 - s) * config.filter_sweep,
          echoSend: 0,
          reverbSend: 0,
        },
      };
    }

    case "extended_phrase": {
      const rawDropU = span > 0 ? clamp01((0 - startBar) / span) : 0.5;
      const dropU = rawDropU > 0.05 && rawDropU < 0.95 ? rawDropU : 0.5;
      const bell = Math.sin(u * Math.PI);
      if (u < dropU) {
        const p = clamp01(u / dropU);
        const s = shapeCurve(p, config.curve);
        return {
          a: {
            fader: 1,
            low: 1,
            mid: 1,
            high: 1,
            filter: 0,
            echoSend: 0,
            reverbSend: bell * config.reverb_wet,
          },
          b: {
            fader: s,
            low: 0,
            mid: 1,
            high: 1,
            filter: -(1 - s) * config.filter_sweep,
            echoSend: 0,
            reverbSend: 0,
          },
        };
      }
      const p = clamp01((u - dropU) / Math.max(1e-4, 1 - dropU));
      const s = shapeCurve(p, config.curve);
      return {
        a: {
          fader: 1 - s,
          low: 0,
          mid: 1,
          high: 1,
          filter: s * config.filter_sweep * 0.6,
          echoSend: p * config.echo_wet,
          reverbSend: bell * config.reverb_wet,
        },
        b: {
          fader: 1,
          low: 1,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0,
        },
      };
    }

    case "filter_sweep": {
      const [faderA, faderB] = crossfadePair(u, config.curve);
      const s = shapeCurve(u, config.curve);
      const lowMix = smoothstep((u - 0.35) / 0.3);
      return {
        a: {
          fader: faderA,
          low: 1 - lowMix,
          mid: 1,
          high: 1,
          filter: s * config.filter_sweep,
          echoSend: s * config.echo_wet,
          reverbSend: Math.sin(u * Math.PI) * config.reverb_wet,
        },
        b: {
          fader: faderB,
          low: lowMix,
          mid: 1,
          high: 1,
          filter: -(1 - s) * config.filter_sweep,
          echoSend: 0,
          reverbSend: 0,
        },
      };
    }

    case "echo_out_wash": {
      const s = shapeCurve(u, config.curve);
      const lowA = 1 - clamp01((u - 0.5) / 0.5);
      return {
        a: {
          fader: 1 - 0.55 * s,
          low: lowA,
          mid: 1,
          high: 1,
          filter: s * config.filter_sweep,
          echoSend: s * config.echo_wet,
          reverbSend: s * config.reverb_wet,
        },
        b: {
          fader: 0.35 * s,
          low: 0,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0,
        },
      };
    }
  }
}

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

/**
 * Folds `bpmB` into `bpmA`'s tempo octave (`1.0x`, `2.0x`, or `0.5x`).
 * Only folds to half-time or double-time when the folded tempo lands within 20%
 * of `bpmA` and closer than `1.0x`.
 */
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
  let bestAbsPct = Math.abs((bpmA / bpmB - 1) * 100);
  for (const factor of [2, 0.5]) {
    const folded = bpmB * factor;
    const absPct = Math.abs((bpmA / folded - 1) * 100);
    if (absPct <= 20 && absPct < bestAbsPct) {
      bestAbsPct = absPct;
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
  resolvedBpmA: number | null = null,
): CandidateMatch[] {
  const bpmA =
    deckA.key_bpm.bpm !== null && deckA.key_bpm.bpm > 0
      ? deckA.key_bpm.bpm
      : resolvedBpmA !== null && resolvedBpmA > 0
        ? resolvedBpmA
        : null;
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
