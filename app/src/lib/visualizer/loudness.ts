import type { ParsedVisualizerFrame } from "./frame";

/** RMS at or below this level maps to 0; full scale maps to 1. */
const RMS_FLOOR_DB = -60;
const MAX_DT = 0.1;

export interface AdaptiveLevelOptions {
  /** Inputs below this unit level count as silence and freeze adaptation. */
  gate: number;
  /** Smallest floor-to-ceiling range, so steady material does not amplify noise. */
  minSpan: number;
  initialFloor: number;
  initialCeiling: number;
  /** Rates in 1/s. Infinity disables that smoothing stage. */
  inputRate: number;
  ceilingAttack: number;
  ceilingRelease: number;
  floorFall: number;
  floorRise: number;
  outputRate: number;
  /** Seconds of active input during which adaptation runs faster. */
  warmup: number;
  warmupBoost: number;
}

function approach(current: number, target: number, rate: number, dt: number) {
  if (rate === Infinity) return target;
  return current + (target - current) * (1 - Math.exp(-rate * dt));
}

function finite(value: number, fallback = 0): number {
  return Number.isFinite(value) ? value : fallback;
}

/** Map linear RMS to a 0..1 decibel scale, which follows perceived loudness. */
export function rmsToUnit(rms: number): number {
  const amplitude = finite(rms);
  if (amplitude <= 0) return 0;
  const db = 20 * Math.log10(amplitude);
  return Math.min(1, Math.max(0, (db - RMS_FLOOR_DB) / -RMS_FLOOR_DB));
}

/**
 * Adaptive gain control: follows a slow floor and ceiling of the input so quiet
 * and loud masters both sweep the full 0..1 range while dynamics survive.
 *
 * Hardened against non-finite values, frame-rate changes, long frame gaps,
 * silence (pauses and fades keep the learned range), and cold starts (each new
 * track adapts quickly for its first seconds of audio).
 */
export class AdaptiveLevel {
  /** Normalized level in 0..1. */
  value = 0;
  private smoothed = 0;
  private floor: number;
  private ceiling: number;
  private activeTime = 0;

  constructor(private readonly options: AdaptiveLevelOptions) {
    this.floor = options.initialFloor;
    this.ceiling = options.initialCeiling;
  }

  reset(): void {
    this.value = 0;
    this.smoothed = 0;
    this.floor = this.options.initialFloor;
    this.ceiling = this.options.initialCeiling;
    this.activeTime = 0;
  }

  update(dtSec: number, input: number, active: boolean): number {
    const o = this.options;
    const dt = Math.min(MAX_DT, Math.max(0, finite(dtSec)));
    if (dt === 0) return this.value;
    const level = active ? Math.min(1, Math.max(0, finite(input))) : 0;
    this.smoothed = approach(this.smoothed, level, o.inputRate, dt);

    const audible = active && this.smoothed > o.gate;
    if (audible) {
      this.activeTime += dt;
      const boost = this.activeTime < o.warmup ? o.warmupBoost : 1;
      const x = this.smoothed;
      const half = o.minSpan * 0.5;
      // Attack straight to new extremes; release only to half a span around
      // the input, so a steady passage settles mid-range instead of pinning.
      this.ceiling =
        x > this.ceiling
          ? approach(this.ceiling, x, o.ceilingAttack * boost, dt)
          : approach(this.ceiling, x + half, o.ceilingRelease * boost, dt);
      this.floor =
        x < this.floor
          ? approach(this.floor, x, o.floorFall * boost, dt)
          : approach(this.floor, x - half, o.floorRise * boost, dt);
      // Keep the range open by lifting the ceiling, never by burying the floor.
      this.floor = Math.min(this.floor, 1 - o.minSpan);
      this.ceiling = Math.max(this.ceiling, this.floor + o.minSpan);
    }

    const target = audible
      ? (this.smoothed - this.floor) / (this.ceiling - this.floor)
      : 0;
    this.value = approach(
      this.value,
      Math.min(1, Math.max(0, target)),
      o.outputRate,
      dt,
    );
    return this.value;
  }
}

/** Overall loudness: a few seconds of memory and a gently eased output for color. */
export const LOUDNESS_OPTIONS: AdaptiveLevelOptions = {
  gate: rmsToUnit(0.004),
  minSpan: 0.1,
  initialFloor: rmsToUnit(0.03),
  initialCeiling: rmsToUnit(0.25),
  inputRate: 4.5,
  ceilingAttack: 3.5,
  ceilingRelease: 0.06,
  floorFall: 1.2,
  floorRise: 0.08,
  outputRate: 2.2,
  warmup: 3,
  warmupBoost: 8,
};

/** Bass: peaks on kicks and troughs between them, with no output smoothing. */
export const BASS_OPTIONS: AdaptiveLevelOptions = {
  gate: 0.05,
  minSpan: 0.08,
  initialFloor: 0.15,
  initialCeiling: 0.55,
  inputRate: Infinity,
  ceilingAttack: 20,
  ceilingRelease: 0.2,
  floorFall: 6,
  floorRise: 0.35,
  outputRate: Infinity,
  warmup: 2,
  warmupBoost: 6,
};

export interface AudioLevels {
  /** Normalized overall loudness in 0..1. */
  loudness: number;
  /** Normalized low-frequency loudness in 0..1. */
  bass: number;
}

/** One normalizer per signal, shared by every scene so switching scenes never starts cold. */
export class AudioLevelTracker implements AudioLevels {
  loudness = 0;
  bass = 0;
  private readonly loudnessLevel = new AdaptiveLevel(LOUDNESS_OPTIONS);
  private readonly bassLevel = new AdaptiveLevel(BASS_OPTIONS);
  private duration = Number.NaN;

  reset(): void {
    this.loudnessLevel.reset();
    this.bassLevel.reset();
    this.loudness = 0;
    this.bass = 0;
  }

  update(dt: number, frame: ParsedVisualizerFrame): void {
    // A different duration means a different track with its own mastering.
    const duration = finite(frame.duration);
    if (frame.playing) {
      if (Number.isNaN(this.duration)) {
        this.duration = duration;
      } else if (Math.abs(duration - this.duration) > 0.05) {
        this.reset();
        this.duration = duration;
      }
    }
    const rms = 0.5 * (finite(frame.rmsLeft) + finite(frame.rmsRight));
    this.loudness = this.loudnessLevel.update(
      dt,
      rmsToUnit(rms),
      frame.playing,
    );
    this.bass = this.bassLevel.update(
      dt,
      finite(frame.subBass) * 0.7 + finite(frame.bass) * 0.3,
      frame.playing,
    );
  }
}
