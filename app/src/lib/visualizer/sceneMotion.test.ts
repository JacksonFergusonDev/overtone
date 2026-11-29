import { describe, expect, it } from "vitest";
import { createEmptyFrame, evaluateBeatState } from "./frame";
import { SceneVariations, TunnelImpact } from "./sceneMotion";

describe("tunnel impacts", () => {
  it("separates bass attacks at 174 BPM, including off-grid double kicks", () => {
    const impact = new TunnelImpact();
    const frame = createEmptyFrame();
    frame.playing = true;
    const dt = 1 / 120;
    const spacing = 60 / 174 / 2;
    const hits: number[] = [];
    for (let i = 0; i < 120; i += 1) {
      const time = i * dt;
      const pulse = Math.exp(-25 * (time % spacing));
      frame.subBass = 0.15 + 0.35 * pulse;
      frame.bass = pulse * 0.15;
      impact.update(dt, frame, 0);
      if (impact.age === 0) hits.push(time);
    }
    expect(hits).toHaveLength(6);
    for (let i = 0; i < hits.length; i += 1) {
      expect(Math.abs(hits[i] - spacing * i)).toBeLessThan(dt);
    }
  });

  it("ignores high-frequency attacks with no bass", () => {
    const impact = new TunnelImpact();
    const frame = createEmptyFrame();
    frame.playing = true;
    frame.onsetFlux = 1;
    frame.highs = 1;
    impact.update(0.02, frame, 1);
    expect(impact.strength).toBe(0);
  });
});

describe("scene variations", () => {
  const noBeat = evaluateBeatState(undefined, 0);

  it("crossfades and wraps through all three looks without beat analysis", () => {
    const motion = new SceneVariations();
    for (const expected of [1, 2, 0]) {
      for (let tick = 0; tick < 171; tick += 1)
        motion.update(0.1, false, noBeat);
      expect(motion.current).not.toBe(expected);
      expect(motion.next).toBe(expected);
      expect(motion.blend).toBeGreaterThan(0);
      motion.update(2.2, false, noBeat);
      expect(motion.current).toBe(expected);
      expect(motion.blend).toBe(0);
    }
  });
});
