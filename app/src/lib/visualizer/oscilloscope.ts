import { sceneLighting } from "./cinematicShaders";
import { WAVEFORM_SAMPLES } from "./frame";

export const OSCILLOSCOPE_ROWS = 2;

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

/**
 * Packs a rising-edge-triggered waveform (row 0) and its short phosphor
 * persistence trace (row 1) into a 2-row unsigned byte texture.
 */
export class OscilloscopeTrace {
  readonly bytes = new Uint8Array(WAVEFORM_SAMPLES * OSCILLOSCOPE_ROWS);
  private readonly live = new Float32Array(WAVEFORM_SAMPLES);
  private readonly trail = new Float32Array(WAVEFORM_SAMPLES);

  reset(): void {
    this.live.fill(0);
    this.trail.fill(0);
    this.bytes.fill(128);
  }

  update(dt: number, waveform: Float32Array, playing: boolean): void {
    const start = playing ? findTriggerStart(waveform) : 0;
    const windowLength = WAVEFORM_SAMPLES - start;
    const trailBlend = 1 - Math.exp(-dt * 12);
    const liveDecay = Math.exp(-dt * 18);

    for (let i = 0; i < WAVEFORM_SAMPLES; i += 1) {
      let target = 0;
      if (playing && windowLength > 1) {
        const src = start + (i / (WAVEFORM_SAMPLES - 1)) * (windowLength - 1);
        const lo = Math.floor(src);
        const hi = Math.min(waveform.length - 1, lo + 1);
        const frac = src - lo;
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
    }
  }
}

export const oscilloscopeFragment = /* glsl */ `
  ${sceneLighting}
  uniform sampler2D uOscilloscope;
  varying vec2 vUv;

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

    // Looks: x P31 classic green, y P11 lab cyan-blue, z P3 vintage amber dual-trace.
    vec3 phosphor = vec3(0.14, 1.0, 0.44) * uVariants.x
      + vec3(0.20, 0.78, 1.0) * uVariants.y
      + vec3(1.0, 0.66, 0.14) * uVariants.z;
    vec3 coreTint = vec3(0.84, 1.0, 0.90) * uVariants.x
      + vec3(0.86, 0.96, 1.0) * uVariants.y
      + vec3(1.0, 0.94, 0.76) * uVariants.z;
    vec3 glassTint = vec3(0.006, 0.020, 0.011) * uVariants.x
      + vec3(0.005, 0.014, 0.024) * uVariants.y
      + vec3(0.022, 0.012, 0.004) * uVariants.z;

    float vignette = exp(-dot(scope * vec2(0.62, 0.70), scope * vec2(0.62, 0.70)));
    float scanlines = 0.94 + 0.06 * sin(vUv.y * uResolution.y * 1.4);
    float glare = exp(-dot((scope - vec2(-0.42, 0.48)) * vec2(1.1, 1.6),
      (scope - vec2(-0.42, 0.48)) * vec2(1.1, 1.6))) * 0.026;

    // Illuminated graticule brightens slightly on kicks like an internal lamp.
    float graticuleLevel = 0.045 + uLoudness * 0.018 + uKick * 0.015;
    vec3 graticule = phosphor * (majorGrid * graticuleLevel
      + (centerAxes * 0.55 + ticks * 0.75) * graticuleLevel * 1.35);

    // Live beam (row 0 = 0.25) and warm phosphor persistence (row 1 = 0.75).
    float amp = 0.64 + uBass * 0.14;
    float beamWidth = 0.0052 + uKick * 0.0014;
    float beamGlow = 0.024 + uKick * 0.012;
    float liveBeam = beamProfile(scope, 0.25, amp, 0.0, beamWidth, beamGlow);
    float trailBeam = beamProfile(scope, 0.75, amp, 0.0, beamWidth * 1.6, beamGlow * 1.5);

    // Dual-trace reference channel in the amber look.
    float ch2 = 0.0;
    if (uVariants.z > 0.0) {
      vec2 shifted = vec2(scope.x + 0.08, scope.y);
      ch2 = beamProfile(shifted, 0.25, amp * 0.55, -0.34, beamWidth * 0.95, beamGlow * 0.9)
        * uVariants.z;
    }

    float intensity = 0.92 + uHiHat * 0.28 + uKick * 0.22;
    vec3 traceLight = phosphor * (liveBeam * 0.95 + trailBeam * 0.34) * intensity
      + coreTint * pow(clamp(liveBeam, 0.0, 1.2), 2.4) * (0.55 + uHiHat * 0.35);
    traceLight += vec3(1.0, 0.38, 0.16) * ch2 * 0.72;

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
