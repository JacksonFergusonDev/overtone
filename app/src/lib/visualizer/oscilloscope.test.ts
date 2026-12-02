import { describe, expect, it } from "vitest";
import { WAVEFORM_SAMPLES } from "./frame";
import { findTriggerStart, OscilloscopeTrace } from "./oscilloscope";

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
});
