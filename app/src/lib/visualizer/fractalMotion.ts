/**
 * Moves the Fractal scene: a 3D sculpted fractal world where each musical
 * element acts on its own part of the geometry and light.
 *
 * | Music            | Fractal                                                       |
 * | ---------------- | ------------------------------------------------------------- |
 * | Kick             | Traveling radial light shockwaves propagating outward through |
 * |                  | the 3D folds from the inner sanctum                           |
 * | Sub-bass & bass  | Sustained structural breathing, fold openness, and warm core  |
 * |                  | glow held for as long as the bass note lasts                  |
 * | Snare or clap    | Crisp localized energy arcs snapping along outer facets/edges |
 * | Hats & highs     | Fine metallic/crystalline micro-shimmer on delicate ridges    |
 * | Mids & melody    | Continuous articulation of secondary fold angles and ribs     |
 * | Downbeat         | Measured axial light breath and rhythmic glide cadence        |
 * | Build            | Tightens chambers inward, pulls camera closer, focuses light  |
 * | Drop             | Releases chambers outward with an expanding core wave         |
 * | Breakdown        | Opens into calmer, slower, deeply shadowed geometry           |
 *
 * The fractal stays centered and nothing shakes: the camera only ever glides.
 * All continuous phases are integrated monotonically (never `time * level`).
 */
import * as THREE from "three";
import type { LiveBeatState, ParsedVisualizerFrame } from "./frame";
import { HitHistory, KICK_SLOTS, SNARE_SLOTS, SPENT } from "./hitHistory";
import type { AudioLevels } from "./loudness";
import type { MusicEvents } from "./musicEvents";
import type { MusicState } from "./musicMap";

const RADIANS = Math.PI / 180;
/** Kicks closer than this share a shockwave so rings never blur together. */
const SHOCK_GAP = 0.14;
/** Speed at which kick shockwaves propagate outward in fractal space. */
export const SHOCK_SPEED = 2.4;
/** Starting radius of kick shockwaves at the inner sanctum. */
export const SHOCK_START = 0.14;

export interface FractalLookSpec {
  readonly name: string;
  readonly scale: number;
  readonly offset: readonly [number, number, number];
  readonly rotXY: number;
  readonly rotYZ: number;
  readonly boxFold: number;
  readonly sphereFold: number;
  readonly planeFold: number;
  readonly primitiveMix: number;
  readonly cameraElevation: number;
  readonly cameraDistance: number;
  readonly cameraRoll: number;
  readonly deepColor: readonly [number, number, number];
  readonly midColor: readonly [number, number, number];
  readonly accentColor: readonly [number, number, number];
}

/**
 * Five distinct 3D fractal architectures, each with its own topology,
 * silhouette, camera framing, and restrained palette + single accent.
 */
export const FRACTAL_LOOK_SPECS: readonly FractalLookSpec[] = [
  {
    name: "Obsidian Sanctum",
    scale: 2.18,
    offset: [1.12, 0.94, 0.88],
    rotXY: 0.14,
    rotYZ: 0.18,
    boxFold: 0.08,
    sphereFold: 0.14,
    planeFold: 1.0,
    primitiveMix: 0.0,
    cameraElevation: 18,
    cameraDistance: 3.05,
    cameraRoll: -8,
    deepColor: [0.04, 0.05, 0.08],
    midColor: [1.0, 0.48, 0.1],
    accentColor: [0.35, 0.82, 1.0],
  },
  {
    name: "Apollonian Vault",
    scale: 2.04,
    offset: [0.76, 0.78, 0.74],
    rotXY: 0.24,
    rotYZ: -0.2,
    boxFold: 0.84,
    sphereFold: 0.95,
    planeFold: 0.25,
    primitiveMix: 0.85,
    cameraElevation: 12,
    cameraDistance: 2.95,
    cameraRoll: 11,
    deepColor: [0.03, 0.05, 0.11],
    midColor: [0.08, 0.76, 0.92],
    accentColor: [1.0, 0.36, 0.48],
  },
  {
    name: "Crystalline Octahedron",
    scale: 2.24,
    offset: [1.26, 0.66, 1.06],
    rotXY: 0.44,
    rotYZ: 0.32,
    boxFold: 0.14,
    sphereFold: 0.32,
    planeFold: 1.0,
    primitiveMix: 0.5,
    cameraElevation: 28,
    cameraDistance: 3.15,
    cameraRoll: -15,
    deepColor: [0.06, 0.03, 0.09],
    midColor: [0.62, 0.24, 1.0],
    accentColor: [1.0, 0.86, 0.45],
  },
  {
    name: "Toroidal Spire",
    scale: 1.98,
    offset: [0.96, 1.16, 0.64],
    rotXY: 0.66,
    rotYZ: -0.42,
    boxFold: 0.52,
    sphereFold: 0.66,
    planeFold: 0.48,
    primitiveMix: 1.0,
    cameraElevation: 22,
    cameraDistance: 2.9,
    cameraRoll: 16,
    deepColor: [0.02, 0.07, 0.06],
    midColor: [0.1, 0.85, 0.56],
    accentColor: [1.0, 0.64, 0.32],
  },
  {
    name: "Monolith Crucible",
    scale: 2.3,
    offset: [1.34, 0.54, 1.12],
    rotXY: 0.1,
    rotYZ: 0.54,
    boxFold: 0.74,
    sphereFold: 0.22,
    planeFold: 0.82,
    primitiveMix: 0.18,
    cameraElevation: 15,
    cameraDistance: 3.1,
    cameraRoll: -12,
    deepColor: [0.07, 0.03, 0.04],
    midColor: [0.98, 0.18, 0.3],
    accentColor: [0.68, 0.88, 1.0],
  },
];

export const FRACTAL_LOOKS = FRACTAL_LOOK_SPECS.length;

function clamp01(v: number): number {
  return v > 0 ? Math.min(1, v) : 0;
}

function lerp(a: number, b: number, t: number): number {
  return a + (b - a) * t;
}

function ease(from: number, to: number, seconds: number, dt: number): number {
  return from + (to - from) * (1 - Math.exp(-dt / seconds));
}

/**
 * Pure TypeScript motion and morphing controller for Fractal (no WebGL).
 * Precomputes per-hit curves, morphed SDF parameters, camera basis, and
 * palette colors once per frame so the raymarch shader stays fast and branchless.
 */
export class FractalMotion {
  readonly hits: HitHistory;
  /** Age, strength, and seed of the last drop. */
  readonly drop = new THREE.Vector3(SPENT, 0, 0);
  /** Per kick: radial front, brightness (0 when spent), width, youth. */
  readonly shocks = Array.from(
    { length: KICK_SLOTS },
    () => new THREE.Vector4(),
  );
  /** Per snare: seed, outward sweep, brightness (0 when spent). */
  readonly arcs = Array.from(
    { length: SNARE_SLOTS },
    () => new THREE.Vector3(),
  );

  // Musical envelopes
  bassSwell = 0;
  bassPitch = 0.4;
  midArticulation = 0;
  melodyShift = 0;
  highShimmer = 0;
  fluxEnergy = 0;
  downbeatPulse = 0;
  downbeatAge = SPENT;
  tension = 0;
  drive = 0;
  /** Negative as a build tightens the fractal, positive when a drop opens it. */
  chamberOpen = 0;

  // Monotonically integrated phases (never `time * level`)
  orbitAngle = 0;
  depthFlow = 0;
  foldDrift = 0;
  bassPhase = 0;

  // Morphed 3D fractal geometry parameters
  foldScale = FRACTAL_LOOK_SPECS[0].scale;
  readonly foldOffset = new THREE.Vector3(...FRACTAL_LOOK_SPECS[0].offset);
  readonly foldAngles = new THREE.Vector2(
    FRACTAL_LOOK_SPECS[0].rotXY,
    FRACTAL_LOOK_SPECS[0].rotYZ,
  );
  /** x: boxFold, y: sphereFold, z: planeFold, w: primitiveMix */
  readonly shapeWeights = new THREE.Vector4(
    FRACTAL_LOOK_SPECS[0].boxFold,
    FRACTAL_LOOK_SPECS[0].sphereFold,
    FRACTAL_LOOK_SPECS[0].planeFold,
    FRACTAL_LOOK_SPECS[0].primitiveMix,
  );

  // Cohesive palette (deep mineral + primary core light + single accent)
  readonly deepColor = new THREE.Color(...FRACTAL_LOOK_SPECS[0].deepColor);
  readonly midColor = new THREE.Color(...FRACTAL_LOOK_SPECS[0].midColor);
  readonly accentColor = new THREE.Color(...FRACTAL_LOOK_SPECS[0].accentColor);

  // Smoothly gliding camera basis centered on the origin (zero shake)
  readonly camPos = new THREE.Vector3(
    0,
    0,
    FRACTAL_LOOK_SPECS[0].cameraDistance,
  );
  readonly camRight = new THREE.Vector3(1, 0, 0);
  readonly camUp = new THREE.Vector3(0, 1, 0);
  readonly camForward = new THREE.Vector3(0, 0, -1);
  zoom = 1;

  private time = 0;
  private sinceShock = SPENT;
  private readonly shocked = Array.from({ length: KICK_SLOTS }, () => false);
  private readonly lean = {
    elevation: 0,
    roll: 0,
    rotXY: 0,
    rotYZ: 0,
    scaleBias: 0,
  };
  private readonly leanTarget = {
    elevation: 0,
    roll: 0,
    rotXY: 0,
    rotYZ: 0,
    scaleBias: 0,
  };
  private readonly worldUp = new THREE.Vector3(0, 1, 0);
  private readonly rawUp = new THREE.Vector3();

  constructor(private readonly random: () => number = Math.random) {
    this.hits = new HitHistory(random);
  }

  reset(): void {
    this.hits.reset();
    this.drop.set(SPENT, 0, 0);
    this.bassSwell = 0;
    this.midArticulation = 0;
    this.melodyShift = 0;
    this.highShimmer = 0;
    this.fluxEnergy = 0;
    this.downbeatPulse = 0;
    this.downbeatAge = SPENT;
    this.tension = 0;
    this.drive = 0;
    this.chamberOpen = 0;
    this.sinceShock = SPENT;
    this.shocked.fill(false);
    this.zoom = 1;
    this.publish();
  }

  /** Picks a subtle new framing and geometric variation when returning to a look. */
  reseed(): void {
    const spread = (amount: number) => (this.random() * 2 - 1) * amount;
    this.leanTarget.elevation = spread(8);
    this.leanTarget.roll = spread(14);
    this.leanTarget.rotXY = spread(0.11);
    this.leanTarget.rotYZ = spread(0.11);
    this.leanTarget.scaleBias = spread(0.05);
  }

  /**
   * Advances all musical reactions, morphs look geometry, and updates camera.
   * Returns true when a kick stored a new waveform.
   */
  update(
    dtSec: number,
    events: MusicEvents,
    beat: LiveBeatState,
    levels: AudioLevels,
    frame: ParsedVisualizerFrame,
    music: MusicState | null,
    currentLook: number,
    nextLook: number,
    lookBlend: number,
  ): boolean {
    const dt = Math.min(0.1, Math.max(0, Number.isFinite(dtSec) ? dtSec : 0));
    if (dt === 0) return false;
    this.time += dt;

    const playing = frame.playing;
    const stored = this.hits.update(dt, events, frame.waveform);

    this.sinceShock += dt;
    if (stored) {
      const slot = this.hits.kicks.findIndex(({ x: age }) => age === 0);
      if (slot >= 0) {
        this.shocked[slot] = this.sinceShock >= SHOCK_GAP;
        if (this.shocked[slot]) this.sinceShock = 0;
      }
    }

    if (events.drop > 0) {
      this.drop.z = this.random() * 100;
      this.reseed();
    }
    this.drop.x = Math.min(60, events.dropAge);
    this.drop.y = playing
      ? events.dropStrength
      : ease(this.drop.y, 0, 0.25, dt);

    // Downbeat cadence breath
    this.downbeatAge = Math.min(SPENT, this.downbeatAge + dt);
    if (playing && events.downbeat) {
      this.downbeatAge = 0;
      this.downbeatPulse = 0.45 + events.drive * 0.55;
    }
    this.downbeatPulse *= Math.exp(-dt / 0.46);

    // Sustained bass & sub-bass breathing (holds as long as the bass note lasts)
    const rawBass = playing
      ? clamp01(
          (levels.subBass * 0.6 + levels.bass * 0.4) *
            (0.35 + events.drive * 0.65) +
            (music?.bass ?? 0) * 0.22,
        )
      : 0;
    this.bassSwell = ease(
      this.bassSwell,
      rawBass,
      rawBass > this.bassSwell ? 0.035 : 0.19,
      dt,
    );
    this.bassPitch = ease(this.bassPitch, events.bassPitch, 0.09, dt);

    // Mids, vocals, melodic instruments, and spectral flux
    const rawMids = playing
      ? clamp01(
          levels.mids * 0.55 +
            (music?.vocal ?? 0) * 0.3 +
            (music?.other ?? 0) * 0.28 +
            levels.lowMids * 0.15,
        )
      : 0;
    this.midArticulation = ease(
      this.midArticulation,
      rawMids,
      rawMids > this.midArticulation ? 0.07 : 0.24,
      dt,
    );

    const rawMelody = playing
      ? clamp01(
          levels.brightness * 0.55 +
            (music?.vocal ?? 0) * 0.35 +
            (music?.other ?? 0) * 0.2,
        )
      : 0;
    this.melodyShift = ease(this.melodyShift, rawMelody, 0.22, dt);

    // Highs & hi-hat shimmer
    const rawHighs = playing
      ? clamp01(levels.highs * 0.65 + levels.hiHat * 0.55)
      : 0;
    this.highShimmer = ease(
      this.highShimmer,
      rawHighs,
      rawHighs > this.highShimmer ? 0.025 : 0.12,
      dt,
    );

    const rawFlux = playing ? clamp01(levels.onset) : 0;
    this.fluxEnergy = ease(
      this.fluxEnergy,
      rawFlux,
      rawFlux > this.fluxEnergy ? 0.04 : 0.16,
      dt,
    );

    // Builds, drops, and breakdowns
    const targetTension = playing ? clamp01(events.tension) : 0;
    this.tension = ease(
      this.tension,
      targetTension,
      targetTension > this.tension ? 0.32 : 0.08,
      dt,
    );
    const targetDrive = playing ? clamp01(events.drive) : 0;
    this.drive = ease(
      this.drive,
      targetDrive,
      targetDrive > this.drive ? 0.22 : 0.5,
      dt,
    );

    // Drop release wave opens the chambers cleanly after a build tightens them
    const dropRelease =
      this.drop.y *
      Math.exp(-this.drop.x / 1.8) *
      (1 - Math.exp(-this.drop.x / 0.08));
    const targetOpen =
      dropRelease * 0.85 - this.tension * 0.65 + (1 - this.drive) * 0.16;
    this.chamberOpen = ease(
      this.chamberOpen,
      targetOpen,
      this.drop.x < 0.6 ? 0.08 : 0.3,
      dt,
    );

    // Monotonic phase integrations (always positive rate, never reverse)
    const barPace =
      playing && beat.barSeconds !== null && beat.barSeconds > 0
        ? 2 / beat.barSeconds
        : 1;
    const orbitRate =
      0.065 +
      this.drive * 0.085 +
      this.downbeatPulse * 0.09 +
      this.tension * 0.14;
    this.orbitAngle +=
      dt * orbitRate * (playing ? 0.65 + 0.35 * barPace : 0.45);

    const flowRate =
      0.16 +
      this.drive * 0.34 +
      this.bassSwell * 0.28 +
      this.tension * 0.72 +
      dropRelease * 0.45;
    this.depthFlow += dt * flowRate;

    const driftRate =
      0.1 + this.midArticulation * 0.42 + this.fluxEnergy * 0.28;
    this.foldDrift += dt * driftRate;

    this.bassPhase += dt * (3.5 + this.bassPitch * 6.5);

    // Smooth variation lean
    const leanBlend = 1 - Math.exp(-dt / 1.4);
    this.lean.elevation +=
      (this.leanTarget.elevation - this.lean.elevation) * leanBlend;
    this.lean.roll += (this.leanTarget.roll - this.lean.roll) * leanBlend;
    this.lean.rotXY += (this.leanTarget.rotXY - this.lean.rotXY) * leanBlend;
    this.lean.rotYZ += (this.leanTarget.rotYZ - this.lean.rotYZ) * leanBlend;
    this.lean.scaleBias +=
      (this.leanTarget.scaleBias - this.lean.scaleBias) * leanBlend;

    // Morph geometry, palette, and camera smoothly between look A and look B
    this.morphLook(dt, currentLook, nextLook, clamp01(lookBlend), dropRelease);
    this.publish();
    return stored;
  }

  private morphLook(
    dt: number,
    currentLook: number,
    nextLook: number,
    blend: number,
    dropRelease: number,
  ): void {
    const a =
      FRACTAL_LOOK_SPECS[
        ((Math.floor(currentLook) % FRACTAL_LOOKS) + FRACTAL_LOOKS) %
          FRACTAL_LOOKS
      ];
    const b =
      FRACTAL_LOOK_SPECS[
        ((Math.floor(nextLook) % FRACTAL_LOOKS) + FRACTAL_LOOKS) % FRACTAL_LOOKS
      ];

    // Smooth morphing of architectural fold parameters
    const baseScale = lerp(a.scale, b.scale, blend) + this.lean.scaleBias;
    // Builds tighten scale upward; bass breathes and drops open chambers
    this.foldScale = THREE.MathUtils.clamp(
      baseScale +
        this.tension * 0.16 -
        this.bassSwell * 0.085 -
        Math.max(0, this.chamberOpen) * 0.09,
      1.78,
      2.55,
    );

    const bassBreath =
      this.bassSwell * (0.055 + 0.018 * Math.sin(this.bassPhase));
    const chamberExpand = this.chamberOpen * 0.1;
    this.foldOffset.set(
      lerp(a.offset[0], b.offset[0], blend) + bassBreath + chamberExpand,
      lerp(a.offset[1], b.offset[1], blend) +
        Math.sin(this.foldDrift * 0.7) * 0.04 * this.midArticulation +
        bassBreath * 0.6,
      lerp(a.offset[2], b.offset[2], blend) +
        Math.cos(this.foldDrift * 0.55) * 0.04 * this.midArticulation -
        this.tension * 0.08,
    );

    // Mids and flux continuously articulate the secondary fold angles
    const midXY =
      Math.sin(this.foldDrift) * (0.04 + this.midArticulation * 0.14) +
      this.fluxEnergy * 0.05;
    const midYZ =
      Math.cos(this.foldDrift * 0.83) * (0.04 + this.midArticulation * 0.14) -
      this.bassSwell * 0.05;
    this.foldAngles.set(
      lerp(a.rotXY, b.rotXY, blend) + this.lean.rotXY + midXY,
      lerp(a.rotYZ, b.rotYZ, blend) + this.lean.rotYZ + midYZ,
    );

    this.shapeWeights.set(
      lerp(a.boxFold, b.boxFold, blend),
      lerp(a.sphereFold, b.sphereFold, blend),
      lerp(a.planeFold, b.planeFold, blend),
      lerp(a.primitiveMix, b.primitiveMix, blend),
    );

    // Cohesive look palette with subtle melodic temperature shift
    this.deepColor.setRGB(
      lerp(a.deepColor[0], b.deepColor[0], blend),
      lerp(a.deepColor[1], b.deepColor[1], blend),
      lerp(a.deepColor[2], b.deepColor[2], blend),
    );
    this.midColor.setRGB(
      lerp(a.midColor[0], b.midColor[0], blend),
      lerp(a.midColor[1], b.midColor[1], blend),
      lerp(a.midColor[2], b.midColor[2], blend),
    );
    this.accentColor.setRGB(
      lerp(a.accentColor[0], b.accentColor[0], blend),
      lerp(a.accentColor[1], b.accentColor[1], blend),
      lerp(a.accentColor[2], b.accentColor[2], blend),
    );

    // Smooth camera glide: pull closer during a build, glide back on drop release
    const targetZoom = 1 + this.tension * 0.24 - dropRelease * 0.16;
    this.zoom = ease(
      this.zoom,
      targetZoom,
      this.drop.x < 0.7 ? 0.16 : 0.45,
      dt,
    );

    const baseDist = lerp(a.cameraDistance, b.cameraDistance, blend);
    const dist = baseDist / Math.max(0.75, this.zoom);
    const elevDeg =
      lerp(a.cameraElevation, b.cameraElevation, blend) +
      this.lean.elevation +
      Math.sin(this.time * 0.14) * 4.5;
    const elevation = THREE.MathUtils.clamp(elevDeg, -38, 48) * RADIANS;
    const roll =
      (lerp(a.cameraRoll, b.cameraRoll, blend) +
        this.lean.roll +
        Math.sin(this.time * 0.09) * 4.0) *
      RADIANS;

    const az = this.orbitAngle;
    const cosEl = Math.cos(elevation);
    this.camPos.set(
      Math.cos(az) * cosEl * dist,
      Math.sin(elevation) * dist,
      Math.sin(az) * cosEl * dist,
    );
    this.camForward.copy(this.camPos).negate().normalize();
    this.camRight.crossVectors(this.camForward, this.worldUp).normalize();
    this.rawUp.crossVectors(this.camRight, this.camForward).normalize();

    const cr = Math.cos(roll);
    const sr = Math.sin(roll);
    const rx = this.camRight.x;
    const ry = this.camRight.y;
    const rz = this.camRight.z;
    const ux = this.rawUp.x;
    const uy = this.rawUp.y;
    const uz = this.rawUp.z;
    this.camRight
      .set(rx * cr + ux * sr, ry * cr + uy * sr, rz * cr + uz * sr)
      .normalize();
    this.camUp
      .set(ux * cr - rx * sr, uy * cr - ry * sr, uz * cr - rz * sr)
      .normalize();
  }

  private publish(): void {
    this.hits.kicks.forEach(({ x: age, y: strength }, i) => {
      const fade = 1 - THREE.MathUtils.smoothstep(age, 0.95, 1.35);
      const brightness =
        this.shocked[i] && age < 1.35
          ? strength * Math.exp(-age * 2.35) * fade
          : 0;
      this.shocks[i].set(
        SHOCK_START + age * SHOCK_SPEED,
        brightness,
        0.15 + age * 0.22,
        Math.exp(-age * 4.5),
      );
    });

    this.hits.snares.forEach(({ x: age, y: strength, z: seed }, i) => {
      const brightness = age > 0.85 ? 0 : strength * Math.exp(-age * 6.5);
      this.arcs[i].set(seed, 1 - Math.exp(-age * 4.5), brightness);
    });
  }
}
