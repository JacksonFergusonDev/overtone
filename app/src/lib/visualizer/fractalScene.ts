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
  uniform vec2 uJuliaC;
  uniform float uBeat;
  uniform float uDownbeat;
  uniform float uFlux;
  uniform float uIntensity;
  uniform float uSubBass;
  uniform float uBass;
  uniform float uMids;
  uniform float uHighs;
  uniform float uCentroid;
  uniform float uRotation;
  uniform float uZoomFlow;
  uniform float uBreathZoom;
  uniform float uSymmetryMix;
  uniform float uSpiralTwist;
  uniform float uShockRadius;
  uniform float uShockStrength;
  uniform sampler2D uSpectrum;
  uniform vec3 uPrimary;
  uniform vec3 uSecondary;
  uniform vec3 uAccent;

  varying vec2 vUv;

  const float PI = 3.14159265;
  const float TAU = 6.2831853;
  const int MAX_ITER = 60;
  const float ESCAPE_R2 = 256.0;
  const float INV_LOG2 = 1.44269504;

  mat2 rot2(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat2(c, -s, s, c);
  }

  vec3 cosPalette(float t, vec3 a, vec3 b, vec3 c, vec3 d) {
    return a + b * cos(TAU * (c * t + d));
  }

  vec3 acesFilm(vec3 x) {
    const float a = 2.51;
    const float b = 0.03;
    const float c = 2.43;
    const float d = 0.59;
    const float e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), 0.0, 1.0);
  }

  // Seamless integer-sector kaleidoscopic fold with smooth mirror creases
  vec2 kaleidoscopeFold(vec2 p, float sectors, float spin) {
    float r = length(p);
    float a = atan(p.y, p.x) + spin;
    float sector = TAU / sectors;
    float folded = mod(a + PI, sector) - 0.5 * sector;
    // Smooth absolute value avoids hard seam lines along mirror axes
    folded = sqrt(folded * folded + 0.0022) - 0.047;
    return vec2(cos(folded), sin(folded)) * r;
  }

  // Transform screen-space UV into the breathing, log-spiral kaleidoscopic Julia plane
  vec2 mapFractalPlane(vec2 uv) {
    vec2 p = rot2(uRotation) * uv;
    float r = max(length(p), 1e-4);
    float a = atan(p.y, p.x);

    // Infinite seamless breathing log-radius fold keeps the entire viewport
    // immersed in the rich fractal boundary without harsh wrap seams
    float logR = log(r) * (0.68 + uBreathZoom * 0.14) - uZoomFlow;
    float tri = fract(logR * 0.5) * 2.0 - 1.0;
    float smoothTri = sqrt(tri * tri + 0.018);
    float mappedR = mix(0.24, 1.34, smoothTri) * (1.0 - uBeat * 0.055);

    // Continuous log-spiral flow modulated by intensity and mids
    float spiralAngle = a + log(r) * uSpiralTwist + sin(uTime * 0.37 + r * 1.4) * 0.12;
    vec2 spiraled = vec2(cos(spiralAngle), sin(spiralAngle)) * mappedR;

    // Blend between 6-fold and 8-fold kaleidoscopic symmetry as intensity rises
    vec2 fold6 = kaleidoscopeFold(spiraled, 6.0, uTime * 0.08);
    vec2 fold8 = kaleidoscopeFold(spiraled, 8.0, -uTime * 0.11);
    vec2 folded = mix(fold6, fold8, smoothstep(0.45, 1.0, uSymmetryMix));

    // Smoothly blend unfolded spiral Julia with full kaleidoscope
    vec2 z0 = mix(spiraled * 0.92, folded, 0.52 + 0.42 * uSymmetryMix);

    // Gentle organic drift so symmetry axes never feel rigid
    z0 += vec2(sin(uTime * 0.23), cos(uTime * 0.19)) * (0.045 + uMids * 0.03);
    return z0;
  }

  // Evaluate 2D continuous Julia set with multi-trap orbit traps & NEON spectrum coloring
  vec3 evalJulia(vec2 uv, float specRing, float specLow) {
    vec2 z = mapFractalPlane(uv);
    vec2 c = uJuliaC;

    float ringRad = 0.52 + specRing * 0.34 + uBeat * 0.16 + sin(uTime * 0.9) * 0.07;

    float trapOrigin = 1e6;
    float trapCross = 1e6;
    float trapRing = 1e6;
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

      z = vec2(x2 - y2, 2.0 * z.x * z.y) + c;

      float r = sqrt(r2);
      trapOrigin = min(trapOrigin, r);
      trapCross = min(trapCross, min(abs(z.x), abs(z.y)));
      trapRing = min(trapRing, abs(r - ringRad));
      trapGlow += exp(-r * 1.85);
    }

    float normIter = escaped ? clamp(smoothIter / float(MAX_ITER), 0.0, 1.0) : 1.0;

    // Sample 128-bin NEON FFT spectrum using orbit traps for audio-locked iridescence
    float specU1 = clamp(fract(trapOrigin * 0.72 + normIter * 0.42 + uTime * 0.025), 0.01, 0.99);
    float specU2 = clamp(fract(trapRing * 1.35 + uCentroid * 0.35), 0.01, 0.99);
    float specTrap = texture2D(uSpectrum, vec2(specU1, 0.5)).r;
    float specVein = texture2D(uSpectrum, vec2(specU2, 0.5)).r;

    // Vivid psychedelic spectral cosine palette blended with structural section colors
    float palPhase =
      normIter * (2.6 + uIntensity * 0.9) +
      trapOrigin * 0.55 +
      specTrap * 0.32 +
      uTime * 0.075;

    vec3 spectral = cosPalette(
      palPhase,
      vec3(0.46, 0.42, 0.52),
      vec3(0.48, 0.44, 0.50),
      vec3(1.0, 0.92, 0.84),
      vec3(0.02 + uCentroid * 0.14, 0.28 + uMids * 0.10, 0.58 - uBass * 0.08)
    );

    // Blend cosine spectrum with section primary / secondary / accent
    vec3 sectionGrad = mix(uSecondary, uPrimary, smoothstep(0.05, 0.85, normIter));
    sectionGrad = mix(sectionGrad, uAccent, clamp(specTrap * 0.52 + uBeat * 0.25, 0.0, 1.0));
    vec3 baseHue = mix(sectionGrad, spectral * (0.45 + 0.85 * sectionGrad + 0.25 * uPrimary), 0.58);

    // Deep velvet dark-first backdrop & interior contrast
    vec3 velvetDark = vec3(0.012, 0.014, 0.032) + uSecondary * (0.07 + specLow * 0.08);

    // Multi-trap glowing filaments:
    // 1. Cross-axis jewel veins
    float crossVein = exp(-trapCross * (24.0 - uBeat * 5.0));
    // 2. Pulsing spectrum ring filament
    float ringFilament = exp(-trapRing * (22.0 - specVein * 6.0));
    // 3. Origin core bloom
    float originGem = exp(-trapOrigin * 6.5);

    vec3 col;
    if (escaped) {
      // Smooth luminous ridges rising toward the Julia boundary
      float ridge = pow(normIter, 0.72);
      float boundaryGlow = smoothstep(0.18, 0.96, normIter);

      col = mix(velvetDark, baseHue * (0.65 + 0.95 * ridge), smoothstep(0.02, 0.48, normIter));

      // Beat-pulsed glowing fractal ridges
      float ridgePulse = (0.35 + uBeat * 0.85 + uIntensity * 0.28) * boundaryGlow;
      col += mix(uPrimary, uAccent, 0.55) * ridge * ridgePulse * 0.55;

      // Onset flux sparks crisp electric highlights right along the escape boundary
      float fluxSpark = pow(boundaryGlow, 2.2) * (uFlux * 1.45 + uHighs * 0.35);
      col += mix(uAccent, vec3(1.0), 0.6) * fluxSpark * (0.65 + specVein * 0.85);
    } else {
      // Deep velvet interior veined with glowing jewel orbit traps (never flat dead black)
      float innerEnergy = clamp(trapGlow * 0.085, 0.0, 1.0);
      col = velvetDark * (0.65 + 0.65 * innerEnergy);
      col += mix(uSecondary, uPrimary, 0.55) * originGem * (0.45 + uSubBass * 0.55);
    }

    // Add luminous orbit-trap veins across both escaped and interior regions
    vec3 veinColor = mix(uPrimary, uAccent, clamp(0.45 + specVein * 0.55, 0.0, 1.0));
    vec3 ringColor = mix(uSecondary, spectral, 0.65);

    col += veinColor * crossVein * (0.38 + specTrap * 0.85 + uBeat * 0.55 + uFlux * 0.65);
    col += ringColor * ringFilament * (0.32 + specVein * 0.95 + uIntensity * 0.25);
    col += mix(uAccent, spectral, 0.4) * originGem * (0.22 + uBeat * 0.38);

    return col;
  }

  void main() {
    float minDim = max(min(uResolution.x, uResolution.y), 1.0);
    vec2 uv = (vUv - 0.5) * 2.0 * (uResolution / minDim);

    float screenRad = length(uv);
    vec2 radialDir = screenRad > 1e-4 ? uv / screenRad : vec2(1.0, 0.0);

    // Pre-sample spectrum bands for ring trap & low-end velvet glow
    float specRing = texture2D(
      uSpectrum,
      vec2(clamp(fract(screenRad * 0.42 + uTime * 0.03), 0.01, 0.99), 0.5)
    ).r;
    float specLow = texture2D(uSpectrum, vec2(0.06, 0.5)).r;

    // Downbeat expanding radial shockwave ripple
    float ringDelta = screenRad - uShockRadius;
    float shockBand = exp(-ringDelta * ringDelta * 28.0) * uShockStrength;
    float rippleWarp = shockBand * sin(ringDelta * 26.0) * 0.065;
    vec2 warpedUv = uv + radialDir * rippleWarp;

    // Chromatic aberration / RGB split driven by the downbeat shockwave + subtle beat dispersion
    float caAmount = shockBand * 0.052 + uDownbeat * screenRad * 0.008 + uBeat * screenRad * 0.0025;

    vec3 col;
    if (caAmount > 0.0025) {
      vec2 caShift = radialDir * caAmount;
      float rChan = evalJulia(warpedUv + caShift, specRing, specLow).r;
      vec3 gSample = evalJulia(warpedUv, specRing, specLow);
      float bChan = evalJulia(warpedUv - caShift, specRing, specLow).b;
      col = vec3(rChan, gSample.g, bChan);
    } else {
      col = evalJulia(warpedUv, specRing, specLow);
    }

    // Luminous prismatic shockwave crest on downbeats
    if (shockBand > 0.005) {
      vec3 shockTint = mix(uAccent, vec3(0.45, 0.92, 1.0), 0.35);
      col += shockTint * shockBand * (0.48 + uFlux * 0.35);
    }

    // Subtle radial vignette preserving deep dark-first framing
    float vignette = 1.0 - smoothstep(0.95, 2.35, screenRad);
    col *= mix(0.68, 1.0, vignette);

    // Filmic ACES tone mapping for vivid psychedelic color without harsh drop clipping
    col = acesFilm(col * (1.06 + uBeat * 0.08 + uDownbeat * 0.12));
    gl_FragColor = vec4(col, 1.0);
  }
`;

/**
 * High-energy 2D GPU animated Julia fractal visualizer scene.
 * Combines a continuous Mandelbrot-boundary Julia orbit, seamless kaleidoscopic
 * polar symmetry folding, infinite breathing log-spiral zoom, multi-trap NEON
 * spectrum filaments, and Beat This! downbeat RGB-split shockwave ripples.
 */
export function createFractalScene(ctx: SceneContext): VisualizerSceneModule {
  const group = new THREE.Group();

  const initialAspect = Math.max(ctx.camera.aspect || 16 / 9, 0.1);
  const resolution = new THREE.Vector2(initialAspect * 1000, 1000);
  const juliaC = new THREE.Vector2(-0.52, 0.52);

  const uniforms = {
    uResolution: { value: resolution },
    uTime: { value: 0 },
    uJuliaC: { value: juliaC },
    uBeat: { value: 0 },
    uDownbeat: { value: 0 },
    uFlux: { value: 0 },
    uIntensity: { value: 0.9 },
    uSubBass: { value: 0 },
    uBass: { value: 0 },
    uMids: { value: 0 },
    uHighs: { value: 0 },
    uCentroid: { value: 0.5 },
    uRotation: { value: 0 },
    uZoomFlow: { value: 0 },
    uBreathZoom: { value: 0 },
    uSymmetryMix: { value: 0.4 },
    uSpiralTwist: { value: 0.45 },
    uShockRadius: { value: 4.0 },
    uShockStrength: { value: 0 },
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

  // Smoothed primitive state variables -> zero per-frame heap allocations
  let smoothBeat = 0;
  let smoothDownbeat = 0;
  let smoothFlux = 0;
  let smoothSubBass = 0;
  let smoothBass = 0;
  let smoothMids = 0;
  let smoothHighs = 0;
  let smoothCentroid = 0.5;
  let smoothIntensity = 0.9;
  let smoothSymmetry = 0.4;
  let smoothSpiral = 0.45;

  // Integrated motion phases
  let cTheta = 2.25; // Start in the lush Douady-rabbit / Seahorse boundary arc
  let rotation = 0;
  let zoomFlow = 0;

  // Downbeat expanding shockwave state
  let prevDownbeatPulse = 0;
  let shockAge = 10.0;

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

      const slowAlpha = 1 - Math.exp(-3.0 * safeDt);
      const medAlpha = 1 - Math.exp(-8.0 * safeDt);
      const fastAlpha = 1 - Math.exp(-16.0 * safeDt);

      const subBass = Math.min(Math.max(frame.subBass, 0), 1.5);
      const bass = Math.min(Math.max(frame.bass, 0), 1.5);
      const mids = Math.min(Math.max(frame.mids, 0), 1.5);
      const highs = Math.min(Math.max(frame.highs, 0), 1.5);
      const flux = Math.min(Math.max(frame.onsetFlux, 0), 1.5);
      const centroid = Math.min(Math.max(frame.centroid, 0), 1.0);

      smoothSubBass += (subBass - smoothSubBass) * medAlpha;
      smoothBass += (bass - smoothBass) * medAlpha;
      smoothMids += (mids - smoothMids) * medAlpha;
      smoothHighs += (highs - smoothHighs) * medAlpha;
      smoothCentroid += (centroid - smoothCentroid) * slowAlpha;
      smoothFlux += (flux - smoothFlux) * fastAlpha;
      smoothBeat += (beat.beatPulse - smoothBeat) * fastAlpha;
      smoothDownbeat += (beat.downbeatPulse - smoothDownbeat) * medAlpha;
      smoothIntensity += (intensity - smoothIntensity) * slowAlpha;

      // Detect fresh downbeat impulse to launch an expanding radial shockwave ripple
      if (
        beat.downbeatPulse > prevDownbeatPulse + 0.22 &&
        beat.downbeatPulse > 0.45
      ) {
        shockAge = 0;
      }
      prevDownbeatPulse = beat.downbeatPulse;
      shockAge += safeDt;

      // Shockwave expands smoothly from center across the entire viewport over ~0.95s
      const shockSpeed = 2.15 + smoothIntensity * 0.45;
      const shockRadius = shockAge * shockSpeed;
      const shockStrength =
        shockAge < 1.25
          ? Math.exp(-shockAge * 2.8) * (0.78 + smoothIntensity * 0.35)
          : 0;

      // Orbit Julia parameter c along the Mandelbrot main cardioid boundary:
      // c(theta) = 0.5 * e^(i*theta) - 0.25 * e^(2*i*theta)
      // Glide slightly faster past the simple theta=0 cusp and linger in the
      // intricate Seahorse Valley (theta ~ pi) and Douady-rabbit arcs.
      const cuspBoost = 1.0 + 0.85 * Math.max(0, Math.cos(cTheta));
      const cSpeed =
        (0.14 + smoothIntensity * 0.11 + smoothMids * 0.08) * cuspBoost;
      cTheta += safeDt * cSpeed;

      const cardioidX = 0.5 * Math.cos(cTheta) - 0.25 * Math.cos(2 * cTheta);
      const cardioidY = 0.5 * Math.sin(cTheta) - 0.25 * Math.sin(2 * cTheta);

      // Offset slightly outward from cardioid center (-0.25, 0) so the Julia set
      // stays lacy, luminous, and richly detailed without collapsing to black
      const boundaryScale =
        1.008 +
        smoothSubBass * 0.016 +
        smoothCentroid * 0.012 +
        Math.sin(elapsed * 0.41) * 0.008;
      const cx =
        -0.25 +
        (cardioidX + 0.25) * boundaryScale +
        Math.cos(elapsed * 0.53) * smoothMids * 0.014;
      const cy =
        cardioidY * boundaryScale +
        Math.sin(elapsed * 0.47) * (smoothMids * 0.014 + smoothSubBass * 0.01);
      juliaC.set(cx, cy);

      // Continuous beat-reactive rotation and infinite log-spiral zoom flow
      const rotSpeed = 0.12 + smoothIntensity * 0.18 + smoothBeat * 0.24;
      rotation += safeDt * rotSpeed;

      const flowSpeed =
        0.22 + smoothIntensity * 0.34 + smoothBass * 0.22 + smoothBeat * 0.28;
      zoomFlow += safeDt * flowSpeed;

      const breathZoom =
        Math.sin(elapsed * 0.65) * 0.5 +
        smoothSubBass * 0.45 +
        smoothBeat * 0.35;

      // Higher intensity (buildup / drop) intensifies kaleidoscopic symmetry and spiral twist
      const targetSymmetry = Math.min(
        1.0,
        Math.max(0.0, (smoothIntensity - 0.62) * 1.15 + smoothMids * 0.2),
      );
      smoothSymmetry += (targetSymmetry - smoothSymmetry) * slowAlpha;

      const targetSpiral =
        0.34 +
        smoothIntensity * 0.38 +
        smoothMids * 0.24 +
        Math.sin(elapsed * 0.29) * 0.16;
      smoothSpiral += (targetSpiral - smoothSpiral) * slowAlpha;

      uniforms.uTime.value = elapsed;
      uniforms.uBeat.value = smoothBeat;
      uniforms.uDownbeat.value = smoothDownbeat;
      uniforms.uFlux.value = smoothFlux;
      uniforms.uIntensity.value = smoothIntensity;
      uniforms.uSubBass.value = smoothSubBass;
      uniforms.uBass.value = smoothBass;
      uniforms.uMids.value = smoothMids;
      uniforms.uHighs.value = smoothHighs;
      uniforms.uCentroid.value = smoothCentroid;
      uniforms.uRotation.value = rotation;
      uniforms.uZoomFlow.value = zoomFlow;
      uniforms.uBreathZoom.value = breathZoom;
      uniforms.uSymmetryMix.value = smoothSymmetry;
      uniforms.uSpiralTwist.value = smoothSpiral;
      uniforms.uShockRadius.value = shockRadius;
      uniforms.uShockStrength.value = shockStrength;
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
