import * as THREE from "three";
import type { LiveBeatState, ParsedVisualizerFrame } from "./frame";
import type { SceneContext, VisualizerSceneModule } from "./scene";

const FRACTAL_VERTEX = /* glsl */ `
  varying vec2 vUv;

  void main() {
    vUv = uv;
    gl_Position = vec4(position.xy, 0.0, 1.0);
  }
`;

const FRACTAL_FRAGMENT = /* glsl */ `
  precision highp float;

  uniform vec2 uResolution;
  uniform float uTime;
  uniform float uPower;
  uniform float uBeat;
  uniform float uDownbeat;
  uniform float uFlux;
  uniform float uIntensity;
  uniform float uBass;
  uniform float uMids;
  uniform float uHighs;
  uniform float uOrbitAngle;
  uniform float uCamDist;
  uniform float uJuliaMix;
  uniform float uFold;
  uniform sampler2D uSpectrum;
  uniform vec3 uPrimary;
  uniform vec3 uSecondary;
  uniform vec3 uAccent;

  varying vec2 vUv;

  const int MAX_STEPS = 68;
  const int BULB_ITERS = 7;
  const float BOUND_RADIUS = 1.65;
  const float MAX_DIST = 6.5;

  mat2 rot2(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat2(c, -s, s, c);
  }

  vec2 intersectSphere(vec3 ro, vec3 rd, float rad) {
    float b = dot(ro, rd);
    float c = dot(ro, ro) - rad * rad;
    float h = b * b - c;
    if (h < 0.0) return vec2(-1.0);
    h = sqrt(h);
    return vec2(-b - h, -b + h);
  }

  float map(vec3 pos, out vec4 trap) {
    // Slow sculptural spin plus subtle vertical twist driven by mids
    vec3 p = pos;
    p.xz = rot2(uTime * 0.14 + p.y * (0.12 + uMids * 0.18)) * p.xz;
    p.xy = rot2(sin(uTime * 0.21) * 0.24) * p.xy;

    // Smooth Julia-like perturbation orbiting gently in 3D
    vec3 juliaOffset = vec3(
      sin(uTime * 0.31) * 0.16,
      cos(uTime * 0.27) * 0.14,
      sin(uTime * 0.23 + 1.4) * 0.16
    );

    vec3 z = p;
    float dr = 1.0;
    float r = 0.0;
    vec4 orbitTrap = vec4(1e4);
    float power = uPower;
    float twistPhase = uMids * 0.22 + uFlux * 0.14;
    float phiDrift = uTime * 0.11;

    for (int i = 0; i < BULB_ITERS; i++) {
      r = length(z);
      if (r > 2.2) break;

      float invR = 1.0 / max(r, 1e-5);
      float theta = acos(clamp(z.y * invR, -1.0, 1.0));
      float phi = atan(z.z, z.x);

      float rPowMinus1 = pow(r, power - 1.0);
      dr = rPowMinus1 * power * dr + 1.0;

      float zr = rPowMinus1 * r;
      theta = theta * power + twistPhase;
      phi = phi * power + phiDrift;

      float sinT = sin(theta);
      z = zr * vec3(sinT * cos(phi), cos(theta), sinT * sin(phi));
      z += mix(p, p * 0.86 + juliaOffset, uJuliaMix);

      // Gentle soft-fold modulation on energetic transients
      if (uFold > 0.002) {
        vec3 folded = abs(z) - vec3(0.06, 0.03, 0.06);
        z = mix(z, folded, uFold * 0.12);
      }

      orbitTrap.x = min(orbitTrap.x, r);
      orbitTrap.y = min(orbitTrap.y, abs(z.x));
      orbitTrap.z = min(orbitTrap.z, abs(z.y));
      orbitTrap.w = min(orbitTrap.w, dot(z, z));
    }

    trap = orbitTrap;
    return 0.5 * log(max(r, 1e-5)) * r / max(dr, 1e-5);
  }

  vec3 calcNormal(vec3 p, float eps) {
    const vec2 k = vec2(1.0, -1.0);
    vec4 dummy;
    return normalize(
      k.xyy * map(p + k.xyy * eps, dummy) +
      k.yyx * map(p + k.yyx * eps, dummy) +
      k.yxy * map(p + k.yxy * eps, dummy) +
      k.xxx * map(p + k.xxx * eps, dummy)
    );
  }

  float calcSoftAO(vec3 p, vec3 n) {
    vec4 dummy;
    float occ = 0.0;
    float sca = 1.0;
    for (int i = 1; i <= 3; i++) {
      float h = 0.025 + 0.055 * float(i);
      float d = map(p + n * h, dummy);
      occ += (h - d) * sca;
      sca *= 0.62;
    }
    return clamp(1.0 - 2.6 * occ, 0.08, 1.0);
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
    float minDim = max(min(uResolution.x, uResolution.y), 1.0);
    vec2 uv = (vUv - 0.5) * 2.0 * (uResolution / minDim);

    // Smooth orbital camera with beat-locked radial push-in
    float camElev = sin(uTime * 0.24) * 0.55 + cos(uTime * 0.13) * 0.2;
    vec3 ro = vec3(
      cos(uOrbitAngle) * uCamDist,
      camElev,
      sin(uOrbitAngle) * uCamDist
    );
    vec3 target = vec3(0.0);
    vec3 fw = normalize(target - ro);
    vec3 worldUp = vec3(sin(uTime * 0.11) * 0.12, 1.0, 0.0);
    vec3 rt = normalize(cross(fw, worldUp));
    vec3 up = cross(rt, fw);

    float fov = 1.55 - uBeat * 0.06 - uDownbeat * 0.08;
    vec3 rd = normalize(uv.x * rt + uv.y * up + fov * fw);

    // Polar spectrum sampling for deep cosmic backdrop & outer aura
    float screenRad = length(uv);
    float polarAngle = atan(uv.y, uv.x) / 6.2831853 + 0.5;
    float bgSpec = texture2D(uSpectrum, vec2(clamp(fract(polarAngle * 2.0), 0.01, 0.99), 0.5)).r;
    float lowSpec = texture2D(uSpectrum, vec2(0.07, 0.5)).r;

    vec3 bgBase = vec3(0.018, 0.024, 0.052);
    vec3 bgTint = mix(uSecondary, uPrimary, clamp(0.35 + bgSpec * 0.65, 0.0, 1.0));
    float radialGlow = exp(-screenRad * (1.85 - uBass * 0.35 - uDownbeat * 0.25));
    vec3 col = bgBase + bgTint * radialGlow * (0.18 + bgSpec * 0.28 + uIntensity * 0.14);

    // Bounding-sphere acceleration skips raymarching on outer background pixels
    vec2 bounds = intersectSphere(ro, rd, BOUND_RADIUS);
    float glow = 0.0;
    float minDist = 10.0;
    bool hit = false;
    float t = 0.0;
    vec4 trap = vec4(0.0);

    if (bounds.y > 0.0) {
      t = max(0.0, bounds.x);
      float tMax = min(bounds.y, MAX_DIST);

      for (int i = 0; i < MAX_STEPS; i++) {
        vec3 p = ro + rd * t;
        float d = map(p, trap);
        minDist = min(minDist, d);

        // Adaptive hit threshold scales with distance for crisp edges and fast convergence
        float eps = max(0.00075, 0.00105 * t);
        if (d < eps) {
          hit = true;
          break;
        }

        // Exponential volumetric halo accumulation near the fractal surface
        glow += exp(-d * 10.5) * (0.017 + 0.014 * uIntensity + 0.02 * uBeat);

        // Conservative step factor prevents overstepping under soft-fold morphing
        t += d * 0.82;
        if (t > tMax) break;
      }
    }

    if (hit) {
      vec3 p = ro + rd * t;
      float eps = max(0.0008, 0.0012 * t);
      vec3 n = calcNormal(p, eps);
      vec3 v = -rd;

      // Sample 128-bin NEON FFT spectrum using orbit traps for iridescent micro-detail
      float specU = clamp(fract(trap.x * 0.62 + trap.y * 0.45 + uTime * 0.035), 0.01, 0.99);
      float specVal = texture2D(uSpectrum, vec2(specU, 0.5)).r;
      float specHi = texture2D(uSpectrum, vec2(clamp(fract(trap.z * 0.8 + 0.5), 0.01, 0.99), 0.5)).r;

      // Subtle spectrum-driven surface micro-detail normal shimmer
      vec3 microDetail = sin(p * 26.0 + vec3(uTime * 1.4, trap.x * 8.0, trap.y * 8.0));
      n = normalize(n + microDetail * (0.028 + specVal * 0.065 + uHighs * 0.035));

      float ao = calcSoftAO(p, n);
      float cavity = clamp(pow(trap.w, 0.35), 0.0, 1.0);
      ao *= mix(0.42, 1.0, cavity);

      // Orbit-trap iridescent palette blending section colors
      float trapMix = clamp(trap.x * 0.95 + specVal * 0.45, 0.0, 1.0);
      float iridPhase = trap.y * 4.5 + trap.z * 3.2 + specVal * 2.4 + uTime * 0.35;
      vec3 iridShift = 0.5 + 0.5 * cos(iridPhase + vec3(0.0, 2.094, 4.188));

      vec3 albedo = mix(uSecondary, uPrimary, trapMix);
      albedo = mix(albedo, uAccent, clamp(specVal * 0.55 + (1.0 - cavity) * 0.35, 0.0, 1.0));
      albedo = mix(albedo, albedo * (0.65 + 0.7 * iridShift), 0.38 + uHighs * 0.22);

      // Key light + rim back light
      vec3 keyDir = normalize(vec3(cos(uTime * 0.32) * 0.8 + 0.4, 0.85, sin(uTime * 0.32) * 0.8 + 0.5));
      vec3 fillDir = normalize(vec3(-0.7, -0.4, -0.6));

      float diff = max(dot(n, keyDir), 0.0);
      float fill = max(dot(n, fillDir), 0.0);

      vec3 hVec = normalize(keyDir + v);
      float specPow = mix(28.0, 72.0, clamp(specHi + uHighs * 0.5, 0.0, 1.0));
      float specLight = pow(max(dot(n, hVec), 0.0), specPow);

      float fresnel = pow(1.0 - max(dot(n, v), 0.0), 3.0);

      // Emissive orbit-trap veins pulsing with spectrum and beat
      float vein = smoothstep(0.18, 0.02, trap.y) + smoothstep(0.16, 0.015, trap.z) * 0.65;
      vec3 emissive = mix(uPrimary, uAccent, clamp(specVal + uBeat * 0.4, 0.0, 1.0))
        * vein * (0.35 + specVal * 1.15 + uBeat * 0.65 + uFlux * 0.45);

      vec3 rimColor = mix(uPrimary, uAccent, clamp(0.45 + uDownbeat * 0.55 + uBeat * 0.35, 0.0, 1.0));
      float rimStrength = 0.75 + uBeat * 0.85 + uDownbeat * 1.35 + uFlux * 0.55;

      vec3 surf = albedo * (0.14 + diff * 0.92 + fill * 0.22) * ao;
      surf += mix(uAccent, vec3(1.0), 0.35) * specLight * (0.55 + uIntensity * 0.45 + uBeat * 0.65);
      surf += rimColor * fresnel * rimStrength;
      surf += emissive * (0.55 + 0.45 * ao);

      // Subtle atmospheric depth blend into background
      float fogFactor = smoothstep(1.2, MAX_DIST, t);
      col = mix(surf, col, fogFactor * 0.42);
    }

    // Volumetric exponential halo + tight silhouette corona
    float corona = exp(-minDist * 14.0) * (0.28 + uBeat * 0.42 + uDownbeat * 0.68 + lowSpec * 0.35);
    vec3 haloColor = mix(uSecondary, uPrimary, clamp(0.4 + bgSpec * 0.5, 0.0, 1.0));
    haloColor = mix(haloColor, uAccent, clamp(uDownbeat * 0.65 + uFlux * 0.35, 0.0, 1.0));
    col += haloColor * (glow * (0.65 + uIntensity * 0.45) + corona * 0.85);

    // Gentle radial vignette to keep focus centered on the fractal
    float vignette = 1.0 - smoothstep(0.85, 2.35, screenRad);
    col *= mix(0.72, 1.0, vignette);

    // Filmic tone curve for rich contrast without harsh clipping on drops
    col = acesFilm(col * (1.05 + uDownbeat * 0.14));
    gl_FragColor = vec4(col, 1.0);
  }
`;

/**
 * Real-time GPU-raymarched 3D Mandelbulb fractal visualizer scene.
 * Renders via a clip-space fullscreen quad with bounding-sphere acceleration,
 * smooth Beat This! / NEON FFT morphing, and zero per-frame heap allocations.
 */
export function createFractalScene(ctx: SceneContext): VisualizerSceneModule {
  const group = new THREE.Group();

  const initialAspect = Math.max(ctx.camera.aspect || 16 / 9, 0.1);
  const resolution = new THREE.Vector2(initialAspect * 1000, 1000);

  const uniforms = {
    uResolution: { value: resolution },
    uTime: { value: 0 },
    uPower: { value: 8.0 },
    uBeat: { value: 0 },
    uDownbeat: { value: 0 },
    uFlux: { value: 0 },
    uIntensity: { value: 0.9 },
    uBass: { value: 0 },
    uMids: { value: 0 },
    uHighs: { value: 0 },
    uOrbitAngle: { value: 0 },
    uCamDist: { value: 2.55 },
    uJuliaMix: { value: 0.12 },
    uFold: { value: 0 },
    uSpectrum: { value: ctx.spectrumTexture },
    uPrimary: { value: ctx.primaryColor },
    uSecondary: { value: ctx.secondaryColor },
    uAccent: { value: ctx.accentColor },
  };

  const geometry = new THREE.PlaneGeometry(2, 2);
  const material = new THREE.ShaderMaterial({
    vertexShader: FRACTAL_VERTEX,
    fragmentShader: FRACTAL_FRAGMENT,
    uniforms,
    depthTest: false,
    depthWrite: false,
  });

  const quad = new THREE.Mesh(geometry, material);
  quad.frustumCulled = false;
  group.add(quad);

  // Smoothed state variables (primitives only -> zero per-frame allocations)
  let smoothPower = 8.0;
  let smoothBeat = 0;
  let smoothDownbeat = 0;
  let smoothFlux = 0;
  let smoothBass = 0;
  let smoothMids = 0;
  let smoothHighs = 0;
  let smoothIntensity = 0.9;
  let smoothCamDist = 2.55;
  let smoothJuliaMix = 0.12;
  let smoothFold = 0;
  let orbitAngle = 0;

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

      // Exponential smoothing rates tuned for liquid, non-jittery motion
      const slowAlpha = 1 - Math.exp(-3.2 * safeDt);
      const medAlpha = 1 - Math.exp(-7.5 * safeDt);
      const fastAlpha = 1 - Math.exp(-14.0 * safeDt);

      const subBass = Math.min(Math.max(frame.subBass, 0), 1.5);
      const bass = Math.min(Math.max(frame.bass, 0), 1.5);
      const mids = Math.min(Math.max(frame.mids, 0), 1.5);
      const highs = Math.min(Math.max(frame.highs, 0), 1.5);
      const flux = Math.min(Math.max(frame.onsetFlux, 0), 1.5);

      smoothBass += (bass - smoothBass) * medAlpha;
      smoothMids += (mids - smoothMids) * medAlpha;
      smoothHighs += (highs - smoothHighs) * medAlpha;
      smoothFlux += (flux - smoothFlux) * fastAlpha;
      smoothBeat += (beat.beatPulse - smoothBeat) * fastAlpha;
      smoothDownbeat += (beat.downbeatPulse - smoothDownbeat) * medAlpha;
      smoothIntensity += (intensity - smoothIntensity) * slowAlpha;

      // Mandelbulb exponent smoothly morphing around ~7.0-9.0
      const idleWave = Math.sin(elapsed * 0.28) * 0.35;
      const targetPower = Math.min(
        9.4,
        Math.max(
          6.8,
          7.85 +
            idleWave +
            subBass * 0.65 -
            mids * 0.45 +
            beat.beatPulse * 0.48 +
            beat.downbeatPulse * 0.32,
        ),
      );
      smoothPower += (targetPower - smoothPower) * slowAlpha;

      // Subtle Julia-like morphing & soft-fold driven by mids, flux, and drops
      const targetJulia = Math.min(
        0.34,
        0.08 + smoothMids * 0.16 + smoothIntensity * 0.06,
      );
      smoothJuliaMix += (targetJulia - smoothJuliaMix) * slowAlpha;

      const targetFold = Math.min(
        0.45,
        Math.max(0, smoothFlux * 0.28 + smoothDownbeat * 0.24),
      );
      smoothFold += (targetFold - smoothFold) * medAlpha;

      // Smooth orbital motion with beat-locked camera push-in
      const orbitSpeed = 0.2 + smoothIntensity * 0.14 + smoothBeat * 0.08;
      orbitAngle += safeDt * orbitSpeed;

      const targetCamDist = Math.min(
        2.85,
        Math.max(
          2.08,
          2.64 -
            smoothBeat * 0.22 -
            smoothDownbeat * 0.26 -
            smoothBass * 0.14 -
            (smoothIntensity - 0.8) * 0.12,
        ),
      );
      smoothCamDist += (targetCamDist - smoothCamDist) * medAlpha;

      uniforms.uTime.value = elapsed;
      uniforms.uPower.value = smoothPower;
      uniforms.uBeat.value = smoothBeat;
      uniforms.uDownbeat.value = smoothDownbeat;
      uniforms.uFlux.value = smoothFlux;
      uniforms.uIntensity.value = smoothIntensity;
      uniforms.uBass.value = smoothBass;
      uniforms.uMids.value = smoothMids;
      uniforms.uHighs.value = smoothHighs;
      uniforms.uOrbitAngle.value = orbitAngle;
      uniforms.uCamDist.value = smoothCamDist;
      uniforms.uJuliaMix.value = smoothJuliaMix;
      uniforms.uFold.value = smoothFold;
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
