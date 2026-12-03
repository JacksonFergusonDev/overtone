import * as THREE from "three";
import { GPUComputationRenderer } from "three/examples/jsm/misc/GPUComputationRenderer.js";
import type { TrackSection } from "../types";
import {
  FOURIER_PARTIALS,
  PARTIAL_FLOATS,
  type LiveBeatState,
  type ParsedVisualizerFrame,
} from "./frame";
import type { SceneContext, VisualizerSceneModule } from "./scene";

/** 384 x 384 = 147,456 luminous particles simulated entirely on the GPU. */
const SIZE = 384;
/** Half-width of the resonant plate in world units. */
const PLATE_HALF_SIZE = 3.2;
/** Prewarm duration so the scene opens already crystallized into a Chladni pattern. */
const PREWARM_SECONDS = 3.0;
const PREWARM_STEP = 1 / 30;
/** Default crossfade duration between resonant modes, in seconds. */
export const DEFAULT_MODE_CROSSFADE_SEC = 0.8;
/** Fallback hold duration when beat structure is absent or not advancing. */
export const DEFAULT_FALLBACK_HOLD_SEC = 5.0;

export interface CymaticMode {
  /** Primary square-plate harmonic index. */
  readonly m: number;
  /** Secondary square-plate harmonic index (distinct from `m`). */
  readonly n: number;
  /** Symmetry sign: +1 symmetric, -1 antisymmetric. */
  readonly sign: 1 | -1;
  /** Angular symmetry order for circular mandala modes. */
  readonly radialM: number;
  /** Radial ring count for circular mandala modes. */
  readonly radialN: number;
  /** Normalized 0..1 visual complexity used for spectral mapping. */
  readonly complexity: number;
  /** Compact human-readable identifier, e.g. "2:3+". */
  readonly label: string;
}

/**
 * Curated bank of classic Chladni standing-wave resonant modes ordered from bold
 * low-order figures to intricate high-order sacred geometry. Every entry uses
 * distinct `(m, n)` indices so antisymmetric modes never cancel identically.
 */
export const CYMATIC_MODE_BANK: readonly CymaticMode[] = [
  {
    m: 1,
    n: 2,
    sign: 1,
    radialM: 3,
    radialN: 2,
    complexity: 0.0,
    label: "1:2+",
  },
  {
    m: 1,
    n: 2,
    sign: -1,
    radialM: 4,
    radialN: 2,
    complexity: 0.07,
    label: "1:2-",
  },
  {
    m: 1,
    n: 3,
    sign: 1,
    radialM: 4,
    radialN: 3,
    complexity: 0.14,
    label: "1:3+",
  },
  {
    m: 1,
    n: 3,
    sign: -1,
    radialM: 5,
    radialN: 2,
    complexity: 0.21,
    label: "1:3-",
  },
  {
    m: 2,
    n: 3,
    sign: 1,
    radialM: 5,
    radialN: 3,
    complexity: 0.28,
    label: "2:3+",
  },
  {
    m: 2,
    n: 3,
    sign: -1,
    radialM: 6,
    radialN: 2,
    complexity: 0.35,
    label: "2:3-",
  },
  {
    m: 1,
    n: 4,
    sign: 1,
    radialM: 6,
    radialN: 3,
    complexity: 0.42,
    label: "1:4+",
  },
  {
    m: 2,
    n: 4,
    sign: -1,
    radialM: 6,
    radialN: 4,
    complexity: 0.49,
    label: "2:4-",
  },
  {
    m: 1,
    n: 5,
    sign: 1,
    radialM: 7,
    radialN: 3,
    complexity: 0.56,
    label: "1:5+",
  },
  {
    m: 2,
    n: 5,
    sign: -1,
    radialM: 7,
    radialN: 4,
    complexity: 0.63,
    label: "2:5-",
  },
  {
    m: 3,
    n: 4,
    sign: 1,
    radialM: 8,
    radialN: 3,
    complexity: 0.7,
    label: "3:4+",
  },
  {
    m: 3,
    n: 5,
    sign: -1,
    radialM: 8,
    radialN: 4,
    complexity: 0.77,
    label: "3:5-",
  },
  {
    m: 2,
    n: 6,
    sign: 1,
    radialM: 8,
    radialN: 5,
    complexity: 0.84,
    label: "2:6+",
  },
  {
    m: 3,
    n: 6,
    sign: -1,
    radialM: 9,
    radialN: 4,
    complexity: 0.9,
    label: "3:6-",
  },
  {
    m: 4,
    n: 5,
    sign: 1,
    radialM: 9,
    radialN: 5,
    complexity: 0.95,
    label: "4:5+",
  },
  {
    m: 4,
    n: 7,
    sign: -1,
    radialM: 10,
    radialN: 5,
    complexity: 1.0,
    label: "4:7-",
  },
];

export interface CymaticModeState {
  readonly previous: CymaticMode;
  readonly current: CymaticMode;
  readonly previousIndex: number;
  readonly currentIndex: number;
  /** Smoothstep-eased crossfade weight in 0..1 (0 = previous, 1 = current). */
  readonly blend: number;
  /** Linear crossfade progress in 0..1. */
  readonly rawBlend: number;
  /** Total number of mode transitions triggered since initialization or reset. */
  readonly transitionCount: number;
}

export interface CymaticModeControllerOptions {
  crossfadeDurationSec?: number;
  minHoldBars?: number;
  maxHoldBars?: number;
  fallbackHoldSec?: number;
  initialIndex?: number;
  bank?: readonly CymaticMode[];
}

function clamp01(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.min(1, Math.max(0, value));
}

export function smoothstep01(t: number): number {
  const x = clamp01(t);
  return x * x * (3 - 2 * x);
}

/**
 * Extracts a normalized 0..1 harmonic complexity estimate from the frame's
 * dominant Fourier sine partials (`[cycles, amp, phase]` tuples).
 */
export function extractDominantPartialRatio(partials: Float32Array): number {
  let weightedCycles = 0;
  let totalAmp = 0;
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
    weightedCycles += Math.max(0, cycles) * amp;
    totalAmp += amp;
  }
  if (totalAmp <= 1e-4) return 0;
  // Dominant cycle counts typically span 1..16 across musical material.
  return clamp01((weightedCycles / totalAmp - 1) / 14);
}

/** Complexity offset based on the active musical section. */
export function sectionComplexityBias(section: TrackSection | null): number {
  if (!section) return 0;
  switch (section.kind) {
    case "intro":
    case "outro":
      return -0.18;
    case "breakdown":
      return -0.1;
    case "verse":
      return 0;
    case "buildup":
      return 0.14;
    case "drop":
      return 0.24;
  }
}

/**
 * Chooses how many bars (clamped to `[minBars, maxBars]`, default 2..4) to hold
 * a resonant mode before morphing, pacing faster in drops/buildups and slower
 * in intros/breakdowns.
 */
export function holdBarsForSection(
  section: TrackSection | null,
  minBars = 2,
  maxBars = 4,
): number {
  let target = 3;
  if (section) {
    switch (section.kind) {
      case "drop":
      case "buildup":
        target = 2;
        break;
      case "verse":
        target = 3;
        break;
      case "intro":
      case "breakdown":
      case "outro":
        target = 4;
        break;
    }
  }
  return Math.max(minBars, Math.min(maxBars, target));
}

/**
 * Selects the next resonant mode index from spectral centroid, dominant Fourier
 * partials, and beat/section context, guaranteeing a distinct mode when the
 * bank has at least two entries.
 */
export function selectCymaticModeIndex(
  frame: ParsedVisualizerFrame,
  beat: LiveBeatState,
  currentIndex: number,
  bank: readonly CymaticMode[] = CYMATIC_MODE_BANK,
): number {
  if (bank.length <= 1) return 0;

  const centroid = clamp01(frame.centroid);
  const partialRatio = extractDominantPartialRatio(frame.partials);
  const hasPartials = partialRatio > 0;
  const spectralComplexity = hasPartials
    ? centroid * 0.58 + partialRatio * 0.42
    : centroid;
  const targetComplexity = clamp01(
    spectralComplexity + sectionComplexityBias(beat.section),
  );

  // Find the closest mode by complexity, with a subtle bar-driven deterministic
  // offset among near neighbors so steady passages still evolve gracefully.
  let bestIndex = 0;
  let bestDistance = Infinity;
  for (let i = 0; i < bank.length; i += 1) {
    const distance = Math.abs(bank[i].complexity - targetComplexity);
    if (distance < bestDistance) {
      bestDistance = distance;
      bestIndex = i;
    }
  }

  if (bestIndex === currentIndex) {
    const barParity = Math.abs(Math.floor(beat.barNumber)) % 2 === 0 ? 1 : -1;
    const candidate = bestIndex + barParity;
    if (candidate >= 0 && candidate < bank.length) {
      return candidate;
    }
    return bestIndex - barParity >= 0 && bestIndex - barParity < bank.length
      ? bestIndex - barParity
      : (currentIndex + 1) % bank.length;
  }

  return bestIndex;
}

/**
 * Picks a paired low-order bass mode and higher-order harmonic mode for the
 * dual-harmonic interference look (`variants.z`).
 */
export function selectInterferenceModes(
  activeIndex: number,
  bank: readonly CymaticMode[] = CYMATIC_MODE_BANK,
): { low: CymaticMode; high: CymaticMode } {
  const safeIndex = Math.max(0, Math.min(bank.length - 1, activeIndex));
  const lowSpan = Math.max(1, Math.floor(bank.length / 3));
  const lowIndex = safeIndex % lowSpan;
  const highFloor = Math.min(bank.length - 1, Math.floor(bank.length / 2));
  const highSpan = Math.max(1, bank.length - highFloor);
  let highIndex = highFloor + (safeIndex % highSpan);
  if (highIndex === lowIndex && bank.length > 1) {
    highIndex = (lowIndex + 1) % bank.length;
  }
  return { low: bank[lowIndex], high: bank[highIndex] };
}

function sectionKey(section: TrackSection | null): string | null {
  return section ? `${section.kind}:${section.start_sec.toFixed(2)}` : null;
}

/**
 * Stateful resonant-mode controller that holds each Chladni mode for 2 to 4
 * musical bars (falling back to a ~5s timer when beat structure is unavailable)
 * and smoothly crossfades between modes over ~0.8s.
 */
export class CymaticModeController {
  private readonly bank: readonly CymaticMode[];
  private readonly crossfadeDurationSec: number;
  private readonly minHoldBars: number;
  private readonly maxHoldBars: number;
  private readonly fallbackHoldSec: number;
  private readonly defaultInitialIndex: number;

  private previousIndex: number;
  private currentIndex: number;
  private rawBlend = 1;
  private transitionCount = 0;

  private lastBarNumber: number | null = null;
  private lastSectionKey: string | null = null;
  private barsHeld = 0;
  private holdBarsTarget: number;
  private timeSinceBarAdvance = 0;

  constructor(options: CymaticModeControllerOptions = {}) {
    this.bank =
      options.bank && options.bank.length > 0
        ? options.bank
        : CYMATIC_MODE_BANK;
    this.crossfadeDurationSec = Math.max(
      0.05,
      options.crossfadeDurationSec ?? DEFAULT_MODE_CROSSFADE_SEC,
    );
    this.minHoldBars = Math.max(1, options.minHoldBars ?? 2);
    this.maxHoldBars = Math.max(this.minHoldBars, options.maxHoldBars ?? 4);
    this.fallbackHoldSec = Math.max(
      0.5,
      options.fallbackHoldSec ?? DEFAULT_FALLBACK_HOLD_SEC,
    );
    this.defaultInitialIndex = Math.max(
      0,
      Math.min(
        this.bank.length - 1,
        options.initialIndex ?? Math.min(4, this.bank.length - 1),
      ),
    );
    this.previousIndex = this.defaultInitialIndex;
    this.currentIndex = this.defaultInitialIndex;
    this.holdBarsTarget = holdBarsForSection(
      null,
      this.minHoldBars,
      this.maxHoldBars,
    );
  }

  reset(initialIndex = this.defaultInitialIndex): void {
    const clamped = Math.max(0, Math.min(this.bank.length - 1, initialIndex));
    this.previousIndex = clamped;
    this.currentIndex = clamped;
    this.rawBlend = 1;
    this.transitionCount = 0;
    this.lastBarNumber = null;
    this.lastSectionKey = null;
    this.barsHeld = 0;
    this.holdBarsTarget = holdBarsForSection(
      null,
      this.minHoldBars,
      this.maxHoldBars,
    );
    this.timeSinceBarAdvance = 0;
  }

  getState(): CymaticModeState {
    return {
      previous: this.bank[this.previousIndex],
      current: this.bank[this.currentIndex],
      previousIndex: this.previousIndex,
      currentIndex: this.currentIndex,
      blend: smoothstep01(this.rawBlend),
      rawBlend: this.rawBlend,
      transitionCount: this.transitionCount,
    };
  }

  update(
    dt: number,
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
  ): CymaticModeState {
    const safeDt = Number.isFinite(dt) ? Math.max(0, Math.min(dt, 0.25)) : 0;

    // Always allow an already-started crossfade to settle cleanly.
    if (this.rawBlend < 1) {
      this.rawBlend = Math.min(
        1,
        this.rawBlend + safeDt / this.crossfadeDurationSec,
      );
    }

    if (!frame.playing) {
      return this.getState();
    }

    const currentSection = sectionKey(beat.section);
    const barNumber = Number.isFinite(beat.barNumber) ? beat.barNumber : 1;

    if (this.lastBarNumber === null) {
      this.lastBarNumber = barNumber;
      this.lastSectionKey = currentSection;
      this.holdBarsTarget = holdBarsForSection(
        beat.section,
        this.minHoldBars,
        this.maxHoldBars,
      );
    } else {
      const barDelta = barNumber - this.lastBarNumber;
      if (barDelta > 0) {
        this.barsHeld += Math.min(barDelta, this.maxHoldBars);
        this.lastBarNumber = barNumber;
        this.timeSinceBarAdvance = 0;
      } else if (barDelta < 0) {
        // Track was scrubbed backwards or restarted.
        this.lastBarNumber = barNumber;
        this.barsHeld = 0;
        this.timeSinceBarAdvance = 0;
      } else {
        this.timeSinceBarAdvance += safeDt;
      }
    }

    const sectionChanged =
      currentSection !== null &&
      this.lastSectionKey !== null &&
      currentSection !== this.lastSectionKey;

    if (currentSection !== this.lastSectionKey) {
      this.lastSectionKey = currentSection;
      this.holdBarsTarget = holdBarsForSection(
        beat.section,
        this.minHoldBars,
        this.maxHoldBars,
      );
    }

    const shouldTransition =
      sectionChanged ||
      this.barsHeld >= this.holdBarsTarget ||
      this.timeSinceBarAdvance >= this.fallbackHoldSec;

    if (shouldTransition) {
      const nextIndex = selectCymaticModeIndex(
        frame,
        beat,
        this.currentIndex,
        this.bank,
      );
      if (nextIndex !== this.currentIndex) {
        this.previousIndex = this.currentIndex;
        this.currentIndex = nextIndex;
        this.rawBlend = 0;
        this.transitionCount += 1;
      }
      this.barsHeld = 0;
      this.timeSinceBarAdvance = 0;
      this.holdBarsTarget = holdBarsForSection(
        beat.section,
        this.minHoldBars,
        this.maxHoldBars,
      );
    }

    return this.getState();
  }
}

/**
 * Shared GLSL standing-wave evaluator used by both the GPU particle simulation
 * and the subtle resonant backdrop plane so nodal glow and particles align
 * pixel-for-pixel.
 */
const chladniFieldCommon = /* glsl */ `
  const float PI = 3.14159265359;

  uniform float uTime;
  uniform float uBass;
  uniform float uMids;
  uniform float uHighs;
  uniform float uLoudness;
  uniform float uKick;
  uniform float uKickAge;
  uniform vec3 uVariants;
  // vec4(m, n, sign, radialM)
  uniform vec4 uModePrev;
  uniform vec4 uModeTarget;
  // vec2(prevRadialN, targetRadialN)
  uniform vec2 uRadialN;
  // vec3(lowM, lowN, lowSign) for bass-anchored interference mode (variants.z)
  uniform vec3 uLowModePrev;
  uniform vec3 uLowModeTarget;
  uniform float uModeBlend;

  float squareChladni(vec2 p, vec3 mode) {
    vec2 u = p * 0.5 + 0.5;
    float m = mode.x;
    float n = mode.y;
    float s = mode.z;
    return 0.5 * (
      cos(n * PI * u.x) * cos(m * PI * u.y) +
      s * cos(m * PI * u.x) * cos(n * PI * u.y)
    );
  }

  float circularChladni(vec2 p, float angularM, float radialN, float signVal) {
    float r = length(p);
    float theta = atan(p.y, p.x) + uTime * 0.035 * signVal;
    float wave = cos(angularM * theta) * sin(radialN * PI * r);
    // Subtle secondary harmonic rim keeps the mandala crisp near the center.
    float rim = 0.16 * signVal * cos(radialN * PI * r);
    return clamp(wave + rim * (1.0 - smoothstep(0.0, 0.22, r)), -1.0, 1.0);
  }

  float evalField(vec2 p) {
    float fx = mix(
      squareChladni(p, uModePrev.xyz),
      squareChladni(p, uModeTarget.xyz),
      uModeBlend
    );

    float fy = mix(
      circularChladni(p, uModePrev.w, uRadialN.x, uModePrev.z),
      circularChladni(p, uModeTarget.w, uRadialN.y, uModeTarget.z),
      uModeBlend
    );

    // Dual-harmonic interference: bass anchors a low-order square mode while
    // mids/highs weave the active higher-order + circular overtone lattice.
    float fLow = mix(
      squareChladni(p, uLowModePrev),
      squareChladni(p, uLowModeTarget),
      uModeBlend
    );
    float fHigh = 0.65 * fx + 0.35 * fy;
    float wLow = 0.55 + uBass * 0.32;
    float wHigh = 0.45 + uMids * 0.28 + uHighs * 0.24;
    float fz = (fLow * wLow + fHigh * wHigh) / max(wLow + wHigh, 0.001);

    return uVariants.x * fx + uVariants.y * fy + uVariants.z * fz;
  }
`;

const simulationCommon = /* glsl */ `
  ${chladniFieldCommon}

  uniform float uDelta;
  uniform float uHiHat;
  uniform float uPlaying;

  float hash12(vec2 p) {
    vec3 p3 = fract(vec3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
  }

  vec2 hash22(vec2 p) {
    return vec2(hash12(p), hash12(p + vec2(37.21, 17.83))) * 2.0 - 1.0;
  }

  float lifespan(vec2 uv) {
    return 9.0 + 14.0 * hash12(uv * 271.3);
  }

  vec2 spawnPoint(vec2 uv) {
    float seed = uTime * 7.37;
    vec2 sq = vec2(
      hash12(uv * 1.37 + seed) * 1.92 - 0.96,
      hash12(uv * 2.91 + seed + 19.7) * 1.92 - 0.96
    );
    float angle = hash12(uv * 3.13 + seed + 5.1) * 6.2831853;
    float radius = sqrt(hash12(uv * 4.71 + seed + 11.3)) * 0.94;
    vec2 circ = vec2(cos(angle), sin(angle)) * radius;
    return mix(sq, circ, uVariants.y);
  }
`;

const velocityShader = /* glsl */ `
  ${simulationCommon}

  void main() {
    vec2 uv = gl_FragCoord.xy / resolution.xy;
    vec4 posState = texture2D(texturePosition, uv);
    vec4 velState = texture2D(textureVelocity, uv);
    float life = posState.w - uDelta / lifespan(uv);
    if (life <= 0.0) {
      gl_FragColor = vec4(0.0, 0.0, 0.0, 0.0);
      return;
    }

    vec2 p = posState.xy;
    vec2 vel = velState.xy;

    float f = evalField(p);
    float absF = abs(f);

    // Central-difference gradient of the standing-wave field.
    const float eps = 0.0045;
    vec2 grad = vec2(
      evalField(p + vec2(eps, 0.0)) - evalField(p - vec2(eps, 0.0)),
      evalField(p + vec2(0.0, eps)) - evalField(p - vec2(0.0, eps))
    ) / (2.0 * eps);
    float gradMag = length(grad);
    vec2 gradDir = grad / max(gradMag, 0.28);

    // 1. Nodal contour attraction with per-particle equilibrium spread so
    // particles form luminous ribbons instead of collapsing to a 1-pixel hairline.
    float g1 = hash12(uv * 173.1 + 5.3);
    float g2 = hash12(uv * 359.7 + 19.7);
    float stray = step(0.86, hash12(uv * 577.3 + 11.1));
    float targetF = (g1 + g2 - 1.0) * mix(0.075, 0.20, stray);
    float err = f - targetF;
    float lockStrength = 4.6 + (1.0 - uPlaying) * 1.4 + uBass * 1.2;
    vec2 force = -gradDir * err * lockStrength;

    // 2. Stochastic antinode agitation proportional to |f(x, y)| * energy.
    float energy = mix(0.05, 0.22 + uBass * 0.95 + uLoudness * 0.8 + uKick * 0.85, uPlaying);
    vec2 jitter = hash22(uv * 91.7 + vec2(fract(uTime * 11.3), fract(uTime * 17.9)));
    force += jitter * absF * energy * 5.2;

    // Fine crystalline sparkle from highs & hi-hat transients.
    vec2 microJitter = hash22(uv * 213.1 + vec2(fract(uTime * 29.7), fract(uTime * 41.3)));
    force += microJitter * (uHighs * 0.45 + uHiHat * 0.95) * uPlaying * 0.85;

    // 3. Subtle tangential drift/curl along nodal contours driven by mids so
    // settled particles shimmer and flow gracefully along the geometry.
    vec2 tangent = vec2(-gradDir.y, gradDir.x);
    float settle = 1.0 - smoothstep(0.0, 0.34, absF);
    float flowSign = sin(uv.x * 18.849 + uv.y * 12.566) >= 0.0 ? 1.0 : -1.0;
    float tangentialSpeed = mix(0.07, 0.14 + uMids * 0.72 + uLoudness * 0.22, uPlaying);
    force += tangent * flowSign * settle * tangentialSpeed;

    // 4. Radial shockwave & dispersion pulse on kick hits.
    float r = max(length(p), 0.001);
    vec2 outward = p / r;
    float shockRadius = uKickAge * 1.85;
    float shockRing = exp(-pow((r - shockRadius) * 8.0, 2.0)) * smoothstep(0.65, 0.0, uKickAge);
    float kickImpulse = uKick * (1.8 + 2.4 * hash12(uv * 13.7)) + shockRing * (0.6 + uKick * 2.2);
    force += outward * kickImpulse * uPlaying;

    // 5. Soft plate boundary confinement (square for x/z, circular for y).
    vec2 sqOverflow = max(abs(p) - vec2(0.95), vec2(0.0)) * sign(p);
    float circOverflow = max(r - 0.94, 0.0);
    force -= sqOverflow * 18.0 * (1.0 - uVariants.y);
    force -= outward * circOverflow * 22.0 * uVariants.y;

    vel += force * uDelta;
    // Strong viscous damping locks particles crisply to nodal lines without overshoot.
    vel *= exp(-uDelta * 5.4);
    float maxSpeed = 3.2;
    float speed = length(vel);
    if (speed > maxSpeed) {
      vel = vel * (maxSpeed / speed);
    }

    // Store absF in .z and normalized speed in .w for luminous shading.
    gl_FragColor = vec4(vel, absF, clamp(speed / 1.4, 0.0, 1.0));
  }
`;

const positionShader = /* glsl */ `
  ${simulationCommon}

  void main() {
    vec2 uv = gl_FragCoord.xy / resolution.xy;
    vec4 posState = texture2D(texturePosition, uv);
    vec4 velState = texture2D(textureVelocity, uv);
    float life = posState.w - uDelta / lifespan(uv);
    if (life <= 0.0) {
      gl_FragColor = vec4(spawnPoint(uv), 0.0, 1.0);
      return;
    }

    vec2 nextPos = posState.xy + velState.xy * uDelta;
    // Smooth safety clamp inside plate bounds (square <-> circle via uVariants.y).
    vec2 sqClamped = clamp(nextPos, vec2(-0.98), vec2(0.98));
    float r = length(nextPos);
    vec2 ciClamped = r > 0.96 ? nextPos * (0.96 / r) : nextPos;
    nextPos = mix(sqClamped, ciClamped, clamp(uVariants.y, 0.0, 1.0));

    // Subtle vertical relief when agitated or struck by a kick.
    float targetZ = (velState.w * 0.16 + velState.z * 0.08) * (0.4 + uLoudness * 0.6 + uKick * 0.5);
    float nextZ = mix(posState.z, targetZ, min(1.0, uDelta * 9.0));

    gl_FragColor = vec4(nextPos, nextZ, life);
  }
`;

const backdropVertex = /* glsl */ `
  varying vec2 vPlate;

  void main() {
    // Backdrop quad is 1.06x PLATE_HALF_SIZE so the outer vignette fades cleanly
    // while vPlate in [-1, 1] aligns pixel-for-pixel with particle posState.xy.
    vPlate = (uv * 2.0 - 1.0) * 1.06;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
  }
`;

const backdropFragment = /* glsl */ `
  ${chladniFieldCommon}

  uniform vec3 uPrimary;
  uniform vec3 uSecondary;
  uniform vec3 uAccent;
  uniform float uKickStrength;
  uniform float uPlaying;

  varying vec2 vPlate;

  void main() {
    float r = length(vPlate);
    vec2 absP = abs(vPlate);
    float edgeDistSquare = max(absP.x, absP.y);
    float edgeDist = mix(edgeDistSquare, r, uVariants.y);

    // Smooth dark vignette keeps the plate grounded without hard borders.
    float plateMask = 1.0 - smoothstep(0.92, 1.04, edgeDist);
    if (plateMask <= 0.001) discard;

    float f = evalField(vPlate);
    float absF = abs(f);

    // Luminous nodal glow behind the settled particles.
    float nodalGlow = exp(-absF * 11.0);
    float softHalo = exp(-absF * 3.8) * 0.42;

    // Travelling radial kick ripple across the resonant surface.
    float shockRadius = uKickAge * 1.85;
    float ring = exp(-pow((r - shockRadius) * 11.0, 2.0)) * smoothstep(0.75, 0.0, uKickAge);
    float rippleEnergy = ring * (0.25 + uKickStrength * 0.75) * uPlaying;

    // Whisper-thin acoustic plate frame.
    float frameLine = exp(-abs(edgeDist - 0.955) * 65.0) * 0.28;

    vec3 baseTint = mix(uSecondary, uPrimary, clamp(0.35 + 0.55 * (1.0 - r * 0.7), 0.0, 1.0));
    float energy = mix(0.70, 0.85 + uLoudness * 0.65 + uBass * 0.40, uPlaying);

    vec3 col = baseTint * (nodalGlow * 0.26 + softHalo * 0.09) * energy;
    col += uAccent * rippleEnergy * 0.24;
    col += mix(uSecondary, uPrimary, 0.5) * frameLine * (0.55 + uLoudness * 0.35);

    gl_FragColor = vec4(col * plateMask, 1.0);
    #include <colorspace_fragment>
  }
`;

const pointVertex = /* glsl */ `
  uniform sampler2D uPositions;
  uniform sampler2D uVelocities;
  uniform sampler2D uSpectrum;
  uniform float uPixelRatio;
  uniform float uKick;
  uniform float uHiHat;
  uniform float uHighs;
  uniform float uPlateHalfSize;

  attribute vec2 reference;

  varying float vLife;
  varying float vSignal;
  varying float vSpeed;
  varying float vAbsF;
  varying float vBand;
  varying float vSparkle;

  void main() {
    vec4 posState = texture2D(uPositions, reference);
    vec4 velState = texture2D(uVelocities, reference);

    vec3 worldPos = vec3(posState.xy * uPlateHalfSize, posState.z);
    vec4 view = modelViewMatrix * vec4(worldPos, 1.0);

    float radial = clamp(length(posState.xy), 0.0, 1.0);
    float hashBand = fract(reference.x * 7.31 + reference.y * 3.17);
    vBand = mix(radial, hashBand, 0.45);
    vSignal = texture2D(uSpectrum, vec2(0.03 + vBand * 0.85, 0.5)).r;
    vLife = posState.w;
    vAbsF = velState.z;
    vSpeed = velState.w;

    float highMask = smoothstep(0.62, 0.96, hashBand);
    vSparkle = highMask * (uHiHat * 0.9 + uHighs * 0.45);

    float size =
      1.75 +
      vSignal * 2.2 +
      vSpeed * 1.9 +
      uKick * 1.45 +
      vSparkle * 2.3;
    gl_PointSize = clamp(
      uPixelRatio * size * (7.8 / max(-view.z, 0.5)),
      2.0,
      11.0
    );
    gl_Position = projectionMatrix * view;
  }
`;

const pointFragment = /* glsl */ `
  uniform vec3 uPrimary;
  uniform vec3 uSecondary;
  uniform vec3 uAccent;
  uniform float uLoudness;
  uniform float uKick;
  uniform float uPlaying;

  varying float vLife;
  varying float vSignal;
  varying float vSpeed;
  varying float vAbsF;
  varying float vBand;
  varying float vSparkle;

  void main() {
    vec2 c = gl_PointCoord - 0.5;
    float d2 = dot(c, c);
    // Smooth Gaussian glow with a crisp luminous core.
    float falloff = exp(-d2 * 18.0) + 0.35 * exp(-d2 * 52.0);
    // Fade smoothly on spawn and expiry so respawns never pop.
    float fade = smoothstep(0.0, 0.1, vLife) * smoothstep(1.0, 0.88, vLife);

    // Settled nodal particles glow in rich primary/secondary tones modulated by spectrum.
    float paletteMix = clamp(vBand * 0.72 + vSignal * 0.35, 0.0, 1.0);
    vec3 settledTint = mix(uSecondary, uPrimary, paletteMix);

    // Fast-moving, kick-excited, or sparkling particles flash bright toward uAccent.
    float excite = clamp(
      smoothstep(0.18, 0.85, vSpeed) * 0.72 +
      uKick * 0.42 +
      vSparkle * 0.55,
      0.0,
      1.0
    );
    vec3 tint = mix(settledTint, uAccent, excite);

    // Brighter when locked onto a nodal ribbon, calibrated for 147,456 additive
    // particles spread across organic ridge widths.
    float nodalFocus = 1.0 - smoothstep(0.0, 0.34, vAbsF);
    float baseEnergy = mix(0.095, 0.115 + uLoudness * 0.085, uPlaying);
    float energy =
      baseEnergy +
      nodalFocus * 0.095 +
      vSignal * 0.12 +
      vSpeed * 0.14 +
      uKick * 0.10 +
      vSparkle * 0.16;

    gl_FragColor = vec4(tint * falloff * fade * energy, 1.0);
    #include <colorspace_fragment>
  }
`;

function seedPositions(texture: THREE.DataTexture): void {
  const data = texture.image.data as Float32Array;
  for (let i = 0; i < data.length; i += 4) {
    data[i] = Math.random() * 1.92 - 0.96;
    data[i + 1] = Math.random() * 1.92 - 0.96;
    data[i + 2] = 0;
    // Stagger lifespans so particles never respawn in unison.
    data[i + 3] = Math.random();
  }
}

function packMode(target: THREE.Vector4, mode: CymaticMode): void {
  target.set(mode.m, mode.n, mode.sign, mode.radialM);
}

/**
 * Stylized, luminous Cymatics (Chladni resonance) GPU particle visualizer.
 * 65,536 particles self-organize along acoustic standing-wave nodal contours
 * across square lattice, circular mandala, and dual-harmonic interference looks.
 */
export function createCymaticsScene(
  renderer: THREE.WebGLRenderer,
  ctx: SceneContext,
): VisualizerSceneModule {
  const group = new THREE.Group();
  const modeController = new CymaticModeController();

  const compute = new GPUComputationRenderer(SIZE, SIZE, renderer);
  if (!renderer.extensions.has("EXT_color_buffer_float")) {
    compute.setDataType(THREE.HalfFloatType);
  }

  const initialPositions = compute.createTexture();
  seedPositions(initialPositions);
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

  const initialState = modeController.getState();
  const initialInterference = selectInterferenceModes(
    initialState.currentIndex,
  );

  const uModePrev = new THREE.Vector4();
  const uModeTarget = new THREE.Vector4();
  packMode(uModePrev, initialState.previous);
  packMode(uModeTarget, initialState.current);
  const uRadialN = new THREE.Vector2(
    initialState.previous.radialN,
    initialState.current.radialN,
  );
  const uLowModePrev = new THREE.Vector3(
    initialInterference.low.m,
    initialInterference.low.n,
    initialInterference.low.sign,
  );
  const uLowModeTarget = uLowModePrev.clone();

  const sharedFieldUniforms = {
    uTime: { value: 0 },
    uBass: { value: 0 },
    uMids: { value: 0 },
    uHighs: { value: 0 },
    uLoudness: { value: 0 },
    uKick: { value: 0 },
    uKickAge: ctx.audioUniforms.uKickAge,
    uVariants: { value: ctx.variants },
    uModePrev: { value: uModePrev },
    uModeTarget: { value: uModeTarget },
    uRadialN: { value: uRadialN },
    uLowModePrev: { value: uLowModePrev },
    uLowModeTarget: { value: uLowModeTarget },
    uModeBlend: { value: 1 },
    uPlaying: { value: 1 },
  };

  const simulationUniforms = {
    ...sharedFieldUniforms,
    uDelta: { value: 0 },
    uHiHat: ctx.audioUniforms.uHiHat,
  };

  Object.assign(positions.material.uniforms, simulationUniforms);
  Object.assign(velocities.material.uniforms, simulationUniforms);

  const initError = compute.init();
  if (initError !== null) {
    console.error(`Cymatics simulation: ${initError}`);
  }

  // Subtle dark resonant backdrop plane illuminating nodal glow and kick ripples.
  const backdropGeometry = new THREE.PlaneGeometry(
    PLATE_HALF_SIZE * 2.12,
    PLATE_HALF_SIZE * 2.12,
  );
  const backdropMaterial = new THREE.ShaderMaterial({
    vertexShader: backdropVertex,
    fragmentShader: backdropFragment,
    uniforms: {
      ...sharedFieldUniforms,
      uPrimary: { value: ctx.primaryColor },
      uSecondary: { value: ctx.secondaryColor },
      uAccent: { value: ctx.accentColor },
      uKickStrength: ctx.audioUniforms.uKickStrength,
    },
    blending: THREE.AdditiveBlending,
    transparent: true,
    depthWrite: false,
    toneMapped: false,
  });
  const backdrop = new THREE.Mesh(backdropGeometry, backdropMaterial);
  backdrop.position.z = -0.04;
  backdrop.renderOrder = 0;
  group.add(backdrop);

  // 65,536 GPU-driven additive particles.
  const references = new Float32Array(SIZE * SIZE * 2);
  for (let y = 0; y < SIZE; y += 1) {
    for (let x = 0; x < SIZE; x += 1) {
      const i = (y * SIZE + x) * 2;
      references[i] = (x + 0.5) / SIZE;
      references[i + 1] = (y + 0.5) / SIZE;
    }
  }
  const pointGeometry = new THREE.BufferGeometry();
  pointGeometry.setAttribute(
    "position",
    new THREE.BufferAttribute(new Float32Array(SIZE * SIZE * 3), 3),
  );
  pointGeometry.setAttribute(
    "reference",
    new THREE.BufferAttribute(references, 2),
  );

  const pointMaterial = new THREE.ShaderMaterial({
    vertexShader: pointVertex,
    fragmentShader: pointFragment,
    uniforms: {
      uPositions: { value: null as THREE.Texture | null },
      uVelocities: { value: null as THREE.Texture | null },
      uSpectrum: { value: ctx.spectrumTexture },
      uPixelRatio: { value: Math.min(window.devicePixelRatio || 1, 2) },
      uKick: sharedFieldUniforms.uKick,
      uHiHat: ctx.audioUniforms.uHiHat,
      uHighs: sharedFieldUniforms.uHighs,
      uLoudness: sharedFieldUniforms.uLoudness,
      uPlaying: sharedFieldUniforms.uPlaying,
      uPlateHalfSize: { value: PLATE_HALF_SIZE },
      uPrimary: { value: ctx.primaryColor },
      uSecondary: { value: ctx.secondaryColor },
      uAccent: { value: ctx.accentColor },
    },
    blending: THREE.AdditiveBlending,
    transparent: true,
    depthWrite: false,
    toneMapped: false,
  });

  const points = new THREE.Points(pointGeometry, pointMaterial);
  points.frustumCulled = false;
  points.renderOrder = 1;
  group.add(points);

  let warmed = false;

  return {
    group,
    update(dt, elapsed, intensity, frame, beat) {
      const clampedDt = Math.min(Math.max(dt, 0), 0.05);

      if (!warmed) {
        warmed = true;
        simulationUniforms.uDelta.value = PREWARM_STEP;
        sharedFieldUniforms.uBass.value = 0.25;
        sharedFieldUniforms.uMids.value = 0.2;
        sharedFieldUniforms.uHighs.value = 0.1;
        sharedFieldUniforms.uLoudness.value = 0.3;
        sharedFieldUniforms.uKick.value = 0;
        sharedFieldUniforms.uPlaying.value = 1;
        for (let t = 0; t < PREWARM_SECONDS; t += PREWARM_STEP) {
          sharedFieldUniforms.uTime.value = t - PREWARM_SECONDS;
          compute.compute();
        }
      }

      const modeState = modeController.update(dt, frame, beat);
      packMode(uModePrev, modeState.previous);
      packMode(uModeTarget, modeState.current);
      uRadialN.set(modeState.previous.radialN, modeState.current.radialN);
      sharedFieldUniforms.uModeBlend.value = modeState.blend;

      const prevInterference = selectInterferenceModes(modeState.previousIndex);
      const currInterference = selectInterferenceModes(modeState.currentIndex);
      uLowModePrev.set(
        prevInterference.low.m,
        prevInterference.low.n,
        prevInterference.low.sign,
      );
      uLowModeTarget.set(
        currInterference.low.m,
        currInterference.low.n,
        currInterference.low.sign,
      );

      const active = frame.playing ? 1 : 0;
      const energyScale = Math.max(0.5, Math.min(1.5, intensity));

      simulationUniforms.uDelta.value = clampedDt;
      sharedFieldUniforms.uTime.value = elapsed;
      sharedFieldUniforms.uPlaying.value = active;
      sharedFieldUniforms.uLoudness.value = ctx.levels.loudness * active;
      sharedFieldUniforms.uBass.value =
        Math.min(1, ctx.levels.bass * energyScale) * active;
      sharedFieldUniforms.uMids.value = ctx.levels.mids * active;
      sharedFieldUniforms.uHighs.value = ctx.levels.highs * active;
      sharedFieldUniforms.uKick.value =
        Math.min(1.4, ctx.levels.kick * energyScale) * active;

      compute.compute();

      pointMaterial.uniforms.uPositions.value =
        compute.getCurrentRenderTarget(positions).texture;
      pointMaterial.uniforms.uVelocities.value =
        compute.getCurrentRenderTarget(velocities).texture;

      // Top-down framing adapted cleanly to window aspect ratio, with gentle
      // breathing distance and subtle roll response to loudness and bass.
      const aspect = Math.max(0.45, ctx.camera.aspect || 1);
      const fovRad = THREE.MathUtils.degToRad(ctx.camera.fov);
      const baseHalfView = PLATE_HALF_SIZE / 0.78;
      const baseDistance = baseHalfView / Math.tan(fovRad * 0.5);
      const aspectScale = aspect < 1 ? 1 / aspect : 1;
      const breathe =
        (ctx.levels.loudness * 0.35 + ctx.levels.bass * 0.28) * active;
      const distance = baseDistance * aspectScale - breathe;

      const swayX = Math.sin(elapsed * 0.17) * 0.18;
      const swayY = Math.cos(elapsed * 0.13) * 0.14;
      ctx.camera.position.set(swayX, swayY, distance);
      ctx.camera.lookAt(0, 0, 0);
      ctx.camera.rotation.z =
        Math.sin(elapsed * 0.11) *
        (0.03 + ctx.levels.loudness * 0.035 * active);
    },
    resize() {
      pointMaterial.uniforms.uPixelRatio.value = Math.min(
        window.devicePixelRatio || 1,
        2,
      );
    },
    dispose() {
      compute.dispose();
      pointGeometry.dispose();
      pointMaterial.dispose();
      backdropGeometry.dispose();
      backdropMaterial.dispose();
    },
  };
}
