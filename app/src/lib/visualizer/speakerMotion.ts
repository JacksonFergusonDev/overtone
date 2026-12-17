import * as THREE from "three";
import { DECON_BANDS, WAVEFORM_SAMPLES } from "./frame";

/** Drivers from the bottom up: subwoofer, woofer, tweeter. */
export const SPEAKER_DRIVERS = 3;
/** Positions along each cone's travel that the picture draws it at. */
export const TRAVEL_TAPS = 3;

/**
 * The IFFT bands each driver plays, like a three-way crossover at 140 Hz and
 * 2.2 kHz: the subwoofer takes the sub band, the woofer the bass and mids,
 * and the tweeter the highs.
 */
const DRIVER_BANDS: readonly (readonly number[])[] = [[0], [1, 2], [3]];
/** Farthest each cone moves from rest, in meters. */
export const DRIVER_TRAVEL = [0.016, 0.0055, 0.0011];
/** Seconds for a reference level to rise toward a louder passage, and to fall. */
const REFERENCE_RISE = 1.5;
const REFERENCE_FALL = 8;
/** A driver's reference never falls below this share of the whole mix's. */
const REFERENCE_SHARE = 0.25;
/** The quietest level treated as sound, so silence doesn't amplify noise. */
const REFERENCE_FLOOR = 0.004;
/** A driver at its own typical level travels to 1 over this many RMS. */
const PEAK_RMS = 3;
/** Seconds the eye holds a cone's widest travel after it narrows. */
const TRAVEL_HOLD = 0.07;
/** Seconds over which the time spent at each position is averaged. */
const DWELL_SECONDS = 0.05;
/** Seconds for the cones to settle when playback pauses. */
const SETTLE_SECONDS = 0.12;
/** Seconds for the air in front of the subwoofer to be pushed, and to relax. */
const AIR_RISE = 0.03;
const AIR_FALL = 0.35;

function follow(current: number, target: number, seconds: number, dt: number) {
  return current + (target - current) * (1 - Math.exp(-dt / seconds));
}

function rms(values: ArrayLike<number>): number {
  let sum = 0;
  for (let i = 0; i < values.length; i += 1) sum += values[i] * values[i];
  return Math.sqrt(sum / Math.max(1, values.length));
}

/**
 * Moves each driver's cone with its own band of the audio. A frame holds
 * about 23 ms of each band, which is a whole cycle of sub-bass, so a cone
 * can't be drawn at one position: like a camera's shutter, the picture shows
 * where it went over the frame and how long it stayed at each place.
 *
 * Each driver's travel is relative to its own typical level, so a quiet master
 * still moves, but the shape and timing of the motion are the signal's.
 */
export class SpeakerMotion {
  /** Each driver's travel this frame, from its innermost to outermost, in meters. */
  readonly travel = Array.from(
    { length: SPEAKER_DRIVERS },
    () => new THREE.Vector2(),
  );
  /**
   * For each driver, the share of the frame its cone spent at each of
   * `TRAVEL_TAPS` evenly spaced positions across `travel`. Each driver's
   * shares add up to 1.
   */
  readonly dwell = new Float32Array(SPEAKER_DRIVERS * TRAVEL_TAPS);
  /** How hard the subwoofer is pushing the air in front of it, 0 to 1. */
  air = 0;

  /** Travel as a fraction of each driver's limit, -1 to 1. */
  private readonly reach = Array.from(
    { length: SPEAKER_DRIVERS },
    () => new THREE.Vector2(),
  );
  private readonly references = new Float32Array(SPEAKER_DRIVERS);
  private mixReference = 0;
  private readonly signal = new Float32Array(WAVEFORM_SAMPLES);
  private readonly counts = new Float32Array(TRAVEL_TAPS);

  constructor() {
    this.reset();
  }

  reset(): void {
    for (const v of this.reach) v.set(0, 0);
    for (const v of this.travel) v.set(0, 0);
    this.dwell.fill(1 / TRAVEL_TAPS);
    this.references.fill(0);
    this.mixReference = 0;
    this.air = 0;
  }

  update(
    dt: number,
    waveform: Float32Array,
    bandWaves: Float32Array,
    playing: boolean,
  ): void {
    if (playing) {
      const level = rms(waveform);
      this.mixReference = follow(
        this.mixReference,
        level,
        level > this.mixReference ? REFERENCE_RISE : REFERENCE_FALL,
        dt,
      );
    }
    for (let d = 0; d < SPEAKER_DRIVERS; d += 1) {
      if (playing) this.followDriver(d, dt, bandWaves);
      else this.settle(d, dt);
      this.travel[d].copy(this.reach[d]).multiplyScalar(DRIVER_TRAVEL[d]);
    }
    const sub = this.reach[0];
    const push = Math.min(1, (sub.y - sub.x) / 2);
    this.air = follow(
      this.air,
      push,
      push > this.air ? AIR_RISE : AIR_FALL,
      dt,
    );
  }

  private followDriver(d: number, dt: number, bandWaves: Float32Array): void {
    const { signal } = this;
    signal.fill(0);
    for (const band of DRIVER_BANDS[d]) {
      if (band >= DECON_BANDS) continue;
      const offset = band * WAVEFORM_SAMPLES;
      for (let i = 0; i < WAVEFORM_SAMPLES; i += 1) {
        signal[i] += bandWaves[offset + i] ?? 0;
      }
    }
    const level = rms(signal);
    this.references[d] = follow(
      this.references[d],
      level,
      level > this.references[d] ? REFERENCE_RISE : REFERENCE_FALL,
      dt,
    );
    const reference = Math.max(
      this.references[d],
      this.mixReference * REFERENCE_SHARE,
      REFERENCE_FLOOR,
    );
    const scale = 1 / (reference * PEAK_RMS);
    let low = 0;
    let high = 0;
    for (let i = 0; i < WAVEFORM_SAMPLES; i += 1) {
      const at = THREE.MathUtils.clamp(signal[i] * scale, -1, 1);
      signal[i] = at;
      low = Math.min(low, at);
      high = Math.max(high, at);
    }

    // The widest travel shows at once and narrows as the eye lets it go.
    const reach = this.reach[d];
    reach.x = low < reach.x ? low : follow(reach.x, low, TRAVEL_HOLD, dt);
    reach.y = high > reach.y ? high : follow(reach.y, high, TRAVEL_HOLD, dt);

    // Where the cone spent this frame, measured across the travel drawn.
    const { counts } = this;
    counts.fill(0);
    const span = reach.y - reach.x;
    for (let i = 0; i < WAVEFORM_SAMPLES; i += 1) {
      const slot =
        span > 1e-6
          ? Math.min(
              TRAVEL_TAPS - 1,
              Math.max(
                0,
                Math.floor(((signal[i] - reach.x) / span) * TRAVEL_TAPS),
              ),
            )
          : 0;
      counts[slot] += 1 / WAVEFORM_SAMPLES;
    }
    if (span <= 1e-6) counts.fill(1 / TRAVEL_TAPS);
    this.blendDwell(d, counts, DWELL_SECONDS, dt);
  }

  private settle(d: number, dt: number): void {
    const reach = this.reach[d];
    reach.x = follow(reach.x, 0, SETTLE_SECONDS, dt);
    reach.y = follow(reach.y, 0, SETTLE_SECONDS, dt);
  }

  private blendDwell(
    d: number,
    target: Float32Array,
    seconds: number,
    dt: number,
  ): void {
    const base = d * TRAVEL_TAPS;
    let sum = 0;
    for (let k = 0; k < TRAVEL_TAPS; k += 1) {
      const value = follow(this.dwell[base + k], target[k], seconds, dt);
      this.dwell[base + k] = value;
      sum += value;
    }
    for (let k = 0; k < TRAVEL_TAPS; k += 1) {
      this.dwell[base + k] /= sum > 0 ? sum : 1;
    }
  }
}

/** One of the camera's three looks at the speaker. */
interface Look {
  /** Degrees around the speaker from straight in front; + is the viewer's right. */
  yaw: number;
  /** Degrees above the target. */
  pitch: number;
  distance: number;
  target: [number, number, number];
  /** Vertical field of view, in degrees. */
  fov: number;
  /** Blur at twice the focus distance, as a share of the picture's height. */
  aperture: number;
  /** The key light: where it is, its color, and its power. */
  key: [number, number, number];
  keyColor: [number, number, number];
  /** A light from behind that outlines the cabinet: the look's accent. */
  rim: [number, number, number];
  rimColor: [number, number, number];
}

/**
 * The speaker stands on the floor at the origin, its front facing +z. Each
 * look is one light and one accent: warm tungsten on the whole tower, cool
 * steel on the subwoofer up close, and violet light from above, seen from the
 * floor looking up.
 */
export const SPEAKER_LOOKS: readonly Look[] = [
  {
    yaw: -30,
    pitch: 6,
    distance: 2.8,
    target: [0, 0.56, 0.08],
    fov: 30,
    aperture: 0.0035,
    key: [1.3, 2.1, 1.7],
    keyColor: [1.0, 0.68, 0.4].map((c) => c * 58) as [number, number, number],
    rim: [-1.2, 1.6, -1.4],
    rimColor: [0.35, 0.72, 1.0].map((c) => c * 22) as [number, number, number],
  },
  {
    yaw: 17,
    pitch: 7,
    distance: 1.25,
    target: [0, 0.38, 0.2],
    fov: 32,
    aperture: 0.009,
    key: [-0.8, 1.35, 1.2],
    keyColor: [0.62, 0.84, 1.0].map((c) => c * 24) as [number, number, number],
    rim: [1.0, 0.9, -0.6],
    rimColor: [1.0, 0.55, 0.25].map((c) => c * 9) as [number, number, number],
  },
  {
    yaw: 24,
    pitch: -21,
    distance: 1.7,
    target: [0.06, 0.6, 0.12],
    fov: 40,
    aperture: 0.007,
    key: [-0.9, 2.3, 1.1],
    keyColor: [0.7, 0.62, 1.0].map((c) => c * 42) as [number, number, number],
    rim: [1.1, 1.5, -1.0],
    rimColor: [0.8, 0.5, 1.0].map((c) => c * 6) as [number, number, number],
  },
];

/** Seconds the camera takes to settle on a new look, on top of the blend. */
const GLIDE_SECONDS = 0.4;
const DEGREES = Math.PI / 180;

/**
 * Places the camera and lights from the three looks' weights. Every time a
 * look comes back it is seen from the other side, and the camera always
 * drifts a little, so the picture is never quite still.
 */
export class SpeakerCamera {
  readonly position = new THREE.Vector3();
  readonly right = new THREE.Vector3();
  readonly up = new THREE.Vector3();
  readonly forward = new THREE.Vector3();
  /** 1 / tan(half the vertical field of view), focus distance, and aperture. */
  readonly lens = new THREE.Vector3();
  readonly key = new THREE.Vector3();
  readonly keyColor = new THREE.Vector3();
  readonly rim = new THREE.Vector3();
  readonly rimColor = new THREE.Vector3();
  /** Which side each look is seen from: 1, or -1 for its mirror image. */
  readonly sides = [1, 1, 1];

  private readonly shown = [false, false, false];
  private readonly pose = {
    yaw: 0,
    pitch: 0,
    distance: 0,
    fov: 0,
    aperture: 0,
    target: new THREE.Vector3(),
  };
  private fresh = true;
  private drift = 0;
  private readonly aim = new THREE.Vector3();

  reset(): void {
    this.sides.fill(1);
    this.shown.fill(false);
    this.fresh = true;
    this.drift = 0;
  }

  update(dt: number, looks: THREE.Vector3): void {
    const raw = [looks.x, looks.y, looks.z].map((w) => Math.max(0, w));
    const total = raw[0] + raw[1] + raw[2];
    const weights = total > 1e-6 ? raw.map((w) => w / total) : [1, 0, 0];
    // A look that has left comes back from the other side.
    weights.forEach((w, i) => {
      if (w === 0 && this.shown[i]) this.sides[i] = -this.sides[i];
      this.shown[i] = w > 0;
    });

    let yaw = 0;
    let pitch = 0;
    let distance = 0;
    let fov = 0;
    let aperture = 0;
    const target = this.aim.set(0, 0, 0);
    this.key.set(0, 0, 0);
    this.keyColor.set(0, 0, 0);
    this.rim.set(0, 0, 0);
    this.rimColor.set(0, 0, 0);
    SPEAKER_LOOKS.forEach((look, i) => {
      const w = weights[i];
      if (w === 0) return;
      const side = this.sides[i];
      yaw += look.yaw * side * w;
      pitch += look.pitch * w;
      distance += look.distance * w;
      fov += look.fov * w;
      aperture += look.aperture * w;
      target.x += look.target[0] * side * w;
      target.y += look.target[1] * w;
      target.z += look.target[2] * w;
      this.key.x += look.key[0] * side * w;
      this.key.y += look.key[1] * w;
      this.key.z += look.key[2] * w;
      this.rim.x += look.rim[0] * side * w;
      this.rim.y += look.rim[1] * w;
      this.rim.z += look.rim[2] * w;
      this.keyColor.x += look.keyColor[0] * w;
      this.keyColor.y += look.keyColor[1] * w;
      this.keyColor.z += look.keyColor[2] * w;
      this.rimColor.x += look.rimColor[0] * w;
      this.rimColor.y += look.rimColor[1] * w;
      this.rimColor.z += look.rimColor[2] * w;
    });

    const { pose } = this;
    if (this.fresh) {
      Object.assign(pose, { yaw, pitch, distance, fov, aperture });
      pose.target.copy(target);
      this.fresh = false;
    } else {
      const k = 1 - Math.exp(-dt / GLIDE_SECONDS);
      pose.yaw += (yaw - pose.yaw) * k;
      pose.pitch += (pitch - pose.pitch) * k;
      pose.distance += (distance - pose.distance) * k;
      pose.fov += (fov - pose.fov) * k;
      pose.aperture += (aperture - pose.aperture) * k;
      pose.target.lerp(target, k);
    }

    // A slow drift around the speaker, a couple of degrees at most.
    this.drift += dt;
    const turn = (pose.yaw + 2.2 * Math.sin(this.drift * 0.083)) * DEGREES;
    const rise =
      (pose.pitch + 0.9 * Math.sin(this.drift * 0.061 + 1.3)) * DEGREES;
    this.position
      .set(
        Math.sin(turn) * Math.cos(rise),
        Math.sin(rise),
        Math.cos(turn) * Math.cos(rise),
      )
      .multiplyScalar(pose.distance)
      .add(pose.target);
    this.forward.subVectors(pose.target, this.position).normalize();
    this.right.set(0, 1, 0).cross(this.forward).negate().normalize();
    this.up.crossVectors(this.right, this.forward);
    this.lens.set(
      1 / Math.tan((pose.fov * DEGREES) / 2),
      pose.distance,
      pose.aperture,
    );
  }
}
