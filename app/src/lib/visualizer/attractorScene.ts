import * as THREE from "three";
import type { LiveBeatState, ParsedVisualizerFrame } from "./frame";
import type { SceneContext, VisualizerSceneModule } from "./scene";

// ============================================================================
// Halvorsen strange attractor parameters
// ============================================================================

/** Dissipation parameter: 1.4 produces vast, dense chaotic butterfly sheets. */
const A = 1.4;

/** Trajectory points per strand. */
const NUM_POINTS = 18000;

/** Number of concurrent perturbed strands in the ensemble. */
const NUM_STRANDS = 4;

const TOTAL_VERTICES = NUM_STRANDS * NUM_POINTS;

/** Baseline and peak RK4 substeps per frame for high-velocity kinetic flow. */
const BASE_SUB_STEPS = 4;
const MAX_SUB_STEPS = 10;

/** Fixed RK4 integration step size (stable for Halvorsen at A = 1.4). */
const DT = 0.012;

/** Escape-guard L1 norm bound to keep trajectories safely on the manifold. */
const MAX_STATE_L1 = 60.0;

/** Burn-in iterations to settle initial seeds onto the chaotic manifold. */
const BURN_IN_STEPS = 2500;

/** Plasma head-orbs per strand (leading comet head + fast trailing sparks). */
const ORB_OFFSETS: readonly number[] = [0, 8, 20, 36, 56, 82];
const ORBS_PER_STRAND = ORB_OFFSETS.length;
const TOTAL_ORBS = NUM_STRANDS * ORBS_PER_STRAND;

interface StrandState {
  x: number;
  y: number;
  z: number;
}

const INITIAL_SEEDS: readonly Readonly<StrandState>[] = [
  { x: 1.0, y: 0.0, z: 0.0 },
  { x: 1.0, y: 0.5, z: -0.5 },
  { x: -1.0, y: 0.0, z: 0.8 },
  { x: 0.5, y: -0.8, z: 0.2 },
];

interface CameraShot {
  readonly duration: number;
  readonly baseYaw: number;
  readonly yawSpeed: number;
  readonly pitch: number;
  readonly pitchNutation: number;
  readonly pitchFreq: number;
  readonly distance: number;
  readonly baseRoll: number;
  readonly rollSpeed: number;
  readonly rollOscAmp: number;
  readonly rollOscFreq: number;
  readonly fovBias: number;
  readonly lookOffsetX: number;
  readonly lookOffsetY: number;
  readonly lookOffsetZ: number;
}

/** 8 high-energy shots: tight core fly-throughs, vortex dives, Dutch angles, and whip-orbits. */
const SHOTS: readonly CameraShot[] = [
  {
    // 1. Fly-inside-the-core whip: glowing ribbons tear right past the lens
    duration: 4.2,
    baseYaw: 0.42,
    yawSpeed: 0.68,
    pitch: 0.16,
    pitchNutation: 0.24,
    pitchFreq: 0.9,
    distance: 6.2,
    baseRoll: 0.34,
    rollSpeed: 0.42,
    rollOscAmp: 0.18,
    rollOscFreq: 1.4,
    fovBias: 10,
    lookOffsetX: 0.35,
    lookOffsetY: -0.2,
    lookOffsetZ: 0.0,
  },
  {
    // 2. Vertiginous top-down vortex dive with rapid counter-spin
    duration: 4.0,
    baseYaw: 1.92,
    yawSpeed: -0.88,
    pitch: 1.28,
    pitchNutation: 0.14,
    pitchFreq: 0.75,
    distance: 11.4,
    baseRoll: 0.0,
    rollSpeed: 0.95,
    rollOscAmp: 0.12,
    rollOscFreq: 1.1,
    fovBias: 6,
    lookOffsetX: 0.0,
    lookOffsetY: 0.0,
    lookOffsetZ: 0.0,
  },
  {
    // 3. Dutch low-angle underpass sweeping beneath the chaotic wings
    duration: 4.6,
    baseYaw: -0.92,
    yawSpeed: 0.56,
    pitch: -0.58,
    pitchNutation: 0.18,
    pitchFreq: 0.85,
    distance: 8.8,
    baseRoll: -0.54,
    rollSpeed: -0.28,
    rollOscAmp: 0.22,
    rollOscFreq: 1.25,
    fovBias: 4,
    lookOffsetX: -0.45,
    lookOffsetY: 0.4,
    lookOffsetZ: 0.15,
  },
  {
    // 4. Hyper-close core skim: extreme proximity inside the attractor throat
    duration: 3.6,
    baseYaw: 2.74,
    yawSpeed: -0.78,
    pitch: -0.08,
    pitchNutation: 0.28,
    pitchFreq: 1.15,
    distance: 5.6,
    baseRoll: 0.68,
    rollSpeed: -0.58,
    rollOscAmp: 0.24,
    rollOscFreq: 1.65,
    fovBias: 12,
    lookOffsetX: 0.25,
    lookOffsetY: 0.25,
    lookOffsetZ: -0.25,
  },
  {
    // 5. Inverted barrel-roll whip-orbit
    duration: 4.8,
    baseYaw: 3.82,
    yawSpeed: 0.74,
    pitch: 0.42,
    pitchNutation: 0.22,
    pitchFreq: 0.8,
    distance: 12.6,
    baseRoll: Math.PI * 0.75,
    rollSpeed: 0.86,
    rollOscAmp: 0.16,
    rollOscFreq: 1.0,
    fovBias: 3,
    lookOffsetX: 0.0,
    lookOffsetY: -0.15,
    lookOffsetZ: 0.0,
  },
  {
    // 6. Swooping diagonal slingshot through the mirror wing junction
    duration: 4.0,
    baseYaw: -2.14,
    yawSpeed: -0.66,
    pitch: 0.66,
    pitchNutation: 0.32,
    pitchFreq: 1.05,
    distance: 7.3,
    baseRoll: -0.46,
    rollSpeed: 0.48,
    rollOscAmp: 0.2,
    rollOscFreq: 1.35,
    fovBias: 8,
    lookOffsetX: -0.3,
    lookOffsetY: -0.25,
    lookOffsetZ: 0.3,
  },
  {
    // 7. Abyssal upward spiral looking straight up the luminous funnel
    duration: 4.4,
    baseYaw: 0.96,
    yawSpeed: 0.94,
    pitch: -1.14,
    pitchNutation: 0.16,
    pitchFreq: 0.95,
    distance: 9.8,
    baseRoll: 0.26,
    rollSpeed: -0.82,
    rollOscAmp: 0.15,
    rollOscFreq: 1.2,
    fovBias: 6,
    lookOffsetX: 0.0,
    lookOffsetY: 0.35,
    lookOffsetZ: 0.0,
  },
  {
    // 8. Wide psychedelic panorama whip framing both interlocking manifolds
    duration: 5.2,
    baseYaw: 4.62,
    yawSpeed: -0.54,
    pitch: 0.28,
    pitchNutation: 0.26,
    pitchFreq: 0.7,
    distance: 15.0,
    baseRoll: -0.22,
    rollSpeed: 0.32,
    rollOscAmp: 0.14,
    rollOscFreq: 0.9,
    fovBias: 0,
    lookOffsetX: 0.0,
    lookOffsetY: 0.0,
    lookOffsetZ: 0.0,
  },
];

const ATTRACTOR_VERTEX = /* glsl */ `
#define NUM_POINTS ${NUM_POINTS.toFixed(1)}
#define TAU 6.2831853

attribute float aIndex;
attribute float aStrand;

uniform float uTime;
uniform float uWavePhase;
uniform float uSubBass;
uniform float uBass;
uniform float uHighs;
uniform float uOnsetFlux;
uniform float uBeat;
uniform float uDownbeat;
uniform float uIntensity;
uniform float uGradeMix;
uniform float uLayerPhase;
uniform float uLayerGain;
uniform float uMirrorSign;
uniform sampler2D uSpectrum;
uniform vec3 uPrimary;
uniform vec3 uSecondary;
uniform vec3 uAccent;

varying vec3 vColor;

// Iridescent ultraviolet -> magenta -> cyan -> gold -> acid-lime spectral palette
vec3 psychedelicPalette(float t) {
  vec3 a = vec3(0.52, 0.44, 0.56);
  vec3 b = vec3(0.48, 0.46, 0.44);
  vec3 c = vec3(1.0, 1.0, 1.0);
  vec3 d = vec3(0.78, 0.14, 0.42);
  return a + b * cos(TAU * (c * t + d));
}

void main() {
  float normIdx = aIndex / NUM_POINTS;
  float tailAttenuation = exp(-normIdx * 1.95);

  // Sample real-time 128-bin NEON FFT along the chaotic strand
  float specU1 = fract(normIdx * 2.6 + aStrand * 0.23 - uWavePhase * 0.08 * uMirrorSign);
  float specU2 = clamp(normIdx * 0.78 + 0.04, 0.0, 1.0);
  float specFast = texture2D(uSpectrum, vec2(specU1, 0.5)).r;
  float specBand = texture2D(uSpectrum, vec2(specU2, 0.5)).r;
  float specEnergy = max(specFast, specBand * 0.85);

  // 3D audio-reactive harmonic ripple so strands physically vibrate on kicks & snares
  float rippleAmp =
    (uBass * 0.22 + uBeat * 0.20 + uOnsetFlux * 0.22 + specEnergy * 0.24) *
    (0.32 + 0.68 * tailAttenuation);
  vec3 harmonicDisp = vec3(
    sin(position.y * 0.55 + uTime * 4.4 * uMirrorSign + normIdx * 26.0 + aStrand * 1.7),
    cos(position.z * 0.55 - uTime * 3.8 * uMirrorSign + normIdx * 22.0 + aStrand * 2.3),
    sin(position.x * 0.55 + uTime * 4.1 * uMirrorSign - normIdx * 24.0 + aStrand * 1.1)
  ) * rippleAmp;

  vec3 displaced = position + harmonicDisp;
  vec4 mvPosition = modelViewMatrix * vec4(displaced, 1.0);
  gl_Position = projectionMatrix * mvPosition;

  // Counter-propagating double soliton waves
  float r = length(displaced);
  float spatialWarp =
    sin(r * 0.14 - uTime * 1.6 * uMirrorSign) *
    (0.18 + uSubBass * 0.16 + uDownbeat * 0.14 + specEnergy * 0.12);

  float phaseFwd = normIdx * 10.5 - uWavePhase + aStrand * 0.27 + spatialWarp + uLayerPhase;
  float phaseRev = normIdx * 7.5 + uWavePhase * 1.32 + aStrand * 0.43 - spatialWarp * 0.85 - uLayerPhase;

  float solitonFwd = pow(0.5 + 0.5 * sin(TAU * phaseFwd), 3.4);
  float solitonRev = pow(0.5 + 0.5 * sin(TAU * phaseRev), 4.2);
  float interference = solitonFwd * solitonRev;
  float solitonEnergy = clamp(solitonFwd * 0.85 + solitonRev * 0.72 + interference * 1.65, 0.0, 2.2);

  // High-frequency iridescent spectral cycling modulated by FFT & transients
  float dispersion = 0.92 + uOnsetFlux * 0.42 + uBeat * 0.24 + uHighs * 0.35;
  float colorPhase =
    phaseFwd * dispersion +
    specEnergy * 0.42 +
    uTime * 0.22 * uMirrorSign +
    uDownbeat * 0.25 +
    uLayerPhase;
  vec3 iridA = psychedelicPalette(colorPhase);
  vec3 iridB = psychedelicPalette(phaseRev * 0.75 + uLayerPhase + 0.35 + uTime * 0.14);
  vec3 spectralColor = mix(iridA, iridB, clamp(solitonRev * 0.55 + specFast * 0.35, 0.0, 1.0));

  // Strong structural color-grade on buildups & drops using primary/secondary/accent
  vec3 sectionBase = mix(uSecondary, uPrimary, clamp(solitonFwd * 0.75 + specEnergy * 0.55, 0.0, 1.0));
  vec3 sectionHot = mix(
    sectionBase,
    uAccent,
    clamp(interference * 0.95 + uDownbeat * 0.45 + specFast * 0.35, 0.0, 1.0)
  );
  vec3 gradedPulse = mix(spectralColor, sectionHot, uGradeMix);

  // Luminous quiescent manifold body with subtle FFT shimmer
  vec3 manifoldHue = mix(
    psychedelicPalette(normIdx * 1.6 + uLayerPhase + uTime * 0.08),
    uSecondary,
    uGradeMix * 0.65
  );
  vec3 baseColor =
    manifoldHue *
    (0.11 + 0.26 * tailAttenuation + specBand * 0.24) *
    (0.85 + uBass * 0.35);

  // Active double-soliton plasma pulse boosted by audio, FFT, and beat peaks
  float pulseBoost =
    0.95 +
    uSubBass * 0.45 +
    uOnsetFlux * 0.42 +
    uBeat * 0.38 +
    uDownbeat * 0.58 +
    specEnergy * 0.55;

  // Leading-head hot flash so fast tips burn visibly along the trajectories
  float headFlash = exp(-normIdx * 42.0) * (0.65 + uBeat * 0.5 + uDownbeat * 0.7);
  vec3 headTint = mix(gradedPulse, uAccent, 0.65) * headFlash;

  vec3 activePulse =
    gradedPulse *
    solitonEnergy *
    (0.36 + 0.62 * tailAttenuation) *
    pulseBoost *
    clamp(uIntensity, 0.75, 1.48);

  vColor = (baseColor + activePulse + headTint) * uLayerGain;
}
`;

const ATTRACTOR_FRAGMENT = /* glsl */ `
varying vec3 vColor;

void main() {
  gl_FragColor = vec4(vColor, 1.0);
}
`;

const HEAD_ORB_VERTEX = /* glsl */ `
#define TAU 6.2831853

attribute float aOrbRank;
attribute float aStrand;

uniform float uTime;
uniform float uSubBass;
uniform float uHighs;
uniform float uBeat;
uniform float uDownbeat;
uniform float uIntensity;
uniform float uGradeMix;
uniform float uLayerPhase;
uniform float uLayerGain;
uniform float uPixelRatio;
uniform vec3 uPrimary;
uniform vec3 uAccent;

varying vec3 vColor;
varying float vCoreWeight;

vec3 psychedelicPalette(float t) {
  vec3 a = vec3(0.54, 0.46, 0.58);
  vec3 b = vec3(0.46, 0.44, 0.42);
  vec3 c = vec3(1.0, 1.0, 1.0);
  vec3 d = vec3(0.78, 0.14, 0.42);
  return a + b * cos(TAU * (c * t + d));
}

void main() {
  vec4 mvPosition = modelViewMatrix * vec4(position, 1.0);
  gl_Position = projectionMatrix * mvPosition;

  // Leading tip (rank 0) is a blazing plasma comet head; trailing sparks taper off
  float rankFade = exp(-aOrbRank * 0.58);
  float sizeBase =
    (115.0 * rankFade + 22.0) *
    (1.0 + uSubBass * 0.42 + uBeat * 0.45 + uDownbeat * 0.65 + uHighs * 0.25) *
    clamp(uIntensity, 0.8, 1.45);
  float dist = max(1.8, -mvPosition.z);
  gl_PointSize = clamp((sizeBase * uPixelRatio) / dist, 3.0, 68.0 * uPixelRatio);

  float huePhase = uTime * 0.35 + aStrand * 0.26 + uLayerPhase + aOrbRank * 0.08;
  vec3 orbSpectrum = psychedelicPalette(huePhase);
  vec3 graded = mix(orbSpectrum, mix(uPrimary, uAccent, 0.65), uGradeMix * 0.78);
  vec3 hotCore = mix(graded, vec3(1.0, 0.98, 1.0), 0.35 * rankFade + uDownbeat * 0.25);

  vColor = hotCore * (0.75 + 0.95 * rankFade) * uLayerGain;
  vCoreWeight = rankFade;
}
`;

const HEAD_ORB_FRAGMENT = /* glsl */ `
varying vec3 vColor;
varying float vCoreWeight;

void main() {
  vec2 c = gl_PointCoord - vec2(0.5);
  float d2 = dot(c, c);
  if (d2 > 0.25) discard;

  // Hot plasma core + wide luminous additive halo
  float core = exp(-d2 * 36.0) * (0.85 + 0.55 * vCoreWeight);
  float halo = exp(-d2 * 10.5) * 0.75;
  float alpha = clamp(core + halo, 0.0, 1.0);
  vec3 rgb = vColor * (halo + core * 1.55) + vec3(core * 0.55 * vCoreWeight);

  gl_FragColor = vec4(rgb, alpha);
}
`;

/**
 * High-energy, psychedelic Three.js Halvorsen strange attractor with 4 fast
 * RK4-integrated chaotic strands, a counter-rotating inverted mirror manifold,
 * 128-bin NEON FFT double-soliton waves, plasma head-orbs, and 8 dynamic
 * beat-cut camera angles with live roll and FOV pumping.
 */
export function createAttractorScene(ctx: SceneContext): VisualizerSceneModule {
  const group = new THREE.Group();
  const primaryPivot = new THREE.Group();
  const primaryCentered = new THREE.Group();
  const mirrorPivot = new THREE.Group();
  const mirrorCentered = new THREE.Group();

  // Mirror manifold is inverted across X and Z so its chaotic wings interlock
  mirrorPivot.scale.set(-1, 1, -1);

  primaryPivot.add(primaryCentered);
  mirrorPivot.add(mirrorCentered);
  group.add(primaryPivot, mirrorPivot);

  const initialCameraFov = ctx.camera.fov;

  // Mutable strand states initialized from immutable seeds
  const strandStates: StrandState[] = INITIAL_SEEDS.map((seed) => ({
    x: seed.x,
    y: seed.y,
    z: seed.z,
  }));

  // Pre-allocated RK4 scratch derivatives (zero per-frame allocations)
  const k1: [number, number, number] = [0, 0, 0];
  const k2: [number, number, number] = [0, 0, 0];
  const k3: [number, number, number] = [0, 0, 0];
  const k4: [number, number, number] = [0, 0, 0];

  // Pre-allocated camera scratch vectors (zero per-frame allocations)
  const camPos = new THREE.Vector3();
  const lookTarget = new THREE.Vector3();
  const camForward = new THREE.Vector3();
  const camRight = new THREE.Vector3();
  const camUpBase = new THREE.Vector3();
  const worldUpY = new THREE.Vector3(0, 1, 0);
  const worldUpZ = new THREE.Vector3(0, 0, 1);

  function halvorsenDerivatives(
    x: number,
    y: number,
    z: number,
    out: [number, number, number],
  ): void {
    out[0] = -A * x - 4.0 * y - 4.0 * z - y * y;
    out[1] = -A * y - 4.0 * z - 4.0 * x - z * z;
    out[2] = -A * z - 4.0 * x - 4.0 * y - x * x;
  }

  function stepRK4Single(s: StrandState, dt: number, strandIdx: number): void {
    halvorsenDerivatives(s.x, s.y, s.z, k1);

    halvorsenDerivatives(
      s.x + 0.5 * dt * k1[0],
      s.y + 0.5 * dt * k1[1],
      s.z + 0.5 * dt * k1[2],
      k2,
    );

    halvorsenDerivatives(
      s.x + 0.5 * dt * k2[0],
      s.y + 0.5 * dt * k2[1],
      s.z + 0.5 * dt * k2[2],
      k3,
    );

    halvorsenDerivatives(
      s.x + dt * k3[0],
      s.y + dt * k3[1],
      s.z + dt * k3[2],
      k4,
    );

    s.x += (dt / 6.0) * (k1[0] + 2.0 * k2[0] + 2.0 * k3[0] + k4[0]);
    s.y += (dt / 6.0) * (k1[1] + 2.0 * k2[1] + 2.0 * k3[1] + k4[1]);
    s.z += (dt / 6.0) * (k1[2] + 2.0 * k2[2] + 2.0 * k3[2] + k4[2]);

    const l1 = Math.abs(s.x) + Math.abs(s.y) + Math.abs(s.z);
    if (!Number.isFinite(l1) || l1 > MAX_STATE_L1) {
      const seed = INITIAL_SEEDS[strandIdx];
      s.x = seed.x;
      s.y = seed.y;
      s.z = seed.z;
    }
  }

  // Per-strand position buffers in [Newest -> Oldest] order
  const strandPositions: Float32Array[] = [];
  const positionAttributes: THREE.BufferAttribute[] = [];
  const geometries: THREE.BufferGeometry[] = [];

  // Shared static vertex index attribute [0 .. NUM_POINTS - 1]
  const pointIndices = new Float32Array(NUM_POINTS);
  for (let i = 0; i < NUM_POINTS; i += 1) {
    pointIndices[i] = i;
  }
  const sharedIndexAttr = new THREE.BufferAttribute(pointIndices, 1);

  for (let s = 0; s < NUM_STRANDS; s += 1) {
    strandPositions.push(new Float32Array(NUM_POINTS * 3));
  }

  // Pre-warm: burn initial transients onto the chaotic manifold
  for (let i = 0; i < BURN_IN_STEPS; i += 1) {
    for (let s = 0; s < NUM_STRANDS; s += 1) {
      stepRK4Single(strandStates[s], DT, s);
    }
  }

  // Populate initial trajectory in [Newest -> Oldest] sequence
  let sumX = 0;
  let sumY = 0;
  let sumZ = 0;

  for (let i = 0; i < NUM_POINTS; i += 1) {
    const pointIdx = NUM_POINTS - 1 - i;
    const baseIdx = pointIdx * 3;
    for (let s = 0; s < NUM_STRANDS; s += 1) {
      const state = strandStates[s];
      stepRK4Single(state, DT, s);

      const buf = strandPositions[s];
      buf[baseIdx] = state.x;
      buf[baseIdx + 1] = state.y;
      buf[baseIdx + 2] = state.z;

      sumX += state.x;
      sumY += state.y;
      sumZ += state.z;
    }
  }

  let centroidX = sumX / TOTAL_VERTICES;
  let centroidY = sumY / TOTAL_VERTICES;
  let centroidZ = sumZ / TOTAL_VERTICES;
  primaryCentered.position.set(-centroidX, -centroidY, -centroidZ);
  mirrorCentered.position.set(-centroidX, -centroidY, -centroidZ);

  // Shared uniform factory for primary & psychedelic mirror line materials
  function createLineUniforms(
    layerPhase: number,
    layerGain: number,
    mirrorSign: number,
  ): Record<string, THREE.IUniform> {
    return {
      uTime: { value: 0 },
      uWavePhase: { value: 0 },
      uSubBass: { value: 0 },
      uBass: { value: 0 },
      uHighs: { value: 0 },
      uOnsetFlux: { value: 0 },
      uBeat: { value: 0 },
      uDownbeat: { value: 0 },
      uIntensity: { value: 1.0 },
      uGradeMix: { value: 0.24 },
      uLayerPhase: { value: layerPhase },
      uLayerGain: { value: layerGain },
      uMirrorSign: { value: mirrorSign },
      uSpectrum: { value: ctx.spectrumTexture },
      uPrimary: { value: ctx.primaryColor },
      uSecondary: { value: ctx.secondaryColor },
      uAccent: { value: ctx.accentColor },
    };
  }

  const primaryUniforms = createLineUniforms(0.0, 1.0, 1.0);
  const mirrorUniforms = createLineUniforms(0.47, 0.78, -1.0);

  const primaryMaterial = new THREE.ShaderMaterial({
    vertexShader: ATTRACTOR_VERTEX,
    fragmentShader: ATTRACTOR_FRAGMENT,
    uniforms: primaryUniforms,
    blending: THREE.AdditiveBlending,
    depthTest: false,
    depthWrite: false,
    transparent: true,
  });

  const mirrorMaterial = new THREE.ShaderMaterial({
    vertexShader: ATTRACTOR_VERTEX,
    fragmentShader: ATTRACTOR_FRAGMENT,
    uniforms: mirrorUniforms,
    blending: THREE.AdditiveBlending,
    depthTest: false,
    depthWrite: false,
    transparent: true,
  });

  for (let s = 0; s < NUM_STRANDS; s += 1) {
    const posAttr = new THREE.BufferAttribute(strandPositions[s], 3);
    posAttr.setUsage(THREE.DynamicDrawUsage);
    positionAttributes.push(posAttr);

    const strandArray = new Float32Array(NUM_POINTS);
    strandArray.fill(s);
    const strandAttr = new THREE.BufferAttribute(strandArray, 1);

    const geo = new THREE.BufferGeometry();
    geo.setAttribute("position", posAttr);
    geo.setAttribute("aIndex", sharedIndexAttr);
    geo.setAttribute("aStrand", strandAttr);
    geometries.push(geo);

    const primaryLine = new THREE.Line(geo, primaryMaterial);
    primaryLine.frustumCulled = false;
    primaryCentered.add(primaryLine);

    // Reuse the exact same BufferGeometry for the counter-rotating mirror layer
    const mirrorLine = new THREE.Line(geo, mirrorMaterial);
    mirrorLine.frustumCulled = false;
    mirrorCentered.add(mirrorLine);
  }

  // Additive plasma head-orbs riding the leading tips of all 4 strands (both layers)
  const headPositions = new Float32Array(TOTAL_ORBS * 3);
  const headRanks = new Float32Array(TOTAL_ORBS);
  const headStrands = new Float32Array(TOTAL_ORBS);

  for (let s = 0; s < NUM_STRANDS; s += 1) {
    const buf = strandPositions[s];
    for (let o = 0; o < ORBS_PER_STRAND; o += 1) {
      const idx = s * ORBS_PER_STRAND + o;
      const src = ORB_OFFSETS[o] * 3;
      headPositions[idx * 3] = buf[src];
      headPositions[idx * 3 + 1] = buf[src + 1];
      headPositions[idx * 3 + 2] = buf[src + 2];
      headRanks[idx] = o;
      headStrands[idx] = s;
    }
  }

  const headPosAttr = new THREE.BufferAttribute(headPositions, 3);
  headPosAttr.setUsage(THREE.DynamicDrawUsage);
  const headGeo = new THREE.BufferGeometry();
  headGeo.setAttribute("position", headPosAttr);
  headGeo.setAttribute("aOrbRank", new THREE.BufferAttribute(headRanks, 1));
  headGeo.setAttribute("aStrand", new THREE.BufferAttribute(headStrands, 1));

  const pixelRatio =
    typeof window !== "undefined"
      ? Math.min(window.devicePixelRatio || 1, 2)
      : 1;

  function createHeadUniforms(
    layerPhase: number,
    layerGain: number,
  ): Record<string, THREE.IUniform> {
    return {
      uTime: { value: 0 },
      uSubBass: { value: 0 },
      uHighs: { value: 0 },
      uBeat: { value: 0 },
      uDownbeat: { value: 0 },
      uIntensity: { value: 1.0 },
      uGradeMix: { value: 0.24 },
      uLayerPhase: { value: layerPhase },
      uLayerGain: { value: layerGain },
      uPixelRatio: { value: pixelRatio },
      uPrimary: { value: ctx.primaryColor },
      uAccent: { value: ctx.accentColor },
    };
  }

  const primaryHeadUniforms = createHeadUniforms(0.0, 1.0);
  const mirrorHeadUniforms = createHeadUniforms(0.47, 0.82);

  const primaryHeadMaterial = new THREE.ShaderMaterial({
    vertexShader: HEAD_ORB_VERTEX,
    fragmentShader: HEAD_ORB_FRAGMENT,
    uniforms: primaryHeadUniforms,
    blending: THREE.AdditiveBlending,
    depthTest: false,
    depthWrite: false,
    transparent: true,
  });

  const mirrorHeadMaterial = new THREE.ShaderMaterial({
    vertexShader: HEAD_ORB_VERTEX,
    fragmentShader: HEAD_ORB_FRAGMENT,
    uniforms: mirrorHeadUniforms,
    blending: THREE.AdditiveBlending,
    depthTest: false,
    depthWrite: false,
    transparent: true,
  });

  const primaryHeads = new THREE.Points(headGeo, primaryHeadMaterial);
  primaryHeads.frustumCulled = false;
  primaryCentered.add(primaryHeads);

  const mirrorHeads = new THREE.Points(headGeo, mirrorHeadMaterial);
  mirrorHeads.frustumCulled = false;
  mirrorCentered.add(mirrorHeads);

  // Camera hard-cut choreography state
  let currentShotIdx = 0;
  let shotTime = 0;
  let shotYaw = SHOTS[0].baseYaw;
  let shotRoll = SHOTS[0].baseRoll;
  let currentFov = 64;
  let lastCutBar = -1;
  let lastSectionKind: string | null = null;
  let lastSectionStart = -1;

  // Smoothed audio / soliton / rotational state
  let wavePhase = 0;
  let smoothSubBass = 0;
  let smoothBass = 0;
  let smoothHighs = 0;
  let smoothFlux = 0;
  let smoothGradeMix = 0.24;
  let mirrorSpinY = 0;
  let mirrorSpinX = 0;
  let mirrorSpinZ = 0;
  let primarySpinZ = 0;

  function cutToNextShot(): void {
    shotTime = 0;
    currentShotIdx = (currentShotIdx + 1) % SHOTS.length;
    const nextShot = SHOTS[currentShotIdx];
    shotYaw = nextShot.baseYaw;
    shotRoll = nextShot.baseRoll;
  }

  function stepAttractor(subSteps: number): void {
    const keepFloats = (NUM_POINTS - subSteps) * 3;
    const shiftFloats = subSteps * 3;

    for (let s = 0; s < NUM_STRANDS; s += 1) {
      const state = strandStates[s];
      const buf = strandPositions[s];

      // Subtract the `subSteps` oldest evicted vertices from the running centroid sum
      for (let k = NUM_POINTS - subSteps; k < NUM_POINTS; k += 1) {
        const off = k * 3;
        sumX -= buf[off];
        sumY -= buf[off + 1];
        sumZ -= buf[off + 2];
      }

      // Single bulk shift per strand per frame (4-10x less memory bandwidth than per-substep)
      buf.copyWithin(shiftFloats, 0, keepFloats);

      // Write new RK4 points in [Newest -> Oldest] order at indices [0 .. subSteps - 1]
      for (let sub = 0; sub < subSteps; sub += 1) {
        stepRK4Single(state, DT, s);
        const writeIdx = (subSteps - 1 - sub) * 3;
        buf[writeIdx] = state.x;
        buf[writeIdx + 1] = state.y;
        buf[writeIdx + 2] = state.z;
        sumX += state.x;
        sumY += state.y;
        sumZ += state.z;
      }

      positionAttributes[s].needsUpdate = true;

      // Sync plasma head-orbs to the leading tips & trailing sparks
      for (let o = 0; o < ORBS_PER_STRAND; o += 1) {
        const dst = (s * ORBS_PER_STRAND + o) * 3;
        const src = ORB_OFFSETS[o] * 3;
        headPositions[dst] = buf[src];
        headPositions[dst + 1] = buf[src + 1];
        headPositions[dst + 2] = buf[src + 2];
      }
    }

    headPosAttr.needsUpdate = true;

    centroidX = sumX / TOTAL_VERTICES;
    centroidY = sumY / TOTAL_VERTICES;
    centroidZ = sumZ / TOTAL_VERTICES;
    primaryCentered.position.set(-centroidX, -centroidY, -centroidZ);
    mirrorCentered.position.set(-centroidX, -centroidY, -centroidZ);
  }

  function syncLineUniforms(
    u: Record<string, THREE.IUniform>,
    elapsed: number,
    intensity: number,
    beat: LiveBeatState,
    sceneCtx: SceneContext,
  ): void {
    u.uTime.value = elapsed;
    u.uWavePhase.value = wavePhase;
    u.uSubBass.value = smoothSubBass;
    u.uBass.value = smoothBass;
    u.uHighs.value = smoothHighs;
    u.uOnsetFlux.value = smoothFlux;
    u.uBeat.value = beat.beatPulse;
    u.uDownbeat.value = beat.downbeatPulse;
    u.uIntensity.value = intensity;
    u.uGradeMix.value = smoothGradeMix;
    u.uPrimary.value = sceneCtx.primaryColor;
    u.uSecondary.value = sceneCtx.secondaryColor;
    u.uAccent.value = sceneCtx.accentColor;
  }

  function syncHeadUniforms(
    u: Record<string, THREE.IUniform>,
    elapsed: number,
    intensity: number,
    beat: LiveBeatState,
    sceneCtx: SceneContext,
  ): void {
    u.uTime.value = elapsed;
    u.uSubBass.value = smoothSubBass;
    u.uHighs.value = smoothHighs;
    u.uBeat.value = beat.beatPulse;
    u.uDownbeat.value = beat.downbeatPulse;
    u.uIntensity.value = intensity;
    u.uGradeMix.value = smoothGradeMix;
    u.uPrimary.value = sceneCtx.primaryColor;
    u.uAccent.value = sceneCtx.accentColor;
  }

  function update(
    dt: number,
    elapsed: number,
    intensity: number,
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
    sceneCtx: SceneContext,
  ): void {
    const smoothRate = Math.min(1, dt * 12);
    smoothSubBass += (frame.subBass - smoothSubBass) * smoothRate;
    smoothBass += (frame.bass - smoothBass) * smoothRate;
    smoothHighs += (frame.highs - smoothHighs) * smoothRate;
    smoothFlux += (frame.onsetFlux - smoothFlux) * smoothRate;

    const section = beat.section;
    const sectionKind = section ? section.kind : null;
    const sectionStart = section ? section.start_sec : -1;
    const isDrop = sectionKind === "drop";
    const isBuildup = sectionKind === "buildup";

    // Strong structural color grading during buildups & drops
    let targetGradeMix = 0.24;
    if (isDrop) {
      targetGradeMix = 0.68;
    } else if (isBuildup) {
      targetGradeMix = 0.54;
    } else if (sectionKind === "breakdown") {
      targetGradeMix = 0.36;
    } else if (sectionKind === "verse") {
      targetGradeMix = 0.28;
    } else if (sectionKind === "intro" || sectionKind === "outro") {
      targetGradeMix = 0.22;
    }
    smoothGradeMix += (targetGradeMix - smoothGradeMix) * Math.min(1, dt * 4.5);

    // Advance Halvorsen RK4 simulation: dynamically scale from 4 up to 10 substeps
    if (dt > 0) {
      const kineticEnergy =
        smoothSubBass * 2.4 +
        smoothBass * 1.4 +
        smoothFlux * 1.6 +
        beat.beatPulse * 1.3 +
        beat.downbeatPulse * 1.8 +
        (isDrop ? 2.2 : isBuildup ? 1.1 : 0) +
        Math.max(0, intensity - 0.9) * 2.0;

      const subSteps = Math.min(
        MAX_SUB_STEPS,
        Math.max(BASE_SUB_STEPS, Math.round(BASE_SUB_STEPS + kineticEnergy)),
      );
      stepAttractor(subSteps);

      // Integrate double-soliton phase continuously at high kinetic energy
      const waveSpeed =
        0.95 +
        smoothSubBass * 1.15 +
        smoothFlux * 0.95 +
        beat.beatPulse * 0.72 +
        beat.downbeatPulse * 0.85 +
        (isDrop ? 0.65 : 0);
      wavePhase += dt * waveSpeed;

      // Counter-rotating psychedelic mirror manifold + subtle primary twist
      const spinBoost =
        1.0 +
        smoothSubBass * 1.1 +
        beat.beatPulse * 0.8 +
        beat.downbeatPulse * 1.2 +
        (isDrop ? 0.85 : 0);
      mirrorSpinY -= dt * 0.34 * spinBoost;
      mirrorSpinX += dt * 0.21 * spinBoost;
      mirrorSpinZ += dt * 0.27 * spinBoost;
      primarySpinZ += dt * 0.11 * spinBoost;

      primaryPivot.rotation.set(
        Math.sin(elapsed * 0.45) * 0.12,
        0,
        primarySpinZ,
      );
      mirrorPivot.rotation.set(mirrorSpinX, mirrorSpinY, mirrorSpinZ);
    }

    // Update all shader uniforms (zero allocation)
    syncLineUniforms(primaryUniforms, elapsed, intensity, beat, sceneCtx);
    syncLineUniforms(mirrorUniforms, elapsed, intensity, beat, sceneCtx);
    syncHeadUniforms(primaryHeadUniforms, elapsed, intensity, beat, sceneCtx);
    syncHeadUniforms(mirrorHeadUniforms, elapsed, intensity, beat, sceneCtx);

    // Camera hard-cut choreography:
    // - Immediate cut on structural section transitions
    // - Cut every 2 bars on drops, every 4 bars otherwise
    // - 3.6–5.2s fallback timer when no beat structure is loaded
    shotTime += dt;
    let didCut = false;

    const hasBeatStructure =
      section !== null ||
      beat.downbeatPulse > 0 ||
      beat.beatPulse > 0 ||
      beat.barNumber > 1;
    const cutIntervalBars = isDrop ? 2 : 4;

    if (
      sectionKind !== null &&
      lastSectionKind !== null &&
      (sectionKind !== lastSectionKind || sectionStart !== lastSectionStart)
    ) {
      cutToNextShot();
      didCut = true;
      lastCutBar = beat.barNumber;
    } else if (
      beat.downbeatPulse > 0.85 &&
      beat.barNumber > 0 &&
      beat.barNumber % cutIntervalBars === 0 &&
      beat.barNumber !== lastCutBar &&
      shotTime > 0.75
    ) {
      cutToNextShot();
      didCut = true;
      lastCutBar = beat.barNumber;
    } else if (
      !hasBeatStructure &&
      shotTime >= SHOTS[currentShotIdx].duration
    ) {
      cutToNextShot();
      didCut = true;
    }

    lastSectionKind = sectionKind;
    lastSectionStart = sectionStart;

    const currentShot = SHOTS[currentShotIdx];
    const motionBoost =
      1.0 +
      smoothSubBass * 0.65 +
      beat.beatPulse * 0.55 +
      (isDrop ? 0.52 : isBuildup ? 0.25 : 0);

    if (!didCut) {
      shotYaw += currentShot.yawSpeed * motionBoost * dt;
      shotRoll += currentShot.rollSpeed * motionBoost * dt;
    }

    const pitch =
      currentShot.pitch +
      Math.sin(elapsed * currentShot.pitchFreq) * currentShot.pitchNutation;

    // Beat-locked camera punch-in & roll kick alternating on every beat
    const zoomKick =
      beat.beatPulse * 0.88 +
      beat.downbeatPulse * 1.7 +
      smoothSubBass * 0.95 +
      (isDrop ? 0.55 : 0);
    const r = Math.max(4.2, currentShot.distance - zoomKick);

    const cosPitch = Math.cos(pitch);
    camPos.set(
      r * cosPitch * Math.sin(shotYaw),
      r * Math.sin(pitch),
      r * cosPitch * Math.cos(shotYaw),
    );

    lookTarget.set(
      currentShot.lookOffsetX,
      currentShot.lookOffsetY,
      currentShot.lookOffsetZ,
    );

    // Gimbal-lock-free Dutch-angle & spinning camera roll via orthonormal basis
    camForward.subVectors(lookTarget, camPos).normalize();
    const refUp = Math.abs(camForward.y) > 0.95 ? worldUpZ : worldUpY;
    camRight.crossVectors(camForward, refUp).normalize();
    camUpBase.crossVectors(camRight, camForward).normalize();

    const beatSign = beat.beatInBar % 2 === 0 ? 1 : -1;
    const rollKick =
      beatSign * (beat.beatPulse * 0.14 + beat.downbeatPulse * 0.28);
    const rollAngle =
      shotRoll +
      Math.sin(elapsed * currentShot.rollOscFreq) * currentShot.rollOscAmp +
      rollKick;
    const cosRoll = Math.cos(rollAngle);
    const sinRoll = Math.sin(rollAngle);

    sceneCtx.camera.up.set(
      camUpBase.x * cosRoll + camRight.x * sinRoll,
      camUpBase.y * cosRoll + camRight.y * sinRoll,
      camUpBase.z * cosRoll + camRight.z * sinRoll,
    );
    sceneCtx.camera.position.copy(camPos);
    sceneCtx.camera.lookAt(lookTarget);

    // Dynamic FOV pumping: 64 deg base surging to 82-90 deg on drops & hits
    const targetFov = Math.min(
      91,
      64 +
        currentShot.fovBias * 0.6 +
        smoothSubBass * 10.5 +
        beat.beatPulse * 5.8 +
        beat.downbeatPulse * 11.5 +
        (isDrop ? 7.5 : isBuildup ? 3.5 : 0),
    );
    const fovRate =
      targetFov > currentFov ? Math.min(1, dt * 16) : Math.min(1, dt * 6.5);
    currentFov += (targetFov - currentFov) * fovRate;

    if (Math.abs(sceneCtx.camera.fov - currentFov) > 0.08) {
      sceneCtx.camera.fov = currentFov;
      sceneCtx.camera.updateProjectionMatrix();
    }
  }

  function dispose(): void {
    for (let s = 0; s < geometries.length; s += 1) {
      geometries[s].dispose();
    }
    headGeo.dispose();
    primaryMaterial.dispose();
    mirrorMaterial.dispose();
    primaryHeadMaterial.dispose();
    mirrorHeadMaterial.dispose();

    primaryCentered.clear();
    mirrorCentered.clear();
    primaryPivot.clear();
    mirrorPivot.clear();
    group.clear();

    // Restore default camera orientation & FOV cleanly
    ctx.camera.up.set(0, 1, 0);
    if (Math.abs(ctx.camera.fov - initialCameraFov) > 0.01) {
      ctx.camera.fov = initialCameraFov;
      ctx.camera.updateProjectionMatrix();
    }
  }

  return {
    group,
    update,
    dispose,
  };
}
