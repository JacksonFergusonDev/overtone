/**
 * Moves the Pulsar scene: each musical event drives its own part, so the
 * shader never has to guess what a level means.
 *
 * | Music          | Pulsar                                                |
 * | -------------- | ----------------------------------------------------- |
 * | Kick           | A wave across the disk, shaped by its waveform        |
 * | Bass           | The magnetic field swells and vibrates at its pitch   |
 * | Snare or clap  | The crust cracks and sprays plasma                    |
 * | Hats           | Glints in the disk around the star                    |
 * | Downbeat       | A beam swings past the viewer and flares              |
 * | Build          | Faster spin, infalling matter, a tightening field     |
 * | Drop           | A supernova, then a second pair of beams              |
 */
import * as THREE from "three";
import type { LiveBeatState } from "./frame";
import { HitHistory, KICK_SLOTS, SNARE_SLOTS, SPENT } from "./hitHistory";
import type { AudioLevels } from "./loudness";
import type { MusicEvents } from "./musicEvents";

/** Spins per second without a beat grid. */
const FREE_SPIN = 0.13;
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

/**
 * Values that depend only on a hit's age are worked out here once per frame.
 * The shader would otherwise repeat them for every pixel.
 */
export class PulsarMotion {
  readonly hits: HitHistory;
  readonly drop = new THREE.Vector3(SPENT, 0, 0);
  /** Per kick: ring radius, brightness (0 when spent), ripple, and width. */
  readonly rings = Array.from(
    { length: KICK_SLOTS },
    () => new THREE.Vector4(),
  );
  /** Per snare: seed, how far its plasma has flown, and brightness. */
  readonly shards = Array.from(
    { length: SNARE_SLOTS },
    () => new THREE.Vector3(),
  );
  /** How hard the crust is cracking, and the seed of the crack pattern. */
  quake = 0;
  /** Unit axes in view space: x right, y up, z toward the viewer. */
  readonly spinAxis = new THREE.Vector3(0, 1, 0);
  readonly magneticAxis = new THREE.Vector3(0, 1, 0);
  /** The equator's direction facing the viewer, where spin phase 0 points. */
  readonly facing = new THREE.Vector3(0, 0, 1);
  /** Rotation of the star, in turns. */
  turns = 0;
  /** Rotation of the matter around it, which lags behind. */
  diskTurns = 0;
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
  private spinRate = FREE_SPIN;
  private barSeconds: number | null = null;
  private time = 0;
  private shock = 0;
  private readonly lean = { inclination: 0, roll: 0, obliquity: 0 };
  private readonly leanTarget = { inclination: 0, roll: 0, obliquity: 0 };
  private readonly side = new THREE.Vector3();

  constructor(private readonly random: () => number = Math.random) {
    this.hits = new HitHistory(random);
  }

  reset(): void {
    this.hits.reset();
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
    const stored = this.hits.update(dt, events, waveform);
    if (stored) this.shock = Math.max(this.shock, events.kick.strength);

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
    this.diskTurns += this.spinRate * dt * 0.3;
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
    this.hits.kicks.forEach(({ x: age, y: strength }, i) => {
      const fade = THREE.MathUtils.smoothstep(age, 1.5, 2);
      this.rings[i].set(
        0.05 + age * (0.5 + strength * 0.2),
        strength * Math.exp(-age * 1.9) * (1 - fade),
        0.026 * strength * THREE.MathUtils.smoothstep(age, 0, 0.25),
        Math.exp(-age * 3),
      );
    });
    this.quake = 0;
    this.hits.snares.forEach(({ x: age, y: strength, z: seed }, i) => {
      this.quake += strength * Math.exp(-age * 7);
      this.shards[i].set(
        seed,
        1 - Math.exp(-age * 2.3),
        age > 1.1 ? 0 : strength * Math.exp(-age * 4.2) * 1.15,
      );
    });
  }
}
