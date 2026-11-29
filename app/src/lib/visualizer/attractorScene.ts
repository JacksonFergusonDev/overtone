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

/** Smooth RK4 substep bounds: 2 (calm/intro) up to 4 (drops/high energy). */
const BASE_SUB_STEPS = 2;
const MAX_SUB_STEPS = 4;

/** Fixed RK4 integration step size (stable for Halvorsen at A = 1.4). */
const DT = 0.012;

/** Escape-guard L1 norm bound to keep trajectories safely on the manifold. */
const MAX_STATE_L1 = 60.0;

/** Burn-in iterations to settle initial seeds onto the chaotic manifold. */
const BURN_IN_STEPS = 2500;

/** Maximum camera banking roll (±12 degrees in radians). */
const MAX_ROLL_RAD = (12 * Math.PI) / 180;

/** Camera FOV bounds (gentle musical breath, never dizzying). */
const BASE_FOV = 58;
const MAX_FOV = 66;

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
  readonly yawDelta: number;
  readonly yawSpeed: number;
  readonly pitch: number;
  readonly pitchNutation: number;
  readonly pitchFreq: number;
  readonly distance: number;
  readonly bankAngle: number;
  readonly bankOscAmp: number;
  readonly bankOscFreq: number;
  readonly fovBias: number;
  readonly lookOffsetX: number;
  readonly lookOffsetY: number;
  readonly lookOffsetZ: number;
}

/** 6 varied, scenic camera angles gliding smoothly around the Halvorsen wings. */
const SHOTS: readonly CameraShot[] = [
  {
    // 1. Wing skim panorama sweeping close along the luminous butterfly folds
    duration: 11.0,
    yawDelta: 0.95,
    yawSpeed: 0.15,
    pitch: 0.14,
    pitchNutation: 0.09,
    pitchFreq: 0.28,
    distance: 14.0,
    bankAngle: 0.12,
    bankOscAmp: 0.03,
    bankOscFreq: 0.32,
    fovBias: 1.5,
    lookOffsetX: 0.22,
    lookOffsetY: -0.1,
    lookOffsetZ: 0.0,
  },
  {
    // 2. Graceful high-angle spiral revealing the 3-fold chaotic symmetry
    duration: 11.5,
    yawDelta: -1.05,
    yawSpeed: -0.13,
    pitch: 0.86,
    pitchNutation: 0.07,
    pitchFreq: 0.24,
    distance: 14.6,
    bankAngle: -0.1,
    bankOscAmp: 0.025,
    bankOscFreq: 0.26,
    fovBias: 0.8,
    lookOffsetX: 0.0,
    lookOffsetY: 0.0,
    lookOffsetZ: 0.0,
  },
  {
    // 3. Low-angle wing sweep soaring beneath the glowing ribbons
    duration: 10.5,
    yawDelta: 1.15,
    yawSpeed: 0.16,
    pitch: -0.44,
    pitchNutation: 0.08,
    pitchFreq: 0.3,
    distance: 12.3,
    bankAngle: -0.15,
    bankOscAmp: 0.03,
    bankOscFreq: 0.35,
    fovBias: 2.0,
    lookOffsetX: -0.24,
    lookOffsetY: 0.26,
    lookOffsetZ: 0.1,
  },
  {
    // 4. Wide cosmic vista framing all four trails in full balance
    duration: 12.0,
    yawDelta: 0.9,
    yawSpeed: 0.11,
    pitch: 0.26,
    pitchNutation: 0.1,
    pitchFreq: 0.22,
    distance: 16.8,
    bankAngle: 0.08,
    bankOscAmp: 0.025,
    bankOscFreq: 0.24,
    fovBias: 0.0,
    lookOffsetX: 0.0,
    lookOffsetY: 0.0,
    lookOffsetZ: 0.0,
  },
  {
    // 5. Diagonal wing glide descending across the outer ribbon arcs
    duration: 10.8,
    yawDelta: -1.1,
    yawSpeed: -0.15,
    pitch: 0.52,
    pitchNutation: 0.1,
    pitchFreq: 0.27,
    distance: 12.2,
    bankAngle: 0.15,
    bankOscAmp: 0.03,
    bankOscFreq: 0.31,
    fovBias: 1.4,
    lookOffsetX: 0.18,
    lookOffsetY: -0.16,
    lookOffsetZ: -0.14,
  },
  {
    // 6. Hypnotic upward gaze into the attractor's luminous funnel
    duration: 11.2,
    yawDelta: 1.05,
    yawSpeed: 0.13,
    pitch: -0.66,
    pitchNutation: 0.07,
    pitchFreq: 0.25,
    distance: 13.4,
    bankAngle: -0.11,
    bankOscAmp: 0.028,
    bankOscFreq: 0.28,
    fovBias: 1.0,
    lookOffsetX: 0.0,
    lookOffsetY: 0.22,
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
uniform float uMids;
uniform float uBeat;
uniform float uDownbeat;
uniform float uIntensity;
uniform float uGradeMix;
uniform sampler2D uSpectrum;
uniform vec3 uPrimary;
uniform vec3 uAccent;

varying vec3 vColor;
varying float vOpacity;

// Wide iridescent bioluminescent sweep:
// deep indigo -> cyan/teal -> electric violet -> magenta
vec3 iridescentPalette(float t) {
  vec3 a = vec3(0.44, 0.40, 0.76);
  vec3 b = vec3(0.42, 0.38, 0.22);
  vec3 c = vec3(1.0, 1.0, 1.0);
  vec3 d = vec3(0.80, 0.38, 0.95);
  return a + b * cos(TAU * (c * t + d));
}

void main() {
  vec4 view = modelViewMatrix * vec4(position, 1.0);
  gl_Position = projectionMatrix * view;

  float normIdx = aIndex / NUM_POINTS;
  float tailAttenuation = exp(-normIdx * 1.85);

  // Subtle FFT shimmer sampled smoothly along the ribbon
  float specU1 = clamp(normIdx * 0.85 + 0.03, 0.0, 1.0);
  float specU2 = fract(normIdx * 1.4 + aStrand * 0.25 - uWavePhase * 0.035);
  float specBand = texture2D(uSpectrum, vec2(specU1, 0.5)).r;
  float specDrift = texture2D(uSpectrum, vec2(specU2, 0.5)).r;
  float specEnergy = mix(specBand, specDrift, 0.35);

  // Smooth dual-harmonic soliton wave modulated by damped audio & beats
  float r = length(position);
  float spatialWarp =
    sin(r * 0.11 - uTime * 0.55) *
    (0.12 + uSubBass * 0.08 + uMids * 0.06);

  float phase1 = normIdx * 6.0 - uWavePhase + aStrand * 0.25 + spatialWarp;
  float phase2 = normIdx * 11.5 - uWavePhase * 1.5 + aStrand * 0.38 - spatialWarp * 0.6;

  float soliton1 = pow(0.5 + 0.5 * sin(TAU * phase1), 2.8);
  float soliton2 = pow(0.5 + 0.5 * sin(TAU * phase2), 3.6);
  float solitonPeak = soliton1 * soliton2;
  float solitonEnergy = clamp(soliton1 * 0.78 + soliton2 * 0.42 + solitonPeak * 0.95, 0.0, 1.85);

  // Iridescent spectral sweep with warm gold highlights on luminous peaks
  float colorPhase =
    normIdx * 1.35 +
    phase1 * 0.18 +
    uTime * 0.045 +
    aStrand * 0.18 +
    uMids * 0.12 +
    specEnergy * 0.16;
  vec3 iridA = iridescentPalette(colorPhase);
  vec3 iridB = iridescentPalette(colorPhase + 0.28 + soliton2 * 0.15);
  vec3 spectralColor = mix(iridA, iridB, clamp(soliton2 * 0.45 + specDrift * 0.25, 0.0, 1.0));

  vec3 warmGold = vec3(1.0, 0.82, 0.38);
  float goldFactor = clamp(
    solitonPeak * (0.55 + uBeat * 0.35 + uDownbeat * 0.55) + specEnergy * soliton1 * 0.25,
    0.0,
    0.78
  );
  vec3 richSpectral = mix(spectralColor, warmGold, goldFactor * 0.68);

  // Smoothly blend structural section primary/accent colors (~20-38%)
  vec3 sectionColor = mix(
    uPrimary,
    uAccent,
    clamp(solitonPeak * 0.7 + uDownbeat * 0.35 + specEnergy * 0.25, 0.0, 1.0)
  );
  vec3 gradedColor = mix(richSpectral, sectionColor, uGradeMix);

  // Quiescent bioluminescent manifold body
  vec3 bodyHue = mix(
    iridescentPalette(normIdx * 0.9 + aStrand * 0.2 + uTime * 0.02),
    uPrimary,
    uGradeMix * 0.5
  );
  vec3 baseBody = bodyHue * (0.09 + 0.22 * tailAttenuation + specBand * 0.14);

  // Active dual-harmonic soliton glow
  float pulseGain =
    (0.78 + uSubBass * 0.28 + uMids * 0.22 + uBeat * 0.24 + uDownbeat * 0.38 + specEnergy * 0.26) *
    clamp(uIntensity, 0.75, 1.32);
  vec3 activeWave = gradedColor * solitonEnergy * (0.28 + 0.58 * tailAttenuation) * pulseGain;

  // Soft silk highlight at the leading ribbon tip
  float headGlow = exp(-normIdx * 55.0) * (0.35 + uBeat * 0.2 + uDownbeat * 0.3);
  vec3 headColor = mix(warmGold, uAccent, 0.45) * headGlow;

  vColor = baseBody + activeWave + headColor;
  // Keep crossing strands translucent so nearby detail survives overlaps.
  float depth = smoothstep(5.0, 27.0, -view.z);
  vOpacity = mix(0.40, 0.13, depth) * (0.6 + tailAttenuation * 0.4);
}
`;

const ATTRACTOR_FRAGMENT = /* glsl */ `
varying vec3 vColor;
varying float vOpacity;

void main() {
  gl_FragColor = vec4(vColor, vOpacity);
}
`;

/**
 * Hypnotic, bioluminescent Three.js Halvorsen strange attractor with 4 smooth
 * RK4-integrated chaotic strands, iridescent dual-harmonic soliton waves with
 * subtle FFT reactivity, and 6 smoothly gliding cinematic camera angles.
 */
export function createAttractorScene(ctx: SceneContext): VisualizerSceneModule {
  const group = new THREE.Group();
  const centered = new THREE.Group();
  group.add(centered);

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
  centered.position.set(-centroidX, -centroidY, -centroidZ);

  const uniforms: Record<string, THREE.IUniform> = {
    uTime: { value: 0 },
    uWavePhase: { value: 0 },
    uSubBass: { value: 0 },
    uMids: { value: 0 },
    uBeat: { value: 0 },
    uDownbeat: { value: 0 },
    uIntensity: { value: 1.0 },
    uGradeMix: { value: 0.24 },
    uSpectrum: { value: ctx.spectrumTexture },
    uPrimary: { value: ctx.primaryColor },
    uAccent: { value: ctx.accentColor },
  };

  const material = new THREE.ShaderMaterial({
    vertexShader: ATTRACTOR_VERTEX,
    fragmentShader: ATTRACTOR_FRAGMENT,
    uniforms,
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

    const line = new THREE.Line(geo, material);
    line.frustumCulled = false;
    centered.add(line);
  }

  // Smooth gliding camera choreography state
  const firstShot = SHOTS[0];
  let currentShotIdx = 0;
  let shotTime = 0;
  let targetYaw = 0.4;
  let curYaw = targetYaw;
  let curPitch = firstShot.pitch;
  let curDistance = firstShot.distance;
  let curRoll = firstShot.bankAngle;
  let curLookX = firstShot.lookOffsetX;
  let curLookY = firstShot.lookOffsetY;
  let curLookZ = firstShot.lookOffsetZ;
  let currentFov = BASE_FOV;
  let lastTransitionBar = -1;
  let lastSectionKind: string | null = null;
  let lastSectionStart = -1;

  // Heavily damped audio / soliton state
  let wavePhase = 0;
  let smoothSubBass = 0;
  let smoothMids = 0;
  let smoothBeat = 0;
  let smoothDownbeat = 0;
  let smoothGradeMix = 0.24;
  let smoothSubSteps = BASE_SUB_STEPS;
  let stepBudget = 0;

  function glideToNextShot(): void {
    shotTime = 0;
    currentShotIdx = (currentShotIdx + 1) % SHOTS.length;
    targetYaw += SHOTS[currentShotIdx].yawDelta;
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

      // Single bulk shift per strand per frame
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
    }

    centroidX = sumX / TOTAL_VERTICES;
    centroidY = sumY / TOTAL_VERTICES;
    centroidZ = sumZ / TOTAL_VERTICES;
    centered.position.set(-centroidX, -centroidY, -centroidZ);
  }

  function update(
    dt: number,
    elapsed: number,
    intensity: number,
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
    sceneCtx: SceneContext,
  ): void {
    // Heavily damped audio envelopes for silky, hypnotic modulation
    const audioDamp = 1 - Math.exp(-dt * 4.5);
    const pulseDamp = 1 - Math.exp(-dt * 7.5);
    smoothSubBass += (frame.subBass - smoothSubBass) * audioDamp;
    smoothMids += (frame.mids - smoothMids) * audioDamp;
    smoothBeat += (beat.beatPulse - smoothBeat) * pulseDamp;
    smoothDownbeat += (beat.downbeatPulse - smoothDownbeat) * pulseDamp;

    const section = beat.section;
    const sectionKind = section ? section.kind : null;
    const sectionStart = section ? section.start_sec : -1;
    const isDrop = sectionKind === "drop";
    const isBuildup = sectionKind === "buildup";
    const isCalm =
      sectionKind === "intro" ||
      sectionKind === "outro" ||
      sectionKind === "breakdown";

    // Smoothly blend structural section primary/accent colors (~20-38%)
    let targetGradeMix = 0.24;
    if (isDrop) {
      targetGradeMix = 0.38;
    } else if (isBuildup) {
      targetGradeMix = 0.32;
    } else if (sectionKind === "verse") {
      targetGradeMix = 0.26;
    } else if (sectionKind === "breakdown") {
      targetGradeMix = 0.24;
    } else if (sectionKind === "intro" || sectionKind === "outro") {
      targetGradeMix = 0.2;
    }
    smoothGradeMix +=
      (targetGradeMix - smoothGradeMix) * (1 - Math.exp(-dt * 2.2));

    // Advance Halvorsen RK4 simulation smoothly between 2 and 4 substeps
    if (dt > 0) {
      const targetSubSteps =
        BASE_SUB_STEPS +
        smoothSubBass * 0.9 +
        smoothMids * 0.45 +
        smoothDownbeat * 0.65 +
        (isDrop ? 0.95 : isBuildup ? 0.45 : isCalm ? -0.2 : 0.15) +
        Math.max(0, intensity - 0.95) * 0.6;
      smoothSubSteps +=
        (targetSubSteps - smoothSubSteps) * (1 - Math.exp(-dt * 2.4));

      // Integrate at the same rate on 60 and 120 Hz displays.
      stepBudget +=
        dt *
        60 *
        THREE.MathUtils.clamp(smoothSubSteps, BASE_SUB_STEPS, MAX_SUB_STEPS);
      const subSteps = Math.floor(stepBudget);
      if (subSteps > 0) {
        stepAttractor(subSteps);
        stepBudget -= subSteps;
      }

      // Smoothly integrate dual-harmonic soliton phase
      const waveSpeed =
        0.42 +
        smoothSubBass * 0.35 +
        smoothMids * 0.22 +
        smoothBeat * 0.18 +
        smoothDownbeat * 0.28 +
        (isDrop ? 0.22 : isBuildup ? 0.1 : 0);
      wavePhase += dt * waveSpeed;
    }

    // Update shader uniforms (zero allocation)
    uniforms.uTime.value = elapsed;
    uniforms.uWavePhase.value = wavePhase;
    uniforms.uSubBass.value = smoothSubBass;
    uniforms.uMids.value = smoothMids;
    uniforms.uBeat.value = smoothBeat;
    uniforms.uDownbeat.value = smoothDownbeat;
    uniforms.uIntensity.value = intensity;
    uniforms.uGradeMix.value = smoothGradeMix;
    uniforms.uPrimary.value = sceneCtx.primaryColor;
    uniforms.uAccent.value = sceneCtx.accentColor;

    // Smooth camera shot transitions:
    // - On structural section changes
    // - On 8-bar downbeats
    // - Fallback ~10-12s timer when no beat structure is active (or long static passages)
    shotTime += dt;

    if (
      sectionKind !== null &&
      lastSectionKind !== null &&
      (sectionKind !== lastSectionKind || sectionStart !== lastSectionStart)
    ) {
      glideToNextShot();
      lastTransitionBar = beat.barNumber;
    } else if (
      beat.downbeatPulse > 0.85 &&
      beat.barNumber > 0 &&
      beat.barNumber % 8 === 0 &&
      beat.barNumber !== lastTransitionBar &&
      shotTime > 2.5
    ) {
      glideToNextShot();
      lastTransitionBar = beat.barNumber;
    } else if (shotTime >= SHOTS[currentShotIdx].duration) {
      glideToNextShot();
    }

    lastSectionKind = sectionKind;
    lastSectionStart = sectionStart;

    const currentShot = SHOTS[currentShotIdx];
    const orbitFlow =
      1.0 +
      smoothSubBass * 0.2 +
      smoothMids * 0.1 +
      (isDrop ? 0.18 : isBuildup ? 0.08 : 0);
    targetYaw += currentShot.yawSpeed * orbitFlow * dt;

    const targetPitch =
      currentShot.pitch +
      Math.sin(elapsed * currentShot.pitchFreq) * currentShot.pitchNutation;

    const distanceBreath =
      smoothSubBass * 0.45 + smoothDownbeat * 0.4 + (isDrop ? 0.35 : 0);
    const targetDistance = Math.max(
      10.0,
      currentShot.distance - distanceBreath,
    );

    const rawTargetRoll =
      currentShot.bankAngle +
      Math.sin(elapsed * currentShot.bankOscFreq) * currentShot.bankOscAmp;
    const targetRoll = Math.max(
      -MAX_ROLL_RAD,
      Math.min(MAX_ROLL_RAD, rawTargetRoll),
    );

    // Smooth ~2.5s glide damping between shots (1 - exp(-2.5 * 1.35) ≈ 0.966)
    const glideDamp = 1 - Math.exp(-dt * 1.35);
    curYaw += (targetYaw - curYaw) * glideDamp;
    curPitch += (targetPitch - curPitch) * glideDamp;
    curDistance += (targetDistance - curDistance) * glideDamp;
    curRoll += (targetRoll - curRoll) * glideDamp;
    curLookX += (currentShot.lookOffsetX - curLookX) * glideDamp;
    curLookY += (currentShot.lookOffsetY - curLookY) * glideDamp;
    curLookZ += (currentShot.lookOffsetZ - curLookZ) * glideDamp;

    const cosPitch = Math.cos(curPitch);
    camPos.set(
      curDistance * cosPitch * Math.sin(curYaw),
      curDistance * Math.sin(curPitch),
      curDistance * cosPitch * Math.cos(curYaw),
    );
    lookTarget.set(curLookX, curLookY, curLookZ);

    // Gimbal-lock-free gentle banking roll via orthonormal basis
    camForward.subVectors(lookTarget, camPos).normalize();
    const refUp = Math.abs(camForward.y) > 0.95 ? worldUpZ : worldUpY;
    camRight.crossVectors(camForward, refUp).normalize();
    camUpBase.crossVectors(camRight, camForward).normalize();

    const clampedRoll = Math.max(
      -MAX_ROLL_RAD,
      Math.min(MAX_ROLL_RAD, curRoll),
    );
    const cosRoll = Math.cos(clampedRoll);
    const sinRoll = Math.sin(clampedRoll);

    sceneCtx.camera.up.set(
      camUpBase.x * cosRoll + camRight.x * sinRoll,
      camUpBase.y * cosRoll + camRight.y * sinRoll,
      camUpBase.z * cosRoll + camRight.z * sinRoll,
    );
    sceneCtx.camera.position.copy(camPos);
    sceneCtx.camera.lookAt(lookTarget);

    // Gentle musical FOV breath: 58 deg base up to 66 deg max on big drops/downbeats
    const targetFov = Math.min(
      MAX_FOV,
      Math.max(
        BASE_FOV,
        BASE_FOV +
          currentShot.fovBias +
          smoothSubBass * 2.2 +
          smoothBeat * 0.9 +
          smoothDownbeat * 2.1 +
          (isDrop ? 1.8 : isBuildup ? 0.8 : 0),
      ),
    );
    const fovDamp = 1 - Math.exp(-dt * 3.0);
    currentFov += (targetFov - currentFov) * fovDamp;

    if (Math.abs(sceneCtx.camera.fov - currentFov) > 0.05) {
      sceneCtx.camera.fov = currentFov;
      sceneCtx.camera.updateProjectionMatrix();
    }
  }

  function dispose(): void {
    for (let s = 0; s < geometries.length; s += 1) {
      geometries[s].dispose();
    }
    material.dispose();
    centered.clear();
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
