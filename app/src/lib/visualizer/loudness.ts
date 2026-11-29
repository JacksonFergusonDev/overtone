import { SILENT_LUFS, type ParsedVisualizerFrame } from "./frame";

/** Loudness at or below this maps to 0; 0 LUFS maps to 1. */
const UNIT_FLOOR_LUFS = -60;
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

/** Map loudness in LUFS (or any decibel level) onto 0..1, linear in decibels. */
export function lufsToUnit(lufs: number): number {
  const level = finite(lufs, SILENT_LUFS);
  return Math.min(1, Math.max(0, (level - UNIT_FLOOR_LUFS) / -UNIT_FLOOR_LUFS));
}

/** A track's audited loudness, used to start the normalizer in the right range. */
export interface LoudnessReference {
  integratedLufs: number;
  /** EBU Tech 3342 loudness range. */
  rangeLu: number;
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

  /**
   * Start from a known range instead of learning one. Skips the warmup, since
   * the range is already right; adaptation continues normally from here.
   */
  seed(floor: number, ceiling: number): void {
    const o = this.options;
    if (!Number.isFinite(floor) || !Number.isFinite(ceiling)) return;
    this.floor = Math.min(Math.max(floor, 0), 1 - o.minSpan);
    this.ceiling = Math.min(1, Math.max(ceiling, this.floor + o.minSpan));
    this.activeTime = o.warmup;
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

/**
 * Overall loudness from Rust's K-weighted momentary loudness. The meter
 * already averages 400 ms, so input smoothing is light; output is eased for
 * color.
 */
export const LOUDNESS_OPTIONS: AdaptiveLevelOptions = {
  gate: lufsToUnit(-50),
  // 6 LU: steady material never stretches its noise over the full range.
  minSpan: 6 / -UNIT_FLOOR_LUFS,
  initialFloor: lufsToUnit(-24),
  initialCeiling: lufsToUnit(-10),
  inputRate: 8,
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
  subBass: number;
  /** Energy from 120 to 400 Hz. */
  lowMids: number;
  mids: number;
  highs: number;
  kick: number;
  hiHat: number;
  brightness: number;
  onset: number;
}

/** One normalizer per signal, shared by every scene so switching scenes never starts cold. */
export class AudioLevelTracker implements AudioLevels {
  loudness = 0;
  bass = 0;
  subBass = 0;
  lowMids = 0;
  mids = 0;
  highs = 0;
  kick = 0;
  hiHat = 0;
  brightness = 0;
  onset = 0;
  private readonly loudnessLevel = new AdaptiveLevel(LOUDNESS_OPTIONS);
  private readonly bassLevel = new AdaptiveLevel(BASS_OPTIONS);
  private duration = Number.NaN;
  private reference: LoudnessReference | null = null;

  reset(): void {
    this.loudnessLevel.reset();
    this.bassLevel.reset();
    this.loudness = 0;
    this.bass = 0;
    this.subBass = 0;
    this.lowMids = 0;
    this.mids = 0;
    this.highs = 0;
    this.kick = 0;
    this.hiHat = 0;
    this.brightness = 0;
    this.onset = 0;
    this.applyReference();
  }

  /**
   * Use a track's audited integrated loudness and loudness range so its first
   * seconds already map onto the right range. Pass null for tracks without an
   * audit; they fall back to learning their range during the warmup.
   */
  setReference(reference: LoudnessReference | null): void {
    this.reference = reference;
    if (reference) {
      this.applyReference();
    } else {
      this.loudnessLevel.reset();
    }
  }

  private applyReference(): void {
    const ref = this.reference;
    if (!ref) return;
    const range = Math.min(Math.max(finite(ref.rangeLu, 6), 3), 20);
    // Momentary loudness spends most of its time within roughly the loudness
    // range below the integrated level and a few LU above it.
    this.loudnessLevel.seed(
      lufsToUnit(ref.integratedLufs - range * 0.5 - 4),
      lufsToUnit(ref.integratedLufs + 3),
    );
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
    const unit = (value: number) =>
      frame.playing ? Math.max(0, Math.min(1, finite(value))) : 0;
    this.subBass = unit(frame.subBass);
    this.lowMids = unit(frame.bass);
    this.mids = unit(frame.mids);
    this.highs = unit(frame.highs);
    this.brightness = unit(frame.centroid);
    this.onset = unit(frame.onsetFlux);
    // Keep a short visible tail when the renderer polls between FFT hops.
    const decay = frame.playing
      ? Math.exp(-Math.max(0, finite(dt)) / 0.045)
      : 0;
    this.kick = Math.max(unit(frame.kick), this.kick * decay);
    this.hiHat = Math.max(unit(frame.hiHat), this.hiHat * decay);
    this.loudness = this.loudnessLevel.update(
      dt,
      lufsToUnit(frame.momentaryLufs),
      frame.playing,
    );
    this.bass = this.bassLevel.update(
      dt,
      this.subBass * 0.7 + this.lowMids * 0.3,
      frame.playing,
    );
  }
}
