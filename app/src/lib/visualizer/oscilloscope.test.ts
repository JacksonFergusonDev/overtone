import { describe, expect, it } from "vitest";
import {
  DECON_BANDS,
  FOURIER_PARTIALS,
  PARTIAL_FLOATS,
  WAVEFORM_SAMPLES,
} from "./frame";
import {
  findTriggerStart,
  OscilloscopeTrace,
  PHOSPHOR_SECONDS,
  phosphorKeep,
} from "./oscilloscope";

describe("oscilloscope trace", () => {
  it("finds the first rising zero-crossing within the search window", () => {
    const wave = new Float32Array(WAVEFORM_SAMPLES);
    for (let i = 0; i < wave.length; i += 1) {
      wave[i] = Math.sin(((i - 10) / 24) * Math.PI * 2);
    }
    expect(findTriggerStart(wave)).toBe(11);
  });

  it("falls back to index 0 when no rising zero-crossing appears in range", () => {
    const wave = new Float32Array(WAVEFORM_SAMPLES).fill(0.5);
    expect(findTriggerStart(wave)).toBe(0);
  });

  it("centers on 0V after reset and decays smoothly back to 0V when paused", () => {
    const trace = new OscilloscopeTrace();
    trace.reset();
    expect(trace.bytes[0]).toBe(128);
    expect(trace.bytes[WAVEFORM_SAMPLES]).toBe(128);

    const wave = new Float32Array(WAVEFORM_SAMPLES).fill(0.8);
    trace.update(1 / 60, wave, true);
    expect(trace.bytes[0]).toBeGreaterThan(220);
    // Phosphor trail lags behind the live beam.
    expect(trace.bytes[WAVEFORM_SAMPLES]).toBeGreaterThan(128);
    expect(trace.bytes[WAVEFORM_SAMPLES]).toBeLessThan(trace.bytes[0]);

    for (let i = 0; i < 30; i += 1) {
      trace.update(1 / 30, wave, false);
    }
    expect(Math.abs(trace.bytes[0] - 128)).toBeLessThanOrEqual(1);
    expect(Math.abs(trace.bytes[WAVEFORM_SAMPLES] - 128)).toBeLessThanOrEqual(
      1,
    );
  });

  it("packs phase-aligned IFFT bands, trigger-adjusted Fourier partials, and deconstruction spread", () => {
    const trace = new OscilloscopeTrace();
    trace.reset();
    expect(trace.deconSpread).toBe(0);

    const wave = new Float32Array(WAVEFORM_SAMPLES);
    const bands = new Float32Array(DECON_BANDS * WAVEFORM_SAMPLES);
    for (let i = 0; i < WAVEFORM_SAMPLES; i += 1) {
      wave[i] = Math.sin(((i - 8) / 24) * Math.PI * 2);
      bands[i] = 0.6; // band 0 (Sub)
      bands[3 * WAVEFORM_SAMPLES + i] = -0.4; // band 3 (Highs)
    }
    const partials = new Float32Array(FOURIER_PARTIALS * PARTIAL_FLOATS);
    partials[0] = 4.0;
    partials[1] = 0.5;
    partials[2] = 0.25;

    for (let i = 0; i < 90; i += 1) {
      trace.update(1 / 30, wave, true, bands, partials);
    }

    // Each row knows how far its trace swings from 0 V.
    expect(trace.reach[0]).toBeCloseTo(1, 1);
    expect(trace.reach[2]).toBeCloseTo(0.6, 2);
    expect(trace.reach[5]).toBeCloseTo(0.4, 2);
    expect(trace.reach[3]).toBe(0);
    // Band 0 (row 2) is positive, band 3 (row 5) is negative.
    expect(trace.bytes[2 * WAVEFORM_SAMPLES]).toBeGreaterThan(190);
    expect(trace.bytes[5 * WAVEFORM_SAMPLES]).toBeLessThan(90);
    // Partial 0 is populated and smoothed toward its amplitude.
    expect(trace.partials[0].x).toBeGreaterThan(2.5);
    expect(trace.partials[0].y).toBeGreaterThan(0.45);
    // Spread has peeled open after ~3 seconds of playback and stays open
    // rather than collapsing on an independent timer.
    expect(trace.deconSpread).toBe(1);
    for (let i = 0; i < 600; i += 1) {
      trace.update(1 / 30, wave, true, bands, partials);
    }
    expect(trace.deconSpread).toBe(1);
  });

  it("fades the phosphor's afterglow at the same rate at any frame rate", () => {
    // Two frames at 120 Hz keep as much as one at 60 Hz.
    expect(phosphorKeep(1 / 120) ** 2).toBeCloseTo(phosphorKeep(1 / 60), 10);
    expect(phosphorKeep(PHOSPHOR_SECONDS)).toBeCloseTo(Math.exp(-1), 10);
    expect(phosphorKeep(0)).toBe(1);
    expect(phosphorKeep(-1)).toBe(1);
  });

  it("builds a repeating trace up to full brightness and leaves a wandering one faint", () => {
    // Glow at one pixel after a second of frames, mixed in as the scene does.
    const glowAfter = (hitEvery: number) => {
      let glow = 0;
      for (let frame = 0; frame < 60; frame += 1) {
        const beam = frame % hitEvery === 0 ? 1 : 0;
        const keep = phosphorKeep(1 / 60);
        glow = beam * (1 - keep) + glow * keep;
      }
      return glow;
    };
    expect(glowAfter(1)).toBeGreaterThan(0.99);
    expect(glowAfter(8)).toBeLessThan(0.35);
  });
});
