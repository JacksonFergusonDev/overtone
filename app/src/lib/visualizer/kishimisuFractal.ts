import * as THREE from "three";
import type { LiveBeatState, ParsedVisualizerFrame } from "./frame";
import type { SceneContext, VisualizerSceneModule } from "./scene";

const TAU = Math.PI * 2;

const KISHIMISU_VERTEX = /* glsl */ `
  varying vec2 vUv;

  void main() {
    vUv = uv;
    gl_Position = vec4(position.xy, 0.0, 1.0);
  }
`;

const KISHIMISU_FRAGMENT = /* glsl */ `
  precision highp float;

  uniform vec2 uResolution;
  uniform float uPhase;
  uniform float uPalettePhase;
  uniform float uRotation;
  uniform float uBreath;
  uniform float uIntensity;
  uniform float uBass;
  uniform float uBeat;
  uniform float uDownbeat;
  uniform sampler2D uSpectrum;
  uniform vec3 uPrimary;
  uniform vec3 uSecondary;
  uniform vec3 uAccent;

  varying vec2 vUv;

  const float TAU = 6.28318530718;
  // Deep velvet dark background (#04060c)
  const vec3 VELVET_BG = vec3(0.0157, 0.0235, 0.0471);

  mat2 rot2(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat2(c, -s, s, c);
  }

  // Inigo Quilez cosine palette
  vec3 cosPalette(float t, vec3 a, vec3 b, vec3 c, vec3 d) {
    return a + b * cos(TAU * (c * t + d));
  }

  // Smooth, bounded shoulder compression so overlapping rings stay luminous
  // without ever blowing out to harsh white
  vec3 softToneMap(vec3 x) {
    return x / (1.0 + x * 1.08);
  }

  void main() {
    float minDim = max(min(uResolution.x, uResolution.y), 1.0);
    vec2 uv = (vUv - 0.5) * 2.0 * (uResolution / minDim);

    // Subtle slow rotation and gentle bass breathing scale
    uv = rot2(uRotation) * uv;
    uv /= 1.0 + uBreath * 0.085;

    vec2 uv0 = uv;
    float r0 = length(uv0);
    float radialAtten = exp(-r0);

    // Smooth 3-tap radial spectrum sampling across low -> mid -> high rings
    float baseSpecU = clamp(r0 * 0.42, 0.03, 0.95);
    float specRadial =
      texture2D(uSpectrum, vec2(baseSpecU - 0.02, 0.5)).r * 0.25 +
      texture2D(uSpectrum, vec2(baseSpecU, 0.5)).r * 0.50 +
      texture2D(uSpectrum, vec2(baseSpecU + 0.02, 0.5)).r * 0.25;

    vec3 acc = vec3(0.0);

    for (int i = 0; i < 4; i++) {
      float fi = float(i);

      // Iconic Kishimisu recursive spatial fold
      uv = fract(uv * 1.5) - 0.5;

      float d = length(uv) * radialAtten;

      // Softly modulate each recursive layer with radial spectrum energy
      float layerSpecU = clamp(r0 * 0.34 + fi * 0.17, 0.02, 0.96);
      float layerSpec = texture2D(uSpectrum, vec2(layerSpecU, 0.5)).r;
      float specMod = mix(specRadial, layerSpec, 0.45);

      // Smooth cosine palette harmonized with structural section colors
      vec3 iqCol = cosPalette(
        r0 + fi * 0.4 + uPalettePhase,
        vec3(0.50, 0.50, 0.50),
        vec3(0.50, 0.50, 0.50),
        vec3(1.00, 1.00, 1.00),
        vec3(0.263, 0.416, 0.557)
      );

      vec3 sectionGrad = mix(
        uSecondary,
        uPrimary,
        smoothstep(0.0, 1.3, r0 * 0.65 + fi * 0.22)
      );
      sectionGrad = mix(
        sectionGrad,
        uAccent,
        clamp(0.16 + specMod * 0.22 + uDownbeat * 0.18, 0.0, 0.52)
      );

      vec3 layerCol = mix(
        iqCol,
        iqCol * (0.45 + 0.82 * sectionGrad) + sectionGrad * 0.26,
        0.58
      );

      // Continuous forward-flowing sine-wave rings
      d = sin(d * 8.0 - uPhase + fi * 0.32) / 8.0;
      d = abs(d);

      // Restrained glow width modulated by intensity, radial spectrum, and soft beat pulse
      float glowWidth =
        0.0082 +
        uIntensity * 0.0036 +
        specMod * 0.0032 +
        uBeat * 0.0016 +
        uDownbeat * 0.0022;

      float ring = pow(glowWidth / max(d, 0.002), 1.25);

      // Per-layer soft clamp prevents harsh clipping at multi-ring intersections
      ring = ring / (1.0 + ring * 0.55);

      // Gentle depth weighting keeps foreground symmetry crisp and hypnotic
      float layerWeight = mix(1.0, 0.72, fi / 3.0);
      acc += layerCol * ring * layerWeight;
    }

    // Subtle radial vignette anchoring the deep velvet edges
    float vignette = 1.0 - smoothstep(0.85, 2.35, r0);
    acc *= mix(0.68, 1.0, vignette);

    // Soft exposure lift on structural intensity and beats
    float exposure = 0.56 + uIntensity * 0.26 + uBeat * 0.06 + uDownbeat * 0.09;
    vec3 neon = softToneMap(acc * exposure);

    // Anchor on deep velvet dark background (#04060c) with subtle low-end warmth
    vec3 bg = VELVET_BG + uSecondary * (0.012 * vignette * (0.55 + uBass * 0.45));
    vec3 finalColor = clamp(bg + neon * (1.0 - bg * 0.45), 0.0, 0.96);

    gl_FragColor = vec4(finalColor, 1.0);
  }
`;

/**
 * Calm, hypnotic Kishimisu-style 2D Recursive Neon Folding Fractal scene.
 * Renders 4 recursive spatial folding iterations on a fullscreen clip-space quad
 * with heavily damped audio reactivity, continuous forward ring flow, and soft
 * tone mapping over a deep velvet dark background.
 */
export function createKishimisuFractalScene(
  ctx: SceneContext,
): VisualizerSceneModule {
  const group = new THREE.Group();

  const initialAspect = Math.max(ctx.camera.aspect || 16 / 9, 0.1);
  const resolution = new THREE.Vector2(initialAspect * 1000, 1000);

  const uniforms = {
    uResolution: { value: resolution },
    uPhase: { value: 0 },
    uPalettePhase: { value: 0 },
    uRotation: { value: 0 },
    uBreath: { value: 0 },
    uIntensity: { value: 0.35 },
    uBass: { value: 0 },
    uBeat: { value: 0 },
    uDownbeat: { value: 0 },
    uSpectrum: { value: ctx.spectrumTexture },
    uPrimary: { value: ctx.primaryColor },
    uSecondary: { value: ctx.secondaryColor },
    uAccent: { value: ctx.accentColor },
  };

  const geometry = new THREE.PlaneGeometry(2, 2);
  const material = new THREE.ShaderMaterial({
    vertexShader: KISHIMISU_VERTEX,
    fragmentShader: KISHIMISU_FRAGMENT,
    uniforms,
    depthTest: false,
    depthWrite: false,
  });

  const quad = new THREE.Mesh(geometry, material);
  quad.frustumCulled = false;
  group.add(quad);

  // Heavily damped primitive state -> zero per-frame allocations
  let smoothSubBass = 0;
  let smoothBass = 0;
  let smoothMids = 0;
  let smoothBeat = 0;
  let smoothDownbeat = 0;
  let smoothIntensity = 0.9;
  let smoothBreath = 0;

  // Strictly monotonic forward-flowing integrated phases
  let phase = 0;
  let palettePhase = 0;
  let rotation = 0;

  return {
    group,

    update(
      dt: number,
      _elapsed: number,
      intensity: number,
      frame: ParsedVisualizerFrame,
      beat: LiveBeatState,
      sceneCtx: SceneContext,
    ): void {
      const safeDt = Math.min(Math.max(dt, 0), 0.1);

      // Heavily damped exponential smoothing for silky, non-strobing motion
      const ultraSlowAlpha = 1 - Math.exp(-1.4 * safeDt);
      const slowAlpha = 1 - Math.exp(-2.8 * safeDt);
      const pulseAlpha = 1 - Math.exp(-5.5 * safeDt);

      const subBass = Math.min(Math.max(frame.subBass, 0), 1.5);
      const bass = Math.min(Math.max(frame.bass, 0), 1.5);
      const mids = Math.min(Math.max(frame.mids, 0), 1.5);

      smoothSubBass += (subBass - smoothSubBass) * slowAlpha;
      smoothBass += (bass - smoothBass) * slowAlpha;
      smoothMids += (mids - smoothMids) * slowAlpha;
      smoothBeat += (beat.beatPulse - smoothBeat) * pulseAlpha;
      smoothDownbeat += (beat.downbeatPulse - smoothDownbeat) * pulseAlpha;
      smoothIntensity += (intensity - smoothIntensity) * ultraSlowAlpha;

      // Map structural intensity (~0.65 outro/intro -> ~1.35 drop) into [0, 1]
      const intensityNorm = Math.min(
        Math.max((smoothIntensity - 0.65) / 0.7, 0),
        1,
      );

      // Gentle bass breathing scale
      const targetBreath =
        smoothBass * 0.55 + smoothSubBass * 0.45 + smoothDownbeat * 0.18;
      smoothBreath += (targetBreath - smoothBreath) * slowAlpha;

      // Continuous, forward-flowing ring phase (never reverses)
      const phaseSpeed =
        0.58 + intensityNorm * 0.48 + smoothBass * 0.32 + smoothSubBass * 0.16;
      phase += safeDt * phaseSpeed;
      if (phase > TAU * 64) {
        phase -= TAU * 64;
      }

      // Slow, meditative palette drift (wraps seamlessly at integer period)
      const paletteSpeed = 0.075 + intensityNorm * 0.045 + smoothMids * 0.025;
      palettePhase += safeDt * paletteSpeed;
      if (palettePhase > 1000) {
        palettePhase -= 1000;
      }

      // Subtle slow rotation (~0.06 rad/s)
      const rotSpeed = 0.055 + intensityNorm * 0.02 + smoothMids * 0.012;
      rotation += safeDt * rotSpeed;
      if (rotation > TAU * 64) {
        rotation -= TAU * 64;
      }

      uniforms.uPhase.value = phase;
      uniforms.uPalettePhase.value = palettePhase;
      uniforms.uRotation.value = rotation;
      uniforms.uBreath.value = smoothBreath;
      uniforms.uIntensity.value = intensityNorm;
      uniforms.uBass.value = smoothBass;
      uniforms.uBeat.value = smoothBeat;
      uniforms.uDownbeat.value = smoothDownbeat;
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
