import { describe, expect, it } from "vitest";
import type { SectionKind, TrackSection } from "../types";
import {
  createEmptyFrame,
  PARTIAL_FLOATS,
  type LiveBeatState,
  type ParsedVisualizerFrame,
} from "./frame";
import {
  CYMATIC_MODE_BANK,
  CymaticModeController,
  DEFAULT_FALLBACK_HOLD_SEC,
  DEFAULT_MODE_CROSSFADE_SEC,
  extractDominantPartialRatio,
  holdBarsForSection,
  selectCymaticModeIndex,
  selectInterferenceModes,
  smoothstep01,
} from "./cymaticsScene";

function makeFrame(
  overrides: Partial<ParsedVisualizerFrame> = {},
): ParsedVisualizerFrame {
  const frame = createEmptyFrame();
  frame.playing = true;
  return Object.assign(frame, overrides);
}

function makeSection(
  kind: SectionKind,
  startSec = 0,
  endSec = 32,
  energy = 0.5,
): TrackSection {
  return { kind, start_sec: startSec, end_sec: endSec, energy };
}

function makeBeat(overrides: Partial<LiveBeatState> = {}): LiveBeatState {
  return {
    beatPulse: 0,
    downbeatPulse: 0,
    beatInBar: 1,
    barNumber: 1,
    section: null,
    ...overrides,
  };
}

describe("CYMATIC_MODE_BANK & spectral mapping", () => {
  it("contains valid non-degenerate modes ordered by complexity", () => {
    expect(CYMATIC_MODE_BANK.length).toBeGreaterThanOrEqual(12);
    expect(CYMATIC_MODE_BANK[0].complexity).toBe(0);
    expect(CYMATIC_MODE_BANK[CYMATIC_MODE_BANK.length - 1].complexity).toBe(1);

    for (let i = 0; i < CYMATIC_MODE_BANK.length; i += 1) {
      const mode = CYMATIC_MODE_BANK[i];
      expect(Number.isInteger(mode.m)).toBe(true);
      expect(Number.isInteger(mode.n)).toBe(true);
      expect(mode.m).toBeGreaterThanOrEqual(1);
      expect(mode.n).toBeGreaterThanOrEqual(1);
      // Distinct (m, n) ensures antisymmetric modes never cancel identically.
      expect(mode.m).not.toBe(mode.n);
      expect(mode.sign === 1 || mode.sign === -1).toBe(true);
      expect(mode.radialM).toBeGreaterThanOrEqual(3);
      expect(mode.radialN).toBeGreaterThanOrEqual(2);
      if (i > 0) {
        expect(mode.complexity).toBeGreaterThan(
          CYMATIC_MODE_BANK[i - 1].complexity,
        );
      }
    }
  });

  it("extracts amplitude-weighted harmonic ratios from Fourier partials", () => {
    const empty = new Float32Array(5 * PARTIAL_FLOATS);
    expect(extractDominantPartialRatio(empty)).toBe(0);

    const low = new Float32Array(5 * PARTIAL_FLOATS);
    low[0] = 2; // cycles
    low[1] = 0.9; // amp
    low[PARTIAL_FLOATS] = 12;
    low[PARTIAL_FLOATS + 1] = 0.1;

    const high = new Float32Array(5 * PARTIAL_FLOATS);
    high[0] = 13;
    high[1] = 0.85;
    high[PARTIAL_FLOATS] = 3;
    high[PARTIAL_FLOATS + 1] = 0.15;

    const lowRatio = extractDominantPartialRatio(low);
    const highRatio = extractDominantPartialRatio(high);
    expect(lowRatio).toBeGreaterThan(0);
    expect(lowRatio).toBeLessThan(0.3);
    expect(highRatio).toBeGreaterThan(0.7);
    expect(highRatio).toBeLessThanOrEqual(1);

    // Non-finite values are safely ignored.
    const bad = new Float32Array(5 * PARTIAL_FLOATS);
    bad[0] = Number.NaN;
    bad[1] = Number.POSITIVE_INFINITY;
    expect(extractDominantPartialRatio(bad)).toBe(0);
  });

  it("selects higher-order modes for brighter centroids, high partials, and drops", () => {
    const darkFrame = makeFrame({ centroid: 0.12 });
    const darkBeat = makeBeat({ section: makeSection("intro") });
    const darkIdx = selectCymaticModeIndex(darkFrame, darkBeat, 6);

    const brightPartials = new Float32Array(5 * PARTIAL_FLOATS);
    brightPartials[0] = 14;
    brightPartials[1] = 1.0;
    const brightFrame = makeFrame({ centroid: 0.85, partials: brightPartials });
    const dropBeat = makeBeat({ section: makeSection("drop") });
    const brightIdx = selectCymaticModeIndex(brightFrame, dropBeat, 6);

    expect(CYMATIC_MODE_BANK[darkIdx].complexity).toBeLessThan(0.25);
    expect(CYMATIC_MODE_BANK[brightIdx].complexity).toBeGreaterThan(0.75);
  });

  it("always chooses a mode distinct from currentIndex so transitions visibly morph", () => {
    const frame = makeFrame({ centroid: 0.5 });
    const beat = makeBeat({ barNumber: 4, section: makeSection("verse") });
    for (let current = 0; current < CYMATIC_MODE_BANK.length; current += 1) {
      const next = selectCymaticModeIndex(frame, beat, current);
      expect(next).not.toBe(current);
      expect(next).toBeGreaterThanOrEqual(0);
      expect(next).toBeLessThan(CYMATIC_MODE_BANK.length);
    }
  });

  it("pairs a low-order mode with a distinct higher-order mode for interference", () => {
    for (let i = 0; i < CYMATIC_MODE_BANK.length; i += 1) {
      const { low, high } = selectInterferenceModes(i);
      expect(low.complexity).toBeLessThan(high.complexity);
      expect(low.label).not.toBe(high.label);
    }
  });

  it("paces hold duration between 2 and 4 bars by musical section", () => {
    expect(holdBarsForSection(makeSection("drop"))).toBe(2);
    expect(holdBarsForSection(makeSection("buildup"))).toBe(2);
    expect(holdBarsForSection(makeSection("verse"))).toBe(3);
    expect(holdBarsForSection(null)).toBe(3);
    expect(holdBarsForSection(makeSection("intro"))).toBe(4);
    expect(holdBarsForSection(makeSection("breakdown"))).toBe(4);
    expect(holdBarsForSection(makeSection("outro"))).toBe(4);
  });
});

describe("CymaticModeController", () => {
  it("starts settled on the initial mode", () => {
    const controller = new CymaticModeController({ initialIndex: 4 });
    const state = controller.getState();
    expect(state.currentIndex).toBe(4);
    expect(state.previousIndex).toBe(4);
    expect(state.blend).toBe(1);
    expect(state.rawBlend).toBe(1);
    expect(state.transitionCount).toBe(0);
  });

  it("holds modes for 2 bars in a drop and 4 bars in a breakdown", () => {
    const controller = new CymaticModeController({ initialIndex: 4 });
    const frame = makeFrame({ centroid: 0.78 });
    const drop = makeSection("drop", 32, 64);

    // Bar 1: initializes bar tracking.
    let state = controller.update(
      0.016,
      frame,
      makeBeat({ barNumber: 1, section: drop }),
    );
    expect(state.transitionCount).toBe(0);

    // Bar 2: 1 bar held (< 2).
    state = controller.update(
      0.016,
      frame,
      makeBeat({ barNumber: 2, section: drop }),
    );
    expect(state.transitionCount).toBe(0);

    // Bar 3: 2 bars held -> triggers transition.
    state = controller.update(
      0.016,
      frame,
      makeBeat({ barNumber: 3, section: drop }),
    );
    expect(state.transitionCount).toBe(1);
    expect(state.rawBlend).toBe(0);
    expect(state.currentIndex).not.toBe(state.previousIndex);

    // Switch to breakdown section at bar 3 (section change triggers transition).
    const breakdown = makeSection("breakdown", 64, 96);
    state = controller.update(
      0.016,
      makeFrame({ centroid: 0.25 }),
      makeBeat({ barNumber: 3, section: breakdown }),
    );
    expect(state.transitionCount).toBe(2);

    // Hold for 3 bars in breakdown (bars 4, 5, 6) -> no new transition yet.
    for (const bar of [4, 5, 6]) {
      state = controller.update(
        0.016,
        makeFrame({ centroid: 0.25 }),
        makeBeat({ barNumber: bar, section: breakdown }),
      );
      expect(state.transitionCount).toBe(2);
    }

    // Bar 7 (4 bars held) -> triggers transition.
    state = controller.update(
      0.016,
      makeFrame({ centroid: 0.25 }),
      makeBeat({ barNumber: 7, section: breakdown }),
    );
    expect(state.transitionCount).toBe(3);
  });

  it("crossfades smoothly over ~0.8s with smoothstep easing", () => {
    const controller = new CymaticModeController({
      initialIndex: 2,
      crossfadeDurationSec: DEFAULT_MODE_CROSSFADE_SEC,
    });
    const frame = makeFrame({ centroid: 0.8 });
    const drop = makeSection("drop");

    controller.update(0.016, frame, makeBeat({ barNumber: 1, section: drop }));
    let state = controller.update(
      0.016,
      frame,
      makeBeat({ barNumber: 3, section: drop }),
    );
    expect(state.transitionCount).toBe(1);
    expect(state.rawBlend).toBe(0);
    expect(state.blend).toBe(0);

    // Advance 0.2s (25% of 0.8s): smoothstep(0.25) = 0.15625.
    state = controller.update(
      0.2,
      frame,
      makeBeat({ barNumber: 3, section: drop }),
    );
    expect(state.rawBlend).toBeCloseTo(0.25, 5);
    expect(state.blend).toBeCloseTo(smoothstep01(0.25), 5);

    // Advance another 0.2s (50%): smoothstep(0.5) = 0.5.
    state = controller.update(
      0.2,
      frame,
      makeBeat({ barNumber: 3, section: drop }),
    );
    expect(state.rawBlend).toBeCloseTo(0.5, 5);
    expect(state.blend).toBeCloseTo(0.5, 5);

    // Finish the remaining 0.4s in two 0.2s steps.
    controller.update(0.2, frame, makeBeat({ barNumber: 3, section: drop }));
    state = controller.update(
      0.2,
      frame,
      makeBeat({ barNumber: 3, section: drop }),
    );
    expect(state.rawBlend).toBe(1);
    expect(state.blend).toBe(1);
  });

  it("uses the fallback timer when barNumber is not advancing", () => {
    const controller = new CymaticModeController({
      initialIndex: 1,
      fallbackHoldSec: DEFAULT_FALLBACK_HOLD_SEC,
    });
    const frame = makeFrame({ centroid: 0.6 });
    const staticBeat = makeBeat({ barNumber: 1, section: null });

    // First frame initializes lastBarNumber.
    controller.update(0.1, frame, staticBeat);

    // Advance 4.8s in 0.2s steps -> still holding.
    let state = controller.getState();
    for (let i = 0; i < 24; i += 1) {
      state = controller.update(0.2, frame, staticBeat);
    }
    expect(state.transitionCount).toBe(0);

    // One more 0.25s step crosses 5.0s -> triggers transition.
    state = controller.update(0.25, frame, staticBeat);
    expect(state.transitionCount).toBe(1);
    expect(state.currentIndex).not.toBe(1);
  });

  it("freezes transitions when paused while completing any in-progress crossfade", () => {
    const controller = new CymaticModeController({ initialIndex: 3 });
    const playingFrame = makeFrame({ playing: true, centroid: 0.85 });
    const pausedFrame = makeFrame({ playing: false, centroid: 0.85 });
    const drop = makeSection("drop");

    controller.update(
      0.016,
      playingFrame,
      makeBeat({ barNumber: 1, section: drop }),
    );
    let state = controller.update(
      0.016,
      playingFrame,
      makeBeat({ barNumber: 3, section: drop }),
    );
    expect(state.transitionCount).toBe(1);
    expect(state.rawBlend).toBe(0);

    // Pause playback and advance 6 seconds: crossfade settles to 1, no new transitions.
    for (let i = 0; i < 30; i += 1) {
      state = controller.update(
        0.2,
        pausedFrame,
        makeBeat({ barNumber: 3, section: drop }),
      );
    }
    expect(state.blend).toBe(1);
    expect(state.transitionCount).toBe(1);
  });

  it("handles backward scrubbing and reset cleanly", () => {
    const controller = new CymaticModeController({ initialIndex: 2 });
    const frame = makeFrame({ centroid: 0.5 });
    const verse = makeSection("verse");

    controller.update(
      0.016,
      frame,
      makeBeat({ barNumber: 10, section: verse }),
    );
    controller.update(
      0.016,
      frame,
      makeBeat({ barNumber: 12, section: verse }),
    );
    // Scrub back to bar 2 -> resets bar hold counter without spurious transition.
    const afterScrub = controller.update(
      0.016,
      frame,
      makeBeat({ barNumber: 2, section: verse }),
    );
    expect(afterScrub.transitionCount).toBe(0);

    // 3 bars later (bar 5) -> transitions cleanly.
    const afterHold = controller.update(
      0.016,
      frame,
      makeBeat({ barNumber: 5, section: verse }),
    );
    expect(afterHold.transitionCount).toBe(1);

    controller.reset(0);
    const resetState = controller.getState();
    expect(resetState.currentIndex).toBe(0);
    expect(resetState.previousIndex).toBe(0);
    expect(resetState.blend).toBe(1);
    expect(resetState.transitionCount).toBe(0);
  });
});
