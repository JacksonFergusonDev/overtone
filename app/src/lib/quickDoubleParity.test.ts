import { describe, expect, it } from "vitest";
import type {
  DeckSide,
  DoubleTransitionConfig,
  DoubleTransitionPreset,
} from "./types";
import {
  checkCamelotCompatibility,
  defaultTransitionConfig,
  evaluateTransition,
  foldTempo,
  transitionWindowBars,
  type DeckTransitionState,
} from "./quickDouble";
import parityFixture from "./quickDoubleParity.json";

interface DeckVector {
  fader: number;
  low: number;
  mid: number;
  high: number;
  filter: number;
  echo_send: number;
  reverb_send: number;
}

interface TransitionVector {
  preset: DoubleTransitionPreset;
  progress: number;
  bar_rel: number;
  bar_sec: number;
  bass_owner: DeckSide;
  solo: DeckSide | null;
  a: DeckVector;
  b: DeckVector;
}

interface CamelotVector {
  a: string;
  b: string;
  compatible: boolean;
  same_key: boolean;
}

interface FoldTempoVector {
  bpm_a: number;
  bpm_b: number;
  folded_bpm: number;
  octave_factor: number;
  stretch_pct: number;
}

interface CustomVector {
  config: DoubleTransitionConfig;
  window: [number, number];
  bar_rel: number;
  bar_sec: number;
  bass_owner: DeckSide;
  a: DeckVector;
  b: DeckVector;
}

interface ParityFixture {
  custom: CustomVector[];
  presets: DoubleTransitionConfig[];
  transitions: TransitionVector[];
  camelot: CamelotVector[];
  fold_tempo: FoldTempoVector[];
}

const fixture = parityFixture as unknown as ParityFixture;
const EPS = 1e-5;

function expectDeckClose(
  actual: DeckTransitionState,
  expected: DeckVector,
  label: string,
): void {
  expect(
    Math.abs(actual.fader - expected.fader),
    `${label}.fader`,
  ).toBeLessThan(EPS);
  expect(Math.abs(actual.low - expected.low), `${label}.low`).toBeLessThan(EPS);
  expect(Math.abs(actual.mid - expected.mid), `${label}.mid`).toBeLessThan(EPS);
  expect(Math.abs(actual.high - expected.high), `${label}.high`).toBeLessThan(
    EPS,
  );
  expect(
    Math.abs(actual.filter - expected.filter),
    `${label}.filter`,
  ).toBeLessThan(EPS);
  expect(
    Math.abs(actual.echoSend - expected.echo_send),
    `${label}.echoSend`,
  ).toBeLessThan(EPS);
  expect(
    Math.abs(actual.reverbSend - expected.reverb_send),
    `${label}.reverbSend`,
  ).toBeLessThan(EPS);
}

describe("Quick Double Rust <-> TypeScript golden parity", () => {
  it("matches DoubleTransitionConfig::for_preset across all 6 presets", () => {
    expect(fixture.presets).toHaveLength(6);
    for (const expected of fixture.presets) {
      const actual = defaultTransitionConfig(expected.preset);
      expect(actual.preset).toBe(expected.preset);
      expect(actual.anchor).toBe(expected.anchor);
      expect(actual.curve).toBe(expected.curve);
      expect(actual.echo_division).toBe(expected.echo_division);
      expect(actual.vocal_ducking).toBe(expected.vocal_ducking);
      expect(actual.offset_bars).toBe(expected.offset_bars);
      expect(actual.bass_swap_bar).toBe(expected.bass_swap_bar);
      expect(
        Math.abs(actual.duration_bars - expected.duration_bars),
      ).toBeLessThan(EPS);
      expect(
        Math.abs(actual.filter_sweep - expected.filter_sweep),
      ).toBeLessThan(EPS);
      expect(
        Math.abs(actual.filter_resonance - expected.filter_resonance),
      ).toBeLessThan(EPS);
      expect(Math.abs(actual.echo_wet - expected.echo_wet)).toBeLessThan(EPS);
      expect(
        Math.abs(actual.echo_feedback - expected.echo_feedback),
      ).toBeLessThan(EPS);
      expect(Math.abs(actual.reverb_wet - expected.reverb_wet)).toBeLessThan(
        EPS,
      );
      expect(
        Math.abs(actual.reverb_decay - expected.reverb_decay),
      ).toBeLessThan(EPS);
    }
  });

  it("matches evaluate_transition across all 6 presets and progress points", () => {
    for (const vec of fixture.transitions) {
      const cfg = defaultTransitionConfig(vec.preset);
      const actual = evaluateTransition(
        cfg,
        vec.bar_rel,
        vec.bar_sec,
        vec.bass_owner,
        vec.solo,
      );
      const tag = `${vec.preset}@${vec.progress}(bar=${vec.bar_rel},bass=${vec.bass_owner},solo=${vec.solo})`;
      expectDeckClose(actual.a, vec.a, `${tag}.a`);
      expectDeckClose(actual.b, vec.b, `${tag}.b`);
    }
  });

  it("matches moved windows, long transitions and bass swaps", () => {
    for (const [index, vec] of fixture.custom.entries()) {
      const [start, end] = transitionWindowBars(vec.config);
      expect(start, `custom ${index} start`).toBeCloseTo(vec.window[0], 5);
      expect(end, `custom ${index} end`).toBeCloseTo(vec.window[1], 5);
      const actual = evaluateTransition(
        vec.config,
        vec.bar_rel,
        vec.bar_sec,
        vec.bass_owner,
        null,
      );
      expectDeckClose(actual.a, vec.a, `custom ${index}.a`);
      expectDeckClose(actual.b, vec.b, `custom ${index}.b`);
    }
  });

  it("matches MusicalKey::is_camelot_adjacent across compatible and incompatible pairs", () => {
    for (const vec of fixture.camelot) {
      const actual = checkCamelotCompatibility(vec.a, vec.b);
      expect(actual.harmonic, `${vec.a} vs ${vec.b}`).toBe(vec.compatible);
      expect(actual.sameKey, `${vec.a} vs ${vec.b} sameKey`).toBe(vec.same_key);
    }
  });

  it("matches fold_tempo across same-octave, double-time, half-time, and unrelated tempos", () => {
    for (const vec of fixture.fold_tempo) {
      const actual = foldTempo(vec.bpm_a, vec.bpm_b);
      const tag = `foldTempo(${vec.bpm_a}, ${vec.bpm_b})`;
      expect(
        Math.abs(actual.foldedBpm - vec.folded_bpm),
        `${tag}.foldedBpm`,
      ).toBeLessThan(EPS);
      expect(
        Math.abs(actual.octaveFactor - vec.octave_factor),
        `${tag}.octaveFactor`,
      ).toBeLessThan(EPS);
      expect(
        Math.abs(actual.stretchPct - vec.stretch_pct),
        `${tag}.stretchPct`,
      ).toBeLessThan(EPS);
    }
  });
});
