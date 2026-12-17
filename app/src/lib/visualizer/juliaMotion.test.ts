import { describe, expect, it } from "vitest";
import { createEmptyFrame } from "./frame";
import {
  depth,
  escapes,
  JULIA_LOOKS,
  JuliaMotion,
  juliaParameter,
  koenigsSeries,
  MAX_RADIUS,
  threadPoint,
  WAVE_START,
} from "./juliaMotion";
import { AudioLevelTracker } from "./loudness";
import { MusicEvents } from "./musicEvents";

const DT = 1 / 60;

function setUp(random = () => 0.5) {
  const motion = new JuliaMotion(random);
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

/** Whether c lies in the main cardioid, where the Julia set is one curve. */
function inCardioid(c: { x: number; y: number }): boolean {
  // The fixed point attracts when |1 - sqrt(1 - 4c)| < 1.
  const re = 1 - 4 * c.x;
  const im = -4 * c.y;
  const size = Math.hypot(re, im);
  const root = {
    x: Math.sqrt((size + re) / 2),
    y: Math.sign(im) * Math.sqrt((size - re) / 2),
  };
  return Math.hypot(1 - root.x, root.y) < 1;
}

/** Which of escaping and staying occur within a hair of a point. */
function aroundThread(
  spot: { x: number; y: number },
  c: { x: number; y: number },
): boolean[] {
  const seen = new Set<boolean>();
  for (let i = 0; i < 16; i += 1) {
    const a = (i / 16) * Math.PI * 2;
    seen.add(
      escapes(
        { x: spot.x + Math.cos(a) * 0.002, y: spot.y + Math.sin(a) * 0.002 },
        c,
      ),
    );
  }
  return [true, false].filter((kind) => seen.has(kind));
}

describe("julia geometry", () => {
  it("gives each look an attracting heart with the chosen multiplier", () => {
    for (const look of JULIA_LOOKS) {
      const { c, mu } = juliaParameter(look.turn, look.radius);
      expect(inCardioid(c)).toBe(true);
      // The heart, mu / 2, is fixed by z^2 + c.
      const heart = { x: mu.x / 2, y: mu.y / 2 };
      expect(heart.x * heart.x - heart.y * heart.y + c.x).toBeCloseTo(heart.x);
      expect(2 * heart.x * heart.y + c.y).toBeCloseTo(heart.y);
      expect(escapes(heart, c)).toBe(false);
    }
  });

  it("finds points on the thread, between the body and the dark", () => {
    const { c, mu } = juliaParameter(1 / 3, 0.972);
    for (let i = 0; i < 8; i += 1) {
      const spot = threadPoint((i / 8) * Math.PI * 2, c, mu);
      expect(aroundThread(spot, c)).toEqual([true, false]);
    }
  });

  it("maps one orbit step to a multiplication by mu near the heart", () => {
    const { mu } = juliaParameter(0.15, 0.972);
    const series = koenigsSeries(mu);
    const phi = (w: { x: number; y: number }) => {
      let x = w.x;
      let y = w.y;
      let px = w.x;
      let py = w.y;
      for (let i = 0; i < series.length / 2; i += 1) {
        const nx = px * w.x - py * w.y;
        py = px * w.y + py * w.x;
        px = nx;
        x += series[i * 2] * px - series[i * 2 + 1] * py;
        y += series[i * 2] * py + series[i * 2 + 1] * px;
      }
      return { x, y };
    };
    const w = { x: 0.08, y: -0.05 };
    // One step from the heart: w -> mu w + w^2.
    const next = {
      x: mu.x * w.x - mu.y * w.y + w.x * w.x - w.y * w.y,
      y: mu.x * w.y + mu.y * w.x + 2 * w.x * w.y,
    };
    const here = phi(w);
    const there = phi(next);
    expect(there.x).toBeCloseTo(mu.x * here.x - mu.y * here.y, 5);
    expect(there.y).toBeCloseTo(mu.x * here.y + mu.y * here.x, 5);
  });

  it("measures depth smoothly, deeper toward the heart", () => {
    const { c, mu } = juliaParameter(1 / 3, 0.972);
    const series = koenigsSeries(mu);
    const heart = { x: mu.x / 2, y: mu.y / 2 };
    const at = (t: number) =>
      depth({ x: heart.x + t, y: heart.y }, c, mu, series);
    let last = -Infinity;
    for (let t = 0.02; t < 0.3; t += 0.01) {
      const here = at(t)!;
      expect(here).toBeGreaterThan(last);
      // Crossing from one more step to settle to one fewer leaves no seam.
      if (last > -Infinity) expect(here - last).toBeLessThan(0.6);
      last = here;
    }
    expect(depth({ x: 3, y: 0 }, c, mu, series)).toBeNull();
  });
});

describe("JuliaMotion", () => {
  it("sends each kick out from the hearts as its own wave, then lets it go", () => {
    const { motion, events, step } = setUp();
    events.kickHit = true;
    events.kick.strength = 1;
    step();
    events.kickHit = false;
    expect(motion.waves[0].x).toBeCloseTo(WAVE_START, 0);
    expect(motion.waves[0].y).toBeGreaterThan(0.9);
    expect(motion.waves[1].y).toBe(0);
    step(30);
    expect(motion.waves[0].x).toBeGreaterThan(WAVE_START + 1.5);
    step(90);
    expect(motion.waves[0].y).toBe(0);
  });

  it("answers claps with a flare on the thread and hats with glints", () => {
    const { motion, events, step } = setUp(() => 0.3);
    events.snareHit = true;
    events.snare.strength = 1;
    step();
    events.snareHit = false;
    const lit = motion.flares.filter(({ w }) => w > 0.5);
    expect(lit).toHaveLength(1);
    expect(motion.waves.every(({ y }) => y === 0)).toBe(true);
    // The spot sits on the thread: both the body and the dark are near.
    expect(aroundThread(lit[0], motion.c)).toEqual([true, false]);

    events.hatHit = true;
    events.hat.strength = 1;
    step();
    events.hatHit = false;
    expect(motion.hits.glints.some(({ y }) => y > 0.5)).toBe(true);
    step(90);
    expect(motion.flares.every(({ w }) => w === 0)).toBe(true);
    expect(motion.hits.glints.every(({ y }) => y === 0)).toBe(true);
  });

  it("closes a ring in on every downbeat and holds the bass while it lasts", () => {
    const { motion, events, levels, step } = setUp();
    events.downbeat = true;
    events.drive = 1;
    step();
    events.downbeat = false;
    expect(motion.ring.x).toBe(0);
    expect(motion.ring.y).toBeGreaterThan(0.9);
    step(120);
    expect(motion.ring.y).toBeLessThan(0.1);

    levels.bass = 1;
    step(60);
    const held = motion.swell;
    expect(held).toBeGreaterThan(0.9);
    step(60);
    expect(motion.swell).toBeCloseTo(held, 2);
    levels.bass = 0;
    step(60);
    expect(motion.swell).toBeLessThan(0.05);
  });

  it("carries the bass ripples outward only, even while the note changes", () => {
    const { motion, events, levels, step } = setUp();
    levels.bass = 1;
    let turned = 0;
    for (let i = 0; i < 120; i += 1) {
      events.bassPitch = i % 20 < 10 ? 1 : 0;
      const before = motion.bassPhase;
      step();
      const moved = (motion.bassPhase - before + Math.PI * 2) % (Math.PI * 2);
      expect(moved).toBeGreaterThan(0);
      expect(moved).toBeLessThan(1);
      turned += moved;
    }
    expect(turned).toBeGreaterThan(2 * Math.PI * 2);
  });

  it("pulls the folds and the light in through a build and lets go on the drop", () => {
    const calm = setUp();
    const tense = setUp();
    tense.events.tension = 1;
    calm.step(180);
    tense.step(180);
    const size = (v: { x: number; y: number }) => Math.hypot(v.x, v.y);
    expect(tense.motion.drain).toBeGreaterThan(0.95);
    expect(size(tense.motion.mu)).toBeLessThan(size(calm.motion.mu) - 0.1);
    expect(tense.motion.zoom).toBeGreaterThan(calm.motion.zoom + 0.1);

    const { motion, events, step } = tense;
    events.tension = 0;
    events.drop = 1;
    events.dropAge = 0;
    events.dropStrength = 1;
    step();
    events.drop = 0;
    for (let i = 0; i < 20; i += 1) {
      events.dropAge += DT;
      step();
    }
    expect(motion.drain).toBeLessThan(0.05);
    expect(motion.drop.y).toBe(1);
    expect(size(motion.mu)).toBeGreaterThan(0.95);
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

  it("bends one look into the next, never jumping, and stays one curve", () => {
    const { motion, step } = setUp();
    step(10, 0);
    for (let look = 1; look <= JULIA_LOOKS.length; look += 1) {
      let previous = motion.c.clone();
      let moved = 0;
      for (let i = 0; i < 780; i += 1) {
        step(1, look % JULIA_LOOKS.length);
        const jump = motion.c.distanceTo(previous);
        expect(jump).toBeLessThan(0.012);
        expect(Math.hypot(motion.mu.x, motion.mu.y)).toBeLessThanOrEqual(
          MAX_RADIUS,
        );
        expect(inCardioid(motion.c)).toBe(true);
        moved += jump;
        previous = motion.c.clone();
      }
      const target = JULIA_LOOKS[look % JULIA_LOOKS.length];
      const { c } = juliaParameter(target.turn, target.radius);
      expect(motion.c.x).toBeCloseTo(c.x, 2);
      expect(motion.c.y).toBeCloseTo(c.y, 2);
      expect(moved).toBeGreaterThan(0.05);
    }
  });

  it("brings back a variation of a look, not the same picture", () => {
    const { motion, step } = setUp(() => 0.9);
    step(300, 0);
    const before = motion.c.clone();
    const span = motion.span;
    motion.reseed();
    step(300, 0);
    expect(motion.c.distanceTo(before)).toBeGreaterThan(0.001);
    expect(motion.span).not.toBeCloseTo(span, 3);
  });

  it("never twitches: hits and drops only ever glide the view", () => {
    const { motion, events, step } = setUp(() => 0.95);
    step(60);
    events.kickHit = events.snareHit = events.downbeat = true;
    events.kick.strength = events.snare.strength = 1;
    events.drop = events.dropStrength = 1;
    events.dropAge = 0;
    for (let i = 0; i < 240; i += 1) {
      const { rotation, zoom } = motion;
      step();
      events.kickHit = events.snareHit = events.downbeat = false;
      events.drop = 0;
      events.dropAge += DT;
      expect(Math.abs(motion.rotation - rotation)).toBeLessThan(0.003);
      expect(Math.abs(motion.zoom - zoom)).toBeLessThan(0.02);
    }
  });
});
