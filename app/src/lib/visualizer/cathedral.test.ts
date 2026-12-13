import { describe, expect, it } from "vitest";
import { CathedralState } from "./cathedral";
import type { LiveBeatState } from "./frame";
import type { AudioLevels } from "./loudness";

function levels(overrides: Partial<AudioLevels> = {}): AudioLevels {
  return {
    loudness: 0,
    bass: 0,
    subBass: 0,
    lowMids: 0,
    mids: 0,
    highs: 0,
    kick: 0,
    hiHat: 0,
    brightness: 0,
    onset: 0,
    ...overrides,
  };
}

function beatState(beatPulse = 0): LiveBeatState {
  return {
    barNumber: 1,
    beatInBar: 1,
    barPhase: null,
    barSeconds: null,
    beatPulse,
    downbeatPulse: 0,
    section: null,
  };
}

describe("CathedralState", () => {
  it("advances beat index on musical transients with a 200 ms refractory window", () => {
    const state = new CathedralState();
    const quiet = levels({ bass: 0.1, mids: 0.1, highs: 0.1 });
    const hit = levels({ bass: 0.95, kick: 0.9, highs: 0.4 });

    const initial = state.update(1 / 60, quiet, beatState(0), true);
    const startIndex = initial.index;

    // A strong hit after warmup triggers a beat.
    let afterHit = state.update(0.05, hit, beatState(1), true);
    expect(afterHit.index).toBe((startIndex + 1) % 64);

    // A second hit within 200 ms does not double-trigger.
    afterHit = state.update(0.05, hit, beatState(1), true);
    expect(afterHit.index).toBe((startIndex + 1) % 64);

    // After letting peak decay past 200 ms, another hit advances the index.
    for (let i = 0; i < 6; i += 1) {
      state.update(0.05, quiet, beatState(0), true);
    }
    const nextHit = state.update(0.05, hit, beatState(1), true);
    expect(nextHit.index).toBe((startIndex + 2) % 64);
  });

  it("keeps finite bounded orb diameter and drifts smoothly while paused", () => {
    const state = new CathedralState();
    const silent = levels();
    const first = state.update(0.05, silent, beatState(0), false);
    const second = state.update(0.05, silent, beatState(0), false);

    expect(second.movX).toBeGreaterThan(first.movX);
    expect(second.dia).toBeGreaterThan(0.02);
    expect(second.dia).toBeLessThan(0.35);
    expect(Number.isFinite(second.silhouette)).toBe(true);
    expect(Number.isFinite(second.wallSweep)).toBe(true);
  });

  it("boosts orb diameter on kicks and resets cleanly", () => {
    const state = new CathedralState();
    const calm = state.update(0.016, levels(), beatState(0), true);
    const kick = state.update(
      0.016,
      levels({ bass: 0.9, kick: 1 }),
      beatState(1),
      true,
    );
    expect(kick.dia).toBeGreaterThan(calm.dia);

    state.reset();
    const afterReset = state.update(0.016, levels(), beatState(0), true);
    expect(afterReset.movX).toBeCloseTo(calm.movX, 5);
  });
});
