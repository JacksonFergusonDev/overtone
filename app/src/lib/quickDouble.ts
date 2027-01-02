import { trackTitle } from "./format";
import { isAndroid } from "./platform";
import type {
  DeckSide,
  DoubleDeckSummary,
  DoubleTransitionConfig,
  DoubleTransitionPreset,
  EchoDivision,
  MusicSummary,
  Track,
  TrackId,
  TransitionAnchor,
  TransitionCurve,
  Vibe,
  VibeId,
} from "./types";
import { vibeWithDescendants } from "./vibes";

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
    "Smooth 16-bar equal-power blend with gradual low handoff, gentle HPF on Deck A, and subtle reverb glue",
  drop_switchup:
    "4-bar Deck B tease with light HPF buildup and brief echo kiss on Deck A, then a crisp cut to Deck B on the mix point",
  double_drop:
    "8-bar blend into a full layered double drop where the bass owner holds 100% Low (press X to swap)",
  extended_phrase:
    "16-bar S-curve blend across the mix point with LPF entry on Deck B, bass swap on the point, and Deck A easing out",
  filter_sweep:
    "8-bar exponential HPF sweep out on Deck A paired with an LPF sweep in on Deck B up to the mix point",
  echo_out_wash:
    "4-bar dotted 3/4 beat-synced stereo echo and plate reverb wash on Deck A whose wet tail rings over Deck B",
};

export const DURATION_OPTIONS: readonly { value: number; label: string }[] = [
  { value: 0, label: "Cut" },
  { value: 0.25, label: "1 beat" },
  { value: 1, label: "1 bar" },
  { value: 2, label: "2 bars" },
  { value: 4, label: "4 bars" },
  { value: 8, label: "8 bars" },
  { value: 16, label: "16 bars" },
  { value: 32, label: "32 bars" },
  { value: 64, label: "64 bars" },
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

/** The placements, named for the place that lines up ("the drop"). */
export const anchorOptions = (
  point: string,
): readonly { value: TransitionAnchor; label: string }[] => [
  { value: "pre_drop", label: `Ends at ${point}` },
  { value: "straddle_drop", label: `Centered on ${point}` },
  { value: "post_drop", label: `Starts at ${point}` },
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
        offset_bars: 0,
        bass_swap_bar: null,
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
        offset_bars: 0,
        bass_swap_bar: null,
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
        offset_bars: 0,
        bass_swap_bar: null,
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
        offset_bars: 0,
        bass_swap_bar: null,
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
        offset_bars: 0,
        bass_swap_bar: null,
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
        offset_bars: 0,
        bass_swap_bar: null,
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
    diff(config.offset_bars, def.offset_bars) ||
    config.bass_swap_bar !== def.bass_swap_bar ||
    diff(config.filter_sweep, def.filter_sweep) ||
    diff(config.filter_resonance, def.filter_resonance) ||
    diff(config.echo_wet, def.echo_wet) ||
    diff(config.echo_feedback, def.echo_feedback) ||
    diff(config.reverb_wet, def.reverb_wet) ||
    diff(config.reverb_decay, def.reverb_decay)
  );
}

/** The longest transition, and how far a window can reach from the point. */
export const MAX_TRANSITION_BARS = 64;

/**
 * How long a transition can play, and how far from the point: half as far on a
 * phone, which has less memory to decode into. A saved transition keeps its
 * own numbers. The Rust side has the same limit.
 */
export const transitionReach = (): number =>
  isAndroid() ? 32 : MAX_TRANSITION_BARS;

/** Compact length label, e.g. `"8 bars"`, `"1 beat"`, or `"Cut"`. */
export function formatTransitionDuration(durationBars: number): string {
  if (durationBars <= 0.001) return "Cut";
  if (durationBars < 1) {
    const beats = Math.round(durationBars * 4);
    return beats === 1 ? "1 beat" : `${beats} beats`;
  }
  const bars = Math.round(durationBars * 100) / 100;
  return bars === 1 ? "1 bar" : `${bars} bars`;
}

/** Where `anchor` starts a window of `duration` bars before any offset. */
function placedStart(anchor: TransitionAnchor, duration: number): number {
  switch (anchor) {
    case "pre_drop":
      return -duration;
    case "straddle_drop":
      return -duration / 2;
    case "post_drop":
      return 0;
  }
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value));
}

/**
 * Returns `[startBar, endBar]` of the transition window relative to the
 * lined-up point, matching `transition_window_bars` in Rust.
 */
export function transitionWindowBars(
  config: DoubleTransitionConfig,
): [number, number] {
  const reach = transitionReach();
  const duration = clamp(config.duration_bars, 0, reach);
  const start = clamp(
    placedStart(config.anchor, duration) + config.offset_bars,
    -reach,
    reach - duration,
  );
  return [start, start + duration];
}

/** Edges and lengths set by hand land on a beat. */
const toBeat = (bars: number) => Math.round(bars * 4) / 4;

/** `config` with its window from `start` to `end`, in bars from the point. */
function withWindow(
  config: DoubleTransitionConfig,
  start: number,
  end: number,
): DoubleTransitionConfig {
  const duration = end - start;
  return {
    ...config,
    duration_bars: duration,
    offset_bars: start - placedStart(config.anchor, duration),
  };
}

/** Moves the start of the window, leaving its end. */
export function setWindowStart(
  config: DoubleTransitionConfig,
  bar: number,
): DoubleTransitionConfig {
  const end = transitionWindowBars(config)[1];
  const start = clamp(toBeat(bar), -transitionReach(), end);
  return withWindow(config, Math.max(start, end - transitionReach()), end);
}

/** Moves the end of the window, leaving its start. */
export function setWindowEnd(
  config: DoubleTransitionConfig,
  bar: number,
): DoubleTransitionConfig {
  const start = transitionWindowBars(config)[0];
  const end = clamp(toBeat(bar), start, transitionReach());
  return withWindow(config, start, Math.min(end, start + transitionReach()));
}

/** Moves the whole window to begin at `bar`. */
export function moveWindow(
  config: DoubleTransitionConfig,
  bar: number,
): DoubleTransitionConfig {
  const [from, to] = transitionWindowBars(config);
  const length = to - from;
  const start = clamp(
    toBeat(bar),
    -transitionReach(),
    transitionReach() - length,
  );
  return withWindow(config, start, start + length);
}

/** A new length, which grows away from the side the placement holds. */
export function setWindowLength(
  config: DoubleTransitionConfig,
  bars: number,
): DoubleTransitionConfig {
  return {
    ...config,
    duration_bars: clamp(toBeat(bars), 0, transitionReach()),
  };
}

export function clampBassSwap(bar: number): number {
  return clamp(toBeat(bar), -transitionReach(), transitionReach());
}

/**
 * `config` changed to another preset. A length or position set by hand stays,
 * and so does a bass swap.
 */
export function withPreset(
  config: DoubleTransitionConfig,
  preset: DoubleTransitionPreset,
): DoubleTransitionConfig {
  const old = defaultTransitionConfig(config.preset);
  const { anchor, duration_bars, offset_bars } = config;
  const byHand =
    anchor !== old.anchor ||
    duration_bars !== old.duration_bars ||
    offset_bars !== old.offset_bars;
  return {
    ...defaultTransitionConfig(preset),
    ...(byHand && { anchor, duration_bars, offset_bars }),
    bass_swap_bar: config.bass_swap_bar,
    vocal_ducking: config.vocal_ducking,
  };
}

/** Where the preset itself hands Deck B the bass, or null if it never does. */
export function presetBassSwapBar(
  config: DoubleTransitionConfig,
  bassOwner: DeckSide,
): number | null {
  const own = { ...config, bass_swap_bar: null };
  const [start, end] = transitionWindowBars(config);
  for (let beat = Math.floor(start * 4); beat <= Math.ceil(end * 4); beat++) {
    const after = beat / 4 + 0.05;
    if (evaluateTransition(own, after, 2, bassOwner, null).b.low >= 0.5)
      return beat / 4;
  }
  return null;
}

/** The deck that has the bass at the lined-up point. */
export function bassDeck(
  config: DoubleTransitionConfig,
  bassOwner: DeckSide,
): DeckSide {
  if (config.bass_swap_bar === null) return bassOwner;
  return config.bass_swap_bar > 0 ? "a" : "b";
}

/**
 * The bars a key moves something by: arrows a beat, with Shift a bar, Page Up
 * and Down 8 bars. Null for other keys.
 */
export function barKeyStep(event: {
  key: string;
  shiftKey: boolean;
}): number | null {
  const arrow = event.shiftKey ? 1 : 0.25;
  const steps: Record<string, number> = {
    ArrowLeft: -arrow,
    ArrowDown: -arrow,
    ArrowRight: arrow,
    ArrowUp: arrow,
    PageDown: -8,
    PageUp: 8,
  };
  return steps[event.key] ?? null;
}

/** Whether a deck is lined up on a detected drop, which the wording can say. */
export function isDropPoint(deck: DoubleDeckSummary): boolean {
  return deck.anchors.some(
    ({ id, kind }) => id === deck.selected_anchor_id && kind === "drop",
  );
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
  mid: 1,
  high: 1,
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

const SEC_MID_GAIN = Math.pow(10, -2.5 / 20);
const CUT_RAMP_SEC = 0.03;

function cutRamp(barRel: number, edgeBar: number, barSec: number): number {
  const cutBars = Math.max(CUT_RAMP_SEC / Math.max(barSec, 0.1), 1e-4);
  return clamp01((barRel - edgeBar) / cutBars);
}

function curveValue(
  curve: TransitionCurve,
  u: number,
  barRel: number,
  endBar: number,
  barSec: number,
): number {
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
      return cutRamp(barRel, endBar, barSec);
  }
}

function crossfadePair(
  u: number,
  curve: TransitionCurve,
  barRel: number,
  endBar: number,
  barSec: number,
): [number, number] {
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
    case "step_cut": {
      const s = cutRamp(barRel, endBar, barSec);
      return [1 - s, s];
    }
  }
}

/**
 * Evaluates both decks' fader, 3-band EQ, bipolar filter, and FX send levels
 * at `barRel` (bars relative to Drop 0), matching `crates/audio/src/double/transition.rs`.
 */
export function evaluateTransition(
  config: DoubleTransitionConfig,
  barRel: number,
  barSec: number,
  bassOwner: DeckSide,
  solo: DeckSide | null,
): TransitionEvaluation {
  const result = evaluatePreset(config, barRel, barSec, bassOwner, solo);
  // A bass swap set by hand replaces the preset's low band on both decks.
  if (solo === null && config.bass_swap_bar !== null) {
    const cut = cutRamp(barRel, config.bass_swap_bar, barSec);
    // Double Drop dips the mids of the deck without the bass, so the dip moves
    // with the swap.
    if (config.preset === "double_drop") {
      const dip = Math.min(result.a.mid, result.b.mid) - 1;
      result.a.mid = 1 + dip * cut;
      result.b.mid = 1 + dip * (1 - cut);
    }
    result.a.low = 1 - cut;
    result.b.low = cut;
  }
  return result;
}

function evaluatePreset(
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
  const cutBars = Math.max(CUT_RAMP_SEC / Math.max(barSec, 0.1), 1e-4);

  switch (config.preset) {
    case "breakdown_blend": {
      if (span <= 1e-4) {
        const cut = cutRamp(barRel, endBar, barSec);
        return {
          a: { ...FULL_DECK, fader: 1 - cut, low: 1 - cut },
          b: { ...FULL_DECK, fader: cut, low: cut },
        };
      }
      if (barRel <= startBar) {
        return { a: { ...FULL_DECK }, b: { ...SILENT_DECK } };
      }
      if (
        barRel >= endBar &&
        (config.curve !== "step_cut" || barRel >= endBar + cutBars)
      ) {
        return { a: { ...SILENT_DECK }, b: { ...FULL_DECK } };
      }
      const u = clamp01((barRel - startBar) / span);
      const [faderA, faderB] = crossfadePair(
        u,
        config.curve,
        barRel,
        endBar,
        barSec,
      );
      const lowMix = clamp01((u - 0.25) / 0.5);
      const hpfT = clamp01((u - 0.75) / 0.25);
      const revEnv = barRel < endBar ? Math.sin(u * Math.PI) : 0;
      return {
        a: {
          fader: faderA,
          low: 1 - lowMix,
          mid: 1,
          high: 1,
          filter: config.filter_sweep * hpfT,
          echoSend: barRel < endBar ? config.echo_wet * hpfT : 0,
          reverbSend: config.reverb_wet * revEnv,
        },
        b: {
          fader: faderB,
          low: lowMix,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0.5 * config.reverb_wet * revEnv,
        },
      };
    }

    case "drop_switchup": {
      if (barRel < endBar) {
        if (span <= 1e-4 || barRel <= startBar) {
          return { a: { ...FULL_DECK }, b: { ...SILENT_DECK } };
        }
        const u = clamp01((barRel - startBar) / span);
        const kiss = clamp01((u - 0.75) / 0.25);
        return {
          a: {
            fader: 1,
            low: 1,
            mid: 1,
            high: 1,
            filter: config.filter_sweep * u,
            echoSend: config.echo_wet * kiss,
            reverbSend: config.reverb_wet * kiss,
          },
          b: {
            fader: 0.55 * u,
            low: 0,
            mid: 1,
            high: 1,
            filter: 0,
            echoSend: 0,
            reverbSend: 0,
          },
        };
      }
      const cut = cutRamp(barRel, endBar, barSec);
      const bPre = span <= 1e-4 ? 0 : 0.55;
      return {
        a: {
          fader: 1 - cut,
          low: 1 - cut,
          mid: 1,
          high: 1,
          filter: span <= 1e-4 ? 0 : config.filter_sweep * (1 - cut),
          echoSend: 0,
          reverbSend: 0,
        },
        b: {
          fader: bPre + (1 - bPre) * cut,
          low: cut,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0,
        },
      };
    }

    case "double_drop": {
      if (barRel < endBar) {
        if (span <= 1e-4 || barRel <= startBar) {
          return { a: { ...FULL_DECK }, b: { ...SILENT_DECK } };
        }
        const u = clamp01((barRel - startBar) / span);
        const bFader = curveValue(config.curve, u, barRel, endBar, barSec);
        return {
          a: { ...FULL_DECK },
          b: {
            fader: bFader,
            low: 0,
            mid: 1,
            high: 1,
            filter: -config.filter_sweep * (1 - u),
            echoSend: 0,
            reverbSend: 0,
          },
        };
      }
      const cut =
        span <= 1e-4 || config.curve === "step_cut"
          ? cutRamp(barRel, endBar, barSec)
          : 1;
      if (bassOwner === "a") {
        return {
          a: { ...FULL_DECK },
          b: {
            fader: cut,
            low: 0,
            mid: 1 + (SEC_MID_GAIN - 1) * cut,
            high: 1,
            filter: 0,
            echoSend: 0,
            reverbSend: 0,
          },
        };
      }
      return {
        a: {
          fader: 1,
          low: 1 - cut,
          mid: 1 + (SEC_MID_GAIN - 1) * cut,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0,
        },
        b: {
          fader: cut,
          low: cut,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0,
        },
      };
    }

    case "extended_phrase": {
      if (span <= 1e-4) {
        const cut = cutRamp(barRel, endBar, barSec);
        return {
          a: { ...FULL_DECK, fader: 1 - cut, low: 1 - cut },
          b: { ...FULL_DECK, fader: cut, low: cut },
        };
      }
      if (barRel <= startBar) {
        return { a: { ...FULL_DECK }, b: { ...SILENT_DECK } };
      }
      if (
        barRel >= endBar &&
        (config.curve !== "step_cut" || barRel >= endBar + cutBars)
      ) {
        return { a: { ...SILENT_DECK }, b: { ...FULL_DECK } };
      }
      const midBar = (startBar + endBar) * 0.5;
      const halfSpan = Math.max(0.5 * span, 1e-4);
      if (barRel < midBar) {
        const u1 = clamp01((barRel - startBar) / halfSpan);
        const bFader = curveValue(config.curve, u1, barRel, midBar, barSec);
        return {
          a: { ...FULL_DECK },
          b: {
            fader: bFader,
            low: 0,
            mid: 1,
            high: 1,
            filter: -config.filter_sweep * (1 - u1),
            echoSend: 0,
            reverbSend: 0,
          },
        };
      }
      const u2 = clamp01((barRel - midBar) / halfSpan);
      const aOut = curveValue(config.curve, u2, barRel, endBar, barSec);
      const midCut =
        config.curve === "step_cut" ? cutRamp(barRel, midBar, barSec) : 1;
      return {
        a: {
          fader: 1 - aOut,
          low: 1 - midCut,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0,
        },
        b: {
          fader: midCut,
          low: midCut,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0,
        },
      };
    }

    case "filter_sweep": {
      if (span <= 1e-4) {
        const cut = cutRamp(barRel, endBar, barSec);
        return {
          a: { ...FULL_DECK, fader: 1 - cut, low: 1 - cut },
          b: { ...FULL_DECK, fader: cut, low: cut },
        };
      }
      if (barRel <= startBar) {
        return { a: { ...FULL_DECK }, b: { ...SILENT_DECK } };
      }
      if (
        barRel >= endBar &&
        (config.curve !== "step_cut" || barRel >= endBar + cutBars)
      ) {
        return { a: { ...SILENT_DECK }, b: { ...FULL_DECK } };
      }
      const u = clamp01((barRel - startBar) / span);
      const [faderA, faderB] = crossfadePair(
        u,
        config.curve,
        barRel,
        endBar,
        barSec,
      );
      const bLow = clamp01((u - 0.75) / 0.25);
      return {
        a: {
          fader: faderA,
          low: 1 - bLow,
          mid: 1,
          high: 1,
          filter: config.filter_sweep * u,
          echoSend: 0,
          reverbSend: 0,
        },
        b: {
          fader: faderB,
          low: bLow,
          mid: 1,
          high: 1,
          filter: -config.filter_sweep * (1 - u),
          echoSend: 0,
          reverbSend: 0,
        },
      };
    }

    case "echo_out_wash": {
      if (barRel >= endBar) {
        const cut = cutRamp(barRel, endBar, barSec);
        if (cut >= 1) {
          return { a: { ...SILENT_DECK }, b: { ...FULL_DECK } };
        }
        const aPre = span <= 1e-4 ? 1 : 0.45;
        return {
          a: {
            fader: aPre * (1 - cut),
            low: 1 - cut,
            mid: 1,
            high: 1,
            filter: span <= 1e-4 ? 0 : config.filter_sweep,
            echoSend: 0,
            reverbSend: 0,
          },
          b: {
            fader: cut,
            low: cut,
            mid: 1,
            high: 1,
            filter: 0,
            echoSend: 0,
            reverbSend: 0,
          },
        };
      }
      if (span <= 1e-4 || barRel <= startBar) {
        return { a: { ...FULL_DECK }, b: { ...SILENT_DECK } };
      }
      const u = clamp01((barRel - startBar) / span);
      const s = curveValue(config.curve, u, barRel, endBar, barSec);
      return {
        a: {
          fader: clamp01(1 - 0.55 * s),
          low: 1,
          mid: 1,
          high: 1,
          filter: config.filter_sweep * u,
          echoSend: config.echo_wet * u,
          reverbSend: config.reverb_wet * u,
        },
        b: { ...SILENT_DECK },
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

export type CandidateVibeScope =
  | { kind: "shared" }
  | { kind: "branch"; vibeId: VibeId; includeDescendants: boolean };

export interface CandidateFilters {
  vibeScope?: CandidateVibeScope | null;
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
  vibes: readonly Vibe[] = [],
): CandidateMatch[] {
  const scope = filters.vibeScope;
  const vibeIds =
    scope?.kind === "shared"
      ? new Set(deckA.vibes)
      : scope?.kind === "branch"
        ? vibeWithDescendants(vibes, scope.vibeId, scope.includeDescendants)
        : null;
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
    if (vibeIds && !track.vibes.some((id) => vibeIds.has(id))) continue;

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
