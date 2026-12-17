import { describe, expect, it } from "vitest";
import { createEmptyFrame } from "./frame";
import {
  FRACTAL_LOOKS,
  FractalMotion,
  FractalShape,
  MORPH_SECONDS,
  RIPPLE_END,
  RIPPLE_START,
} from "./fractalMotion";
import { AudioLevelTracker } from "./loudness";
import { MusicEvents } from "./musicEvents";

const DT = 1 / 60;

function setUp(random = () => 0.5) {
  const motion = new FractalMotion(random);
  const events = new MusicEvents();
  const levels = new AudioLevelTracker();
  const { waveform } = createEmptyFrame();
  let look = 0;
  const step = (count = 1, next = look) => {
    look = next;
    for (let i = 0; i < count; i += 1) {
      motion.update(DT, events, levels, waveform, look);
    }
  };
  return { motion, events, levels, step };
}

/** Every number the shader reads for the shape, in one list. */
function numbers(shape: FractalShape): number[] {
  return [
    ...shape.round.toArray(),
    ...shape.angular.toArray(),
    ...shape.turn.toArray(),
    ...shape.base.toArray(),
    ...shape.accent.toArray(),
    shape.tiling,
    shape.falloff,
    shape.fold,
    shape.spiral,
    shape.frequency,
  ];
}

describe("FractalMotion", () => {
  it("sends each kick out through the rings as its own ripple, gone before the edge", () => {
    const { motion, events, step } = setUp();
    events.kickHit = true;
    events.kick.strength = 1;
    step();
    events.kickHit = false;
    expect(motion.ripples[0].x).toBeCloseTo(RIPPLE_START, 1);
    expect(motion.ripples[0].y).toBeGreaterThan(0.9);
    expect(motion.ripples[1].y).toBe(0);
    let last = motion.ripples[0].x;
    for (let i = 0; i < 90; i += 1) {
      step();
      const { x: radius, y: strength } = motion.ripples[0];
      expect(radius).toBeGreaterThan(last);
      if (radius >= RIPPLE_END) expect(strength).toBe(0);
      last = radius;
    }
    expect(last).toBeGreaterThan(RIPPLE_END);
  });

  it("answers claps with one flare and hats with glints, and lets both go", () => {
    const { motion, events, step } = setUp(() => 0.3);
    events.snareHit = true;
    events.snare.strength = 1;
    step();
    events.snareHit = false;
    expect(motion.flares.filter(({ z }) => z > 0.5)).toHaveLength(1);
    expect(motion.ripples.every(({ y }) => y === 0)).toBe(true);
    events.hatHit = true;
    events.hat.strength = 1;
    step();
    events.hatHit = false;
    expect(motion.hits.glints.some(({ y }) => y > 0.5)).toBe(true);
    step(90);
    expect(motion.flares.every(({ z }) => z === 0)).toBe(true);
    expect(motion.hits.glints.every(({ y }) => y === 0)).toBe(true);
  });

  it("closes a ring in on each downbeat without touching the rest", () => {
    const { motion, events, step } = setUp();
    step(30);
    const { phase, scale } = motion;
    events.downbeat = true;
    events.drive = 1;
    step();
    events.downbeat = false;
    expect(motion.ring.x).toBe(0);
    expect(motion.ring.y).toBeGreaterThan(0.9);
    expect(motion.scale).toBeCloseTo(scale, 2);
    expect(motion.phase - phase).toBeLessThan(0.05);
    step(120);
    expect(motion.ring.y).toBeLessThan(0.05);
  });

  it("swells with the bass for as long as it holds", () => {
    const { motion, levels, step } = setUp();
    levels.bass = 1;
    step(60);
    const held = motion.swell;
    expect(held).toBeGreaterThan(0.25);
    step(60);
    expect(motion.swell).toBeCloseTo(held, 2);
    expect(motion.scale).toBeGreaterThan(1);
    levels.bass = 0;
    step(60);
    expect(motion.swell).toBeLessThan(0.05);
  });

  it("never pumps the whole picture on the beat", () => {
    const { motion, events, levels, step } = setUp();
    levels.loudness = 0.7;
    events.drive = 1;
    step(120);
    const glow = motion.glow;
    for (let i = 0; i < 120; i += 1) {
      events.kickHit = i % 30 === 0;
      events.kick.strength = 1;
      events.downbeat = i % 60 === 0;
      step();
      expect(Math.abs(motion.glow - glow)).toBeLessThan(0.01);
    }
  });

  it("tightens and slows the rings through a build and releases them on the drop", () => {
    const calm = setUp();
    const tense = setUp();
    calm.events.drive = tense.events.drive = 1;
    tense.events.tension = 1;
    calm.step(180);
    tense.step(180);
    expect(tense.motion.drain).toBeGreaterThan(0.95);
    expect(tense.motion.scale).toBeLessThan(calm.motion.scale - 0.15);
    const flow = (run: ReturnType<typeof setUp>) => {
      const before = run.motion.phase;
      run.step(60);
      return run.motion.phase - before;
    };
    const calmFlow = flow(calm);
    expect(flow(tense)).toBeLessThan(calmFlow * 0.4);

    const { motion, events, step } = tense;
    events.tension = 0;
    events.drop = 1;
    events.dropAge = 0;
    events.dropStrength = 1;
    step();
    events.drop = 0;
    const before = motion.phase;
    for (let i = 0; i < 30; i += 1) {
      events.dropAge += DT;
      step();
    }
    expect(motion.drain).toBeLessThan(0.05);
    expect(motion.phase - before).toBeGreaterThan(calmFlow);
  });

  it("stays quiet in quiet passages", () => {
    const loud = setUp();
    const quiet = setUp();
    loud.events.drive = 1;
    loud.levels.loudness = 0.9;
    quiet.levels.loudness = 0.1;
    loud.step(120);
    quiet.step(120);
    expect(quiet.motion.glow).toBeLessThan(loud.motion.glow * 0.5);
  });

  it("bends each look into the next, one set of shapes all the way", () => {
    const { motion, step } = setUp();
    const frames = Math.ceil(MORPH_SECONDS / DT) + 2;
    for (let next = 1; next <= FRACTAL_LOOKS.length; next += 1) {
      const look = next % FRACTAL_LOOKS.length;
      let previous = numbers(motion.shape);
      for (let i = 0; i < frames; i += 1) {
        step(1, look);
        const now = numbers(motion.shape);
        // No parameter ever steps: the pattern is one picture that moves.
        now.forEach((value, k) => {
          expect(Math.abs(value - previous[k])).toBeLessThan(0.06);
        });
        previous = now;
      }
      const target = numbers(new FractalShape().set(FRACTAL_LOOKS[look]));
      numbers(motion.shape).forEach((value, k) => {
        expect(value).toBeCloseTo(target[k], 5);
      });
    }
  });

  it("keeps a changing palette as vivid as its ends", () => {
    const { motion, step } = setUp();
    const chroma = () => {
      const { r, g, b } = motion.shape.base;
      return Math.max(r, g, b) - Math.min(r, g, b);
    };
    step(1, 2);
    for (let i = 0; i < 180; i += 1) {
      step(1, 2);
      expect(chroma()).toBeGreaterThan(0.45);
    }
  });

  it("gives every look its own color and accent", () => {
    for (const look of FRACTAL_LOOKS) {
      expect(look.base).not.toEqual(look.accent);
    }
    const pairs = new Set(FRACTAL_LOOKS.map((l) => `${l.base}|${l.accent}`));
    expect(pairs.size).toBe(FRACTAL_LOOKS.length);
  });

  it("never twitches: hits, drops, and new variations only glide the view", () => {
    const { motion, events, step } = setUp(() => 0.95);
    step(60);
    events.kickHit = events.snareHit = events.downbeat = true;
    events.kick.strength = events.snare.strength = 1;
    events.drop = events.dropStrength = 1;
    events.dropAge = 0;
    motion.reseed();
    for (let i = 0; i < 240; i += 1) {
      const { angle, scale } = motion;
      step();
      events.kickHit = events.snareHit = events.downbeat = false;
      events.drop = 0;
      events.dropAge += DT;
      expect(Math.abs(motion.angle - angle)).toBeLessThan(0.01);
      expect(Math.abs(motion.scale - scale)).toBeLessThan(0.02);
    }
  });
});
