import * as THREE from "three";
import { sceneLighting } from "./cinematicShaders";
import {
  DECON_BANDS,
  FOURIER_PARTIALS,
  PARTIAL_FLOATS,
  WAVEFORM_SAMPLES,
} from "./frame";

export const OSCILLOSCOPE_ROWS = 2 + DECON_BANDS;

const DECON_CYCLE_SECONDS = 11.0;

/**
 * Finds the first rising zero-crossing near the start of `waveform` so
 * pitched tones lock steadily on the oscilloscope graticule.
 */
export function findTriggerStart(
  waveform: Float32Array,
  maxSearch = 32,
): number {
  const limit = Math.min(maxSearch, waveform.length - 1);
  for (let i = 1; i <= limit; i += 1) {
    if (waveform[i - 1] <= 0 && waveform[i] > 0) {
      return i;
    }
  }
  return 0;
}

function smoothstep(edge0: number, edge1: number, x: number): number {
  const t = Math.max(0, Math.min(1, (x - edge0) / (edge1 - edge0)));
  return t * t * (3 - 2 * t);
}

/**
 * Packs a rising-edge-triggered composite waveform (row 0), its phosphor
 * persistence trace (row 1), and 4 phase-aligned IFFT frequency bands
 * (rows 2..5) into a 6-row unsigned byte texture, plus trigger-aligned
 * Fourier sine partials for analytical GLSL rendering.
 */
export class OscilloscopeTrace {
  readonly bytes = new Uint8Array(WAVEFORM_SAMPLES * OSCILLOSCOPE_ROWS);
  readonly partials: THREE.Vector3[] = Array.from(
    { length: FOURIER_PARTIALS },
    () => new THREE.Vector3(),
  );
  deconSpread = 0;

  private readonly live = new Float32Array(WAVEFORM_SAMPLES);
  private readonly trail = new Float32Array(WAVEFORM_SAMPLES);
  private readonly bands = new Float32Array(DECON_BANDS * WAVEFORM_SAMPLES);
  private elapsed = 0;

  reset(): void {
    this.live.fill(0);
    this.trail.fill(0);
    this.bands.fill(0);
    this.bytes.fill(128);
    for (const partial of this.partials) {
      partial.set(0, 0, 0);
    }
    this.elapsed = 0;
    this.deconSpread = 0;
  }

  update(
    dt: number,
    waveform: Float32Array,
    playing: boolean,
    bandWaves?: Float32Array,
    rawPartials?: Float32Array,
    inClassicLook = false,
  ): void {
    const start = playing ? findTriggerStart(waveform) : 0;
    const windowLength = WAVEFORM_SAMPLES - start;
    const trailBlend = 1 - Math.exp(-dt * 12);
    const liveDecay = Math.exp(-dt * 18);
    const bandBlend = 1 - Math.exp(-dt * 26);

    for (let i = 0; i < WAVEFORM_SAMPLES; i += 1) {
      let target = 0;
      let lo = 0;
      let hi = 0;
      let frac = 0;
      if (playing && windowLength > 1) {
        const src = start + (i / (WAVEFORM_SAMPLES - 1)) * (windowLength - 1);
        lo = Math.floor(src);
        hi = Math.min(waveform.length - 1, lo + 1);
        frac = src - lo;
        target = waveform[lo] * (1 - frac) + waveform[hi] * frac;
      }
      const nextLive = playing ? target : this.live[i] * liveDecay;
      this.live[i] = nextLive;
      this.trail[i] += (nextLive - this.trail[i]) * trailBlend;

      this.bytes[i] = Math.round(
        Math.max(0, Math.min(1, nextLive * 0.5 + 0.5)) * 255,
      );
      this.bytes[WAVEFORM_SAMPLES + i] = Math.round(
        Math.max(0, Math.min(1, this.trail[i] * 0.5 + 0.5)) * 255,
      );

      for (let b = 0; b < DECON_BANDS; b += 1) {
        const bandOffset = b * WAVEFORM_SAMPLES;
        const idx = bandOffset + i;
        let bandTarget = 0;
        if (playing && bandWaves && windowLength > 1) {
          bandTarget =
            bandWaves[bandOffset + lo] * (1 - frac) +
            bandWaves[bandOffset + hi] * frac;
        }
        const nextBand = playing
          ? this.bands[idx] + (bandTarget - this.bands[idx]) * bandBlend
          : this.bands[idx] * liveDecay;
        this.bands[idx] = nextBand;
        this.bytes[(2 + b) * WAVEFORM_SAMPLES + i] = Math.round(
          Math.max(0, Math.min(1, nextBand * 0.5 + 0.5)) * 255,
        );
      }
    }

    // Align Fourier partials to the exact same rising-edge trigger window.
    const span = windowLength > 1 ? (windowLength - 1) / WAVEFORM_SAMPLES : 1;
    const offset = start / WAVEFORM_SAMPLES;
    const partialSmooth = 1 - Math.exp(-dt * 14);
    for (let p = 0; p < FOURIER_PARTIALS; p += 1) {
      const dst = this.partials[p];
      if (playing && rawPartials) {
        const base = p * PARTIAL_FLOATS;
        const cycles = rawPartials[base];
        const amp = rawPartials[base + 1];
        const phase = rawPartials[base + 2];
        const effectiveCycles = cycles * span;
        const effectivePhase = phase + Math.PI * 2 * cycles * offset;
        dst.x =
          dst.y < 0.005
            ? effectiveCycles
            : dst.x + (effectiveCycles - dst.x) * partialSmooth;
        dst.y += (amp - dst.y) * partialSmooth;
        dst.z = effectivePhase;
      } else {
        dst.y *= liveDecay;
      }
    }

    // Smooth deconstruction envelope: starts unified at 0V, peels apart into
    // stacked lanes, holds clearly separated, then recombines and repeats.
    // While resting in the classic single-trace look, park at full spread so
    // the upcoming Classic -> IFFT morph always peels cleanly out of 0V on the bar.
    if (inClassicLook) {
      this.elapsed = DECON_CYCLE_SECONDS * 0.22;
      this.deconSpread = 1;
    } else {
      if (playing) {
        this.elapsed += dt;
      }
      const phase = (this.elapsed % DECON_CYCLE_SECONDS) / DECON_CYCLE_SECONDS;
      const peelOut = smoothstep(0.04, 0.19, phase);
      const recombine = 1 - smoothstep(0.84, 0.96, phase);
      this.deconSpread = playing
        ? peelOut * recombine
        : this.deconSpread * liveDecay;
    }
  }
}

export const oscilloscopeFragment = /* glsl */ `
  ${sceneLighting}
  uniform sampler2D uOscilloscope;
  uniform vec3 uPartials[${FOURIER_PARTIALS}];
  uniform float uDeconSpread;
  varying vec2 vUv;

  const float TWO_PI = 6.28318530718;

  float sampleWave(float x, float row) {
    float cx = clamp(x, 0.0, 1.0);
    // 5-tap light smoothing across neighboring samples keeps the beam silky
    // while preserving crisp transients.
    float s = 0.008;
    float w0 = texture2D(uOscilloscope, vec2(cx, row)).r * 2.0 - 1.0;
    float w1 = (texture2D(uOscilloscope, vec2(clamp(cx - s, 0.0, 1.0), row)).r
      + texture2D(uOscilloscope, vec2(clamp(cx + s, 0.0, 1.0), row)).r) - 1.0;
    float w2 = (texture2D(uOscilloscope, vec2(clamp(cx - 2.0 * s, 0.0, 1.0), row)).r
      + texture2D(uOscilloscope, vec2(clamp(cx + 2.0 * s, 0.0, 1.0), row)).r) - 1.0;
    return w0 * 0.44 + w1 * 0.22 + w2 * 0.06;
  }

  float beamProfile(vec2 q, float row, float amplitude, float yOffset, float width, float glow) {
    float x = q.x * 0.5 + 0.5;
    float dx = 0.004;
    float y = sampleWave(x, row) * amplitude + yOffset;
    float yPrev = sampleWave(x - dx, row) * amplitude + yOffset;
    float yNext = sampleWave(x + dx, row) * amplitude + yOffset;
    // Derivative in screen coordinates so the beam keeps even thickness on steep slopes.
    float slope = (yNext - yPrev) / (4.0 * dx);
    float norm = sqrt(1.0 + slope * slope);
    float dist = abs(q.y - y) / norm;
    float sweep = 1.0 / pow(norm, 0.28);
    float core = exp(-dist * dist / (width * width));
    float halo = exp(-dist / glow) * 0.46;
    float scatter = exp(-dist / (glow * 4.5)) * 0.10;
    return (core + halo + scatter) * sweep;
  }

  float morphedLaneBeam(
    vec2 q,
    float row,
    float ifftAmp,
    vec3 partial,
    float sineAmp,
    float morph,
    float yOffset,
    float width,
    float glow
  ) {
    float x = q.x * 0.5 + 0.5;
    float wIfft = 0.0;
    float sIfft = 0.0;
    if (morph < 0.999) {
      float dx = 0.004;
      wIfft = sampleWave(x, row) * ifftAmp;
      float wPrev = sampleWave(x - dx, row) * ifftAmp;
      float wNext = sampleWave(x + dx, row) * ifftAmp;
      sIfft = (wNext - wPrev) / (4.0 * dx);
    }

    float wSine = 0.0;
    float sSine = 0.0;
    if (morph > 0.001) {
      float theta = partial.z + TWO_PI * partial.x * x;
      float a = partial.y * sineAmp;
      wSine = a * cos(theta);
      // Analytical derivative in scope coordinates (dq.x = 2 * dx).
      sSine = -a * partial.x * 3.14159265 * sin(theta);
    }

    float y = mix(wIfft, wSine, morph) + yOffset;
    float slope = mix(sIfft, sSine, morph);
    float norm = sqrt(1.0 + slope * slope);
    float dist = abs(q.y - y) / norm;
    float sweep = 1.0 / pow(norm, 0.26);
    float core = exp(-dist * dist / (width * width));
    float halo = exp(-dist / glow) * 0.45;
    float scatter = exp(-dist / (glow * 4.3)) * 0.09;
    return (core + halo + scatter) * sweep;
  }

  float sineBeamProfile(vec2 q, vec3 partial, float amplitude, float yOffset, float width, float glow) {
    float x = q.x * 0.5 + 0.5;
    float theta = partial.z + TWO_PI * partial.x * x;
    float a = partial.y * amplitude;
    float y = a * cos(theta) + yOffset;
    // Analytical derivative in scope coordinates (dq.x = 2 * dx).
    float slope = -a * partial.x * 3.14159265 * sin(theta);
    float norm = sqrt(1.0 + slope * slope);
    float dist = abs(q.y - y) / norm;
    float sweep = 1.0 / pow(norm, 0.24);
    float core = exp(-dist * dist / (width * width));
    float halo = exp(-dist / glow) * 0.44;
    float scatter = exp(-dist / (glow * 4.2)) * 0.09;
    return (core + halo + scatter) * sweep;
  }

  float partialSumBeam(vec2 q, float amplitude, float yOffset, float width, float glow) {
    float x = q.x * 0.5 + 0.5;
    float y = yOffset;
    float slope = 0.0;
    for (int i = 0; i < ${FOURIER_PARTIALS}; i++) {
      vec3 p = uPartials[i];
      float theta = p.z + TWO_PI * p.x * x;
      float a = p.y * amplitude;
      y += a * cos(theta);
      slope += -a * p.x * 3.14159265 * sin(theta);
    }
    float norm = sqrt(1.0 + slope * slope);
    float dist = abs(q.y - y) / norm;
    float sweep = 1.0 / pow(norm, 0.28);
    float core = exp(-dist * dist / (width * width));
    float halo = exp(-dist / glow) * 0.40;
    return (core + halo) * sweep;
  }

  void main() {
    // Aspect-aware screen coordinates fitted to a 10x8 oscilloscope graticule.
    vec2 centered = vUv * 2.0 - 1.0;
    float aspect = uResolution.x / max(uResolution.y, 1.0);
    // Subtle CRT barrel curvature.
    float r2 = dot(centered, centered);
    vec2 curved = centered * (1.0 + 0.055 * r2);

    // Rounded CRT glass opening with a dark recessed bezel.
    vec2 box = abs(curved) - vec2(0.955, 0.935);
    float corner = length(max(box, 0.0)) + min(max(box.x, box.y), 0.0) - 0.045;
    float glassMask = 1.0 - smoothstep(-0.008, 0.012, corner);
    float bezelRim = exp(-abs(corner) * 90.0) * 0.09;

    // Map the active CRT glass onto a 10-by-8 division graticule.
    vec2 scope = curved / vec2(0.94, 0.91);
    vec2 gridCoord = scope * vec2(5.0, 4.0);
    vec2 gridFrac = abs(fract(gridCoord + 0.5) - 0.5);
    float px = max(2.0 / uResolution.y, 0.001);

    float majorX = 1.0 - smoothstep(0.0, px * 4.2, gridFrac.x / 5.0 * 0.94);
    float majorY = 1.0 - smoothstep(0.0, px * 4.2, gridFrac.y / 4.0 * 0.91);
    float majorGrid = max(majorX, majorY);

    // Brighter 0V horizontal and center vertical axes.
    float axisX = 1.0 - smoothstep(0.0, px * 4.6, abs(scope.y));
    float axisY = 1.0 - smoothstep(0.0, px * 4.6, abs(scope.x));
    float centerAxes = max(axisX, axisY);

    // 5 sub-division ticks per major division along both center axes.
    vec2 subFrac = abs(fract(gridCoord * 5.0 + 0.5) - 0.5);
    float tickX = (1.0 - smoothstep(0.0, px * 22.0, subFrac.x))
      * (1.0 - smoothstep(0.022, 0.026, abs(scope.y)));
    float tickY = (1.0 - smoothstep(0.0, px * 22.0, subFrac.y))
      * (1.0 - smoothstep(0.018 / max(aspect * 0.6, 0.6), 0.022 / max(aspect * 0.6, 0.6), abs(scope.x)));
    float ticks = max(tickX, tickY);

    // Looks:
    // x: Exact 4-band IFFT deconstruction (plays first)
    // y: Dominant 5-partial Fourier sine deconstruction (plays second)
    // z: Classic P31 green CRT single-trace oscilloscope
    vec3 phosphor = vec3(0.18, 0.96, 0.56) * uVariants.x
      + vec3(0.22, 0.80, 1.0) * uVariants.y
      + vec3(0.14, 1.0, 0.44) * uVariants.z;
    vec3 coreTint = vec3(0.88, 1.0, 0.94) * uVariants.x
      + vec3(0.88, 0.96, 1.0) * uVariants.y
      + vec3(0.84, 1.0, 0.90) * uVariants.z;
    vec3 glassTint = vec3(0.006, 0.018, 0.014) * uVariants.x
      + vec3(0.005, 0.013, 0.024) * uVariants.y
      + vec3(0.006, 0.020, 0.011) * uVariants.z;

    float vignette = exp(-dot(scope * vec2(0.62, 0.70), scope * vec2(0.62, 0.70)));
    float scanlines = 0.94 + 0.06 * sin(vUv.y * uResolution.y * 1.4);
    float glare = exp(-dot((scope - vec2(-0.42, 0.48)) * vec2(1.1, 1.6),
      (scope - vec2(-0.42, 0.48)) * vec2(1.1, 1.6))) * 0.026;

    // Illuminated graticule brightens slightly on kicks like an internal lamp.
    float graticuleLevel = 0.045 + uLoudness * 0.018 + uKick * 0.015;
    vec3 graticule = phosphor * (majorGrid * graticuleLevel
      + (centerAxes * 0.55 + ticks * 0.75) * graticuleLevel * 1.35);

    // Texture row centers for the 6-row oscilloscope texture.
    float rowLive = 0.5 / 6.0;
    float rowTrail = 1.5 / 6.0;
    float rowSub = 2.5 / 6.0;
    float rowBass = 3.5 / 6.0;
    float rowMids = 4.5 / 6.0;
    float rowHighs = 5.5 / 6.0;

    // Unified physical CRT morph across all 3 looks (no ghosted fade-out):
    // - Look 0 (x) <-> Look 1 (y): each IFFT band beam continuously morphs its waveform
    //   shape, lane position, and color into its corresponding pure Fourier sinusoid,
    //   while the 5th harmonic splits cleanly out of the Highs lane.
    // - Look 1 (y) -> Look 2 (z): all constituent beams physically collapse back into
    //   the center 0V axis as the composite beam glides down to full classic amplitude.
    // - Look 2 (z) -> Look 0 (x): the composite beam rises from 0V while the 4 IFFT
    //   bands peel directly out from beneath it.
    float deconAmount = clamp(uVariants.x + uVariants.y, 0.0, 1.0);
    float fourierMorph = deconAmount > 0.0001 ? clamp(uVariants.y / deconAmount, 0.0, 1.0) : 0.0;
    float spread = uDeconSpread * deconAmount;

    float amp = 0.62 + uBass * 0.14;
    float beamWidth = 0.0050 + uKick * 0.0012;
    float beamGlow = 0.022 + uKick * 0.010;
    float intensity = 0.92 + uHiHat * 0.24 + uKick * 0.20;

    // Single unbroken composite beam that glides between 0V (classic) and top lane (deconstructed).
    float compY = mix(0.62, 0.64, fourierMorph) * spread;
    float compAmp = mix(amp, amp * mix(0.46, 0.44, fourierMorph), spread);
    float liveBeam = beamProfile(scope, rowLive, compAmp, compY, beamWidth, beamGlow);
    float trailBeam = beamProfile(
      scope,
      rowTrail,
      compAmp,
      compY,
      beamWidth * mix(1.6, 1.5, spread),
      beamGlow * mix(1.5, 1.4, spread)
    );

    vec3 traceLight = phosphor * (liveBeam * 0.95 + trailBeam * mix(0.34, 0.30, spread)) * intensity
      + coreTint * pow(clamp(liveBeam, 0.0, 1.2), 2.4) * (0.52 + uHiHat * 0.30);

    // Warm partial-sum reconstruction overlay behind the composite beam in Fourier mode.
    float reconVis = fourierMorph * smoothstep(0.05, 0.35, spread);
    if (reconVis > 0.001) {
      float reconBeam = partialSumBeam(scope, compAmp, compY, beamWidth * 0.85, beamGlow * 0.85);
      traceLight += vec3(1.0, 0.78, 0.36) * reconBeam * 0.32 * reconVis;
    }

    // Constituent lanes: physically peel out from 0V and morph between IFFT bands and pure sines.
    float laneVis = smoothstep(0.0, 0.22, spread) * 0.94;
    if (laneVis > 0.001) {
      float sepY = mix(0.28, 0.32, fourierMorph) * spread;
      float sepLine = (1.0 - smoothstep(0.0, px * 3.8, abs(scope.y - sepY)))
        * smoothstep(0.2, 0.5, fract(scope.x * 18.0)) * spread * 0.16;
      traceLight += phosphor * sepLine;

      float bandAmp = mix(amp * 0.65, amp * 0.46, spread);
      float partialAmp = mix(amp * 0.55, amp * 0.42, spread);
      float laneWidth = beamWidth * mix(0.88, 0.82, fourierMorph);
      float laneGlow = beamGlow * mix(0.85, 0.78, fourierMorph);

      // Lanes 3..0 (Highs -> Sub) morph continuously from IFFT bands to Fourier partials 3..0.
      float y3 = mix(0.08, -0.06, fourierMorph) * spread;
      float y2 = mix(-0.18, -0.28, fourierMorph) * spread;
      float y1 = mix(-0.44, -0.50, fourierMorph) * spread;
      float y0 = mix(-0.70, -0.72, fourierMorph) * spread;

      float l3 = morphedLaneBeam(scope, rowHighs, bandAmp * 1.15, uPartials[3], partialAmp * 1.15, fourierMorph, y3, laneWidth, laneGlow);
      float l2 = morphedLaneBeam(scope, rowMids,  bandAmp * 1.05, uPartials[2], partialAmp * 1.05, fourierMorph, y2, laneWidth, laneGlow);
      float l1 = morphedLaneBeam(scope, rowBass,  bandAmp * 0.95, uPartials[1], partialAmp * 0.95, fourierMorph, y1, laneWidth, laneGlow);
      float l0 = morphedLaneBeam(scope, rowSub,   bandAmp * 0.85, uPartials[0], partialAmp * 0.85, fourierMorph, y0, laneWidth, laneGlow);

      vec3 c3 = mix(vec3(0.30, 0.90, 1.0), vec3(0.24, 0.86, 1.0), fourierMorph);
      vec3 c2 = mix(vec3(0.24, 1.0, 0.56), vec3(0.22, 1.0, 0.72), fourierMorph);
      vec3 c1 = mix(vec3(1.0, 0.74, 0.22), vec3(1.0, 0.78, 0.26), fourierMorph);
      vec3 c0 = mix(vec3(1.0, 0.36, 0.28), vec3(1.0, 0.38, 0.32), fourierMorph);

      vec3 laneLight = (c3 * l3 + c2 * l2 + c1 * l1 + c0 * l0) * intensity;
      float laneCore = pow(clamp(l3, 0.0, 1.1), 2.6)
        + pow(clamp(l2, 0.0, 1.1), 2.6)
        + pow(clamp(l1, 0.0, 1.1), 2.6)
        + pow(clamp(l0, 0.0, 1.1), 2.6);

      // 5th Fourier partial splits upward out of the Highs lane as fourierMorph rises.
      float splitVis = smoothstep(0.0, 0.35, fourierMorph);
      if (splitVis > 0.001) {
        float y4 = mix(0.08, 0.16, fourierMorph) * spread;
        float l4 = sineBeamProfile(
          scope,
          uPartials[4],
          partialAmp * 1.25 * fourierMorph,
          y4,
          laneWidth,
          laneGlow
        );
        laneLight += vec3(0.64, 0.58, 1.0) * l4 * splitVis * intensity;
        laneCore += pow(clamp(l4, 0.0, 1.1), 2.6) * splitVis;
      }

      traceLight += (laneLight + vec3(0.95, 0.98, 1.0) * laneCore * 0.24) * laneVis;
    }

    // Ambient phosphor bounce across the curved glass.
    vec3 glass = glassTint * (0.55 + 0.65 * vignette + uLoudness * 0.25) + glare;
    vec3 screenLight = (glass + graticule + traceLight) * scanlines;

    // Dark instrument casing outside the CRT tube.
    vec3 casing = BLACK * 0.8 + phosphor * bezelRim;
    vec3 light = mix(casing, screenLight, glassMask);
    gl_FragColor = vec4(film(light), 1.0);
    #include <colorspace_fragment>
  }
`;
