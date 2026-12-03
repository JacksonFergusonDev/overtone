import * as THREE from "three";
import { GPUComputationRenderer } from "three/examples/jsm/misc/GPUComputationRenderer.js";
import type { SectionKind } from "../types";
import {
  FOURIER_PARTIALS,
  PARTIAL_FLOATS,
  type LiveBeatState,
  type ParsedVisualizerFrame,
} from "./frame";
import type { SceneContext, VisualizerSceneModule } from "./scene";

/** 384 x 384 = 147,456 silica sand grains simulated on the GPU. */
const SIZE = 384;
/** World-space half-width of the anodized metal plate. */
const PLATE_HALF_SIZE = 3.2;
/** Slightly oversized quad so the plate shader can render a soft contact shadow. */
const PLATE_QUAD_SCALE = 1.16;
/** Simulated seconds run before the first rendered frame so the figure opens crystallized. */
const PREWARM_SECONDS = 2.6;
const PREWARM_STEP = 1 / 30;
/** Default crossfade time between resonant modes, in seconds. */
export const DEFAULT_MODE_TRANSITION_SEC = 0.7;
/** Default fallback interval (seconds) when beat bar numbers are not advancing. */
export const DEFAULT_FALLBACK_HOLD_SEC = 5.0;

/**
 * Standing-wave eigenmode `(m, n, sign)` for the Chladni plate.
 *
 * - Square look (`variants.x`): `cos(n*pi*u)*cos(m*pi*v) + sign*cos(m*pi*u)*cos(n*pi*v)`
 * - Circular look (`variants.y`): radial/angular mode using `m` nodal diameters and `n` radial order
 * - Superposition look (`variants.z`): interference between a low-order and high-order mode
 */
export interface ChladniMode {
  readonly m: number;
  readonly n: number;
  readonly sign: 1 | -1;
}

/**
 * Curated bank of resonant Chladni modes ordered from sparse, low-frequency
 * figures to dense, intricate high-frequency crystalline patterns.
 * Every entry has `m !== n` so anti-symmetric (`sign = -1`) modes never cancel out.
 */
export const CHLADNI_MODE_BANK: readonly ChladniMode[] = [
  { m: 1, n: 2, sign: -1 }, // 5  - crisp diagonal cross
  { m: 1, n: 3, sign: 1 }, // 10 - central diamond ring
  { m: 1, n: 3, sign: -1 }, // 10 - 8-spoke star
  { m: 2, n: 3, sign: 1 }, // 13 - four-petal rosette
  { m: 2, n: 3, sign: -1 }, // 13 - interlocking loops
  { m: 2, n: 4, sign: 1 }, // 20 - nested concentric square
  { m: 1, n: 4, sign: -1 }, // 17 - broad lattice cross
  { m: 3, n: 4, sign: 1 }, // 25 - woven floral frame
  { m: 2, n: 5, sign: -1 }, // 29 - flared star web
  { m: 3, n: 5, sign: 1 }, // 34 - classic Chladni mandala
  { m: 3, n: 5, sign: -1 }, // 34 - diagonal filigree
  { m: 3, n: 6, sign: 1 }, // 45 - dense symmetric mosaic
  { m: 4, n: 5, sign: -1 }, // 41 - geometric labyrinth
  { m: 4, n: 7, sign: 1 }, // 65 - intricate crystalline grid
  { m: 5, n: 7, sign: -1 }, // 74 - high-order lace
  { m: 5, n: 8, sign: 1 }, // 89 - fine harmonic lattice
];

/** Subset indices for dual-mode superposition (low bass-driven vs high mid-driven). */
const LOW_MODE_MAX_INDEX = 5;
const HIGH_MODE_MIN_INDEX = 8;

function clamp01(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.max(0, Math.min(1, value));
}

function smoothstep01(t: number): number {
  const x = clamp01(t);
  return x * x * (3 - 2 * x);
}

export function modesEqual(a: ChladniMode, b: ChladniMode): boolean {
  return a.m === b.m && a.n === b.n && a.sign === b.sign;
}

/**
 * Extracts a normalized spectral harmonic complexity signal in `[0, 1]` from
 * the frame's dominant Fourier partials (`[cycles, amp, phase]` triplets).
 */
export function computePartialComplexity(partials: Float32Array): {
  complexity: number;
  dominantCycles: number;
  totalAmplitude: number;
} {
  let weightedCycles = 0;
  let totalAmp = 0;
  let dominantAmp = 0;
  let dominantCycles = 0;

  const count = Math.min(
    FOURIER_PARTIALS,
    Math.floor(partials.length / PARTIAL_FLOATS),
  );
  for (let i = 0; i < count; i += 1) {
    const base = i * PARTIAL_FLOATS;
    const cycles = partials[base];
    const amp = partials[base + 1];
    if (!Number.isFinite(cycles) || !Number.isFinite(amp) || amp <= 0) {
      continue;
    }
    const safeCycles = Math.max(0, cycles);
    weightedCycles += safeCycles * amp;
    totalAmp += amp;
    if (amp > dominantAmp) {
      dominantAmp = amp;
      dominantCycles = safeCycles;
    }
  }

  if (totalAmp <= 1e-5) {
    return { complexity: 0.5, dominantCycles: 0, totalAmplitude: 0 };
  }

  const avgCycles = weightedCycles / totalAmp;
  // Typical dominant partial cycles in Overtone span ~1..18 cycles per window.
  const complexity = clamp01((avgCycles - 1) / 14);
  return { complexity, dominantCycles, totalAmplitude: totalAmp };
}

/** Section-based complexity offset and preferred bar hold duration (2 to 4 bars). */
function sectionProfile(kind: SectionKind | undefined): {
  indexOffset: number;
  holdBars: number;
} {
  switch (kind) {
    case "intro":
      return { indexOffset: -3, holdBars: 4 };
    case "outro":
      return { indexOffset: -3, holdBars: 4 };
    case "breakdown":
      return { indexOffset: -2, holdBars: 4 };
    case "verse":
      return { indexOffset: 0, holdBars: 4 };
    case "buildup":
      return { indexOffset: 2, holdBars: 2 };
    case "drop":
      return { indexOffset: 3, holdBars: 2 };
    default:
      return { indexOffset: 0, holdBars: 4 };
  }
}

/**
 * Selects a Chladni mode index from `CHLADNI_MODE_BANK` using spectral centroid,
 * dominant Fourier partials, active musical section, and bar number.
 */
export function selectChladniModeIndex(
  frame: ParsedVisualizerFrame,
  beat: LiveBeatState,
  currentIndex = -1,
): number {
  const bankLen = CHLADNI_MODE_BANK.length;
  const centroid = clamp01(frame.centroid);
  const {
    complexity: partialComplexity,
    dominantCycles,
    totalAmplitude,
  } = computePartialComplexity(frame.partials);

  // Blend centroid with partial complexity when partials carry real energy.
  const partialWeight = totalAmplitude > 0.02 ? 0.35 : 0;
  const spectral =
    centroid * (1 - partialWeight) + partialComplexity * partialWeight;

  const { indexOffset } = sectionProfile(beat.section?.kind);

  // Subtle deterministic variation from bar number and dominant partial parity
  // so sustained passages with constant timbre still evolve across neighboring figures.
  const barNudge = ((Math.max(0, Math.floor(beat.barNumber)) % 3) - 1) | 0;
  const parityNudge =
    totalAmplitude > 0.02 ? (Math.round(dominantCycles) % 2 === 0 ? 0 : 1) : 0;

  const rawIndex = Math.round(
    spectral * (bankLen - 1) +
      indexOffset +
      barNudge * 0.75 +
      parityNudge * 0.5,
  );
  let idx = Math.max(0, Math.min(bankLen - 1, rawIndex));

  // Ensure a transition always moves to a visibly distinct figure.
  if (idx === currentIndex && bankLen > 1) {
    const dir = (Math.floor(beat.barNumber) & 1) === 0 ? 1 : -1;
    const candidate = idx + dir;
    idx = candidate >= 0 && candidate < bankLen ? candidate : idx - dir;
  }

  return idx;
}

export function selectChladniMode(
  frame: ParsedVisualizerFrame,
  beat: LiveBeatState,
  currentMode?: ChladniMode,
): ChladniMode {
  const currentIndex = currentMode
    ? CHLADNI_MODE_BANK.findIndex((mode) => modesEqual(mode, currentMode))
    : -1;
  return CHLADNI_MODE_BANK[selectChladniModeIndex(frame, beat, currentIndex)];
}

/**
 * Picks a paired low-order (bass-driven) and high-order (mid-driven) mode
 * for the dual-mode interference look (`variants.z`).
 */
export function selectSuperpositionModes(
  frame: ParsedVisualizerFrame,
  beat: LiveBeatState,
): { low: ChladniMode; high: ChladniMode } {
  const bassSignal = clamp01(frame.subBass * 0.55 + frame.bass * 0.45);
  const midSignal = clamp01(frame.mids * 0.65 + frame.centroid * 0.35);
  const barStep = Math.max(0, Math.floor(beat.barNumber / 2));

  const lowSpan = LOW_MODE_MAX_INDEX + 1;
  const lowIndex =
    (Math.round(bassSignal * (lowSpan - 1)) + (barStep % 2)) % lowSpan;

  const highSpan = CHLADNI_MODE_BANK.length - HIGH_MODE_MIN_INDEX;
  const highIndex =
    HIGH_MODE_MIN_INDEX +
    ((Math.round(midSignal * (highSpan - 1)) + (barStep % 3)) % highSpan);

  return {
    low: CHLADNI_MODE_BANK[lowIndex],
    high: CHLADNI_MODE_BANK[highIndex],
  };
}

export interface ChladniModeSnapshot {
  readonly prevMode: ChladniMode;
  readonly targetMode: ChladniMode;
  /** Smoothstepped crossfade weight in `[0, 1]` from `prevMode` to `targetMode`. */
  readonly blend: number;
  /** Low-order mode for superposition look (`variants.z`). */
  readonly lowMode: ChladniMode;
  /** High-order mode for superposition look (`variants.z`). */
  readonly highMode: ChladniMode;
  readonly transitioning: boolean;
}

export interface ChladniModeTrackerOptions {
  /** Crossfade duration between modes in seconds (default 0.7). */
  transitionDurationSec?: number;
  /** Fallback interval in seconds when `beat.barNumber` does not advance (default 5.0). */
  fallbackHoldSec?: number;
  /** Initial mode index in `CHLADNI_MODE_BANK` (default 3: classic 4-petal rosette). */
  initialIndex?: number;
}

/**
 * Stateful mode controller that holds each Chladni eigenmode for 2 to 4 bars
 * (or a ~5 s fallback timer when beat structure is absent) and smoothly
 * crossfades into the next figure over ~0.7 s.
 */
export class ChladniModeTracker {
  private readonly transitionDuration: number;
  private readonly fallbackHoldSec: number;
  private currentIndex: number;
  private prevMode: ChladniMode;
  private targetMode: ChladniMode;
  private lowMode: ChladniMode;
  private highMode: ChladniMode;
  private transitionElapsed: number;
  private holdStartBar: number | null = null;
  private lastBarNumber: number | null = null;
  private lastSectionKind: SectionKind | null = null;
  private fallbackTimer = 0;
  private fallbackSteps = 0;
  private barAdvancing = false;

  constructor(options: ChladniModeTrackerOptions = {}) {
    this.transitionDuration = Math.max(
      0.05,
      options.transitionDurationSec ?? DEFAULT_MODE_TRANSITION_SEC,
    );
    this.fallbackHoldSec = Math.max(
      1.0,
      options.fallbackHoldSec ?? DEFAULT_FALLBACK_HOLD_SEC,
    );
    const initial = Math.max(
      0,
      Math.min(CHLADNI_MODE_BANK.length - 1, options.initialIndex ?? 3),
    );
    this.currentIndex = initial;
    this.prevMode = CHLADNI_MODE_BANK[initial];
    this.targetMode = CHLADNI_MODE_BANK[initial];
    this.lowMode = CHLADNI_MODE_BANK[1];
    this.highMode = CHLADNI_MODE_BANK[10];
    this.transitionElapsed = this.transitionDuration;
  }

  getSnapshot(): ChladniModeSnapshot {
    const raw = clamp01(this.transitionElapsed / this.transitionDuration);
    return {
      prevMode: this.prevMode,
      targetMode: this.targetMode,
      blend: smoothstep01(raw),
      lowMode: this.lowMode,
      highMode: this.highMode,
      transitioning: raw < 1,
    };
  }

  private beginTransition(
    nextIndex: number,
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
  ): void {
    const clamped = Math.max(
      0,
      Math.min(CHLADNI_MODE_BANK.length - 1, nextIndex),
    );
    const nextMode = CHLADNI_MODE_BANK[clamped];
    if (modesEqual(nextMode, this.targetMode)) return;
    this.prevMode = this.targetMode;
    this.targetMode = nextMode;
    this.currentIndex = clamped;
    this.transitionElapsed = 0;
    const superModes = selectSuperpositionModes(frame, beat);
    this.lowMode = superModes.low;
    this.highMode = superModes.high;
  }

  update(
    dt: number,
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
  ): ChladniModeSnapshot {
    const safeDt = Number.isFinite(dt) && dt > 0 ? Math.min(dt, 0.25) : 0;

    // Always let an in-flight crossfade finish smoothly, even if playback pauses.
    if (this.transitionElapsed < this.transitionDuration) {
      this.transitionElapsed = Math.min(
        this.transitionDuration,
        this.transitionElapsed + safeDt,
      );
    }

    if (!frame.playing) {
      return this.getSnapshot();
    }

    const bar = Number.isFinite(beat.barNumber)
      ? Math.max(1, Math.floor(beat.barNumber))
      : 1;
    const sectionKind = beat.section?.kind ?? null;
    const { holdBars } = sectionProfile(sectionKind ?? undefined);

    if (this.holdStartBar === null || this.lastBarNumber === null) {
      this.holdStartBar = bar;
      this.lastBarNumber = bar;
      this.lastSectionKind = sectionKind;
      this.fallbackTimer = 0;
      const superModes = selectSuperpositionModes(frame, beat);
      this.lowMode = superModes.low;
      this.highMode = superModes.high;
      return this.getSnapshot();
    }

    let shouldTransition = false;

    // Detect seeks backwards or track switches where bar number jumps down.
    if (bar < this.lastBarNumber) {
      this.holdStartBar = bar;
      this.lastBarNumber = bar;
      this.fallbackTimer = 0;
      this.barAdvancing = false;
    } else if (bar > this.lastBarNumber) {
      this.barAdvancing = true;
      this.lastBarNumber = bar;
      this.fallbackTimer = 0;
      if (bar - this.holdStartBar >= holdBars) {
        shouldTransition = true;
        this.holdStartBar = bar;
      }
    } else {
      // Bar number did not advance this frame: accumulate fallback timer.
      this.fallbackTimer += safeDt;
      // If we haven't seen bars advance (or a track has no beat structure),
      // switch every ~5s. If bars were advancing previously, only fall back
      // after a generous pause in bar updates (e.g. beatless outro).
      const threshold = this.barAdvancing
        ? this.fallbackHoldSec * 1.4
        : this.fallbackHoldSec;
      if (this.fallbackTimer >= threshold) {
        shouldTransition = true;
        this.fallbackTimer = 0;
        this.fallbackSteps += 1;
        this.barAdvancing = false;
      }
    }

    // Immediate musical transition when entering a new structural section.
    if (sectionKind !== null && sectionKind !== this.lastSectionKind) {
      shouldTransition = true;
      this.holdStartBar = bar;
      this.fallbackTimer = 0;
    }
    this.lastSectionKind = sectionKind;

    if (shouldTransition) {
      // In fallback mode (barNumber stuck at 1), feed a synthetic advancing bar
      // number so mode selection still varies across sustained passages.
      const effectiveBeat: LiveBeatState = this.barAdvancing
        ? beat
        : { ...beat, barNumber: bar + this.fallbackSteps };
      const nextIndex = selectChladniModeIndex(
        frame,
        effectiveBeat,
        this.currentIndex,
      );
      this.beginTransition(nextIndex, frame, effectiveBeat);
    }

    return this.getSnapshot();
  }
}

const chladniFieldGlsl = /* glsl */ `
  const float PI = 3.141592653589793;

  // Square free-edge plate eigenmode on p in [-1, 1]^2 (mapped to u, v in [0, 1]).
  float chladniSquare(vec2 p, vec3 mode) {
    vec2 u = p * 0.5 + 0.5;
    float m = mode.x;
    float n = mode.y;
    float s = mode.z;
    return 0.5 * (
      cos(n * PI * u.x) * cos(m * PI * u.y) +
      s * cos(m * PI * u.x) * cos(n * PI * u.y)
    );
  }

  // Circular free-edge plate radial/angular eigenmode on |p| <= 1.
  // Both sign branches place an antinode at r = 1 so sand settles inside the rim.
  float chladniCircle(vec2 p, vec3 mode) {
    float r = length(p);
    float theta = atan(p.y, p.x);
    float m = mode.x;
    float n = max(mode.y, 1.0);
    float s = mode.z;
    // Softly attenuate angular derivative right at the center driver bolt.
    float centerFade = smoothstep(0.0, 0.06, r);
    float radial = s > 0.0
      ? sin((n - 0.5) * PI * r)
      : cos(n * PI * r);
    return cos(m * theta) * radial * mix(1.0, centerFade, step(0.5, m));
  }

  float evaluateChladni(
    vec2 p,
    vec3 prevMode,
    vec3 targetMode,
    float modeBlend,
    vec3 lowMode,
    vec3 highMode,
    float superMix,
    vec3 variants
  ) {
    float fSquare = mix(
      chladniSquare(p, prevMode),
      chladniSquare(p, targetMode),
      modeBlend
    );
    float fCircle = mix(
      chladniCircle(p, prevMode),
      chladniCircle(p, targetMode),
      modeBlend
    );
    float fSuper = mix(
      chladniSquare(p, lowMode),
      chladniSquare(p, highMode),
      superMix
    );
    float wSum = max(variants.x + variants.y + variants.z, 0.001);
    return (fSquare * variants.x + fCircle * variants.y + fSuper * variants.z) / wSum;
  }
`;

const simulationCommon = /* glsl */ `
  uniform float uDelta;
  uniform float uTime;
  uniform float uPlaying;
  uniform float uLoudness;
  uniform float uBass;
  uniform float uKick;
  uniform float uMids;
  uniform float uHighs;
  uniform float uHiHat;
  uniform vec3 uVariants;
  uniform vec3 uPrevMode;
  uniform vec3 uTargetMode;
  uniform float uModeBlend;
  uniform vec3 uLowMode;
  uniform vec3 uHighMode;

  ${chladniFieldGlsl}

  float hash12(vec2 p) {
    vec3 p3 = fract(vec3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
  }

  vec2 hash22(vec2 p) {
    float a = hash12(p) * 6.28318530718;
    float r = sqrt(hash12(p + 19.37));
    return vec2(cos(a), sin(a)) * r;
  }

  float computeSuperMix() {
    float ratio = uMids / max(uBass + uMids + 0.25, 0.25);
    return clamp(0.30 + 0.40 * ratio, 0.28, 0.72);
  }

  float sampleField(vec2 p) {
    return evaluateChladni(
      p,
      uPrevMode,
      uTargetMode,
      uModeBlend,
      uLowMode,
      uHighMode,
      computeSuperMix(),
      uVariants
    );
  }
`;

const velocityShader = /* glsl */ `
  ${simulationCommon}

  const float GRAVITY = 22.0;
  const float PLATE_LIMIT = 0.962;
  const float BOLT_RADIUS = 0.036;

  void main() {
    vec2 uv = gl_FragCoord.xy / resolution.xy;
    vec4 pos = texture2D(texturePosition, uv);
    vec4 vel = texture2D(textureVelocity, uv);
    vec2 p = pos.xy;
    float h = pos.z;

    float dt = clamp(uDelta, 0.0, 0.05);
    float f = sampleField(p);
    float A = abs(f);

    // Per-grain equilibrium offset around f = 0 so 147k grains form realistic,
    // textured sand ridges instead of collapsing onto a 1-pixel hairline.
    float g1 = hash12(uv * 191.3 + 3.7);
    float g2 = hash12(uv * 373.7 + 17.1);
    // Triangular/bell-like distribution centered on 0; ~15% stray grains sit slightly wider.
    float stray = step(0.85, hash12(uv * 613.1 + 9.2));
    float ridgeHalfWidth = mix(0.085, 0.22, stray);
    float targetF = (g1 + g2 - 1.0) * ridgeHalfWidth;
    float err = f - targetF;

    // Central finite-difference gradient of f(p), soft-normalized so every nodal
    // branch attracts sand evenly across both low-order and intricate modes.
    float eps = 0.008;
    vec2 grad = vec2(
      sampleField(p + vec2(eps, 0.0)) - sampleField(p - vec2(eps, 0.0)),
      sampleField(p + vec2(0.0, eps)) - sampleField(p - vec2(0.0, eps))
    ) / (2.0 * eps);
    vec2 gradDir = grad / max(length(grad), 0.35);

    // Gentle idle resonance when paused so sand holds a crisp figure without exploding.
    float activeEnergy = 0.38 + uBass * 0.82 + uLoudness * 0.72 + uKick * 0.55;
    float idleEnergy = 0.18;
    float energy = mix(idleEnergy, activeEnergy, uPlaying);

    // Pull each grain toward its own contour offset inside the nodal sand bank.
    vec2 nodalPull = -gradDir * err * (3.6 + energy * 3.8);
    float pullLen = length(nodalPull);
    if (pullLen > 6.5) {
      nodalPull *= 6.5 / pullLen;
    }

    // Stochastic bouncing proportional to standing-wave amplitude * acoustic energy.
    float timeSeed = fract(uTime * 19.73);
    vec2 rnd = hash22(uv * 257.1 + p * 7.3 + timeSeed * 31.7);
    float bounceAmp = A * (0.16 + energy * 1.15);
    vec2 stochastic = rnd * bounceAmp * 1.85;

    // Fine treble shimmer from highs and hi-hat transients.
    vec2 shimmerRnd = hash22(uv * 521.3 + timeSeed * 67.1);
    vec2 shimmer = shimmerRnd * (uHighs * 0.16 + uHiHat * 0.34) * (0.18 + 0.82 * A) * uPlaying;

    // Kick scatter gives a brief outward pop when grains jump.
    vec2 kickScatter = rnd * uKick * (0.45 + 1.35 * A) * uPlaying;

    vec2 vxy = vel.xy + (nodalPull + stochastic + shimmer + kickScatter) * dt;
    // Slightly lighter air drag while airborne, firmer friction on the metal plate.
    float drag = h > 0.004 ? 4.2 : 8.6;
    vxy *= exp(-dt * drag);

    // Gentle center bolt repulsion so grains don't stack on top of the driver screw.
    float rCenter = length(p);
    if (rCenter < BOLT_RADIUS * 1.35 && rCenter > 1e-4) {
      vxy += (p / rCenter) * (1.0 - rCenter / (BOLT_RADIUS * 1.35)) * 1.6 * dt;
    }

    // Soft inward reflection near the plate rim.
    float circ = clamp(uVariants.y, 0.0, 1.0);
    vec2 sqClamped = clamp(p, -PLATE_LIMIT, PLATE_LIMIT);
    vec2 ciClamped = rCenter > PLATE_LIMIT ? p * (PLATE_LIMIT / rCenter) : p;
    vec2 bounded = mix(sqClamped, ciClamped, circ);
    vec2 toInside = bounded - p;
    if (length(toInside) > 1e-5) {
      vec2 inward = normalize(toInside);
      float outSpeed = dot(vxy, -inward);
      if (outSpeed > 0.0) {
        vxy += inward * outSpeed * 1.25;
      }
    }

    // Vertical hop physics: kicks and strong antinode vibration launch grains off the plate.
    float vz = vel.z;
    if (h <= 0.002 && vz <= 0.0) {
      float grainRand = hash12(uv * 173.9 + timeSeed * 43.1);
      float kickPop = uKick * uPlaying * (1.15 + 1.95 * grainRand) * (0.26 + 0.74 * A);
      float antinodeHop = A * energy * 0.62 * step(0.72, grainRand) * uPlaying;
      float launch = max(kickPop, antinodeHop);
      if (launch > 0.14) {
        vz = launch;
      } else {
        vz = 0.0;
      }
    } else {
      vz -= GRAVITY * dt;
      if (h + vz * dt <= 0.0) {
        vz = -vz * 0.16;
        if (vz < 0.09) vz = 0.0;
      }
    }

    gl_FragColor = vec4(vxy, vz, A);
  }
`;

const positionShader = /* glsl */ `
  ${simulationCommon}

  const float PLATE_LIMIT = 0.962;
  const float BOLT_RADIUS = 0.036;

  void main() {
    vec2 uv = gl_FragCoord.xy / resolution.xy;
    vec4 pos = texture2D(texturePosition, uv);
    vec4 vel = texture2D(textureVelocity, uv);

    float dt = clamp(uDelta, 0.0, 0.05);
    vec2 p = pos.xy + vel.xy * dt;
    float h = max(0.0, pos.z + vel.z * dt);

    // Gently re-sprinkle a tiny fraction of grains while playing so every nodal
    // branch across the whole plate stays evenly populated across mode changes.
    float respawnSeed = fract(uTime * 0.73);
    if (uPlaying > 0.5 && hash12(uv * 997.3 + respawnSeed * 53.1) < dt * 0.035) {
      vec2 sqSpawn = vec2(
        hash12(uv * 17.3 + respawnSeed * 91.7) * 2.0 - 1.0,
        hash12(uv * 31.1 + respawnSeed * 47.3) * 2.0 - 1.0
      ) * 0.94;
      float ang = hash12(uv * 59.7 + respawnSeed * 19.1) * 6.2831853;
      float rad = sqrt(hash12(uv * 83.9 + respawnSeed * 29.3)) * 0.94;
      vec2 ciSpawn = vec2(cos(ang), sin(ang)) * rad;
      p = mix(sqSpawn, ciSpawn, clamp(uVariants.y, 0.0, 1.0));
      h = 0.0;
    }

    // Keep grains clear of the center acoustic driver bolt.
    float rCenter = length(p);
    if (rCenter < BOLT_RADIUS) {
      vec2 dir = rCenter > 1e-4 ? p / rCenter : normalize(hash22(uv * 131.7) + vec2(0.001));
      p = dir * BOLT_RADIUS;
    }

    // Keep grains cleanly inside the plate silhouette (square <-> circle via uVariants.y).
    float circ = clamp(uVariants.y, 0.0, 1.0);
    vec2 sqClamped = clamp(p, -PLATE_LIMIT, PLATE_LIMIT);
    float r = length(p);
    vec2 ciClamped = r > PLATE_LIMIT ? p * (PLATE_LIMIT / r) : p;
    p = mix(sqClamped, ciClamped, circ);

    // Smoothly track how settled the grain is on a nodal ridge for subtle visual piling lift.
    float amp = vel.w;
    float targetSettled = 1.0 - smoothstep(0.03, 0.28, amp);
    float settled = mix(pos.w, targetSettled, clamp(dt * 4.5, 0.0, 1.0));

    gl_FragColor = vec4(p, h, settled);
  }
`;

const plateVertex = /* glsl */ `
  varying vec2 vPlatePos;
  varying vec3 vWorldPos;

  void main() {
    // PlaneGeometry is rotated -PI/2 around X so local +Y maps to world -Z.
    // Negating position.y aligns vPlatePos with particle pos.xy = (worldX, worldZ) / PLATE_HALF_SIZE.
    vPlatePos = vec2(position.x, -position.y) / ${PLATE_HALF_SIZE.toFixed(4)};
    vec4 world = modelMatrix * vec4(position, 1.0);
    vWorldPos = world.xyz;
    gl_Position = projectionMatrix * viewMatrix * world;
  }
`;

const plateFragment = /* glsl */ `
  uniform vec3 uVariants;
  uniform vec3 uPrevMode;
  uniform vec3 uTargetMode;
  uniform float uModeBlend;
  uniform vec3 uLowMode;
  uniform vec3 uHighMode;
  uniform float uBass;
  uniform float uMids;
  uniform float uLoudness;
  uniform float uKick;

  varying vec2 vPlatePos;
  varying vec3 vWorldPos;

  ${chladniFieldGlsl}

  float hash21(vec2 p) {
    p = fract(p * vec2(234.34, 435.345));
    p += dot(p, p + 34.23);
    return fract(p.x * p.y);
  }

  float valueNoise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    float a = hash21(i);
    float b = hash21(i + vec2(1.0, 0.0));
    float c = hash21(i + vec2(0.0, 1.0));
    float d = hash21(i + vec2(1.0, 1.0));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
  }

  float sdRoundedBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
  }

  void main() {
    vec2 p = vPlatePos;
    float circ = clamp(uVariants.y, 0.0, 1.0);

    // Smoothly morph plate silhouette between machined square and circular disc.
    float dSquare = sdRoundedBox(p, vec2(1.0), 0.032);
    float dCircle = length(p) - 1.0;
    float d = mix(dSquare, dCircle, circ);

    // Soft ambient contact shadow on the dark lab bench outside the plate edge.
    if (d > 0.004) {
      float shadow = exp(-d * 18.0) * 0.55;
      gl_FragColor = vec4(vec3(0.012, 0.014, 0.018), shadow);
      #include <colorspace_fragment>
      return;
    }

    float r = length(p);
    float theta = atan(p.y, p.x);

    // Anisotropic brushed anodized aluminum texture (linear on square, radial on circle).
    float linearBrush = valueNoise(vec2(p.x * 16.0, p.y * 240.0)) * 0.65
      + valueNoise(vec2(p.x * 48.0, p.y * 520.0)) * 0.35;
    float radialBrush = valueNoise(vec2(r * 220.0, theta * 14.0)) * 0.65
      + valueNoise(vec2(r * 460.0, theta * 28.0)) * 0.35;
    float brush = mix(linearBrush, radialBrush, circ);

    // Overhead studio lighting with gentle warm-cool laboratory contrast.
    vec2 lightOffset = p - vec2(-0.14, -0.18);
    float studioKey = exp(-dot(lightOffset, lightOffset) * 1.15);
    float vignette = smoothstep(1.38, 0.15, r);

    vec3 gunmetalDark = vec3(0.055, 0.062, 0.074);
    vec3 gunmetalMid = vec3(0.105, 0.116, 0.132);
    vec3 metal = mix(gunmetalDark, gunmetalMid, studioKey * 0.72 + vignette * 0.28);
    metal += (brush - 0.5) * 0.022;

    // Subtle acoustic standing-wave sheen on the metal surface (grounded, never neon).
    float superMix = clamp(
      0.30 + 0.40 * (uMids / max(uBass + uMids + 0.25, 0.25)),
      0.28,
      0.72
    );
    float field = abs(evaluateChladni(
      p,
      uPrevMode,
      uTargetMode,
      uModeBlend,
      uLowMode,
      uHighMode,
      superMix,
      uVariants
    ));
    float nodalSheen = (1.0 - smoothstep(0.0, 0.16, field)) * (0.012 + uLoudness * 0.015);
    metal += vec3(0.024, 0.021, 0.017) * nodalSheen;

    // Machined beveled edge catching overhead studio light.
    float bevelMask = smoothstep(-0.042, -0.008, d);
    float rimLight = smoothstep(-0.022, -0.003, d) * (0.65 + 0.35 * clamp(-p.x - p.y, -0.5, 1.0));
    vec3 bevelColor = vec3(0.22, 0.24, 0.27) * (0.6 + 0.4 * brush);
    metal = mix(metal, bevelColor, bevelMask * 0.55);
    metal += vec3(0.14, 0.15, 0.17) * rimLight * 0.42;

    // Machined center acoustic driver bolt.
    float boltOuter = 1.0 - smoothstep(0.028, 0.036, r);
    float boltRing = smoothstep(0.022, 0.027, r) * (1.0 - smoothstep(0.029, 0.035, r));
    float boltSocket = 1.0 - smoothstep(0.011, 0.015, r);
    vec3 boltMetal = vec3(0.15, 0.16, 0.18) + (brush - 0.5) * 0.02;
    metal = mix(metal, boltMetal, boltOuter);
    metal += vec3(0.16, 0.17, 0.19) * boltRing * 0.6;
    metal = mix(metal, vec3(0.03, 0.034, 0.04), boltSocket);

    // Subtle acoustic thump darkening/lift right around the driver on kicks.
    metal += vec3(0.025, 0.022, 0.018) * exp(-r * 10.0) * uKick * 0.45;

    float edgeAlpha = 1.0 - smoothstep(-0.006, 0.004, d);
    gl_FragColor = vec4(metal, edgeAlpha);
    #include <colorspace_fragment>
  }
`;

const sandVertex = /* glsl */ `
  uniform sampler2D uPositions;
  uniform sampler2D uVelocities;
  uniform float uPixelRatio;
  uniform float uKick;
  uniform float uHiHat;

  attribute vec2 reference;

  varying float vGrainHash;
  varying float vSettled;
  varying float vHop;
  varying float vAmp;
  varying vec2 vPlatePos;

  float hash12(vec2 p) {
    vec3 p3 = fract(vec3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
  }

  void main() {
    vec4 pos = texture2D(uPositions, reference);
    vec4 vel = texture2D(uVelocities, reference);

    vGrainHash = hash12(reference * 317.13 + 4.71);
    vSettled = pos.w;
    vHop = pos.z;
    vAmp = vel.w;
    vPlatePos = pos.xy;

    vec3 worldPos = vec3(
      pos.x * ${PLATE_HALF_SIZE.toFixed(4)},
      0.014 + pos.z,
      pos.y * ${PLATE_HALF_SIZE.toFixed(4)}
    );

    vec4 viewPos = modelViewMatrix * vec4(worldPos, 1.0);
    float grainSize = mix(1.85, 3.15, vGrainHash);
    float hopScale = 1.0 + clamp(pos.z * 2.2, 0.0, 0.55);
    float hiHatSpark = uHiHat * smoothstep(0.80, 0.99, vGrainHash) * 0.65;

    gl_PointSize = clamp(
      uPixelRatio * (grainSize * hopScale + hiHatSpark) * (9.2 / max(-viewPos.z, 1.0)),
      2.0,
      9.0
    );
    gl_Position = projectionMatrix * viewPos;
  }
`;

const sandFragment = /* glsl */ `
  uniform float uLoudness;
  uniform float uHighs;
  uniform float uHiHat;
  uniform float uKick;

  varying float vGrainHash;
  varying float vSettled;
  varying float vHop;
  varying float vAmp;
  varying vec2 vPlatePos;

  void main() {
    vec2 c = gl_PointCoord - 0.5;
    float dist = length(c);
    if (dist > 0.5) discard;

    // Crisp circular silica grain profile with tiny mineral highlight near top-left.
    float disc = 1.0 - smoothstep(0.32, 0.5, dist);
    float facet = 1.0 - smoothstep(0.0, 0.34, length(c + vec2(0.11, 0.11)));

    // Warm natural silica sand palette (ivory, quartz, warm ochre).
    vec3 ochre = vec3(0.79, 0.68, 0.52);
    vec3 silica = vec3(0.92, 0.85, 0.73);
    vec3 quartz = vec3(0.99, 0.95, 0.87);
    vec3 grainColor = mix(ochre, silica, smoothstep(0.12, 0.72, vGrainHash));
    grainColor = mix(grainColor, quartz, smoothstep(0.72, 0.98, vGrainHash) * 0.68);

    // Subtle overhead studio light matching the plate shader.
    vec2 lightOffset = vPlatePos - vec2(-0.14, -0.18);
    float studioLight = 0.78 + 0.32 * exp(-dot(lightOffset, lightOffset) * 0.9);

    // Grains piled onto nodal ridges catch slightly more light; hopping grains catch overhead specular.
    float ridgeLift = mix(0.86, 1.18, vSettled);
    float hopGlow = clamp(vHop * 3.4, 0.0, 0.36);
    float shimmer = (uHighs * 0.08 + uHiHat * 0.16) * smoothstep(0.75, 0.99, vGrainHash);

    vec3 color = grainColor * studioLight * ridgeLift;
    color += vec3(0.15, 0.13, 0.10) * (facet * 0.38 + hopGlow + shimmer);
    color += vec3(0.04, 0.035, 0.025) * uKick * (1.0 - vSettled);

    // Dense settled ridges read crisp and bright; loose scattered grains stay delicate.
    float alpha = disc * (0.74 + 0.24 * vSettled + clamp(vHop * 1.6, 0.0, 0.20));
    gl_FragColor = vec4(color, clamp(alpha, 0.0, 0.98));
    #include <colorspace_fragment>
  }
`;

function seedSandPositions(texture: THREE.DataTexture): void {
  const data = texture.image.data as Float32Array;
  for (let i = 0; i < data.length; i += 4) {
    // Uniform distribution across the plate interior, avoiding the center driver bolt.
    let x = (Math.random() * 2 - 1) * 0.94;
    let y = (Math.random() * 2 - 1) * 0.94;
    const r = Math.hypot(x, y);
    if (r < 0.04) {
      const angle = Math.random() * Math.PI * 2;
      x = Math.cos(angle) * 0.05;
      y = Math.sin(angle) * 0.05;
    }
    data[i] = x;
    data[i + 1] = y;
    data[i + 2] = 0; // vertical hop height
    data[i + 3] = 0.25; // initial settled factor
  }
}

function writeModeVec3(target: THREE.Vector3, mode: ChladniMode): void {
  target.set(mode.m, mode.n, mode.sign);
}

/**
 * Physical Chladni sand-plate visualizer scene: 65,536 silica sand grains
 * simulated on the GPU over a dark anodized metal plate driven by standing-wave
 * eigenmodes, audio energy, kicks, and musical bar/section structure.
 */
export function createSandPlateScene(
  renderer: THREE.WebGLRenderer,
  ctx: SceneContext,
): VisualizerSceneModule {
  const group = new THREE.Group();
  const modeTracker = new ChladniModeTracker();
  const initialSnapshot = modeTracker.getSnapshot();

  const compute = new GPUComputationRenderer(SIZE, SIZE, renderer);
  if (!renderer.extensions.has("EXT_color_buffer_float")) {
    compute.setDataType(THREE.HalfFloatType);
  }

  const initialPositions = compute.createTexture();
  seedSandPositions(initialPositions);
  const positions = compute.addVariable(
    "texturePosition",
    positionShader,
    initialPositions,
  );
  const velocities = compute.addVariable(
    "textureVelocity",
    velocityShader,
    compute.createTexture(),
  );
  compute.setVariableDependencies(positions, [positions, velocities]);
  compute.setVariableDependencies(velocities, [positions, velocities]);

  const prevModeVec = new THREE.Vector3();
  const targetModeVec = new THREE.Vector3();
  const lowModeVec = new THREE.Vector3();
  const highModeVec = new THREE.Vector3();
  writeModeVec3(prevModeVec, initialSnapshot.prevMode);
  writeModeVec3(targetModeVec, initialSnapshot.targetMode);
  writeModeVec3(lowModeVec, initialSnapshot.lowMode);
  writeModeVec3(highModeVec, initialSnapshot.highMode);

  const simulation = {
    uDelta: { value: 0 },
    uTime: { value: 0 },
    uPlaying: { value: 1 },
    uLoudness: { value: 0 },
    uBass: { value: 0 },
    uKick: { value: 0 },
    uMids: { value: 0 },
    uHighs: { value: 0 },
    uHiHat: { value: 0 },
    uVariants: { value: ctx.variants },
    uPrevMode: { value: prevModeVec },
    uTargetMode: { value: targetModeVec },
    uModeBlend: { value: initialSnapshot.blend },
    uLowMode: { value: lowModeVec },
    uHighMode: { value: highModeVec },
  };

  Object.assign(positions.material.uniforms, simulation);
  Object.assign(velocities.material.uniforms, simulation);

  const error = compute.init();
  if (error !== null) console.error(`Sand plate simulation: ${error}`);

  // Anodized metal plate mesh lying in the XZ plane.
  const plateSpan = PLATE_HALF_SIZE * 2 * PLATE_QUAD_SCALE;
  const plateGeometry = new THREE.PlaneGeometry(plateSpan, plateSpan);
  const plateMaterial = new THREE.ShaderMaterial({
    vertexShader: plateVertex,
    fragmentShader: plateFragment,
    uniforms: {
      uVariants: simulation.uVariants,
      uPrevMode: simulation.uPrevMode,
      uTargetMode: simulation.uTargetMode,
      uModeBlend: simulation.uModeBlend,
      uLowMode: simulation.uLowMode,
      uHighMode: simulation.uHighMode,
      uBass: simulation.uBass,
      uMids: simulation.uMids,
      uLoudness: simulation.uLoudness,
      uKick: simulation.uKick,
    },
    transparent: true,
    depthWrite: true,
    toneMapped: false,
  });
  const plateMesh = new THREE.Mesh(plateGeometry, plateMaterial);
  plateMesh.rotation.x = -Math.PI / 2;
  plateMesh.renderOrder = 0;
  group.add(plateMesh);

  // 65,536 silica sand grains rendered as crisp points over the plate.
  const references = new Float32Array(SIZE * SIZE * 2);
  for (let y = 0; y < SIZE; y += 1) {
    for (let x = 0; x < SIZE; x += 1) {
      const i = (y * SIZE + x) * 2;
      references[i] = (x + 0.5) / SIZE;
      references[i + 1] = (y + 0.5) / SIZE;
    }
  }
  const sandGeometry = new THREE.BufferGeometry();
  sandGeometry.setAttribute(
    "position",
    new THREE.BufferAttribute(new Float32Array(SIZE * SIZE * 3), 3),
  );
  sandGeometry.setAttribute(
    "reference",
    new THREE.BufferAttribute(references, 2),
  );

  const sandMaterial = new THREE.ShaderMaterial({
    vertexShader: sandVertex,
    fragmentShader: sandFragment,
    uniforms: {
      uPositions: { value: null as THREE.Texture | null },
      uVelocities: { value: null as THREE.Texture | null },
      uPixelRatio: { value: Math.min(window.devicePixelRatio || 1, 2) },
      uLoudness: simulation.uLoudness,
      uHighs: simulation.uHighs,
      uHiHat: simulation.uHiHat,
      uKick: simulation.uKick,
    },
    blending: THREE.NormalBlending,
    transparent: true,
    depthTest: true,
    depthWrite: false,
    toneMapped: false,
  });
  const sandPoints = new THREE.Points(sandGeometry, sandMaterial);
  sandPoints.frustumCulled = false;
  sandPoints.renderOrder = 1;
  group.add(sandPoints);

  let warmed = false;

  return {
    group,
    update(dt, elapsed, _intensity, frame, beat) {
      const snapshot = modeTracker.update(dt, frame, beat);
      writeModeVec3(prevModeVec, snapshot.prevMode);
      writeModeVec3(targetModeVec, snapshot.targetMode);
      writeModeVec3(lowModeVec, snapshot.lowMode);
      writeModeVec3(highModeVec, snapshot.highMode);
      simulation.uModeBlend.value = snapshot.blend;

      if (!warmed) {
        warmed = true;
        simulation.uDelta.value = PREWARM_STEP;
        simulation.uPlaying.value = 1;
        simulation.uLoudness.value = 0.55;
        simulation.uBass.value = 0.45;
        simulation.uMids.value = 0.45;
        simulation.uHighs.value = 0.15;
        simulation.uKick.value = 0;
        simulation.uHiHat.value = 0;
        for (let t = 0; t < PREWARM_SECONDS; t += PREWARM_STEP) {
          simulation.uTime.value = t - PREWARM_SECONDS;
          compute.compute();
        }
      }

      const playing = frame.playing ? 1 : 0;
      simulation.uDelta.value = dt;
      simulation.uTime.value = elapsed;
      simulation.uPlaying.value = playing;
      simulation.uLoudness.value = playing ? ctx.levels.loudness : 0;
      simulation.uBass.value = playing ? ctx.levels.bass : 0;
      simulation.uKick.value = playing ? ctx.levels.kick : 0;
      simulation.uMids.value = playing ? ctx.levels.mids : 0;
      simulation.uHighs.value = playing ? ctx.levels.highs : 0;
      simulation.uHiHat.value = playing ? ctx.levels.hiHat : 0;

      compute.compute();
      sandMaterial.uniforms.uPositions.value =
        compute.getCurrentRenderTarget(positions).texture;
      sandMaterial.uniforms.uVelocities.value =
        compute.getCurrentRenderTarget(velocities).texture;

      // Overhead laboratory camera (~15 deg tilt) with gentle slow drift,
      // scaled to camera aspect so the full plate fits cleanly at any window ratio.
      const aspect = Math.max(ctx.camera.aspect || 1, 0.35);
      const halfFovRad = THREE.MathUtils.degToRad((ctx.camera.fov || 58) * 0.5);
      const tanHalfFov = Math.max(Math.tan(halfFovRad), 0.2);
      const fitHalfExtent = PLATE_HALF_SIZE * 1.24;
      const distVertical = fitHalfExtent / tanHalfFov;
      const distHorizontal = fitHalfExtent / (tanHalfFov * aspect);
      const distance = Math.max(distVertical, distHorizontal);

      const tilt = 0.26 + Math.sin(elapsed * 0.14) * 0.03; // ~15 deg +/- 1.7 deg
      const azimuth = Math.sin(elapsed * 0.09) * 0.14;
      const horiz = Math.sin(tilt) * distance;
      ctx.camera.position.set(
        Math.sin(azimuth) * horiz,
        Math.cos(tilt) * distance,
        Math.cos(azimuth) * horiz,
      );
      ctx.camera.lookAt(0, 0, 0);
    },
    resize() {
      sandMaterial.uniforms.uPixelRatio.value = Math.min(
        window.devicePixelRatio || 1,
        2,
      );
    },
    dispose() {
      compute.dispose();
      plateGeometry.dispose();
      plateMaterial.dispose();
      sandGeometry.dispose();
      sandMaterial.dispose();
    },
  };
}
