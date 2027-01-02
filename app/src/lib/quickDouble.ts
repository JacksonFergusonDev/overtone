import type { HeldControl } from "../bindings/HeldControl";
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
  Vibe,
  VibeId,
} from "./types";
import { vibeWithDescendants } from "./vibes";

export const STRETCH_WARNING_PCT = 6.0;

/** The presets as the controls group them. `E` cycles them in this order. */
export const TRANSITION_PRESET_GROUPS: readonly {
  label: string;
  presets: readonly DoubleTransitionPreset[];
}[] = [
  {
    label: "Blend",
    presets: ["breakdown_blend", "extended_phrase", "eq_blend", "filter_sweep"],
  },
  { label: "Cut", presets: ["drop_switchup", "double_drop"] },
  {
    label: "Effects",
    presets: [
      "echo_out_wash",
      "echo_out",
      "reverb_out",
      "backspin",
      "brake",
      "loop_roll",
    ],
  },
];

export const TRANSITION_PRESET_ORDER: readonly DoubleTransitionPreset[] =
  TRANSITION_PRESET_GROUPS.flatMap((group) => group.presets);

export const TRANSITION_PRESET_LABELS: Record<DoubleTransitionPreset, string> =
  {
    breakdown_blend: "Breakdown",
    drop_switchup: "Switchup",
    double_drop: "Double Drop",
    extended_phrase: "Ext. Phrase",
    filter_sweep: "Filter Sweep",
    echo_out_wash: "Echo Wash",
    eq_blend: "EQ Blend",
    backspin: "Backspin",
    brake: "Brake",
    echo_out: "Echo Out",
    reverb_out: "Reverb Out",
    loop_roll: "Loop Roll",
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
  eq_blend:
    "EQ only: Deck B fades in over 8 bars with Low off and Mid and High turned down, the two decks swap EQ on the drop, then Deck A fades out over 8 bars",
  backspin:
    "Deck A's platter is thrown backwards over the last 2 beats and slows with friction, then Deck B lands on Drop 0",
  brake:
    "Deck A brakes to a stop over the last bar, its pitch falling, then Deck B lands on Drop 0",
  echo_out:
    "Echo only: the echo rises on Deck A over the last bar, its fader cuts on Drop 0, and the repeats ring over Deck B",
  reverb_out:
    "Reverb only: Deck A loses its lows and fades into a long tail over 4 bars that Deck B comes in over",
  loop_roll:
    "Deck A loops a beat over the last bar, halving it down to 1/8 of a beat, then Deck B lands on Drop 0",
};

/** Degrees an EQ knob travels each side of noon. */
export const EQ_KNOB_TRAVEL_DEG = 150;

/**
 * Linear band gain for an EQ knob `angleDeg` from noon (negative is left),
 * matching `eq_gain_from_angle` in `crates/model/src/double.rs`.
 */
export function eqGainFromAngle(angleDeg: number): number {
  const travel =
    1 +
    Math.max(-EQ_KNOB_TRAVEL_DEG, Math.min(0, angleDeg)) / EQ_KNOB_TRAVEL_DEG;
  return travel * travel;
}

/** Knob angle from noon for a band gain: the inverse of `eqGainFromAngle`. */
export function eqAngleFromGain(gain: number): number {
  return (Math.sqrt(Math.max(0, Math.min(1, gain))) - 1) * EQ_KNOB_TRAVEL_DEG;
}

const PRE_ROLL_BARS = 16;
const POST_DROP_BARS = 32;
const EQ_BLEND_MAX_FADE_BARS = 16;
const EQ_LOW_OFF_DEG = -150;
const EQ_TURNED_DOWN_DEG = -30;

/** Fastest reverse speed a backspin reaches, matching `platter.rs`. */
const BACKSPIN_PEAK_SPEED = 4;
const BACKSPIN_THROW = 0.15;
const ROLL_LOOP_BARS = [0.25, 0.125, 0.0625, 0.03125] as const;
const ROLL_LOOP_STARTS = [0, 0.5, 0.75, 0.875] as const;
const SOURCE_RELEASE_SEC = 0.15;

export const DURATION_OPTIONS: readonly { value: number; label: string }[] = [
  { value: 0, label: "Cut" },
  { value: 0.25, label: "1b" },
  { value: 4, label: "4b" },
  { value: 8, label: "8b" },
  { value: 16, label: "16b" },
  { value: 32, label: "32b" },
];

/** Fader lengths offered for `eq_blend`, whose three moves must all fit. */
export const EQ_BLEND_DURATION_OPTIONS = DURATION_OPTIONS.filter(
  (option) => option.value >= 4 && option.value <= EQ_BLEND_MAX_FADE_BARS,
);

const BEAT = { value: 0.25, label: "1 beat" };
const TWO_BEATS = { value: 0.5, label: "2 beats" };
const ONE_BAR = { value: 1, label: "1 bar" };
const TWO_BARS = { value: 2, label: "2 bars" };
const FOUR_BARS = { value: 4, label: "4 bars" };
const EIGHT_BARS = { value: 8, label: "8 bars" };

/** The window lengths **Tune** offers for `preset`. */
export function durationOptions(
  preset: DoubleTransitionPreset,
): readonly { value: number; label: string }[] {
  switch (preset) {
    case "eq_blend":
      return EQ_BLEND_DURATION_OPTIONS;
    case "backspin":
      return [BEAT, TWO_BEATS, ONE_BAR];
    case "brake":
      return [BEAT, TWO_BEATS, ONE_BAR, TWO_BARS];
    case "echo_out":
      return [BEAT, ONE_BAR, TWO_BARS, FOUR_BARS];
    case "reverb_out":
      return [TWO_BARS, FOUR_BARS, EIGHT_BARS];
    case "loop_roll":
      return [ONE_BAR, TWO_BARS, FOUR_BARS];
    default:
      return DURATION_OPTIONS;
  }
}

export const EQ_SWAP_OPTIONS: readonly { value: number; label: string }[] = [
  { value: 0, label: "Instant" },
  { value: 4, label: "4b" },
  { value: 8, label: "8b" },
  { value: 16, label: "16b" },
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
        eq_swap_bars: 0,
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
        eq_swap_bars: 0,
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
        eq_swap_bars: 0,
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
        eq_swap_bars: 0,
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
        eq_swap_bars: 0,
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
        eq_swap_bars: 0,
      };
    case "eq_blend":
      return {
        preset,
        anchor: "pre_drop",
        duration_bars: 8,
        curve: "linear",
        filter_sweep: 0,
        filter_resonance: 0,
        echo_division: "half",
        echo_wet: 0,
        echo_feedback: 0.4,
        reverb_wet: 0,
        reverb_decay: 0.5,
        vocal_ducking: false,
        eq_swap_bars: 0,
      };
    case "backspin":
      return {
        preset,
        anchor: "pre_drop",
        duration_bars: 0.5,
        curve: "linear",
        filter_sweep: 0,
        filter_resonance: 0,
        echo_division: "half",
        echo_wet: 0,
        echo_feedback: 0.4,
        reverb_wet: 0,
        reverb_decay: 0.5,
        vocal_ducking: false,
        eq_swap_bars: 0,
      };
    case "brake":
      return {
        preset,
        anchor: "pre_drop",
        duration_bars: 1,
        curve: "linear",
        filter_sweep: 0,
        filter_resonance: 0,
        echo_division: "half",
        echo_wet: 0,
        echo_feedback: 0.4,
        reverb_wet: 0,
        reverb_decay: 0.5,
        vocal_ducking: false,
        eq_swap_bars: 0,
      };
    case "echo_out":
      return {
        preset,
        anchor: "pre_drop",
        duration_bars: 1,
        curve: "linear",
        filter_sweep: 0,
        filter_resonance: 0,
        echo_division: "three_quarter",
        echo_wet: 0.9,
        echo_feedback: 0.65,
        reverb_wet: 0,
        reverb_decay: 0.5,
        vocal_ducking: false,
        eq_swap_bars: 0,
      };
    case "reverb_out":
      return {
        preset,
        anchor: "pre_drop",
        duration_bars: 4,
        curve: "linear",
        filter_sweep: 0,
        filter_resonance: 0,
        echo_division: "half",
        echo_wet: 0,
        echo_feedback: 0.4,
        reverb_wet: 0.9,
        reverb_decay: 0.88,
        vocal_ducking: false,
        eq_swap_bars: 0,
      };
    case "loop_roll":
      return {
        preset,
        anchor: "pre_drop",
        duration_bars: 1,
        curve: "linear",
        filter_sweep: 0,
        filter_resonance: 0,
        echo_division: "half",
        echo_wet: 0,
        echo_feedback: 0.4,
        reverb_wet: 0,
        reverb_decay: 0.5,
        vocal_ducking: false,
        eq_swap_bars: 0,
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
    diff(config.eq_swap_bars, def.eq_swap_bars) ||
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
  if (Math.abs(durationBars - 0.25) < 0.01) return "1 beat";
  if (Math.abs(durationBars - 0.5) < 0.01) return "2 beats";
  if (Math.abs(durationBars - 1) < 0.01) return "1 bar";
  return `${Math.round(durationBars)}b`;
}

/**
 * When the three moves of an EQ blend happen: Deck B fades in over `fade` bars
 * up to `swapStart`, the EQ swaps over `swap` bars, then Deck A fades out. The
 * anchor places the swap on Drop 0, around it, or after a fade-in from it, and
 * long settings pull it back inside the timeline.
 */
function eqBlendPhases(config: DoubleTransitionConfig): {
  swapStart: number;
  /** Where the anchor alone would start the swap. */
  preferred: number;
  fade: number;
  swap: number;
} {
  const fade = Math.max(
    0,
    Math.min(EQ_BLEND_MAX_FADE_BARS, config.duration_bars),
  );
  const swap = Math.max(0, Math.min(16, config.eq_swap_bars));
  const preferred = {
    pre_drop: 0,
    straddle_drop: -0.5 * swap,
    post_drop: fade,
  }[config.anchor];
  const swapStart = Math.max(
    fade - PRE_ROLL_BARS,
    Math.min(POST_DROP_BARS - swap - fade, preferred),
  );
  return { swapStart, preferred, fade, swap };
}

/**
 * Says where an EQ blend's swap starts when its settings didn't fit the anchor,
 * or `null` when it is where the anchor puts it.
 */
export function eqBlendFitNote(config: DoubleTransitionConfig): string | null {
  if (config.preset !== "eq_blend") return null;
  const { swapStart, preferred } = eqBlendPhases(config);
  if (Math.abs(swapStart - preferred) < 1e-3) return null;
  const bars = Math.round(Math.abs(swapStart));
  const where =
    bars === 0
      ? "on the drop"
      : `${bars} ${bars === 1 ? "bar" : "bars"} ${swapStart > 0 ? "after" : "before"} the drop`;
  return `Moved to fit: EQ swap starts ${where}`;
}

/**
 * Opacity of the waveform's bass strip for a deck whose Low gain is `low`; `0`
 * hides it. An EQ blend turns the Low knobs slowly, so its strip fades with
 * them. Other presets show it while the deck has most of its Low.
 */
export function bassStripAlpha(
  preset: DoubleTransitionPreset,
  low: number,
): number {
  if (preset !== "eq_blend") return low > 0.5 ? 0.9 : 0;
  return low > 0.02 ? 0.9 * Math.sqrt(Math.min(1, low)) : 0;
}

/**
 * Returns `[startBar, endBar]` of the whole transition relative to Drop 0. For
 * `eq_blend` that covers the fade-in, the EQ swap, and the fade-out.
 */
export function transitionWindowBars(
  config: DoubleTransitionConfig,
): [number, number] {
  if (config.preset === "eq_blend") {
    const { swapStart, fade, swap } = eqBlendPhases(config);
    return [swapStart - fade, swapStart + swap + fade];
  }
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
  /**
   * Bars between where the deck reads its track and where it would playing
   * normally (negative is earlier).
   */
  sourceOffsetBars: number;
  /** `1` normal, `0` stopped, negative in reverse. A loop roll leaves it at `1`. */
  platterSpeed: number;
  /** Length of the loop the deck is repeating, in bars; `0` when not looping. */
  loopBars: number;
}

export interface TransitionEvaluation {
  a: DeckTransitionState;
  b: DeckTransitionState;
}

type DeckSource = Pick<
  DeckTransitionState,
  "sourceOffsetBars" | "platterSpeed" | "loopBars"
>;

const NORMAL_SOURCE: DeckSource = {
  sourceOffsetBars: 0,
  platterSpeed: 1,
  loopBars: 0,
};

/**
 * `state` with the controls held that Rust holds while a move is left out
 * (`held` on a `DeckMove`). It decides nothing: which, when and where are in
 * the data.
 */
export function holdControls(
  state: DeckTransitionState,
  side: DeckSide,
  barRel: number,
  held: readonly HeldControl[],
): DeckTransitionState {
  const out = { ...state };
  for (const hold of held) {
    if (hold.deck !== side) continue;
    if (barRel < hold.from_bar || barRel >= hold.to_bar) continue;
    switch (hold.control) {
      case "high":
      case "mid":
      case "low":
      case "filter":
      case "fader":
        out[hold.control] = hold.value;
        break;
      case "echo":
        out.echoSend = hold.value;
        break;
      case "reverb":
        out.reverbSend = hold.value;
        break;
      case "platter":
      case "loop":
        Object.assign(out, NORMAL_SOURCE);
        break;
    }
  }
  return out;
}

/** A platter thrown backwards, matching `platter::backspin`. */
function backspinSource(elapsed: number, span: number): DeckSource {
  const u = clamp01(elapsed / span);
  const peak = BACKSPIN_PEAK_SPEED;
  const throwEnd = BACKSPIN_THROW;
  let speed: number;
  let travel: number;
  if (u < throwEnd) {
    speed = 1 - ((peak + 1) * u) / throwEnd;
    travel = u - ((peak + 1) * u * u) / (2 * throwEnd);
  } else {
    const v = (u - throwEnd) / (1 - throwEnd);
    speed = -peak * (1 - v);
    travel =
      0.5 * throwEnd * (1 - peak) - peak * (1 - throwEnd) * (v - 0.5 * v * v);
  }
  return {
    sourceOffsetBars: span * travel - elapsed,
    platterSpeed: speed,
    loopBars: 0,
  };
}

/** A platter braked to a stop, matching `platter::brake`. */
function brakeSource(elapsed: number, span: number): DeckSource {
  const u = clamp01(elapsed / span);
  return {
    sourceOffsetBars: span * (u - 0.5 * u * u) - elapsed,
    platterSpeed: 1 - u,
    loopBars: 0,
  };
}

/** A halving loop that engaged `elapsedBars` ago, matching `platter::loop_roll`. */
function loopRollSource(elapsedBars: number, span: number): DeckSource {
  const elapsed = Math.max(0, elapsedBars);
  let stage = 0;
  ROLL_LOOP_STARTS.forEach((start, i) => {
    if (elapsed >= start * span) stage = i;
  });
  const stageStart = ROLL_LOOP_STARTS[stage] * span;
  const length = ROLL_LOOP_BARS[stage];
  const passStart =
    stageStart + Math.floor((elapsed - stageStart) / length) * length;
  return { sourceOffsetBars: 0 - passStart, platterSpeed: 1, loopBars: length };
}

const FULL_DECK: DeckTransitionState = {
  fader: 1,
  low: 1,
  mid: 1,
  high: 1,
  filter: 0,
  echoSend: 0,
  reverbSend: 0,
  ...NORMAL_SOURCE,
};

const SILENT_DECK: DeckTransitionState = {
  fader: 0,
  low: 0,
  mid: 1,
  high: 1,
  filter: 0,
  echoSend: 0,
  reverbSend: 0,
  ...NORMAL_SOURCE,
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
          ...NORMAL_SOURCE,
        },
        b: {
          fader: faderB,
          low: lowMix,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0.5 * config.reverb_wet * revEnv,
          ...NORMAL_SOURCE,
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
            ...NORMAL_SOURCE,
          },
          b: {
            fader: 0.55 * u,
            low: 0,
            mid: 1,
            high: 1,
            filter: 0,
            echoSend: 0,
            reverbSend: 0,
            ...NORMAL_SOURCE,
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
          ...NORMAL_SOURCE,
        },
        b: {
          fader: bPre + (1 - bPre) * cut,
          low: cut,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0,
          ...NORMAL_SOURCE,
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
            ...NORMAL_SOURCE,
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
            ...NORMAL_SOURCE,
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
          ...NORMAL_SOURCE,
        },
        b: {
          fader: cut,
          low: cut,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0,
          ...NORMAL_SOURCE,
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
            ...NORMAL_SOURCE,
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
          ...NORMAL_SOURCE,
        },
        b: {
          fader: midCut,
          low: midCut,
          mid: 1,
          high: 1,
          filter: 0,
          echoSend: 0,
          reverbSend: 0,
          ...NORMAL_SOURCE,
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
          ...NORMAL_SOURCE,
        },
        b: {
          fader: faderB,
          low: bLow,
          mid: 1,
          high: 1,
          filter: -config.filter_sweep * (1 - u),
          echoSend: 0,
          reverbSend: 0,
          ...NORMAL_SOURCE,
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
            ...NORMAL_SOURCE,
          },
          b: {
            fader: cut,
            low: cut,
            mid: 1,
            high: 1,
            filter: 0,
            echoSend: 0,
            reverbSend: 0,
            ...NORMAL_SOURCE,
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
          ...NORMAL_SOURCE,
        },
        b: { ...SILENT_DECK },
      };
    }

    case "backspin":
    case "brake":
    case "echo_out":
    case "reverb_out":
    case "loop_roll": {
      const cut = cutRamp(barRel, endBar, barSec);
      const a = { ...FULL_DECK, fader: 1 - cut, low: 1 - cut };
      const b = { ...FULL_DECK, fader: cut, low: cut };
      if (span > 1e-4 && barRel > startBar) {
        const elapsed = barRel - startBar;
        const u = clamp01(elapsed / span);
        const released =
          barRel >= endBar + SOURCE_RELEASE_SEC / Math.max(barSec, 0.1);
        const sending = barRel < endBar;
        if (config.preset === "backspin" && !released) {
          Object.assign(a, backspinSource(elapsed, span));
        } else if (config.preset === "brake" && !released) {
          Object.assign(a, brakeSource(elapsed, span));
        } else if (config.preset === "loop_roll" && !released) {
          // Halves round up, as in the Rust engine.
          const engaged = Math.floor(startBar * 4 + 0.5) / 4;
          Object.assign(a, loopRollSource(barRel - engaged, span));
        } else if (config.preset === "echo_out" && sending) {
          a.echoSend = config.echo_wet * Math.sin(u * Math.PI * 0.5);
        } else if (config.preset === "reverb_out") {
          a.low = eqGainFromAngle(EQ_LOW_OFF_DEG * Math.min(1, u / 0.25));
          a.fader = 1 - clamp01((u - 0.5) / 0.5);
          if (sending) {
            a.reverbSend =
              config.reverb_wet *
              Math.sin(Math.min(1, u / 0.5) * Math.PI * 0.5);
          }
        }
      }
      return { a, b };
    }

    case "eq_blend": {
      const { swapStart, fade, swap } = eqBlendPhases(config);
      const progress = (from: number, bars: number) =>
        clamp01((barRel - from) / Math.max(bars, cutBars));
      const faders = (from: number) =>
        crossfadePair(
          progress(from, fade),
          config.curve,
          barRel,
          from + Math.max(fade, cutBars),
          barSec,
        );
      const [, faderB] = faders(swapStart - fade);
      const [faderA] = faders(swapStart + swap);
      const t = progress(swapStart, swap);
      const knob = (from: number, to: number) =>
        eqGainFromAngle(from + (to - from) * t);
      const midHighA = knob(0, EQ_TURNED_DOWN_DEG);
      const midHighB = knob(EQ_TURNED_DOWN_DEG, 0);
      return {
        a: {
          ...FULL_DECK,
          fader: faderA,
          low: knob(0, EQ_LOW_OFF_DEG),
          mid: midHighA,
          high: midHighA,
        },
        b: {
          ...FULL_DECK,
          fader: faderB,
          low: knob(EQ_LOW_OFF_DEG, 0),
          mid: midHighB,
          high: midHighB,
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
