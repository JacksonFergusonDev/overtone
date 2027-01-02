import { describe, expect, it } from "vitest";
import type {
  DeckSide,
  TransitionAnchor,
  TransitionCurve,
  DoubleTransitionConfig,
  DoubleTransitionPreset,
} from "./types";
import {
  checkCamelotCompatibility,
  defaultTransitionConfig,
  evaluateTransition,
  foldTempo,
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
  source_offset_bars?: number;
  platter_speed?: number;
  loop_bars?: number;
}

interface TransitionVector {
  preset: DoubleTransitionPreset;
  progress: number;
  bar_rel: number;
  bar_sec: number;
  bass_owner: DeckSide;
  solo: DeckSide | null;
  eq_swap_bars?: number;
  anchor?: TransitionAnchor;
  curve?: TransitionCurve;
  duration_bars?: number;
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

interface ParityFixture {
  presets: DoubleTransitionConfig[];
  transitions: TransitionVector[];
  camelot: CamelotVector[];
  fold_tempo: FoldTempoVector[];
}

const fixture = parityFixture as ParityFixture;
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
  expect(
    Math.abs(actual.sourceOffsetBars - (expected.source_offset_bars ?? 0)),
    `${label}.sourceOffsetBars`,
  ).toBeLessThan(EPS);
  expect(
    Math.abs(actual.platterSpeed - (expected.platter_speed ?? 1)),
    `${label}.platterSpeed`,
  ).toBeLessThan(EPS);
  expect(
    Math.abs(actual.loopBars - (expected.loop_bars ?? 0)),
    `${label}.loopBars`,
  ).toBeLessThan(EPS);
}

describe("Quick Double Rust <-> TypeScript golden parity", () => {
  it("matches DoubleTransitionConfig::for_preset across all 12 presets", () => {
    expect(fixture.presets).toHaveLength(12);
    for (const expected of fixture.presets) {
      const actual = defaultTransitionConfig(expected.preset);
      expect(actual.preset).toBe(expected.preset);
      expect(actual.anchor).toBe(expected.anchor);
      expect(actual.curve).toBe(expected.curve);
      expect(actual.echo_division).toBe(expected.echo_division);
      expect(actual.vocal_ducking).toBe(expected.vocal_ducking);
      expect(actual.eq_swap_bars).toBe(expected.eq_swap_bars);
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

  it("matches evaluate_transition across all 12 presets and progress points", () => {
    for (const vec of fixture.transitions) {
      const defaults = defaultTransitionConfig(vec.preset);
      const cfg = {
        ...defaults,
        eq_swap_bars: vec.eq_swap_bars ?? defaults.eq_swap_bars,
        anchor: vec.anchor ?? defaults.anchor,
        curve: vec.curve ?? defaults.curve,
        duration_bars: vec.duration_bars ?? defaults.duration_bars,
      };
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
