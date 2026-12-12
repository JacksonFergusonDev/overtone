/**
 * Moves the Pulsar scene: each musical event drives its own part, so the
 * shader never has to guess what a level means.
 *
 * | Music          | Pulsar                                                |
 * | -------------- | ----------------------------------------------------- |
 * | Kick           | A shock ring on the equator, shaped by its waveform   |
 * | Bass           | The magnetic field swells and vibrates at its pitch   |
 * | Snare or clap  | The crust cracks and throws lightning and shards      |
 * | Hats           | Glints in the belt around the star                    |
 * | Downbeat       | A beam swings past the viewer and flares              |
 * | Build          | Faster spin, infalling matter, a tightening field     |
 * | Drop           | A supernova, then a second pair of beams              |
 */
import * as THREE from "three";
import { WAVEFORM_SAMPLES, type LiveBeatState } from "./frame";
import type { AudioLevels } from "./loudness";
import type { MusicEvents } from "./musicEvents";

export const PULSAR_KICKS = 6;
export const PULSAR_SNARES = 3;
export const PULSAR_HATS = 4;
export const PULSAR_BOLTS = 5;
export const PULSAR_FIELD_PLANES = 5;
/** Cells per side of the tiling noise texture. */
export const PULSAR_NOISE_SIZE = 256;

/** Spins per second without a beat grid. */
const FREE_SPIN = 0.13;
/** A ring or spark this old has faded out. */
const SPENT = 10;
const RADIANS = Math.PI / 180;

interface Pose {
  /** Degrees between the spin axis and the line of sight. */
  inclination: number;
  roll: number;
  /** Degrees between the magnetic axis and the spin axis. */
  obliquity: number;
}

/** Lighthouse from the side, the disk from above, and a steep magnetar. */
const POSES: readonly Pose[] = [
  { inclination: 62, roll: -17, obliquity: 74 },
  { inclination: 20, roll: 12, obliquity: 86 },
  { inclination: 64, roll: 34, obliquity: 52 },
];

function wrapHalf(turns: number): number {
  return turns - Math.round(turns * 2) / 2;
}

/** A repeatable pseudo-random value in 0..1. */
function scatter(seed: number): number {
  const value = Math.sin(seed * 127.1 + 11.7) * 43758.5453;
  return value - Math.floor(value);
}

function slots(count: number): THREE.Vector3[] {
  return Array.from({ length: count }, () => new THREE.Vector3(SPENT, 0, 0));
}

function vectors4(count: number): THREE.Vector4[] {
  return Array.from({ length: count }, () => new THREE.Vector4());
}

/**
 * Values that depend only on a hit's age are worked out here once per frame.
 * The shader would otherwise repeat them for every pixel.
 */
export class PulsarMotion {
  /** One kick's waveform per row, so every ring has its own shape. */
  readonly bytes = new Uint8Array(WAVEFORM_SAMPLES * PULSAR_KICKS).fill(128);
  /** Age, strength, and a seed (or texture row) for the latest hits. */
  readonly kicks = slots(PULSAR_KICKS);
  readonly snares = slots(PULSAR_SNARES);
  readonly hats = slots(PULSAR_HATS);
  readonly drop = new THREE.Vector3(SPENT, 0, 0);
  /** Per kick: ring radius, brightness (0 when spent), ripple, and width. */
  readonly rings = vectors4(PULSAR_KICKS);
  /** Per bolt: angle, seed, tip radius, and brightness. Live ones first. */
  readonly bolts = vectors4(PULSAR_SNARES * PULSAR_BOLTS);
  liveBolts = 0;
  /** Per snare: seed, how far its shards have flown, and brightness. */
  readonly shards = slots(PULSAR_SNARES);
  /** Per hat: seed and brightness. */
  readonly glints = Array.from(
    { length: PULSAR_HATS },
    () => new THREE.Vector2(),
  );
  /** Per plane of field lines: its direction, and each shell's string phase. */
  readonly strings = vectors4(PULSAR_FIELD_PLANES);
  /** How hard the crust is cracking, and the seed of the crack pattern. */
  quake = 0;
  /** Unit axes in view space: x right, y up, z toward the viewer. */
  readonly spinAxis = new THREE.Vector3(0, 1, 0);
  readonly magneticAxis = new THREE.Vector3(0, 1, 0);
  /** The equator's direction facing the viewer, where spin phase 0 points. */
  readonly facing = new THREE.Vector3(0, 0, 1);
  /** Rotation of the star, in turns. */
  turns = 0;
  zoom = 1;
  readonly shake = new THREE.Vector2();
  /** Downbeat flare, its age, and the swell and phase of the bass strings. */
  flare = 0;
  flareAge = SPENT;
  swell = 0;
  bassPhase = 0;
  bassLobes = 3;
  /** Distance matter has fallen during a build; only ever increases. */
  infall = 0;
  private nextKick = 0;
  private nextSnare = 0;
  private nextHat = 0;
  private spinRate = FREE_SPIN;
  private barSeconds: number | null = null;
  private time = 0;
  private shock = 0;
  private readonly lean = { inclination: 0, roll: 0, obliquity: 0 };
  private readonly leanTarget = { inclination: 0, roll: 0, obliquity: 0 };
  private readonly side = new THREE.Vector3();

  constructor(private readonly random: () => number = Math.random) {}

  reset(): void {
    for (const slot of [...this.kicks, ...this.snares, ...this.hats]) {
      slot.set(SPENT, 0, 0);
    }
    this.drop.set(SPENT, 0, 0);
    this.flare = 0;
    this.flareAge = SPENT;
    this.swell = 0;
    this.shock = 0;
    this.shake.set(0, 0);
  }

  /** Picks a new camera angle near the current look's own. */
  reseed(): void {
    const spread = (degrees: number) => (this.random() * 2 - 1) * degrees;
    this.leanTarget.inclination = spread(11);
    this.leanTarget.roll = spread(24);
    this.leanTarget.obliquity = spread(8);
  }

  /**
   * Returns true when a kick stored a new waveform. `looks` holds the weight
   * of each look and crossfades between them.
   */
  update(
    dt: number,
    events: MusicEvents,
    beat: LiveBeatState,
    levels: AudioLevels,
    waveform: Float32Array,
    looks: THREE.Vector3,
  ): boolean {
    this.time += dt;
    for (const slot of [...this.kicks, ...this.snares, ...this.hats]) {
      slot.x = Math.min(SPENT, slot.x + dt);
    }
    let stored = false;
    if (events.kickHit) {
      this.kicks[this.nextKick].set(0, events.kick.strength, this.nextKick);
      this.storeWaveform(this.nextKick, waveform);
      this.nextKick = (this.nextKick + 1) % PULSAR_KICKS;
      this.shock = Math.max(this.shock, events.kick.strength);
      stored = true;
    }
    if (events.snareHit) {
      const seed = this.random() * 100;
      this.snares[this.nextSnare].set(0, events.snare.strength, seed);
      this.nextSnare = (this.nextSnare + 1) % PULSAR_SNARES;
    }
    if (events.hatHit) {
      this.hats[this.nextHat].set(0, events.hat.strength, this.random() * 100);
      this.nextHat = (this.nextHat + 1) % PULSAR_HATS;
    }

    // The drop's size settles just after it lands, so follow it live.
    if (events.drop > 0) {
      this.drop.z = this.random() * 100;
      this.shock = 1;
      this.reseed();
    }
    this.drop.x = Math.min(60, events.dropAge);
    this.drop.y = events.dropStrength;

    this.flareAge = Math.min(SPENT, this.flareAge + dt);
    if (events.downbeat) {
      this.flareAge = 0;
      // Downbeats keep marking the bar in a breakdown, only more softly.
      this.flare = 0.45 + events.drive * 0.55;
    }
    this.flare *= Math.exp(-dt / 0.42);

    const ease = (from: number, to: number, seconds: number) =>
      from + (to - from) * (1 - Math.exp(-dt / seconds));
    const bass = levels.bass * (0.3 + events.drive * 0.7);
    this.swell = ease(this.swell, bass, bass > this.swell ? 0.03 : 0.16);
    this.bassLobes = ease(this.bassLobes, 2 + events.bassPitch * 7, 0.09);
    this.bassPhase += dt * (9 + events.bassPitch * 16);
    this.infall += dt * (0.25 + events.tension * 1.5);

    this.spin(dt, beat, events.tension);

    this.shock *= Math.exp(-dt / 0.09);
    const jolt = this.shock * (0.0035 + events.drive * 0.0035);
    this.shake.set(
      Math.sin(this.time * 71) * jolt,
      Math.cos(this.time * 83) * jolt,
    );
    // Push in through a build, then throw the camera back on the drop.
    const recoil =
      this.drop.y *
      Math.exp(-this.drop.x / 1.1) *
      (1 - Math.exp(-this.drop.x / 0.05));
    const zoom = 1 + events.tension * 0.42 - recoil * 0.34;
    this.zoom = ease(this.zoom, zoom, events.dropAge < 0.5 ? 0.06 : 0.3);

    this.aim(dt, looks);
    this.publish();
    return stored;
  }

  /**
   * Half a turn per bar, so one of the two beams faces the viewer on every
   * downbeat. A build spins the star up off the grid; once the tension goes,
   * it eases back into step.
   */
  private spin(dt: number, beat: LiveBeatState, tension: number): void {
    if (beat.barSeconds !== null) this.barSeconds = beat.barSeconds;
    const onGrid = beat.barPhase !== null && this.barSeconds !== null;
    const base =
      onGrid && this.barSeconds !== null ? 0.5 / this.barSeconds : FREE_SPIN;
    const rate = base * (1 + tension * tension * 3.2);
    this.spinRate += (rate - this.spinRate) * (1 - Math.exp(-dt / 0.2));
    this.turns += this.spinRate * dt;
    if (onGrid && beat.barPhase !== null) {
      const error = wrapHalf(beat.barPhase / 2 - this.turns);
      const pull = 5 * Math.max(0, 1 - tension * 3);
      this.turns += error * (1 - Math.exp(-dt * pull));
    }
  }

  private aim(dt: number, looks: THREE.Vector3): void {
    const weights = [looks.x, looks.y, looks.z];
    const blend = 1 - Math.exp(-dt / 0.9);
    const angle = (key: keyof Pose) => {
      this.lean[key] += (this.leanTarget[key] - this.lean[key]) * blend;
      const pose = POSES.reduce((sum, p, i) => sum + p[key] * weights[i], 0);
      return (pose + this.lean[key]) * RADIANS;
    };
    // Past about 70 degrees the disk is too thin to show its rings.
    const inclination = Math.min(
      70 * RADIANS,
      angle("inclination") + Math.sin(this.time * 0.11) * 4 * RADIANS,
    );
    const roll = angle("roll") + Math.sin(this.time * 0.07) * 7 * RADIANS;
    const obliquity = angle("obliquity");

    this.spinAxis.set(
      -Math.sin(roll) * Math.sin(inclination),
      Math.cos(roll) * Math.sin(inclination),
      Math.cos(inclination),
    );
    this.facing
      .set(0, 0, 1)
      .addScaledVector(this.spinAxis, -this.spinAxis.z)
      .normalize();
    this.side.crossVectors(this.spinAxis, this.facing);
    const phase = this.turns * Math.PI * 2;
    this.magneticAxis
      .copy(this.spinAxis)
      .multiplyScalar(Math.cos(obliquity))
      .addScaledVector(this.facing, Math.sin(obliquity) * Math.cos(phase))
      .addScaledVector(this.side, Math.sin(obliquity) * Math.sin(phase));
  }

  private publish(): void {
    this.kicks.forEach(({ x: age, y: strength }, i) => {
      const fade = THREE.MathUtils.smoothstep(age, 1.5, 2);
      this.rings[i].set(
        0.05 + age * (0.5 + strength * 0.2),
        strength * Math.exp(-age * 1.9) * (1 - fade),
        0.026 * strength * THREE.MathUtils.smoothstep(age, 0, 0.25),
        Math.exp(-age * 3),
      );
    });
    this.quake = 0;
    this.liveBolts = 0;
    this.snares.forEach(({ x: age, y: strength, z: seed }, i) => {
      this.quake += strength * Math.exp(-age * 7);
      this.shards[i].set(
        seed,
        1 - Math.exp(-age * 2.3),
        age > 1.1 ? 0 : strength * Math.exp(-age * 4.2) * 1.15,
      );
      if (age > 0.34) return;
      // Flicker at a fixed rate, whatever the display's refresh rate.
      const flicker = 0.6 + 0.4 * scatter(Math.floor(age * 45) + seed);
      const level = strength * Math.exp(-age * 10) * flicker;
      for (let bolt = 0; bolt < PULSAR_BOLTS; bolt += 1) {
        const id = seed + bolt;
        this.bolts[this.liveBolts].set(
          scatter(id) * Math.PI * 2,
          id,
          (0.6 + 0.6 * scatter(id + 50)) * (0.186 + age * 3.4),
          level,
        );
        this.liveBolts += 1;
      }
    });
    this.hats.forEach(({ x: age, y: strength, z: seed }, i) => {
      const level = strength * Math.exp(-age * 8.5);
      this.glints[i].set(Math.floor(seed * 37), level > 0.01 ? level : 0);
    });
    this.strings.forEach((string, k) => {
      const angle = ((k + 0.5) * Math.PI) / PULSAR_FIELD_PLANES;
      const phase = this.bassPhase + k * 1.9;
      string.set(
        Math.cos(angle),
        Math.sin(angle),
        Math.sin(phase),
        Math.sin(phase + 2.4),
      );
    });
  }

  /** Smooths the hit's waveform and scales it to its own peak. */
  private storeWaveform(row: number, waveform: Float32Array): void {
    const at = (i: number) => {
      const sample = waveform[Math.max(0, Math.min(WAVEFORM_SAMPLES - 1, i))];
      return Number.isFinite(sample) ? sample : 0;
    };
    const smooth = (i: number) =>
      (at(i - 2) + at(i - 1) * 2 + at(i) * 3 + at(i + 1) * 2 + at(i + 2)) / 9;
    let peak = 0.02;
    for (let i = 0; i < WAVEFORM_SAMPLES; i += 1) {
      peak = Math.max(peak, Math.abs(smooth(i)));
    }
    for (let i = 0; i < WAVEFORM_SAMPLES; i += 1) {
      this.bytes[row * WAVEFORM_SAMPLES + i] = Math.round(
        127.5 + (smooth(i) / peak) * 127.5,
      );
    }
  }
}
