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
import {
  envelope,
  HAT_SLOTS,
  HitHistory,
  KICK_SLOTS,
  SNARE_SLOTS,
  SPENT,
  softGlints,
} from "./hitHistory";
import type { MusicEvents } from "./musicEvents";

const RADIANS = Math.PI / 180;
/** The gas pattern restarts this often, before its shear winds too tight. */
export const GAS_CYCLE = 4;
/** Where rings start, how far they are followed, and how fast they travel. */
export const RING_START = 5;
export const RING_SPAN = 20;
const RING_SPEED = 18;
/** Points along the disk at which the traveling bass is worked out. */
export const RING_CELLS = 128;
/** Kicks closer than this share a ring, so rings never blur together. */
const RING_GAP = 0.2;
/** Bass ripples launched per second, from the lowest notes to the highest. */
const RIPPLE_RATE = [3.6, 6.4];
/** Frames of bass remembered: the trip across the disk at up to 200 fps. */
const TRAIL = 256;
/** Seconds the drop's light takes to swell in. */
const DROP_RISE = 0.15;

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
  /** Per hat: seed and brightness, 0 once it has faded. */
  readonly glints = Array.from(
    { length: HAT_SLOTS },
    () => new THREE.Vector2(),
  );
  /** The disk's axis in view space: x right, y up, z toward the viewer. */
  readonly axis = new THREE.Vector3(0, 1, 0);
  /** How far the gas has turned, in radians at the disk's inner edge. */
  flow = 0;
  /** Distance matter has fallen; only ever increases. */
  infall = 0;
  zoom = 1;
  swell = 0;
  /**
   * Bass along the disk, from its inner edge out: level, then level times the
   * ripple. The center sets it and it only ever travels outward, so a change
   * of note can't squeeze ripples that have already left back toward the hole.
   */
  readonly rings = new Float32Array(RING_CELLS * 2);
  /** Downbeat knots in the jets, easing toward `jetPush`. */
  jet = 0;
  private jetPush = 0;
  jetAge = SPENT;
  /** 1 when a build has drained the disk of light. */
  drain = 0;
  private surge = 0;
  private time = 0;
  private ripplePhase = 0;
  /** Recent bass at the center: time, level, and ripple phase. */
  private readonly trail = new Float64Array(TRAIL * 3);
  private trailEnd = 0;
  /** Whether each kick has a ring of its own. */
  private readonly ringed = Array.from({ length: KICK_SLOTS }, () => false);
  private sinceRing = SPENT;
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
    this.jetPush = 0;
    this.jetAge = SPENT;
    this.drain = 0;
    this.surge = 0;
    this.sinceRing = SPENT;
    this.trail.fill(0);
    this.rings.fill(0);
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
    // The drop swells in over a few frames rather than switching on.
    this.drop.y =
      events.dropStrength *
      THREE.MathUtils.smoothstep(events.dropAge, 0, DROP_RISE);

    const bass = levels.bass * (0.3 + events.drive * 0.7);
    this.swell = ease(this.swell, bass, bass > this.swell ? 0.06 : 0.28);
    const [slow, quick] = RIPPLE_RATE;
    this.ripplePhase +=
      dt * Math.PI * 2 * (slow + events.bassPitch * (quick - slow));
    this.carry();

    this.jetAge = Math.min(SPENT, this.jetAge + dt);
    if (events.downbeat) {
      this.jetAge = 0;
      this.jetPush = 0.45 + events.drive * 0.55;
    }
    this.jetPush *= Math.exp(-dt / 0.6);
    this.jet = ease(this.jet, this.jetPush, 0.07);

    const { tension } = events;
    // Light drains late in a build, and floods back the moment it breaks.
    const drained = THREE.MathUtils.smoothstep(tension, 0.15, 0.95);
    this.drain = ease(this.drain, drained, drained > this.drain ? 0.35 : 0.2);
    this.sinceRing += dt;
    if (stored) {
      this.surge = Math.max(this.surge, events.kick.strength);
      const slot = this.hits.kicks.findIndex(({ x: age }) => age === 0);
      this.ringed[slot] = this.sinceRing >= RING_GAP;
      if (this.ringed[slot]) this.sinceRing = 0;
    }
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

  /** Records the bass at the center and moves the past outward. */
  private carry(): void {
    const { trail } = this;
    trail.set([this.time, this.swell, this.ripplePhase], this.trailEnd * 3);
    let newer = this.trailEnd;
    let older = newer;
    this.trailEnd = (this.trailEnd + 1) % TRAIL;
    for (let i = 0; i < RING_CELLS; i += 1) {
      const left =
        this.time - ((i / (RING_CELLS - 1)) * RING_SPAN) / RING_SPEED;
      while (trail[older * 3] > left) {
        const next = (older + TRAIL - 1) % TRAIL;
        // Stop where the recording does.
        if (next === this.trailEnd || trail[next * 3] >= trail[older * 3]) {
          break;
        }
        newer = older;
        older = next;
      }
      const gap = trail[newer * 3] - trail[older * 3];
      const mix =
        gap > 0
          ? THREE.MathUtils.clamp((left - trail[older * 3]) / gap, 0, 1)
          : 0;
      const at = (k: number) =>
        trail[older * 3 + k] +
        (trail[newer * 3 + k] - trail[older * 3 + k]) * mix;
      const level = at(1);
      this.rings[i * 2] = level;
      this.rings[i * 2 + 1] = level * Math.sin(at(2));
    }
  }

  private publish(): void {
    this.hits.kicks.forEach(({ x: age, y: strength }, i) => {
      const fade = 1 - THREE.MathUtils.smoothstep(age, 0.9, 1.5);
      this.waves[i].set(
        // One speed for every ring, so none ever catches another.
        RING_START + age * RING_SPEED,
        this.ringed[i] ? strength * envelope(age, 0.08, 0.55) * fade : 0,
        strength * THREE.MathUtils.smoothstep(age, 0, 0.2),
        envelope(age, 0.05, 0.3),
      );
    });
    this.hits.snares.forEach(({ x: age, y: strength, z: seed }, i) => {
      this.flares[i].set(
        seed,
        age,
        strength *
          envelope(age, 0.1, 0.4) *
          (1 - THREE.MathUtils.smoothstep(age, 1, 1.6)),
      );
    });
    softGlints(this.hits.hats, this.glints);
  }
}
