/**
 * Moves the Black Hole scene: each musical event drives its own part.
 *
 * | Music          | Black Hole                                            |
 * | -------------- | ----------------------------------------------------- |
 * | Kick           | A shock crossing the disk, shaped by its waveform     |
 * | Bass           | The gas thickens, glows, and ripples at its pitch     |
 * | Snare or clap  | A flare: loops of plasma arcing off the disk          |
 * | Hats           | Sparks in the gas                                     |
 * | Downbeat       | Knots of light fired up both jets                     |
 * | Build          | The disk drains inward and the light goes out         |
 * | Drop           | It reignites from the inside out and throws off a shell |
 *
 * The hole stays centered and nothing shakes: the camera only ever glides.
 */
import * as THREE from "three";
import type { AudioLevels } from "./loudness";
import { HitHistory, KICK_SLOTS, SNARE_SLOTS, SPENT } from "./hitHistory";
import type { MusicEvents } from "./musicEvents";

const RADIANS = Math.PI / 180;
/** The gas pattern restarts this often, before its shear winds too tight. */
export const GAS_CYCLE = 5;

interface Pose {
  /** Degrees above the disk's plane. */
  elevation: number;
  roll: number;
  zoom: number;
}

/** Just over the plane, the quasar almost edge-on, and the spiral from above. */
const POSES: readonly Pose[] = [
  { elevation: 10, roll: -9, zoom: 1 },
  { elevation: 5, roll: 14, zoom: 1 },
  { elevation: 38, roll: -24, zoom: 0.8 },
];

export class BlackHoleMotion {
  readonly hits: HitHistory;
  /** Age, strength, and seed of the last drop. */
  readonly drop = new THREE.Vector3(SPENT, 0, 0);
  /** Per kick: wave radius, brightness (0 when spent), height, and youth. */
  readonly waves = Array.from(
    { length: KICK_SLOTS },
    () => new THREE.Vector4(),
  );
  /** Per snare: seed, age, and brightness. */
  readonly flares = Array.from(
    { length: SNARE_SLOTS },
    () => new THREE.Vector3(),
  );
  /** The disk's axis in view space: x right, y up, z toward the viewer. */
  readonly axis = new THREE.Vector3(0, 1, 0);
  /** How far the gas has turned, in radians at the disk's inner edge. */
  flow = 0;
  /** Distance matter has fallen; only ever increases. */
  infall = 0;
  zoom = 1;
  swell = 0;
  ripplePhase = 0;
  /** Ripples across the disk: more for higher bass notes. */
  ripples = 4;
  /** Downbeat knots in the jets. */
  jet = 0;
  jetAge = SPENT;
  /** 1 when a build has drained the disk of light. */
  drain = 0;
  private surge = 0;
  private time = 0;
  private readonly lean = { elevation: 0, roll: 0 };
  private readonly leanTarget = { elevation: 0, roll: 0 };

  constructor(private readonly random: () => number = Math.random) {
    this.hits = new HitHistory(random);
  }

  reset(): void {
    this.hits.reset();
    this.drop.set(SPENT, 0, 0);
    this.swell = 0;
    this.jet = 0;
    this.jetAge = SPENT;
    this.drain = 0;
    this.surge = 0;
  }

  /** Picks a new camera angle near the current look's own. */
  reseed(): void {
    const spread = (degrees: number) => (this.random() * 2 - 1) * degrees;
    this.leanTarget.elevation = spread(4);
    this.leanTarget.roll = spread(12);
  }

  /** Returns true when a kick stored a new waveform. */
  update(
    dt: number,
    events: MusicEvents,
    levels: AudioLevels,
    waveform: Float32Array,
    looks: THREE.Vector3,
  ): boolean {
    this.time += dt;
    const stored = this.hits.update(dt, events, waveform);
    const ease = (from: number, to: number, seconds: number) =>
      from + (to - from) * (1 - Math.exp(-dt / seconds));

    if (events.drop > 0) {
      this.drop.z = this.random() * 100;
      this.reseed();
    }
    this.drop.x = Math.min(60, events.dropAge);
    this.drop.y = events.dropStrength;

    const bass = levels.bass * (0.3 + events.drive * 0.7);
    this.swell = ease(this.swell, bass, bass > this.swell ? 0.03 : 0.18);
    this.ripples = ease(this.ripples, 3 + events.bassPitch * 9, 0.12);
    this.ripplePhase += dt * (7 + events.bassPitch * 12);

    this.jetAge = Math.min(SPENT, this.jetAge + dt);
    if (events.downbeat) {
      this.jetAge = 0;
      this.jet = 0.45 + events.drive * 0.55;
    }
    this.jet *= Math.exp(-dt / 0.55);

    const { tension } = events;
    // Light drains late in a build, and floods back the moment it breaks.
    const drained = THREE.MathUtils.smoothstep(tension, 0.15, 0.95);
    this.drain = ease(this.drain, drained, drained > this.drain ? 0.35 : 0.06);
    if (stored) this.surge = Math.max(this.surge, events.kick.strength);
    this.surge *= Math.exp(-dt / 0.16);
    this.flow +=
      dt * (0.55 + events.drive * 0.45 + this.surge * 0.9 + tension * 1.7);
    this.infall += dt * (0.045 + tension * tension * 0.5);

    const recoil =
      this.drop.y *
      Math.exp(-this.drop.x / 1.6) *
      (1 - Math.exp(-this.drop.x / 0.12));
    const base =
      looks.x * POSES[0].zoom +
      looks.y * POSES[1].zoom +
      looks.z * POSES[2].zoom;
    const zoom = base * (1 + tension * 0.34 - recoil * 0.22);
    this.zoom = ease(this.zoom, zoom, events.dropAge < 1 ? 0.16 : 0.5);

    this.aim(dt, looks);
    this.publish();
    return stored;
  }

  private aim(dt: number, looks: THREE.Vector3): void {
    const weights = [looks.x, looks.y, looks.z];
    const glide = 1 - Math.exp(-dt / 1.8);
    const angle = (key: "elevation" | "roll") => {
      this.lean[key] += (this.leanTarget[key] - this.lean[key]) * glide;
      const pose = POSES.reduce((sum, p, i) => sum + p[key] * weights[i], 0);
      return pose + this.lean[key];
    };
    const drift = Math.sin(this.time * 0.13) * 1.6;
    // Exactly edge-on the disk would vanish into a line.
    const elevation = Math.max(2.5, angle("elevation") + drift) * RADIANS;
    const roll = (angle("roll") + Math.sin(this.time * 0.09) * 3) * RADIANS;
    this.axis.set(
      -Math.sin(roll) * Math.cos(elevation),
      Math.cos(roll) * Math.cos(elevation),
      Math.sin(elevation),
    );
  }

  private publish(): void {
    this.hits.kicks.forEach(({ x: age, y: strength }, i) => {
      const fade = 1 - THREE.MathUtils.smoothstep(age, 1, 1.4);
      this.waves[i].set(
        5 + age * (19 + strength * 7),
        strength * Math.exp(-age * 2.4) * fade,
        strength * THREE.MathUtils.smoothstep(age, 0, 0.2),
        Math.exp(-age * 4),
      );
    });
    this.hits.snares.forEach(({ x: age, y: strength, z: seed }, i) => {
      this.flares[i].set(
        seed,
        age,
        age > 1.3 ? 0 : strength * Math.exp(-age * 3.2),
      );
    });
  }
}
