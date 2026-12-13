import { describe, expect, it } from "vitest";
import type { BeatStructure } from "../types";
import {
  createEmptyFrame,
  DECON_BANDS,
  evaluateBeatState,
  FRAME_FLOATS,
  HEADER_FLOATS,
  PARTIAL_FLOATS,
  parseVisualizerFrame,
  sectionStartBars,
  SPECTRUM_BINS,
  WAVEFORM_SAMPLES,
} from "./frame";

describe("visualizer frame parsing & beat evaluation", () => {
  it("parses binary float32 frames with header, spectrum, waveform, bands, and partials", () => {
    const buf = new ArrayBuffer(FRAME_FLOATS * 4);
    const f32 = new Float32Array(buf);
    f32[0] = 5;
    f32[1] = 1.0; // playing
    f32[2] = 42.5; // position
    f32[3] = 180.0; // duration
    f32[9] = 0.88; // subBass
    f32[16] = -9.5; // momentary LUFS
    f32[17] = -11.25; // short-term LUFS
    f32[18] = 0.25;
    f32[19] = 0.75;
    f32[20] = 0.5;
    f32[21] = 0.625;
    f32[22] = 0.875;
    f32[HEADER_FLOATS + 3] = 0.75; // spectrum[3]
    const waveStart = HEADER_FLOATS + SPECTRUM_BINS;
    const bandsStart = waveStart + WAVEFORM_SAMPLES;
    const partialsStart = bandsStart + DECON_BANDS * WAVEFORM_SAMPLES;
    f32[waveStart + 5] = -0.5; // waveform[5]
    f32[bandsStart + WAVEFORM_SAMPLES + 7] = 0.35; // band 1, sample 7
    f32[partialsStart + PARTIAL_FLOATS] = 6.5; // partial 1 cycles
    f32[partialsStart + PARTIAL_FLOATS + 1] = 0.4; // partial 1 amp
    f32[partialsStart + PARTIAL_FLOATS + 2] = 1.2; // partial 1 phase

    const out = createEmptyFrame();
    expect(parseVisualizerFrame(buf, out)).toBe(true);
    expect(out.playing).toBe(true);
    expect(out.position).toBeCloseTo(42.5);
    expect(out.duration).toBeCloseTo(180.0);
    expect(out.subBass).toBeCloseTo(0.88);
    expect(out.momentaryLufs).toBeCloseTo(-9.5);
    expect(out.shortTermLufs).toBeCloseTo(-11.25);
    expect(out.kick).toBe(0.25);
    expect(out.hiHat).toBe(0.75);
    expect(out.kickHit).toBe(0.5);
    expect(out.snareHit).toBe(0.625);
    expect(out.hatHit).toBe(0.875);
    expect(out.spectrum[3]).toBeCloseTo(0.75);
    expect(out.waveform[5]).toBeCloseTo(-0.5);
    expect(out.bandWaves[WAVEFORM_SAMPLES + 7]).toBeCloseTo(0.35);
    expect(out.partials[PARTIAL_FLOATS]).toBeCloseTo(6.5);
    expect(out.partials[PARTIAL_FLOATS + 1]).toBeCloseTo(0.4);
    expect(out.partials[PARTIAL_FLOATS + 2]).toBeCloseTo(1.2);
  });

  it("reports the phase and length of each bar, but not of gaps in the grid", () => {
    const structure: BeatStructure = {
      bpm: 120,
      beats: [],
      downbeats: [10, 12, 14, 30, 30.4],
      phrase_boundaries: [],
      sections: [],
      duration_sec: 60,
      model_used: "beat_this_small",
      grid_review: null,
    };
    const at = (position: number) => {
      const { barPhase, barSeconds } = evaluateBeatState(structure, position);
      return { barPhase, barSeconds };
    };
    const none = { barPhase: null, barSeconds: null };
    expect(at(12.5)).toEqual({ barPhase: 0.25, barSeconds: 2 });
    expect(at(5)).toEqual(none);
    expect(at(20)).toEqual(none);
    expect(at(30.2)).toEqual(none);
  });

  it("rejects frames in the older, shorter layout", () => {
    const out = createEmptyFrame();
    expect(parseVisualizerFrame(new ArrayBuffer(276 * 4), out)).toBe(false);
  });

  it("evaluates beat pulse, downbeat shockwave, and active section", () => {
    const structure: BeatStructure = {
      bpm: 120,
      beats: [0, 0.5, 1.0, 1.5, 2.0, 2.5],
      downbeats: [0, 2.0],
      phrase_boundaries: [0],
      sections: [
        { start_sec: 0, end_sec: 2.0, kind: "intro", energy: 0.3 },
        { start_sec: 2.0, end_sec: 10.0, kind: "drop", energy: 0.95 },
      ],
      duration_sec: 10.0,
      model_used: "beat_this_small",
      grid_review: null,
    };

    const onDownbeat = evaluateBeatState(structure, 2.01);
    expect(onDownbeat.barNumber).toBe(2);
    expect(onDownbeat.beatInBar).toBe(1);
    expect(onDownbeat.downbeatPulse).toBeGreaterThan(0.9);
    expect(onDownbeat.beatPulse).toBeGreaterThan(0.85);
    expect(onDownbeat.section?.kind).toBe("drop");

    const onBeatTwo = evaluateBeatState(structure, 2.52);
    expect(onBeatTwo.barNumber).toBe(2);
    expect(onBeatTwo.beatInBar).toBe(2);
    expect(onBeatTwo.beatPulse).toBeGreaterThan(0.7);
    expect(onBeatTwo.downbeatPulse).toBeLessThan(0.15);
  });

  it("finds each section's first bar on the downbeat grid", () => {
    const downbeats = Array.from({ length: 32 }, (_, i) => 0.6 + i * 2);
    const structure: BeatStructure = {
      bpm: 120,
      beats: downbeats.flatMap((t) => [t, t + 0.5, t + 1, t + 1.5]),
      downbeats,
      phrase_boundaries: [],
      sections: [
        // The segmenter starts the first section at 0 s, before the first bar.
        { start_sec: 0, end_sec: downbeats[8], kind: "intro", energy: 0.3 },
        {
          start_sec: downbeats[8],
          end_sec: downbeats[24],
          kind: "drop",
          energy: 0.9,
        },
        { start_sec: downbeats[24], end_sec: 64, kind: "outro", energy: 0.3 },
      ],
      duration_sec: 64,
      model_used: "beat_this_small",
      grid_review: null,
    };
    expect(sectionStartBars(structure)).toEqual([1, 9, 25]);
    // Section starts agree with the bar counter at the boundary.
    expect(evaluateBeatState(structure, downbeats[8]).barNumber).toBe(9);
  });
});
