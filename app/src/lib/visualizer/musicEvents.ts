/**
 * Turns the live audio frame, the beat grid, and the music map into separate
 * musical events, so a scene can answer a kick, a clap, a downbeat, and a drop
 * each in its own way instead of following one overall level.
 *
 * Drops come from the audio itself. Section labels arrive late, can be
 * missing, and often call a drop a "verse", so a label only makes the detector
 * more willing to fire near a boundary.
 */
import type { LiveBeatState, ParsedVisualizerFrame } from "./frame";
import type { MusicState } from "./musicMap";
import { lufsToUnit } from "./loudness";

/** A jump this far between two reads is a seek or a new track. */
const SEEK_SECONDS = 0.35;

function clamp01(value: number): number {
  // NaN compares false both ways, so it lands on 0.
  return value > 0 ? Math.min(1, value) : 0;
}

function smoothstep(low: number, high: number, value: number): number {
  const t = clamp01((value - low) / (high - low));
  return t * t * (3 - 2 * t);
}

function approach(
  current: number,
  target: number,
  seconds: number,
  dt: number,
) {
  return current + (target - current) * (1 - Math.exp(-dt / seconds));
}

/** One drum voice: fires once per attack and remembers how hard it was. */
export class HitLatch {
  /** Seconds since the last hit. */
  age = Infinity;
  /** Strength of the last hit, 0 to 1. */
  strength = 0;
  /** Hits so far, for picking a different look each time. */
  count = 0;
  private armed = true;

  constructor(
    private readonly threshold: number,
    private readonly refractorySeconds: number,
  ) {}

  reset(): void {
    this.age = Infinity;
    this.strength = 0;
    this.armed = true;
  }

  /** Returns true on the frame a new hit starts. */
  update(dt: number, level: number): boolean {
    this.age += dt;
    // An attack spans several analysis hops; re-arm once it has passed.
    if (level < this.threshold * 0.6) this.armed = true;
    const ready = this.armed || this.age > this.refractorySeconds * 2;
    if (
      level >= this.threshold &&
      ready &&
      this.age >= this.refractorySeconds
    ) {
      this.age = 0;
      this.strength = level;
      this.count += 1;
      this.armed = false;
      return true;
    }
    // Keep the strongest value while the same attack is still rising.
    if (this.age < 0.05) this.strength = Math.max(this.strength, level);
    return false;
  }
}

/** Seconds covered by one step of the history a drop is measured against. */
const STEP_SECONDS = 0.25;
/** History compared with now: the 5 seconds before the last half second. */
const HISTORY_STEPS = 20;
const LEAD_STEPS = 2;
/** Least history that can call a drop, so a track's first beat isn't one. */
const MIN_HISTORY_STEPS = 10;
const DROP_REFRACTORY_SECONDS = 7;
/** Lift that counts as a drop on its own, and next to a known boundary. */
const DROP_LIFT = 1.45;
const BOUNDARY_DROP_LIFT = 0.9;
const BOUNDARY_SECONDS = 1.5;
const PICKUP_SECONDS = 1.2;

/** Finds the moment the low end and the loudness come back together. */
export class DropDetector {
  /** How far the last half second stands above the 5 seconds before it. */
  lift = 0;
  private readonly low: number[] = [];
  private readonly loud: number[] = [];
  private lowSum = 0;
  private loudSum = 0;
  private stepTime = 0;
  private sinceDrop = Infinity;
  private nowLow = 0;
  private nowLoud = 0;

  reset(): void {
    this.lift = 0;
    this.low.length = 0;
    this.loud.length = 0;
    this.lowSum = 0;
    this.loudSum = 0;
    this.stepTime = 0;
    this.sinceDrop = Infinity;
    this.nowLow = 0;
    this.nowLoud = 0;
  }

  /** How big a drop the current lift amounts to, 0 to 1. */
  get strength(): number {
    return clamp01(0.4 + (this.lift - BOUNDARY_DROP_LIFT) * 0.32);
  }

  /**
   * Returns true on the frame a drop lands. `low` is sub-bass level and
   * `loudness` momentary loudness, both 0 to 1. `toBoundary` is the time to
   * the nearest known section start: positive ahead of it, negative after.
   */
  update(
    dt: number,
    low: number,
    loudness: number,
    toBoundary: number,
  ): boolean {
    this.sinceDrop += dt;
    this.nowLow = approach(this.nowLow, low, 0.12, dt);
    this.nowLoud = approach(this.nowLoud, loudness, 0.08, dt);
    this.lowSum += low * dt;
    this.loudSum += loudness * dt;
    this.stepTime += dt;
    if (this.stepTime >= STEP_SECONDS) {
      this.low.push(this.lowSum / this.stepTime);
      this.loud.push(this.loudSum / this.stepTime);
      this.lowSum = 0;
      this.loudSum = 0;
      this.stepTime = 0;
      if (this.low.length > HISTORY_STEPS + LEAD_STEPS) {
        this.low.shift();
        this.loud.shift();
      }
    }
    const steps = this.low.length - LEAD_STEPS;
    if (steps < MIN_HISTORY_STEPS) {
      this.lift = 0;
      return false;
    }
    let pastLow = 0;
    let pastLoud = 0;
    for (let i = 0; i < steps; i += 1) {
      pastLow += this.low[i];
      pastLoud += this.loud[i];
    }
    // 0.35 of sub-bass level and 6 LU of loudness each count as one unit.
    const lowLift = Math.max(0, this.nowLow - pastLow / steps) / 0.35;
    const loudLift = Math.max(0, this.nowLoud - pastLoud / steps) / 0.1;
    // A riser is loud without bass, and a lone sub note is bass without
    // loudness; a drop is both.
    this.lift =
      lowLift < 0.25 || loudLift < 0.25 || this.nowLow < 0.3
        ? 0
        : Math.min(lowLift, 1.8) + Math.min(loudLift, 1.8);
    // A fill can bring the bass in a beat early; hold on for the real drop.
    const pickup = toBoundary > 0.05 && toBoundary < PICKUP_SECONDS;
    const afterBoundary = toBoundary <= 0.05 && toBoundary > -BOUNDARY_SECONDS;
    const needed = afterBoundary ? BOUNDARY_DROP_LIFT : DROP_LIFT;
    if (
      pickup ||
      this.lift < needed ||
      this.sinceDrop < DROP_REFRACTORY_SECONDS
    ) {
      return false;
    }
    this.sinceDrop = 0;
    return true;
  }
}

/** A drop's size is still settling for this long after it lands. */
const DROP_SETTLE_SECONDS = 0.7;
/** Run-up, in seconds, over which a breakdown builds toward its end. */
const BREAKDOWN_RUN_UP_SECONDS = 8;

export class MusicEvents {
  readonly kick = new HitLatch(0.5, 0.11);
  readonly snare = new HitLatch(0.6, 0.11);
  readonly hat = new HitLatch(0.5, 0.06);
  /** True only on the frame each event starts. */
  kickHit = false;
  snareHit = false;
  hatHit = false;
  downbeat = false;
  /** Strength of a drop landing on this frame, otherwise 0. */
  drop = 0;
  /** Seconds since the last drop and how big it was. */
  dropAge = Infinity;
  dropStrength = 0;
  /** 0 in a breakdown to 1 with the full low end playing. */
  drive = 0;
  /** 0 to 1 as the track builds toward its next drop. */
  tension = 0;
  /** Bass note, 0 (about 25 Hz) to 1 (about 120 Hz). */
  bassPitch = 0.4;
  readonly drops = new DropDetector();
  private hitRate = 0;
  /** The track's usual hit rate, which a drum roll stands out against. */
  private usualRate = 8;
  private lowCeiling = 0.45;
  private position: number | null = null;
  private duration = 0;
  private bar: number | null = null;
  private section: unknown = undefined;
  private sinceBoundary = Infinity;

  reset(): void {
    this.kick.reset();
    this.snare.reset();
    this.hat.reset();
    this.kickHit = this.snareHit = this.hatHit = this.downbeat = false;
    this.drop = 0;
    this.dropAge = Infinity;
    this.dropStrength = 0;
    this.drive = 0;
    this.tension = 0;
    this.drops.reset();
    this.hitRate = 0;
    this.bar = null;
    this.section = undefined;
    this.sinceBoundary = Infinity;
  }

  update(
    dt: number,
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
    music: MusicState | null,
  ): void {
    const jump = this.position === null ? 0 : frame.position - this.position;
    if (frame.duration !== this.duration) {
      // Another track has its own mastering.
      this.duration = frame.duration;
      this.lowCeiling = 0.45;
      this.usualRate = 8;
      this.reset();
    } else if (jump < -0.05 || jump > SEEK_SECONDS) {
      this.reset();
    }
    this.position = frame.position;
    this.dropAge += dt;
    this.drop = 0;

    const { playing } = frame;
    const low = playing ? clamp01(frame.subBass) : 0;
    // Voices are scaled to their own recent peak, so quiet passages would
    // otherwise turn bleed into hits. Kicks also need real low end behind them.
    const loud = playing ? lufsToUnit(frame.momentaryLufs) : 0;
    const audible = smoothstep(0.35, 0.6, loud);
    const body = smoothstep(0.1, 0.3, low);
    const kickLevel = playing ? clamp01(frame.kickHit) * audible * body : 0;
    let snareLevel = playing ? clamp01(frame.snareHit) * audible : 0;
    const hatLevel = playing ? clamp01(frame.hatHit) * audible : 0;
    // A kick's click reaches the clap band; only a clearly strong clap
    // layered on a kick counts.
    if (kickLevel > 0.6 && snareLevel < 0.8) snareLevel = 0;
    this.kickHit = this.kick.update(dt, kickLevel);
    this.snareHit = this.snare.update(dt, snareLevel);
    this.hatHit = this.hat.update(dt, hatLevel);

    const hits =
      Number(this.kickHit) + Number(this.snareHit) + Number(this.hatHit);
    this.hitRate = this.hitRate * Math.exp(-dt / 1.5) + hits / 1.5;
    if (playing)
      this.usualRate = approach(this.usualRate, this.hitRate, 25, dt);

    const onGrid = playing && beat.barPhase !== null;
    this.downbeat =
      onGrid && this.bar !== null && beat.barNumber === this.bar + 1;
    this.bar = onGrid ? beat.barNumber : null;

    let toNext = Infinity;
    if (playing) {
      const section = music?.section ?? beat.section;
      this.sinceBoundary += dt;
      if (section !== this.section) {
        if (this.section !== undefined) this.sinceBoundary = 0;
        this.section = section;
      }
      if (music) toNext = music.secondsToNext;
      else if (beat.section) toNext = beat.section.end_sec - frame.position;
      const toBoundary = toNext < PICKUP_SECONDS ? toNext : -this.sinceBoundary;
      if (this.drops.update(dt, low, loud, toBoundary)) {
        this.drop = this.drops.strength;
        this.dropAge = 0;
        this.dropStrength = this.drop;
      } else if (this.dropAge < DROP_SETTLE_SECONDS) {
        this.dropStrength = Math.max(this.dropStrength, this.drops.strength);
      }
    }

    // Judge "full low end" against the most this track has shown so far.
    this.lowCeiling = Math.max(
      0.45,
      approach(this.lowCeiling, low, low > this.lowCeiling ? 0.8 : 90, dt),
    );
    const full = smoothstep(0.35, 0.85, low / this.lowCeiling) * audible;
    this.drive = approach(this.drive, full, full > this.drive ? 0.25 : 1.1, dt);

    const roll =
      smoothstep(1.3, 2.1, this.hitRate / Math.max(1, this.usualRate)) *
      smoothstep(8, 14, this.hitRate);
    // Section ends are reliable even where the labels aren't, so any passage
    // without its low end builds toward the next one.
    const runUp =
      (1 - this.drive) *
      smoothstep(BREAKDOWN_RUN_UP_SECONDS, 0, Math.max(0, toNext));
    const target =
      playing && this.dropAge > 4
        ? Math.max(roll * 0.85, runUp * 0.95, music?.anticipation ?? 0)
        : 0;
    // Build gradually, then let go at once when the drop lands.
    const release = this.drop > 0 ? 0.02 : 0.35;
    this.tension = approach(
      this.tension,
      target,
      target > this.tension ? 0.6 : release,
      dt,
    );

    const cycles = frame.partials[0];
    if (playing && cycles > 0 && frame.partials[1] > 0.02) {
      // 0.55 to 2.6 cycles fit the waveform window between 25 and 120 Hz.
      this.bassPitch = approach(
        this.bassPitch,
        clamp01(Math.log2(cycles / 0.55) / 2.25),
        0.07,
        dt,
      );
    }
  }
}
