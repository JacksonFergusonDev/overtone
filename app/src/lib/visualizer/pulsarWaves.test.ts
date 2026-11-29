import { describe, expect, it } from "vitest";
import { createEmptyFrame } from "./frame";
import { PULSAR_WAVE_WIDTH, PulsarWaves } from "./pulsarWaves";

describe("pulsar wave history", () => {
  it("carries a waveform forward and lets it disperse after pausing", () => {
    const history = new PulsarWaves();
    const frame = createEmptyFrame();
    frame.playing = true;
    frame.rmsLeft = 0.2;
    frame.rmsRight = 0.2;
    frame.waveform[0] = -0.5;
    frame.waveform[1] = 0.5;
    expect(history.update(0, frame)).toBe(true);
    const firstWave = history.bytes.slice(0, 3);
    expect(firstWave[0]).toBeGreaterThan(0);
    expect(firstWave[1]).toBeLessThan(128);
    expect(firstWave[2]).toBeGreaterThan(128);

    frame.playing = false;
    expect(history.update(0.0375, frame)).toBe(false);
    expect(history.phase).toBeCloseTo(0.5);
    expect(history.update(0.0375, frame)).toBe(true);
    expect(history.head).toBe(1);
    expect(history.bytes[PULSAR_WAVE_WIDTH]).toBe(0);
    expect(history.bytes.slice(0, 3)).toEqual(firstWave);
  });

  it("clears earlier fronts after a seek", () => {
    const history = new PulsarWaves();
    const frame = createEmptyFrame();
    frame.playing = true;
    frame.rmsLeft = 0.4;
    history.update(0.08, frame);
    frame.position = 0.08;
    history.update(0.08, frame);
    expect(history.bytes[PULSAR_WAVE_WIDTH]).toBeGreaterThan(0);

    frame.position = 8;
    history.update(0.01, frame);
    expect(history.head).toBe(0);
    expect(history.bytes[PULSAR_WAVE_WIDTH]).toBe(0);
  });
});
