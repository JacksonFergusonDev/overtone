import * as THREE from "three";
import {
  DECON_BANDS,
  FOURIER_PARTIALS,
  PARTIAL_FLOATS,
  WAVEFORM_SAMPLES,
} from "./frame";

export const OSCILLOSCOPE_ROWS = 2 + DECON_BANDS;

/**
 * Seconds for the phosphor's afterglow to fall to 1/e. Short, like the P31
 * phosphor of a real scope: a trace that repeats builds up, one that changes
 * every sweep stays faint.
 */
export const PHOSPHOR_SECONDS = 0.12;

/**
 * How much of the glass's previous glow survives `dt` seconds. Mixing each new
 * frame in by `1 - keep` makes the afterglow independent of the frame rate.
 */
export function phosphorKeep(dt: number, seconds = PHOSPHOR_SECONDS): number {
  return Math.exp(-Math.max(0, dt) / seconds);
}

const INITIAL_PEEL_START_SECONDS = 0.25;
const INITIAL_PEEL_END_SECONDS = 1.65;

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
 * Packs a rising-edge-triggered composite waveform (row 0), a smoothed trail
 * of it (row 1), and 4 phase-aligned IFFT frequency bands (rows 2..5) into a
 * 6-row unsigned byte texture, plus trigger-aligned Fourier sine partials for
 * analytical GLSL rendering. The picture no longer draws row 1: the glass
 * keeps its own afterglow (`OscilloscopeScene`).
 */
export class OscilloscopeTrace {
  readonly bytes = new Uint8Array(WAVEFORM_SAMPLES * OSCILLOSCOPE_ROWS);
  readonly partials: THREE.Vector3[] = Array.from(
    { length: FOURIER_PARTIALS },
    () => new THREE.Vector3(),
  );
  deconSpread = 0;
  /**
   * The largest swing from 0 V in each row this frame, so the picture only
   * looks for a trace where it can be.
   */
  readonly reach = new Float32Array(OSCILLOSCOPE_ROWS);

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
    this.reach.fill(0);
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

    this.reach.fill(0);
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
      this.reach[0] = Math.max(this.reach[0], Math.abs(nextLive));
      this.reach[1] = Math.max(this.reach[1], Math.abs(this.trail[i]));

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
        this.reach[2 + b] = Math.max(this.reach[2 + b], Math.abs(nextBand));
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

    // One-shot initial peel-out when entering Oscilloscope, then hold steady at
    // full spread so every transition is driven solely by the 8-bar scene cadence.
    if (inClassicLook) {
      this.elapsed = INITIAL_PEEL_END_SECONDS;
      this.deconSpread = 1;
    } else {
      if (playing && this.elapsed < INITIAL_PEEL_END_SECONDS) {
        this.elapsed = Math.min(INITIAL_PEEL_END_SECONDS, this.elapsed + dt);
      }
      this.deconSpread = smoothstep(
        INITIAL_PEEL_START_SECONDS,
        INITIAL_PEEL_END_SECONDS,
        this.elapsed,
      );
    }
  }
}
