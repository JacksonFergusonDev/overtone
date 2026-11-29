import * as THREE from "three";
import type { LiveBeatState, ParsedVisualizerFrame } from "./frame";
import type { SceneContext, VisualizerSceneModule } from "./scene";

const KALI_VERTEX = /* glsl */ `
  varying vec2 vUv;

  void main() {
    vUv = uv;
    gl_Position = vec4(position.xy, 0.0, 1.0);
  }
`;

const KALI_FRAGMENT = /* glsl */ `
  precision highp float;

  uniform vec2 uResolution;
  uniform float uTime;
  uniform vec2 uKaliC;
  uniform vec2 uPan;
  uniform float uRotation;
  uniform float uZoom;
  uniform float uSubBass;
  uniform float uBass;
  uniform float uMids;
  uniform float uHighs;
  uniform float uBeat;
  uniform float uDownbeat;
  uniform float uCentroid;
  uniform float uIntensity;
  uniform sampler2D uSpectrum;
  uniform vec3 uPrimary;
  uniform vec3 uSecondary;
  uniform vec3 uAccent;

  varying vec2 vUv;

  const int KALI_ITER = 15;

  mat2 rot2(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat2(c, -s, s, c);
  }

  vec3 acesFilm(vec3 x) {
    const float a = 2.51;
    const float b = 0.03;
    const float c = 2.43;
    const float d = 0.59;
    const float e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), 0.0, 1.0);
  }

  // Smooth emission-nebula gradient: deep indigo -> violet -> magenta -> cyan -> soft gold
  vec3 nebulaGradient(float t) {
    vec3 indigo = vec3(0.055, 0.045, 0.21);
    vec3 violet = vec3(0.29, 0.11, 0.54);
    vec3 magenta = vec3(0.76, 0.20, 0.56);
    vec3 cyan = vec3(0.14, 0.68, 0.86);
    vec3 gold = vec3(1.0, 0.83, 0.49);

    float x = clamp(t, 0.0, 1.0);
    vec3 c01 = mix(indigo, violet, smoothstep(0.0, 0.28, x));
    vec3 c12 = mix(c01, magenta, smoothstep(0.24, 0.54, x));
    vec3 c23 = mix(c12, cyan, smoothstep(0.50, 0.78, x));
    return mix(c23, gold, smoothstep(0.76, 1.0, x));
  }

  void main() {
    float aspect = uResolution.x / max(uResolution.y, 1.0);
    vec2 uv = (vUv - 0.5) * 2.0;
    uv.x *= aspect;

    float screenRad = length(uv);

    // Gentle rotation, breathing zoom, and glacial pan across the Kali plane
    vec2 p = rot2(uRotation) * uv;
    p *= uZoom;
    p += uPan;

    vec2 c = uKaliC;

    float prevLen = length(p);
    float avgChange = 0.0;

    float coreCloud = 0.0;
    float midRibbon = 0.0;
    float outerWisp = 0.0;
    float silkCrest = 0.0;
    float footprint = 2.0 * uZoom / max(uResolution.y, 1.0);

    for (int i = 0; i < KALI_ITER; i++) {
      float fi = float(i);
      float tIter = fi / float(KALI_ITER - 1);

      // Kali 2D circle-inversion folding step
      float d = max(dot(p, p), 0.001);
      p = abs(p) / d - c;
      // Circle inversion scales small distances by 1/d. Fade traps once their
      // detail falls below pixel size instead of accumulating sparkling noise.
      footprint = min(footprint / d, 1e6);
      float detail = 1.0 - smoothstep(0.022, 0.35, footprint);

      float len = length(p);
      float delta = min(abs(len - prevLen), 5.5);
      prevLen = len;

      // Smooth average change (classic Kali volumetric field)
      float changeW = mix(1.0, 0.35, tIter);
      avgChange += delta * changeW * detail;

      // Multi-layer orbital traps for nebular depth and silky filaments
      float axisTrap = min(abs(p.x), abs(p.y));
      float diagTrap = min(abs(p.x - p.y), abs(p.x + p.y)) * 0.70710678;
      float ringTrap = abs(len - 0.58);

      silkCrest = max(silkCrest, detail *
        (exp(-12.0 * axisTrap) * 0.55 + exp(-9.0 * ringTrap) * 0.45));

      // Layer 1: Broad velvety core clouds (early-to-mid iterations)
      float coreWeight = (1.0 - smoothstep(0.15, 0.78, tIter));
      coreCloud += exp(-2.2 * ringTrap) * exp(-0.42 * len) * coreWeight * detail;

      // Layer 2: Flowing gossamer orbital ribbons (mid iterations)
      float midWeight = smoothstep(0.08, 0.35, tIter) * (1.0 - smoothstep(0.68, 1.0, tIter));
      midRibbon += exp(-6.2 * axisTrap) * exp(-0.48 * len) * midWeight * detail;

      // Layer 3: Fine shimmering outer wisps (later iterations)
      float wispWeight = smoothstep(0.32, 0.85, tIter);
      outerWisp += exp(-9.5 * diagTrap) * exp(-0.62 * len) * wispWeight * detail;
    }

    // Normalize accumulated fields into smooth [0..1+] ranges
    float meanDelta = avgChange / (float(KALI_ITER) * 0.675);
    float veilField = 1.0 - exp(-meanDelta * 0.52);

    float coreDensity = 1.0 - exp(-coreCloud * 0.36);
    float ribbonDensity = 1.0 - exp(-midRibbon * 0.58);
    float wispDensity = 1.0 - exp(-outerWisp * 0.72);

    // Sample 128-bin FFT spectrum softly across low/mid/high filament bands
    float specLowU = clamp(0.06 + coreDensity * 0.14, 0.02, 0.24);
    float specMidU = clamp(0.28 + ribbonDensity * 0.24 + uCentroid * 0.08, 0.22, 0.62);
    float specHighU = clamp(0.64 + wispDensity * 0.22 + fract(uTime * 0.008) * 0.06, 0.58, 0.96);

    float specLow = texture2D(uSpectrum, vec2(specLowU, 0.5)).r;
    float specMid = texture2D(uSpectrum, vec2(specMidU, 0.5)).r;
    float specHigh = texture2D(uSpectrum, vec2(specHighU, 0.5)).r;

    // Audio-damped layer illumination factors
    float bassEnergy = clamp(uSubBass * 0.55 + uBass * 0.45 + specLow * 0.28, 0.0, 1.4);
    float midEnergy = clamp(uMids * 0.72 + specMid * 0.34, 0.0, 1.4);
    float highEnergy = clamp(uHighs * 0.70 + specHigh * 0.36, 0.0, 1.4);

    // Blend emission-nebula palette with structural section colors
    vec3 deepSpace = vec3(0.009, 0.012, 0.024);
    vec3 coreTint = mix(
      nebulaGradient(0.18 + coreDensity * 0.48),
      mix(uSecondary, uPrimary, 0.45),
      0.30
    );
    vec3 veilTint = mix(
      nebulaGradient(0.10 + veilField * 0.58 + sin(uTime * 0.06) * 0.05),
      uPrimary,
      0.24
    );
    vec3 ribbonTint = mix(
      nebulaGradient(0.42 + ribbonDensity * 0.36),
      mix(uPrimary, uAccent, 0.35),
      0.28
    );
    vec3 wispTint = mix(
      nebulaGradient(0.66 + wispDensity * 0.34),
      mix(vec3(1.0, 0.84, 0.52), uAccent, 0.38),
      0.32
    );

    // Compose luminous nebular layers over deep dark space
    vec3 col = deepSpace;

    // Deep violet/cyan volumetric core gently breathing with bass
    col += coreTint * coreDensity * (0.30 + bassEnergy * 0.34);

    // Smooth Kali average-change gossamer veil
    col += veilTint * smoothstep(0.12, 0.95, veilField) * (0.15 + uIntensity * 0.10);

    // Flowing magenta/cyan orbital ribbons driven by mids
    col += ribbonTint * pow(ribbonDensity, 1.15) * (0.52 + midEnergy * 0.42);

    // Fine outer wisps and soft gold highlights illuminated by highs
    col += wispTint * pow(wispDensity, 1.6) * (0.20 + highEnergy * 0.42);

    // Delicate silk crest highlights along tightest orbital filaments
    vec3 goldHighlight = mix(vec3(1.0, 0.86, 0.58), uAccent, 0.35);
    col += goldHighlight * pow(silkCrest, 2.2) * (0.22 + highEnergy * 0.24 + uDownbeat * 0.14);

    // Subtle, silky luminous swell on beats and downbeats (no harsh flashes)
    float beatSwell = 1.0 + uBeat * 0.09 + uDownbeat * 0.15;
    col *= beatSwell * (0.88 + uIntensity * 0.16);

    // Gentle radial vignette framing the dark space canvas
    float vignette = 1.0 - smoothstep(0.68, 2.15, screenRad);
    col *= mix(0.16, 1.0, vignette);

    // Clean ACES filmic tone mapping
    col = acesFilm(col);
    gl_FragColor = vec4(col, 1.0);
  }
`;

/**
 * Calm, silky 2D Kali circle-inversion fractal flame / orbital filament scene.
 * Glacially drifts through the richest Kali filament zone with multi-layer
 * orbital traps, emission-nebula coloring, and heavily damped audio reactivity.
 */
export function createKaliFractalScene(
  ctx: SceneContext,
): VisualizerSceneModule {
  const group = new THREE.Group();

  const initialAspect = Math.max(ctx.camera.aspect || 16 / 9, 0.1);
  const resolution = new THREE.Vector2(initialAspect * 1000, 1000);
  const kaliC = new THREE.Vector2(0.835, 0.81);
  const pan = new THREE.Vector2(0.08, -0.06);

  const uniforms = {
    uResolution: { value: resolution },
    uTime: { value: 0 },
    uKaliC: { value: kaliC },
    uPan: { value: pan },
    uRotation: { value: 0 },
    uZoom: { value: 0.68 },
    uSubBass: { value: 0 },
    uBass: { value: 0 },
    uMids: { value: 0 },
    uHighs: { value: 0 },
    uBeat: { value: 0 },
    uDownbeat: { value: 0 },
    uCentroid: { value: 0.5 },
    uIntensity: { value: 0.85 },
    uSpectrum: { value: ctx.spectrumTexture },
    uPrimary: { value: ctx.primaryColor },
    uSecondary: { value: ctx.secondaryColor },
    uAccent: { value: ctx.accentColor },
  };

  const geometry = new THREE.PlaneGeometry(2, 2);
  const material = new THREE.ShaderMaterial({
    vertexShader: KALI_VERTEX,
    fragmentShader: KALI_FRAGMENT,
    uniforms,
    depthTest: false,
    depthWrite: false,
  });

  const quad = new THREE.Mesh(geometry, material);
  quad.frustumCulled = false;
  group.add(quad);

  // Heavily damped scalar states (zero per-frame allocations)
  let smoothSubBass = 0;
  let smoothBass = 0;
  let smoothMids = 0;
  let smoothHighs = 0;
  let smoothBeat = 0;
  let smoothDownbeat = 0;
  let smoothCentroid = 0.5;
  let smoothIntensity = 0.85;

  // Integrated glacial drift phases
  let driftPhase = 0;
  let rotation = 0;

  return {
    group,

    update(
      dt: number,
      elapsed: number,
      intensity: number,
      frame: ParsedVisualizerFrame,
      beat: LiveBeatState,
      sceneCtx: SceneContext,
    ): void {
      const safeDt = Math.min(Math.max(dt, 0), 0.1);

      // Heavily damped exponential smoothing for silky, non-strobing motion
      const ultraSlowAlpha = 1 - Math.exp(-1.1 * safeDt);
      const bandAlpha = 1 - Math.exp(-2.6 * safeDt);
      const beatAlpha = 1 - Math.exp(-4.0 * safeDt);

      const subBass = Math.min(Math.max(frame.subBass, 0), 1.4);
      const bass = Math.min(Math.max(frame.bass, 0), 1.4);
      const mids = Math.min(Math.max(frame.mids, 0), 1.4);
      const highs = Math.min(Math.max(frame.highs, 0), 1.4);
      const centroid = Math.min(Math.max(frame.centroid, 0), 1.0);

      smoothSubBass += (subBass - smoothSubBass) * bandAlpha;
      smoothBass += (bass - smoothBass) * bandAlpha;
      smoothMids += (mids - smoothMids) * bandAlpha;
      smoothHighs += (highs - smoothHighs) * bandAlpha;
      smoothBeat += (beat.beatPulse - smoothBeat) * beatAlpha;
      smoothDownbeat += (beat.downbeatPulse - smoothDownbeat) * beatAlpha;
      smoothCentroid += (centroid - smoothCentroid) * ultraSlowAlpha;
      smoothIntensity += (intensity - smoothIntensity) * ultraSlowAlpha;

      // Glacial drift speed, gently nudged by musical energy
      const driftRate = 0.32 + smoothIntensity * 0.12 + smoothMids * 0.06;
      driftPhase += safeDt * driftRate;

      // Dreamy Lissajous orbit strictly within the richest Kali filament zone:
      // c.x in [0.75, 0.92], c.y in [0.72, 0.90]
      const rawCx =
        0.835 +
        Math.sin(driftPhase * 0.11) * 0.062 +
        Math.cos(driftPhase * 0.23 + 1.15) * 0.015 +
        (smoothMids - 0.35) * 0.008;
      const rawCy =
        0.81 +
        Math.cos(driftPhase * 0.087 + 0.6) * 0.068 +
        Math.sin(driftPhase * 0.19 + 0.3) * 0.015 +
        (smoothSubBass - 0.35) * 0.008;

      kaliC.set(
        Math.min(0.92, Math.max(0.75, rawCx)),
        Math.min(0.9, Math.max(0.72, rawCy)),
      );

      // Slow, silky rotation and gentle organic pan across the filament canvas
      rotation += safeDt * (0.028 + smoothIntensity * 0.016);
      pan.set(
        Math.sin(driftPhase * 0.14) * 0.18 + Math.cos(driftPhase * 0.07) * 0.06,
        Math.cos(driftPhase * 0.11 + 0.8) * 0.16 +
          Math.sin(driftPhase * 0.06) * 0.05,
      );

      // Subtle breathing zoom (gentle exhale on beats/bass, no jitter)
      const zoom =
        0.68 +
        Math.sin(elapsed * 0.17) * 0.055 -
        smoothSubBass * 0.032 -
        smoothBeat * 0.018 -
        smoothDownbeat * 0.024;

      uniforms.uTime.value = elapsed;
      uniforms.uRotation.value = rotation;
      uniforms.uZoom.value = zoom;
      uniforms.uSubBass.value = smoothSubBass;
      uniforms.uBass.value = smoothBass;
      uniforms.uMids.value = smoothMids;
      uniforms.uHighs.value = smoothHighs;
      uniforms.uBeat.value = smoothBeat;
      uniforms.uDownbeat.value = smoothDownbeat;
      uniforms.uCentroid.value = smoothCentroid;
      uniforms.uIntensity.value = smoothIntensity;
      uniforms.uSpectrum.value = sceneCtx.spectrumTexture;
      uniforms.uPrimary.value = sceneCtx.primaryColor;
      uniforms.uSecondary.value = sceneCtx.secondaryColor;
      uniforms.uAccent.value = sceneCtx.accentColor;
    },

    resize(width: number, height: number): void {
      resolution.set(Math.max(1, width), Math.max(1, height));
    },

    dispose(): void {
      geometry.dispose();
      material.dispose();
    },
  };
}
