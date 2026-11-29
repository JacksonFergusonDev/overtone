import * as THREE from "three";
import type { LiveBeatState, ParsedVisualizerFrame } from "./frame";
import type { SceneContext, VisualizerSceneModule } from "./scene";

const JULIA_VERTEX = /* glsl */ `
  varying vec2 vUv;

  void main() {
    vUv = uv;
    gl_Position = vec4(position.xy, 0.0, 1.0);
  }
`;

const JULIA_FRAGMENT = /* glsl */ `
  precision highp float;

  uniform vec2 uResolution;
  uniform float uTime;
  uniform vec2 uJuliaC;
  uniform float uZoom;
  uniform float uRotation;
  uniform float uBeat;
  uniform float uDownbeat;
  uniform float uBass;
  uniform float uMids;
  uniform float uHighs;
  uniform float uIntensity;
  uniform sampler2D uSpectrum;
  uniform vec3 uPrimary;
  uniform vec3 uSecondary;
  uniform vec3 uAccent;

  varying vec2 vUv;

  const int MAX_ITER = 104;
  const float ESCAPE_R2 = 256.0;
  const float INV_LOG2 = 1.44269504;
  // Deep velvet black (#04060c)
  const vec3 VELVET_BG = vec3(0.015686, 0.023529, 0.047059);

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

  void main() {
    vec2 res = max(uResolution, vec2(1.0));
    float minDim = min(res.x, res.y);
    vec2 centered = (vUv - 0.5) * res / minDim;

    // Pure, un-folded 2D complex plane with gentle zoom breathing and slow rotation
    vec2 z = rot2(uRotation) * (centered * (2.0 * uZoom));
    vec2 c = uJuliaC;

    // Analytical pixel size in fractal coordinates for resolution-independent anti-aliasing
    float px = (2.0 * uZoom) / minDim;

    float dz = 1.0;
    float trap = 1e6;
    float trapGlow = 0.0;
    float smoothIter = 0.0;
    bool escaped = false;

    for (int i = 0; i < MAX_ITER; i++) {
      float x2 = z.x * z.x;
      float y2 = z.y * z.y;
      float r2 = x2 + y2;

      if (r2 > ESCAPE_R2) {
        float logZn = 0.5 * log(r2);
        float nu = log(max(logZn * INV_LOG2, 1e-5)) * INV_LOG2;
        smoothIter = float(i) + 1.0 - nu;
        escaped = true;
        break;
      }

      float r = sqrt(r2);
      trap = min(trap, r);
      trapGlow += exp(-r * 2.35);

      // Analytical derivative magnitude for z -> z^2 + c: |dz'| = 2 * |z| * |dz|
      dz = min(2.0 * r * dz, 1e32);
      z = vec2(x2 - y2, 2.0 * z.x * z.y) + c;
    }

    // Soft spectrum samples driven by orbit-trap radius for calm tonal tinting
    float specU = clamp(trap * 0.58 + 0.06, 0.02, 0.96);
    float specSample = texture2D(uSpectrum, vec2(specU, 0.5)).r;
    float specLow = texture2D(uSpectrum, vec2(0.08, 0.5)).r;

    // Subtle luminous boost on beats/downbeats without harsh flashing
    float beatLift = 1.0 + uBeat * 0.22 + uDownbeat * 0.36;

    // Palette blends grounded in section primary / secondary / accent
    vec3 deepTint = mix(VELVET_BG, uSecondary, 0.22 + specLow * 0.08);
    vec3 trapTint = mix(uSecondary, uPrimary, clamp(0.32 + specSample * 0.52 + uMids * 0.16, 0.0, 1.0));
    vec3 filamentTint = mix(uPrimary, uAccent, clamp(0.48 + uDownbeat * 0.24 + uHighs * 0.14, 0.0, 1.0));

    vec3 col = VELVET_BG;

    if (!escaped) {
      // Soft internal orbit-trap glow inside the filled Julia interior
      float innerTrap = exp(-trap * 2.65);
      float softBloom = clamp(trapGlow * 0.018, 0.0, 1.0);
      float interiorEnergy = (0.14 + specSample * 0.32 + uMids * 0.12) * (0.85 + uIntensity * 0.2);

      col = mix(VELVET_BG, deepTint, 0.45);
      col += trapTint * innerTrap * interiorEnergy * 0.85;
      col += mix(uPrimary, uAccent, 0.35) * softBloom * (0.09 + specSample * 0.14) * beatLift;
    } else {
      // Inigo Quilez analytical distance estimate: d = 0.5 * |z| * log(|z|) / |dz|
      float r = length(z);
      float d = 0.5 * r * log(r) / max(dz, 1e-12);
      float dPx = d / max(px, 1e-7);

      // Multi-scale anti-aliased boundary filaments
      float coreFilament = exp(-pow(dPx / 0.91, 1.25));
      float innerCorona = exp(-dPx / 4.1);
      float outerHalo = exp(-sqrt(max(dPx, 0.0)) * 0.68);

      // Faint smooth-iteration depth aura fading into velvet black
      float normIter = clamp(smoothIter / float(MAX_ITER), 0.0, 1.0);
      float mist = pow(normIter, 1.35) * (0.18 + uBass * 0.08 + specSample * 0.12);

      vec3 haloColor = mix(uSecondary, uPrimary, clamp(0.35 + normIter * 0.55 + specSample * 0.25, 0.0, 1.0));
      vec3 coral = vec3(0.94, 0.48, 0.24);
      vec3 coreColor = mix(filamentTint, coral, smoothstep(0.07, 0.72, normIter) * 0.60);
      coreColor = mix(coreColor, vec3(0.95, 0.98, 1.0), 0.16 + uDownbeat * 0.12);

      col = mix(VELVET_BG, deepTint, outerHalo * 0.38);
      col += haloColor * mist * 0.45;
      col += trapTint * outerHalo * (0.24 + specSample * 0.22 + uMids * 0.08);
      col += filamentTint * innerCorona * (0.34 + uIntensity * 0.11) * beatLift;
      col += coreColor * coreFilament * (0.64 + uIntensity * 0.14) * beatLift;
    }

    // Gentle radial vignette toward deep velvet black
    float rad2 = dot(centered, centered);
    float vignette = 1.0 - smoothstep(0.18, 1.65, rad2);
    col = mix(VELVET_BG, col, mix(0.62, 1.0, vignette));

    // Clean ACES filmic tone mapping preserving the deep #04060c velvet floor
    col = max(acesFilm(col * 1.04), VELVET_BG * 0.85);
    gl_FragColor = vec4(col, 1.0);
  }
`;

// Classic scenic Julia coordinates ordered along the Mandelbrot boundary so
// Catmull-Rom interpolation stays perpetually intricate and never collapses
// into solid interior or empty Cantor dust.
const SCENIC_WAYPOINTS: ReadonlyArray<readonly [number, number]> = [
  [-0.745, 0.186], // Seahorse Valley
  [-0.8, 0.156], // Classic spiral
  [-0.765, -0.105], // Lower Seahorse spiral
  [-0.70176, -0.3842], // Dendrite
  [-0.758, 0.085], // Seahorse neck
  [-0.618, 0.425], // Cardioid filigree shoulder
  [-0.4, 0.6], // Douady-like
];

const CYCLE_DURATION_SEC = 31.5;

function damp(
  current: number,
  target: number,
  attackRate: number,
  releaseRate: number,
  dt: number,
): number {
  const rate = target > current ? attackRate : releaseRate;
  const alpha = 1 - Math.exp(-rate * dt);
  return current + (target - current) * alpha;
}

function catmullRom(
  p0: number,
  p1: number,
  p2: number,
  p3: number,
  t: number,
): number {
  const t2 = t * t;
  const t3 = t2 * t;
  return (
    0.5 *
    (2 * p1 +
      (-p0 + p2) * t +
      (2 * p0 - 5 * p1 + 4 * p2 - p3) * t2 +
      (-p0 + 3 * p1 - 3 * p2 + p3) * t3)
  );
}

/**
 * Calm, hypnotic Inigo Quilez-style Analytical Distance-Estimated 2D Julia Set.
 * Renders razor-sharp, anti-aliased glowing filaments against deep velvet black
 * with glacial parameter drift and heavily damped, meditative audio reactivity.
 */
export function createJuliaFractalScene(
  ctx: SceneContext,
): VisualizerSceneModule {
  const group = new THREE.Group();

  const initialAspect = Math.max(ctx.camera.aspect || 16 / 9, 0.1);
  const resolution = new THREE.Vector2(initialAspect * 1000, 1000);
  const juliaC = new THREE.Vector2(
    SCENIC_WAYPOINTS[0][0],
    SCENIC_WAYPOINTS[0][1],
  );

  const uniforms = {
    uResolution: { value: resolution },
    uTime: { value: 0 },
    uJuliaC: { value: juliaC },
    uZoom: { value: 1.25 },
    uRotation: { value: 0 },
    uBeat: { value: 0 },
    uDownbeat: { value: 0 },
    uBass: { value: 0 },
    uMids: { value: 0 },
    uHighs: { value: 0 },
    uIntensity: { value: 0.9 },
    uSpectrum: { value: ctx.spectrumTexture },
    uPrimary: { value: ctx.primaryColor },
    uSecondary: { value: ctx.secondaryColor },
    uAccent: { value: ctx.accentColor },
  };

  const geometry = new THREE.PlaneGeometry(2, 2);
  const material = new THREE.ShaderMaterial({
    vertexShader: JULIA_VERTEX,
    fragmentShader: JULIA_FRAGMENT,
    uniforms,
    depthTest: false,
    depthWrite: false,
  });

  const quad = new THREE.Mesh(geometry, material);
  quad.frustumCulled = false;
  group.add(quad);

  // Heavily damped primitive state -> zero per-frame allocations
  let smoothBeat = 0;
  let smoothDownbeat = 0;
  let smoothSubBass = 0;
  let smoothBass = 0;
  let smoothMids = 0;
  let smoothHighs = 0;
  let smoothIntensity = 0.9;
  let smoothZoom = 1.25;
  let rotation = 0;
  let driftTime = 0;

  const waypointCount = SCENIC_WAYPOINTS.length;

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

      const subBass = Math.min(Math.max(frame.subBass, 0), 1.2);
      const bass = Math.min(Math.max(frame.bass, 0), 1.2);
      const mids = Math.min(Math.max(frame.mids, 0), 1.2);
      const highs = Math.min(Math.max(frame.highs, 0), 1.2);
      const clampedIntensity = Math.min(Math.max(intensity, 0.4), 1.5);

      // Slow, silky exponential attack/release damping
      smoothSubBass = damp(smoothSubBass, subBass, 2.2, 1.1, safeDt);
      smoothBass = damp(smoothBass, bass, 2.4, 1.2, safeDt);
      smoothMids = damp(smoothMids, mids, 2.0, 1.0, safeDt);
      smoothHighs = damp(smoothHighs, highs, 2.2, 1.1, safeDt);
      smoothBeat = damp(smoothBeat, beat.beatPulse, 6.0, 2.4, safeDt);
      smoothDownbeat = damp(
        smoothDownbeat,
        beat.downbeatPulse,
        5.0,
        1.8,
        safeDt,
      );
      smoothIntensity = damp(
        smoothIntensity,
        clampedIntensity,
        1.4,
        0.9,
        safeDt,
      );

      // Glacial, meditative spline drift over a ~31.5-second cycle
      driftTime += safeDt;
      const cyclePos = ((driftTime / CYCLE_DURATION_SEC) % 1) * waypointCount;
      const idx1 = Math.floor(cyclePos) % waypointCount;
      const idx0 = (idx1 - 1 + waypointCount) % waypointCount;
      const idx2 = (idx1 + 1) % waypointCount;
      const idx3 = (idx1 + 2) % waypointCount;
      const localT = cyclePos - Math.floor(cyclePos);

      const p0 = SCENIC_WAYPOINTS[idx0];
      const p1 = SCENIC_WAYPOINTS[idx1];
      const p2 = SCENIC_WAYPOINTS[idx2];
      const p3 = SCENIC_WAYPOINTS[idx3];

      // Tiny damped organic breath so the boundary gently responds without jitter
      const breathX = Math.cos(elapsed * 0.27) * (0.002 + smoothMids * 0.0025);
      const breathY =
        Math.sin(elapsed * 0.23) * (0.002 + smoothSubBass * 0.0025);

      juliaC.set(
        catmullRom(p0[0], p1[0], p2[0], p3[0], localT) + breathX,
        catmullRom(p0[1], p1[1], p2[1], p3[1], localT) + breathY,
      );

      // Gentle zoom breathing (~1.15 - 1.35)
      const targetZoom = Math.min(
        1.35,
        Math.max(
          1.15,
          1.25 +
            Math.sin(elapsed * 0.19) * 0.055 -
            smoothSubBass * 0.045 -
            smoothDownbeat * 0.02,
        ),
      );
      smoothZoom = damp(smoothZoom, targetZoom, 1.8, 1.1, safeDt);

      // Very slow, hypnotic rotation (~0.04 rad/s)
      rotation += safeDt * (0.036 + smoothIntensity * 0.006);

      uniforms.uTime.value = elapsed;
      uniforms.uZoom.value = smoothZoom;
      uniforms.uRotation.value = rotation;
      uniforms.uBeat.value = smoothBeat;
      uniforms.uDownbeat.value = smoothDownbeat;
      uniforms.uBass.value = smoothBass;
      uniforms.uMids.value = smoothMids;
      uniforms.uHighs.value = smoothHighs;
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
