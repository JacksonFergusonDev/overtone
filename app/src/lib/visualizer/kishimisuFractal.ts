import * as THREE from "three";
import type { SectionKind } from "../types";
import type { LiveBeatState, ParsedVisualizerFrame } from "./frame";
import type { SceneContext, VisualizerSceneModule } from "./scene";

const TAU = Math.PI * 2;
const SCENE_COUNT = 8;
const TRANSITION_SEC = 2.2;
const MIN_SCENE_DWELL_SEC = 7.0;
const FALLBACK_SCENE_SEC = 13.5;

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
  uniform float uRotation;
  uniform float uBreath;
  uniform float uLoudness;
  uniform float uBass;
  uniform float uBeat;
  uniform float uDownbeat;
  uniform float uSceneA;
  uniform float uSceneB;
  uniform float uBlend;
  uniform sampler2D uSpectrum;

  varying vec2 vUv;

  const float PI = 3.14159265359;
  const float TAU = 6.28318530718;
  // Deep velvet dark background (#05070e) so pastel filaments pop softly
  const vec3 VELVET_BG = vec3(0.0196, 0.0275, 0.0549);

  mat2 rot2(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat2(c, -s, s, c);
  }

  // Chroma-preserving shoulder compression so overlapping pastel rings stay
  // richly colorful instead of bleaching out toward flat white
  vec3 softToneMap(vec3 x) {
    float lum = dot(x, vec3(0.2126, 0.7152, 0.0722));
    vec3 mapped = x / (1.0 + lum * 0.95);
    float mLum = dot(mapped, vec3(0.2126, 0.7152, 0.0722));
    return mix(vec3(mLum), mapped, 1.18);
  }

  // Vivid 6-stop pastel gradient driven by normalized loudness [0..1]:
  // lavender-periwinkle -> bright sky -> aqua mint -> buttercup -> coral peach -> sakura rose
  vec3 pastelGradient(float t) {
    float x = fract(t) * 6.0;
    vec3 c0 = vec3(0.62, 0.56, 1.00); // pastel lavender-periwinkle
    vec3 c1 = vec3(0.42, 0.84, 1.00); // pastel sky cyan
    vec3 c2 = vec3(0.44, 0.95, 0.80); // pastel aqua mint
    vec3 c3 = vec3(1.00, 0.88, 0.48); // pastel buttercup gold
    vec3 c4 = vec3(1.00, 0.62, 0.56); // pastel coral peach
    vec3 c5 = vec3(0.98, 0.54, 0.88); // pastel sakura rose

    if (x < 1.0) return mix(c0, c1, smoothstep(0.0, 1.0, x));
    if (x < 2.0) return mix(c1, c2, smoothstep(0.0, 1.0, x - 1.0));
    if (x < 3.0) return mix(c2, c3, smoothstep(0.0, 1.0, x - 2.0));
    if (x < 4.0) return mix(c3, c4, smoothstep(0.0, 1.0, x - 3.0));
    if (x < 5.0) return mix(c4, c5, smoothstep(0.0, 1.0, x - 4.0));
    return mix(c5, c0, smoothstep(0.0, 1.0, x - 5.0));
  }

  // Distance primitives for the 8 Kishimisu fractal variations
  float sdHex(vec2 p) {
    p = abs(p);
    return max(p.x * 0.8660254 + p.y * 0.5, p.y);
  }

  float sdDiamond(vec2 p) {
    p = abs(p);
    return (p.x + p.y) * 0.70710678;
  }

  float sdRoundBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
  }

  float sdTriangle(vec2 p) {
    const float k = 1.7320508; // sqrt(3)
    p.x = abs(p.x) - 0.35;
    p.y = p.y + 0.35 / k;
    if (p.x + k * p.y > 0.0) {
      p = vec2(p.x - k * p.y, -k * p.x - p.y) * 0.5;
    }
    p.x -= clamp(p.x, -0.7, 0.0);
    return -length(p) * sign(p.y);
  }

  vec2 polarFold(vec2 p, float sectors) {
    float a = atan(p.y, p.x);
    float r = length(p);
    float sector = TAU / sectors;
    a = mod(a + sector * 0.5, sector) - sector * 0.5;
    a = abs(a);
    return vec2(cos(a), sin(a)) * r;
  }

  vec3 renderKishimisuScene(
    int sceneId,
    vec2 baseUv,
    float r0,
    float radialAtten,
    float specRadial
  ) {
    vec2 uv = baseUv;
    if (sceneId == 3) {
      // 6-petal rose mandala symmetry before folding
      uv = polarFold(uv, 6.0);
    } else if (sceneId == 4) {
      // Log-polar spiral vortex domain
      float a = atan(uv.y, uv.x);
      float lr = log(max(r0, 0.035));
      uv = vec2(lr * 0.58 - uPhase * 0.06, a / PI * 1.5);
    }

    vec3 acc = vec3(0.0);

    for (int i = 0; i < 4; i++) {
      float fi = float(i);
      float d = 0.0;

      if (sceneId == 0) {
        // 0: Classic Kishimisu circular interference rings
        uv = fract(uv * 1.5) - 0.5;
        d = length(uv) * radialAtten;
      } else if (sceneId == 1) {
        // 1: Hexagonal honeycomb lattice
        uv = rot2(0.2618 * (fi + 1.0)) * uv;
        uv = fract(uv * 1.48) - 0.5;
        d = sdHex(uv) * exp(-r0 * 0.85);
      } else if (sceneId == 2) {
        // 2: Crystalline diamond starburst
        uv = rot2(0.7854) * uv;
        uv = fract(uv * 1.52) - 0.5;
        d = sdDiamond(uv) * exp(-r0 * 0.9);
      } else if (sceneId == 3) {
        // 3: Kaleidoscopic rose mandala
        uv = fract(uv * 1.45) - 0.5;
        d = (length(uv) * 0.72 + sdHex(uv) * 0.28) * exp(-r0 * 0.78);
      } else if (sceneId == 4) {
        // 4: Hyperbolic spiral ribbons
        uv = fract(uv * 1.42) - 0.5;
        d = length(uv) * exp(-r0 * 0.55);
      } else if (sceneId == 5) {
        // 5: Nested rounded-square architectural portal
        uv = rot2(0.35 * fi * (mod(fi, 2.0) < 0.5 ? 1.0 : -1.0)) * uv;
        uv = fract(uv * 1.5) - 0.5;
        d = abs(sdRoundBox(uv, vec2(0.24), 0.06)) * exp(-r0 * 0.85);
      } else if (sceneId == 6) {
        // 6: Equilateral triangle prism tessellation
        uv = rot2(1.0472 * fi) * uv;
        uv = fract(uv * 1.46) - 0.5;
        d = abs(sdTriangle(uv)) * exp(-r0 * 0.82);
      } else {
        // 7: Astral star-cross bloom
        uv = rot2(0.3927 * fi) * uv;
        uv = fract(uv * 1.54) - 0.5;
        float crossD = min(abs(uv.x), abs(uv.y));
        d = mix(length(uv), crossD, 0.42) * exp(-r0 * 0.88);
      }

      float layerSpecU = clamp(r0 * 0.34 + fi * 0.17, 0.02, 0.96);
      float layerSpec = texture2D(uSpectrum, vec2(layerSpecU, 0.5)).r;
      float specMod = mix(specRadial, layerSpec, 0.45);

      // Pastel hue anchored by normalized loudness, fanned across radius,
      // recursive layers, and spectrum so multiple pastel hues shimmer together
      float pastelT =
        uLoudness * 0.78 +
        r0 * 0.26 +
        fi * 0.145 +
        specMod * 0.14 +
        uPhase * 0.015;
      vec3 layerCol = pastelGradient(pastelT);

      // Continuous forward-flowing sine-wave ripples
      float freq = sceneId == 4 ? 7.0 : 8.0;
      d = sin(d * freq - uPhase + fi * 0.34) / freq;
      d = abs(d);

      float glowWidth =
        0.0076 +
        uLoudness * 0.0038 +
        specMod * 0.0028 +
        uBeat * 0.0014 +
        uDownbeat * 0.0020;

      float ring = pow(glowWidth / max(d, 0.0022), 1.24);
      ring = ring / (1.0 + ring * 0.58);

      float layerWeight = mix(1.0, 0.72, fi / 3.0);
      acc += layerCol * ring * layerWeight;
    }

    return acc;
  }

  void main() {
    float minDim = max(min(uResolution.x, uResolution.y), 1.0);
    vec2 uv = (vUv - 0.5) * 2.0 * (uResolution / minDim);

    // Subtle slow rotation and gentle loudness/bass breathing scale
    uv = rot2(uRotation) * uv;
    uv /= 1.0 + uBreath * 0.08;

    float r0 = length(uv);
    float radialAtten = exp(-r0);

    float baseSpecU = clamp(r0 * 0.42, 0.03, 0.95);
    float specRadial =
      texture2D(uSpectrum, vec2(baseSpecU - 0.02, 0.5)).r * 0.25 +
      texture2D(uSpectrum, vec2(baseSpecU, 0.5)).r * 0.50 +
      texture2D(uSpectrum, vec2(baseSpecU + 0.02, 0.5)).r * 0.25;

    int idA = int(uSceneA + 0.5);
    int idB = int(uSceneB + 0.5);
    vec3 acc = renderKishimisuScene(idA, uv, r0, radialAtten, specRadial);
    if (uBlend > 0.001 && idB != idA) {
      vec3 accB = renderKishimisuScene(idB, uv, r0, radialAtten, specRadial);
      acc = mix(acc, accB, smoothstep(0.0, 1.0, uBlend));
    }

    // Subtle vignette anchoring the deep velvet edges
    float vignette = 1.0 - smoothstep(0.85, 2.35, r0);
    acc *= mix(0.68, 1.0, vignette);

    float exposure =
      0.56 + uLoudness * 0.24 + uBeat * 0.05 + uDownbeat * 0.08;
    vec3 pastelGlow = softToneMap(acc * exposure);

    vec3 bgTint = pastelGradient(uLoudness) * (0.018 * vignette * (0.5 + uBass * 0.5));
    vec3 finalColor = clamp(VELVET_BG + bgTint + pastelGlow * 0.96, 0.0, 0.96);

    gl_FragColor = vec4(finalColor, 1.0);
  }
`;

/**
 * Multi-scene Kishimisu 2D Recursive Fractal visualizer:
 * - Automatically cycles and smoothly crossfades across 8 distinct geometric
 *   Kishimisu scenes on structural changes, 8-bar downbeats, or a calm timer.
 * - Normalizes track loudness adaptively (AGC envelope) and maps normalized
 *   loudness directly across a curated pastel color gradient.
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
    uRotation: { value: 0 },
    uBreath: { value: 0 },
    uLoudness: { value: 0.25 },
    uBass: { value: 0 },
    uBeat: { value: 0 },
    uDownbeat: { value: 0 },
    uSceneA: { value: 0 },
    uSceneB: { value: 0 },
    uBlend: { value: 0 },
    uSpectrum: { value: ctx.spectrumTexture },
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

  // Damped audio state (zero allocations per frame)
  let smoothSubBass = 0;
  let smoothBass = 0;
  let smoothBeat = 0;
  let smoothDownbeat = 0;
  let smoothBreath = 0;

  // Adaptive loudness normalizer (AGC): tracks rolling floor & peak so quiet
  // and loud masters alike sweep smoothly across the full pastel spectrum.
  let rawLoudSmooth = 0;
  let loudFloor = 0.02;
  let loudCeil = 0.28;
  let normLoudness = 0.25;

  // Forward-flowing integrated phases
  let phase = 0;
  let rotation = 0;

  // Auto-switching 8-scene crossfade state
  let currentScene = 0;
  let nextScene = 0;
  let blend = 0;
  let transitioning = false;
  let sceneAge = 0;
  let lastBar = -1;
  let lastSectionKind: SectionKind | null = null;

  function triggerNextScene(): void {
    if (transitioning) {
      currentScene = nextScene;
    }
    nextScene = (currentScene + 1) % SCENE_COUNT;
    blend = 0;
    transitioning = true;
    sceneAge = 0;
  }

  return {
    group,

    update(
      dt: number,
      _elapsed: number,
      _intensity: number,
      frame: ParsedVisualizerFrame,
      beat: LiveBeatState,
    ): void {
      const safeDt = Math.min(Math.max(dt, 0), 0.1);

      const slowAlpha = 1 - Math.exp(-2.8 * safeDt);
      const pulseAlpha = 1 - Math.exp(-5.5 * safeDt);

      const subBass = Math.min(Math.max(frame.subBass, 0), 1.5);
      const bass = Math.min(Math.max(frame.bass, 0), 1.5);

      smoothSubBass += (subBass - smoothSubBass) * slowAlpha;
      smoothBass += (bass - smoothBass) * slowAlpha;
      smoothBeat += (beat.beatPulse - smoothBeat) * pulseAlpha;
      smoothDownbeat += (beat.downbeatPulse - smoothDownbeat) * pulseAlpha;

      // Adaptive loudness normalization
      const rawRms = frame.playing
        ? Math.max(0, 0.5 * (frame.rmsLeft + frame.rmsRight))
        : 0;
      const rmsAlpha = 1 - Math.exp(-4.5 * safeDt);
      rawLoudSmooth += (rawRms - rawLoudSmooth) * rmsAlpha;

      if (frame.playing && rawLoudSmooth > 0.004) {
        // Fast attack on louder peaks, slow 16s release so dynamic range survives
        if (rawLoudSmooth > loudCeil) {
          loudCeil +=
            (rawLoudSmooth - loudCeil) * (1 - Math.exp(-3.5 * safeDt));
        } else {
          loudCeil +=
            (Math.max(rawLoudSmooth, 0.12) - loudCeil) *
            (1 - Math.exp(-0.06 * safeDt));
        }
        // Track quiet floor gently
        if (rawLoudSmooth < loudFloor) {
          loudFloor +=
            (rawLoudSmooth - loudFloor) * (1 - Math.exp(-1.2 * safeDt));
        } else {
          loudFloor +=
            (Math.min(rawLoudSmooth * 0.5, 0.08) - loudFloor) *
            (1 - Math.exp(-0.08 * safeDt));
        }
      }

      const span = Math.max(loudCeil - loudFloor, 0.08);
      const targetNorm = frame.playing
        ? Math.min(Math.max((rawLoudSmooth - loudFloor) / span, 0), 1)
        : 0.18;
      // Smoothly ease normalized loudness so pastel colors glide like watercolor
      const colorAlpha = 1 - Math.exp(-2.2 * safeDt);
      normLoudness += (targetNorm - normLoudness) * colorAlpha;

      // Gentle bass breathing scale
      const targetBreath =
        smoothBass * 0.55 + smoothSubBass * 0.45 + smoothDownbeat * 0.16;
      smoothBreath += (targetBreath - smoothBreath) * slowAlpha;

      // Monotonic forward wave & slow hypnotic rotation
      const phaseRate =
        0.92 +
        normLoudness * 0.72 +
        smoothSubBass * 0.45 +
        smoothDownbeat * 0.25;
      phase = (phase + safeDt * phaseRate) % (TAU * 64);

      const rotRate = 0.055 + normLoudness * 0.035 + smoothBass * 0.025;
      rotation = (rotation + safeDt * rotRate) % TAU;

      // Automatic scene switching across the 8 Kishimisu variations
      sceneAge += safeDt;
      const sectionKind = beat.section?.kind ?? null;
      const sectionChanged =
        sectionKind !== null &&
        lastSectionKind !== null &&
        sectionKind !== lastSectionKind;
      lastSectionKind = sectionKind;

      const isEightBarDownbeat =
        beat.barNumber > 1 &&
        beat.barNumber !== lastBar &&
        beat.barNumber % 8 === 0 &&
        beat.downbeatPulse > 0.82;
      if (beat.downbeatPulse > 0.82) {
        lastBar = beat.barNumber;
      }

      if (
        !transitioning &&
        ((sectionChanged && sceneAge >= MIN_SCENE_DWELL_SEC) ||
          (isEightBarDownbeat && sceneAge >= MIN_SCENE_DWELL_SEC) ||
          sceneAge >= FALLBACK_SCENE_SEC)
      ) {
        triggerNextScene();
      }

      if (transitioning) {
        blend += safeDt / TRANSITION_SEC;
        if (blend >= 1) {
          currentScene = nextScene;
          blend = 0;
          transitioning = false;
        }
      }

      uniforms.uPhase.value = phase;
      uniforms.uRotation.value = rotation;
      uniforms.uBreath.value = smoothBreath;
      uniforms.uLoudness.value = normLoudness;
      uniforms.uBass.value = smoothBass;
      uniforms.uBeat.value = smoothBeat;
      uniforms.uDownbeat.value = smoothDownbeat;
      uniforms.uSceneA.value = currentScene;
      uniforms.uSceneB.value = nextScene;
      uniforms.uBlend.value = transitioning ? blend : 0;
    },

    resize(width: number, height: number): void {
      if (width > 0 && height > 0) {
        resolution.set(width, height);
      }
    },

    dispose(): void {
      geometry.dispose();
      material.dispose();
    },
  };
}
