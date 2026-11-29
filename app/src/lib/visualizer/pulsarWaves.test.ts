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
    expect(history.radii[0]).toBeGreaterThan(0.014);
    expect(history.update(0.0375, frame)).toBe(true);
    expect(history.head).toBe(1);
    expect(history.bytes[PULSAR_WAVE_WIDTH]).toBe(0);
    expect(history.bytes.slice(0, 3)).toEqual(firstWave);
  });

  it("stores an intervening kick in the next ring and leaves older rings alone", () => {
    const history = new PulsarWaves();
    const frame = createEmptyFrame();
    frame.playing = true;
    history.update(0, frame);
    frame.kick = 0.8;
    history.update(0.02, frame);
    frame.kick = 0;
    expect(history.update(0.04, frame)).toBe(true);
    const energy = history.bytes[PULSAR_WAVE_WIDTH];
    expect(energy).toBeGreaterThan(0);
    history.update(0.12, frame);
    expect(history.bytes[PULSAR_WAVE_WIDTH * 2]).toBe(0);
    expect(history.bytes[PULSAR_WAVE_WIDTH]).toBe(energy);
  });

  it("emits unevenly spaced rings and preserves their gaps as they expand", () => {
    const history = new PulsarWaves();
    const frame = createEmptyFrame();
    history.update(0.2, frame);
    const firstGap = history.radii[1] - history.radii[0];
    const secondGap = history.radii[2] - history.radii[1];
    expect(firstGap).toBeGreaterThan(secondGap * 1.8);
    expect(history.update(0.02, frame)).toBe(false);
    expect(history.radii[1] - history.radii[0]).toBeCloseTo(firstGap);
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
    expect(history.radii[1]).toBe(10);
    expect(history.bytes[PULSAR_WAVE_WIDTH]).toBe(0);
  });

  it("packs rings closer when loud and spreads them when quiet", () => {
    const meanGap = (loudness: number) => {
      const history = new PulsarWaves();
      const frame = createEmptyFrame();
      for (let i = 0; i < 120; i += 1) history.update(1 / 60, frame, loudness);
      return (history.radii[8] - history.radii[0]) / 8;
    };
    const quiet = meanGap(0);
    const middle = meanGap(0.5);
    const loud = meanGap(1);
    expect(quiet / middle).toBeCloseTo(2, 0);
    expect(middle / loud).toBeCloseTo(2, 0);
  });
});
