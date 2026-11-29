import * as THREE from "three";
import type { LiveBeatState, ParsedVisualizerFrame } from "./frame";
import type { SceneContext, VisualizerSceneModule } from "./scene";

// ============================================================================
// Halvorsen strange attractor parameters (faithful to data-field.ts)
// ============================================================================

/** Dissipation parameter: 1.4 produces the vast, dense chaotic sheets. */
const A = 1.4;

/** Trajectory points per strand. */
const NUM_POINTS = 18000;

/** Number of concurrent perturbed strands in the ensemble. */
const NUM_STRANDS = 4;

const TOTAL_VERTICES = NUM_STRANDS * NUM_POINTS;

/** Baseline RK4 substeps executed per animation frame. */
const BASE_SUB_STEPS = 2;

/** Fixed RK4 integration step size. */
const DT = 0.012;

/** Burn-in iterations to settle initial seeds onto the chaotic manifold. */
const BURN_IN_STEPS = 2500;

interface StrandState {
  x: number;
  y: number;
  z: number;
}

interface CameraShot {
  readonly duration: number;
  readonly baseYaw: number;
  readonly yawSpeed: number;
  readonly pitch: number;
  readonly pitchNutation: number;
  readonly distance: number;
}

const SHOTS: readonly CameraShot[] = [
  {
    duration: 10.0,
    baseYaw: 0.785,
    yawSpeed: 0.14,
    pitch: 0.48,
    pitchNutation: 0.04,
    distance: 16.5,
  },
  {
    duration: 9.0,
    baseYaw: 2.356,
    yawSpeed: 0.09,
    pitch: 0.12,
    pitchNutation: 0.02,
    distance: 10.8,
  },
  {
    duration: 10.5,
    baseYaw: -0.523,
    yawSpeed: -0.16,
    pitch: 1.18,
    pitchNutation: 0.03,
    distance: 15.5,
  },
  {
    duration: 9.5,
    baseYaw: 3.141,
    yawSpeed: 0.2,
    pitch: -0.22,
    pitchNutation: 0.04,
    distance: 18.5,
  },
];

const ATTRACTOR_VERTEX = /* glsl */ `
#define NUM_POINTS ${NUM_POINTS.toFixed(1)}

attribute float aIndex;
attribute float aStrand;

uniform float uTime;
uniform float uWavePhase;
uniform float uSubBass;
uniform float uOnsetFlux;
uniform float uBeat;
uniform float uDownbeat;
uniform float uIntensity;
uniform float uGradeMix;
uniform vec3 uPrimary;
uniform vec3 uAccent;

varying vec3 vColor;

// Spectral cosine palette tuned for astronomical cyan-violet-teal iridescence
vec3 spectralPalette(float t) {
  vec3 a = vec3(0.20, 0.55, 0.70);
  vec3 b = vec3(0.25, 0.35, 0.30);
  vec3 c = vec3(1.0, 1.0, 1.0);
  vec3 d = vec3(0.00, 0.33, 0.67);
  return a + b * cos(6.2831853 * (c * t + d));
}

void main() {
  vec4 mvPosition = modelViewMatrix * vec4(position, 1.0);
  gl_Position = projectionMatrix * mvPosition;

  float normIdx = aIndex / NUM_POINTS;
  float tailAttenuation = exp(-normIdx * 2.2);

  // Traveling bioluminescent soliton phase wave
  float r = length(position);
  float spatialWarp = sin(r * 0.08) * (0.15 + uSubBass * 0.10 + uDownbeat * 0.09);
  float phase = normIdx * 9.0 - uWavePhase + aStrand * 0.25 + spatialWarp;

  // Soliton pulse envelope: sharpened peak creates distinct traveling packets
  float wave = sin(6.2831853 * phase);
  float soliton = pow(0.5 + 0.5 * wave, 4.0);

  // Chromatic dispersion: wavelength-dependent phase shifts across spectral palette
  float dispersion = 0.8 + uOnsetFlux * 0.26 + uBeat * 0.14;
  float colorPhase = phase * dispersion + sin(uTime * 0.15) * 0.1 + uDownbeat * 0.16;
  vec3 pulseColor = spectralPalette(colorPhase);

  // Subtle structural color-grade while preserving the iconic cyan-violet-teal identity
  vec3 sectionTint = mix(uPrimary, uAccent, clamp(soliton * 0.55 + uDownbeat * 0.35, 0.0, 1.0));
  vec3 gradedPulse = mix(pulseColor, sectionTint, uGradeMix);

  // Baseline quiescent manifold (signature dark cyan)
  vec3 baseColor =
    mix(vec3(0.06, 0.38, 0.46), uPrimary * 0.42, uGradeMix * 0.4) *
    (0.15 + 0.30 * tailAttenuation);

  // Active bioluminescent wave packet boosted by audio & beat energy
  float pulseBoost =
    1.0 + uSubBass * 0.38 + uOnsetFlux * 0.32 + uBeat * 0.30 + uDownbeat * 0.45;
  vec3 activePulse =
    gradedPulse *
    soliton *
    (0.40 + 0.55 * tailAttenuation) *
    pulseBoost *
    clamp(uIntensity, 0.75, 1.35);

  vColor = baseColor + activePulse;
}
`;

const ATTRACTOR_FRAGMENT = /* glsl */ `
varying vec3 vColor;

void main() {
  gl_FragColor = vec4(vColor, 1.0);
}
`;

/**
 * Audio-reactive Three.js implementation of Jackson's Halvorsen strange
 * attractor with 4 RK4-integrated chaotic strands, traveling bioluminescent
 * soliton waves, and Beat This! hard-cut camera choreography.
 */
export function createAttractorScene(ctx: SceneContext): VisualizerSceneModule {
  const group = new THREE.Group();

  // Initial strand seeds
  const strandStates: StrandState[] = [
    { x: 1.0, y: 0.0, z: 0.0 },
    { x: 1.0, y: 0.5, z: -0.5 },
    { x: -1.0, y: 0.0, z: 0.8 },
    { x: 0.5, y: -0.8, z: 0.2 },
  ];

  // Pre-allocated RK4 scratch derivatives (zero per-frame allocations)
  const k1: [number, number, number] = [0, 0, 0];
  const k2: [number, number, number] = [0, 0, 0];
  const k3: [number, number, number] = [0, 0, 0];
  const k4: [number, number, number] = [0, 0, 0];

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

  function stepRK4Single(s: StrandState, dt: number): void {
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
      stepRK4Single(strandStates[s], DT);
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
      stepRK4Single(state, DT);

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
  group.position.set(-centroidX, -centroidY, -centroidZ);

  const uniforms: Record<string, THREE.IUniform> = {
    uTime: { value: 0 },
    uWavePhase: { value: 0 },
    uSubBass: { value: 0 },
    uOnsetFlux: { value: 0 },
    uBeat: { value: 0 },
    uDownbeat: { value: 0 },
    uIntensity: { value: 1.0 },
    uGradeMix: { value: 0.14 },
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
    group.add(line);
  }

  // Camera hard-cut choreography state
  let currentShotIdx = 0;
  let shotTime = 0;
  let shotYaw = SHOTS[0].baseYaw;
  let lastCutBar = -1;
  let lastSectionKind: string | null = null;
  let lastSectionStart = -1;

  // Smoothed audio/soliton state
  let wavePhase = 0;
  let smoothSubBass = 0;
  let smoothFlux = 0;
  let smoothGradeMix = 0.14;

  const tailOffset = (NUM_POINTS - 1) * 3;

  function cutToNextShot(): void {
    shotTime = 0;
    currentShotIdx = (currentShotIdx + 1) % SHOTS.length;
    shotYaw = SHOTS[currentShotIdx].baseYaw;
  }

  function stepAttractor(subSteps: number): void {
    for (let sub = 0; sub < subSteps; sub += 1) {
      for (let s = 0; s < NUM_STRANDS; s += 1) {
        const state = strandStates[s];
        const buf = strandPositions[s];
        stepRK4Single(state, DT);

        sumX += state.x - buf[tailOffset];
        sumY += state.y - buf[tailOffset + 1];
        sumZ += state.z - buf[tailOffset + 2];

        buf.copyWithin(3, 0, tailOffset);
        buf[0] = state.x;
        buf[1] = state.y;
        buf[2] = state.z;
      }
    }

    centroidX = sumX / TOTAL_VERTICES;
    centroidY = sumY / TOTAL_VERTICES;
    centroidZ = sumZ / TOTAL_VERTICES;
    group.position.set(-centroidX, -centroidY, -centroidZ);

    for (let s = 0; s < NUM_STRANDS; s += 1) {
      positionAttributes[s].needsUpdate = true;
    }
  }

  function update(
    dt: number,
    elapsed: number,
    intensity: number,
    frame: ParsedVisualizerFrame,
    beat: LiveBeatState,
    sceneCtx: SceneContext,
  ): void {
    const smoothRate = Math.min(1, dt * 10);
    smoothSubBass += (frame.subBass - smoothSubBass) * smoothRate;
    smoothFlux += (frame.onsetFlux - smoothFlux) * smoothRate;

    // Subtle structural color grading: stronger on drops/buildups, restrained elsewhere
    let targetGradeMix = 0.14;
    if (beat.section) {
      if (beat.section.kind === "drop") {
        targetGradeMix = 0.34;
      } else if (beat.section.kind === "buildup") {
        targetGradeMix = 0.26;
      } else if (beat.section.kind === "breakdown") {
        targetGradeMix = 0.22;
      } else {
        targetGradeMix = 0.18;
      }
    }
    smoothGradeMix += (targetGradeMix - smoothGradeMix) * Math.min(1, dt * 3.5);

    // Advance Halvorsen RK4 simulation (boost to 3 substeps on high-energy peaks)
    if (dt > 0) {
      const highEnergy =
        smoothSubBass + smoothFlux + beat.beatPulse * 0.6 > 1.25 ||
        intensity > 1.18;
      const subSteps = highEnergy ? BASE_SUB_STEPS + 1 : BASE_SUB_STEPS;
      stepAttractor(subSteps);

      // Integrate soliton phase continuously so speed modulation never jumps
      const waveSpeed =
        0.45 +
        smoothSubBass * 0.42 +
        smoothFlux * 0.36 +
        beat.beatPulse * 0.28 +
        beat.downbeatPulse * 0.24;
      wavePhase += dt * waveSpeed;
    }

    // Update shader uniforms (zero allocation)
    uniforms.uTime.value = elapsed;
    uniforms.uWavePhase.value = wavePhase;
    uniforms.uSubBass.value = smoothSubBass;
    uniforms.uOnsetFlux.value = smoothFlux;
    uniforms.uBeat.value = beat.beatPulse;
    uniforms.uDownbeat.value = beat.downbeatPulse;
    uniforms.uIntensity.value = intensity;
    uniforms.uGradeMix.value = smoothGradeMix;
    uniforms.uPrimary.value = sceneCtx.primaryColor;
    uniforms.uAccent.value = sceneCtx.accentColor;

    // Camera hard-cut choreography: section changes & 8-bar downbeats, with timer fallback
    shotTime += dt;
    let didCut = false;

    const section = beat.section;
    const sectionKind = section ? section.kind : null;
    const sectionStart = section ? section.start_sec : -1;
    const hasBeatStructure =
      section !== null ||
      beat.downbeatPulse > 0 ||
      beat.beatPulse > 0 ||
      beat.barNumber > 1;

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
      beat.barNumber % 8 === 0 &&
      beat.barNumber !== lastCutBar &&
      shotTime > 1.5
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
    if (!didCut) {
      shotYaw += currentShot.yawSpeed * dt;
    }

    const pitch =
      currentShot.pitch + Math.sin(elapsed * 0.15) * currentShot.pitchNutation;
    const zoomKick =
      beat.beatPulse * 0.42 + beat.downbeatPulse * 0.92 + smoothSubBass * 0.58;
    const r = Math.max(6.5, currentShot.distance - zoomKick);

    sceneCtx.camera.position.set(
      r * Math.cos(pitch) * Math.sin(shotYaw),
      r * Math.sin(pitch),
      r * Math.cos(pitch) * Math.cos(shotYaw),
    );
    sceneCtx.camera.lookAt(0, 0, 0);
  }

  function dispose(): void {
    for (let s = 0; s < geometries.length; s += 1) {
      geometries[s].dispose();
    }
    material.dispose();
    group.clear();
  }

  return {
    group,
    update,
    dispose,
  };
}
