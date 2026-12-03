import { describe, expect, it } from "vitest";
import type { SectionKind } from "../types";
import {
  createEmptyFrame,
  PARTIAL_FLOATS,
  type LiveBeatState,
  type ParsedVisualizerFrame,
} from "./frame";
import {
  CHLADNI_MODE_BANK,
  ChladniModeTracker,
  computePartialComplexity,
  DEFAULT_FALLBACK_HOLD_SEC,
  DEFAULT_MODE_TRANSITION_SEC,
  modesEqual,
  selectChladniMode,
  selectChladniModeIndex,
  selectSuperpositionModes,
  type ChladniMode,
} from "./sandPlateScene";

function makeFrame(
  overrides: Partial<ParsedVisualizerFrame> = {},
  partials: Array<[number, number, number]> = [],
): ParsedVisualizerFrame {
  const frame = createEmptyFrame();
  frame.playing = true;
  Object.assign(frame, overrides);
  for (let i = 0; i < partials.length; i += 1) {
    const [cycles, amp, phase] = partials[i];
    const base = i * PARTIAL_FLOATS;
    frame.partials[base] = cycles;
    frame.partials[base + 1] = amp;
    frame.partials[base + 2] = phase;
  }
  return frame;
}

function makeBeat(
  barNumber = 1,
  sectionKind: SectionKind | null = null,
): LiveBeatState {
  return {
    beatPulse: 0,
    downbeatPulse: 0,
    beatInBar: 1,
    barNumber,
    section: sectionKind
      ? { start_sec: 0, end_sec: 60, kind: sectionKind, energy: 0.7 }
      : null,
  };
}

function eigenOrder(mode: ChladniMode): number {
  return mode.m * mode.m + mode.n * mode.n;
}

describe("Chladni mode bank & spectral selection", () => {
  it("defines a curated bank of valid, distinct, non-degenerate modes", () => {
    expect(CHLADNI_MODE_BANK.length).toBeGreaterThanOrEqual(12);
    const seen = new Set<string>();
    for (const mode of CHLADNI_MODE_BANK) {
      expect(Number.isInteger(mode.m)).toBe(true);
      expect(Number.isInteger(mode.n)).toBe(true);
      expect(mode.m).toBeGreaterThanOrEqual(1);
      expect(mode.n).toBeGreaterThanOrEqual(1);
      // m === n with sign === -1 would cancel identically to 0.
      expect(mode.m).not.toBe(mode.n);
      expect(mode.sign === 1 || mode.sign === -1).toBe(true);
      const key = `${mode.m}:${mode.n}:${mode.sign}`;
      expect(seen.has(key)).toBe(false);
      seen.add(key);
    }

    // Bank progresses from simple low-order figures to complex high-order figures.
    expect(eigenOrder(CHLADNI_MODE_BANK[0])).toBeLessThan(
      eigenOrder(CHLADNI_MODE_BANK[CHLADNI_MODE_BANK.length - 1]),
    );
  });

  it("extracts amplitude-weighted partial complexity and handles silent/non-finite data", () => {
    const empty = computePartialComplexity(new Float32Array(15));
    expect(empty.totalAmplitude).toBe(0);
    expect(empty.complexity).toBeCloseTo(0.5);

    const lowPartials = new Float32Array(15);
    lowPartials.set([2.0, 0.8, 0, 3.0, 0.2, 0]);
    const highPartials = new Float32Array(15);
    highPartials.set([12.0, 0.8, 0, 15.0, 0.3, 0]);

    const lowResult = computePartialComplexity(lowPartials);
    const highResult = computePartialComplexity(highPartials);
    expect(highResult.complexity).toBeGreaterThan(lowResult.complexity);
    expect(lowResult.dominantCycles).toBeCloseTo(2.0);
    expect(highResult.dominantCycles).toBeCloseTo(12.0);

    // Non-finite or negative amplitudes are ignored safely.
    const dirty = new Float32Array(15);
    dirty.set([Number.NaN, 1.0, 0, 10.0, -0.5, 0, 6.0, 0.4, 0]);
    const dirtyResult = computePartialComplexity(dirty);
    expect(Number.isFinite(dirtyResult.complexity)).toBe(true);
    expect(dirtyResult.dominantCycles).toBeCloseTo(6.0);
  });

  it("maps higher spectral centroid and partials to higher-order modes", () => {
    const beat = makeBeat(4, "verse");
    const darkFrame = makeFrame({ centroid: 0.1 }, [[1.5, 0.7, 0]]);
    const brightFrame = makeFrame({ centroid: 0.9 }, [[13.0, 0.8, 0]]);

    const darkIdx = selectChladniModeIndex(darkFrame, beat);
    const brightIdx = selectChladniModeIndex(brightFrame, beat);
    expect(brightIdx).toBeGreaterThan(darkIdx);

    // Even with identical centroid, higher partials nudge selection upward.
    const lowPartialIdx = selectChladniModeIndex(
      makeFrame({ centroid: 0.45 }, [[1.5, 0.8, 0]]),
      beat,
    );
    const highPartialIdx = selectChladniModeIndex(
      makeFrame({ centroid: 0.45 }, [[14.0, 0.8, 0]]),
      beat,
    );
    expect(highPartialIdx).toBeGreaterThan(lowPartialIdx);
  });

  it("biases mode complexity by musical section and avoids repeating the current mode", () => {
    const frame = makeFrame({ centroid: 0.5 });
    const introIdx = selectChladniModeIndex(frame, makeBeat(4, "intro"));
    const dropIdx = selectChladniModeIndex(frame, makeBeat(4, "drop"));
    expect(dropIdx).toBeGreaterThan(introIdx);

    // Passing currentMode guarantees a distinct next mode.
    const current = CHLADNI_MODE_BANK[dropIdx];
    const next = selectChladniMode(frame, makeBeat(4, "drop"), current);
    expect(modesEqual(next, current)).toBe(false);
  });

  it("selects distinct low-order and high-order modes for superposition", () => {
    const frame = makeFrame({
      subBass: 0.8,
      bass: 0.6,
      mids: 0.7,
      centroid: 0.65,
    });
    const { low, high } = selectSuperpositionModes(frame, makeBeat(6, "drop"));
    expect(modesEqual(low, high)).toBe(false);
    expect(eigenOrder(high)).toBeGreaterThan(eigenOrder(low));
  });
});

describe("ChladniModeTracker timing and crossfades", () => {
  it("holds each mode for 4 bars in verse/default and transitions on bar 5", () => {
    const tracker = new ChladniModeTracker({ initialIndex: 2 });
    const frame = makeFrame({ centroid: 0.6 });

    const initial = tracker.update(0.016, frame, makeBeat(1, "verse"));
    expect(initial.transitioning).toBe(false);
    expect(initial.blend).toBe(1);
    const startMode = initial.targetMode;

    // Bars 2, 3, 4 should hold the current mode.
    for (const bar of [2, 3, 4]) {
      const snap = tracker.update(0.016, frame, makeBeat(bar, "verse"));
      expect(modesEqual(snap.targetMode, startMode)).toBe(true);
      expect(snap.transitioning).toBe(false);
    }

    // Bar 5 (4 bars elapsed) triggers a smooth crossfade into a new mode.
    const onBar5 = tracker.update(0.016, frame, makeBeat(5, "verse"));
    expect(onBar5.transitioning).toBe(true);
    expect(modesEqual(onBar5.prevMode, startMode)).toBe(true);
    expect(modesEqual(onBar5.targetMode, startMode)).toBe(false);
    expect(onBar5.blend).toBe(0);
  });

  it("holds for 2 bars during drop and buildup sections", () => {
    const tracker = new ChladniModeTracker({ initialIndex: 4 });
    const frame = makeFrame({ centroid: 0.75 });

    const s1 = tracker.update(0.016, frame, makeBeat(1, "drop"));
    const startMode = s1.targetMode;

    // Bar 2 still holds.
    const s2 = tracker.update(0.016, frame, makeBeat(2, "drop"));
    expect(modesEqual(s2.targetMode, startMode)).toBe(true);

    // Bar 3 (2 bars elapsed) transitions.
    const s3 = tracker.update(0.016, frame, makeBeat(3, "drop"));
    expect(s3.transitioning).toBe(true);
    expect(modesEqual(s3.targetMode, startMode)).toBe(false);
  });

  it("transitions immediately on musical section changes", () => {
    const tracker = new ChladniModeTracker({ initialIndex: 3 });
    const frame = makeFrame({ centroid: 0.7 });

    const s1 = tracker.update(0.016, frame, makeBeat(1, "buildup"));
    const beforeDrop = s1.targetMode;

    // Section switches to drop on bar 2 (before 2-bar hold expires).
    const s2 = tracker.update(0.016, frame, makeBeat(2, "drop"));
    expect(s2.transitioning).toBe(true);
    expect(modesEqual(s2.prevMode, beforeDrop)).toBe(true);
    expect(modesEqual(s2.targetMode, beforeDrop)).toBe(false);
  });

  it("smoothly crossfades blend from 0 to 1 over transitionDurationSec", () => {
    const duration = DEFAULT_MODE_TRANSITION_SEC;
    const tracker = new ChladniModeTracker({
      initialIndex: 1,
      transitionDurationSec: duration,
    });
    const frame = makeFrame({ centroid: 0.8 });

    tracker.update(0.016, frame, makeBeat(1, "drop"));
    const start = tracker.update(0.016, frame, makeBeat(3, "drop"));
    expect(start.blend).toBe(0);
    expect(start.transitioning).toBe(true);

    // Advance to quarter, half, and completion.
    const q1 = tracker.update(duration * 0.25, frame, makeBeat(3, "drop"));
    expect(q1.blend).toBeGreaterThan(0.1);
    expect(q1.blend).toBeLessThan(0.25); // smoothstep eases out of 0

    const half = tracker.update(duration * 0.25, frame, makeBeat(3, "drop"));
    expect(half.blend).toBeCloseTo(0.5, 4);
    expect(half.transitioning).toBe(true);

    // Advance past completion (clamped dt <= 0.25 per step).
    tracker.update(0.2, frame, makeBeat(3, "drop"));
    const done = tracker.update(0.2, frame, makeBeat(3, "drop"));
    expect(done.blend).toBe(1);
    expect(done.transitioning).toBe(false);
  });

  it("falls back to timed transitions (~5s) when barNumber does not advance", () => {
    const tracker = new ChladniModeTracker({
      initialIndex: 2,
      fallbackHoldSec: DEFAULT_FALLBACK_HOLD_SEC,
    });
    const frame = makeFrame({ centroid: 0.55 });
    const staticBeat = makeBeat(1, null);

    const s0 = tracker.update(0.016, frame, staticBeat);
    const firstMode = s0.targetMode;

    // Advance 4.8 seconds in 0.2s increments: should still hold.
    let snap = s0;
    for (let i = 0; i < 24; i += 1) {
      snap = tracker.update(0.2, frame, staticBeat);
    }
    expect(modesEqual(snap.targetMode, firstMode)).toBe(true);

    // Crossing 5.0 seconds triggers a fallback transition.
    snap = tracker.update(0.25, frame, staticBeat);
    expect(snap.transitioning).toBe(true);
    expect(modesEqual(snap.targetMode, firstMode)).toBe(false);
    const secondMode = snap.targetMode;

    // Another 5 seconds triggers a third distinct mode.
    for (let i = 0; i < 26; i += 1) {
      snap = tracker.update(0.2, frame, staticBeat);
    }
    expect(modesEqual(snap.targetMode, secondMode)).toBe(false);
  });

  it("holds pattern when paused while letting an in-progress crossfade finish", () => {
    const tracker = new ChladniModeTracker({
      initialIndex: 1,
      transitionDurationSec: 0.4,
      fallbackHoldSec: 2.0,
    });
    const playingFrame = makeFrame({ playing: true, centroid: 0.7 });
    const pausedFrame = makeFrame({ playing: false, centroid: 0.7 });

    // Trigger a transition on bar 3 in drop.
    tracker.update(0.016, playingFrame, makeBeat(1, "drop"));
    const mid = tracker.update(0.016, playingFrame, makeBeat(3, "drop"));
    expect(mid.transitioning).toBe(true);
    const targetWhilePlaying = mid.targetMode;

    // Pause playback: in-flight transition finishes, then no further switches occur.
    tracker.update(0.2, pausedFrame, makeBeat(3, "drop"));
    const settled = tracker.update(0.25, pausedFrame, makeBeat(3, "drop"));
    expect(settled.blend).toBe(1);
    expect(settled.transitioning).toBe(false);

    // Stay paused for several seconds past fallbackHoldSec.
    let afterPause = settled;
    for (let i = 0; i < 20; i += 1) {
      afterPause = tracker.update(0.2, pausedFrame, makeBeat(3, "drop"));
    }
    expect(modesEqual(afterPause.targetMode, targetWhilePlaying)).toBe(true);
    expect(afterPause.transitioning).toBe(false);
  });

  it("recovers cleanly when seeking backwards to an earlier bar", () => {
    const tracker = new ChladniModeTracker({ initialIndex: 2 });
    const frame = makeFrame({ centroid: 0.6 });

    tracker.update(0.016, frame, makeBeat(10, "drop"));
    // Seek backwards to bar 2.
    const afterSeek = tracker.update(0.016, frame, makeBeat(2, "drop"));
    const modeAtBar2 = afterSeek.targetMode;

    // Two bars forward (bar 4) should trigger a transition normally.
    tracker.update(0.016, frame, makeBeat(3, "drop"));
    const onBar4 = tracker.update(0.016, frame, makeBeat(4, "drop"));
    expect(onBar4.transitioning).toBe(true);
    expect(modesEqual(onBar4.targetMode, modeAtBar2)).toBe(false);
  });
});
