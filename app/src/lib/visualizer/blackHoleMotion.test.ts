import { Vector3 } from "three";
import { describe, expect, it } from "vitest";
import { BlackHoleMotion } from "./blackHoleMotion";
import { createEmptyFrame } from "./frame";
import { AudioLevelTracker } from "./loudness";
import { MusicEvents } from "./musicEvents";

const DT = 1 / 60;
const LOOKS = [
  new Vector3(1, 0, 0),
  new Vector3(0, 1, 0),
  new Vector3(0, 0.5, 0.5),
  new Vector3(0, 0, 1),
];

function setUp(random = () => 0.5) {
  const motion = new BlackHoleMotion(random);
  const events = new MusicEvents();
  const levels = new AudioLevelTracker();
  const { waveform } = createEmptyFrame();
  const step = (count = 1, looks = LOOKS[0]) => {
    for (let i = 0; i < count; i += 1) {
      motion.update(DT, events, levels, waveform, looks);
    }
  };
  return { motion, events, levels, step };
}

describe("BlackHoleMotion", () => {
  it("sends each kick across the disk as its own wave, then lets it go", () => {
    const { motion, events, step } = setUp();
    events.kickHit = true;
    events.kick.strength = 1;
    step();
    events.kickHit = false;
    const start = motion.waves[0].x;
    expect(motion.waves[1].y).toBe(0);
    step(5);
    expect(motion.waves[0].y).toBeGreaterThan(0.75);
    step(25);
    expect(motion.waves[0].x).toBeGreaterThan(start + 8);
    step(90);
    expect(motion.waves[0].y).toBe(0);
  });

  it("keeps rings apart: equal speed, and quick double kicks share one", () => {
    const { motion, events, step } = setUp();
    const kick = (strength: number) => {
      events.kickHit = true;
      events.kick.strength = strength;
      step();
      events.kickHit = false;
    };
    kick(0.5);
    step(6);
    kick(1);
    expect(motion.waves[1].y).toBe(0);
    step(18);
    kick(1);
    const gap = motion.waves[0].x - motion.waves[2].x;
    expect(gap).toBeGreaterThan(5);
    step(24);
    expect(motion.waves[0].x - motion.waves[2].x).toBeCloseTo(gap, 5);
  });

  it("carries the bass outward only, even while its note jumps", () => {
    const { motion, events, levels, step } = setUp();
    events.drive = 1;
    levels.bass = 1;
    events.bassPitch = 0;
    step(120);
    let before = Array.from(motion.rings);
    for (let i = 0; i < 60; i += 1) {
      events.bassPitch = i % 12 < 6 ? 1 : 0;
      levels.bass = i % 20 < 10 ? 1 : 0.3;
      step();
      // Everything seen now is what was nearer the hole a frame ago.
      const cells = (18 / 60 / 20) * 127;
      for (let cell = 4; cell < 127; cell += 1) {
        const from = cell - cells;
        const low = Math.floor(from);
        const old = (k: number) => before[k * 2 + 1];
        const moved = old(low) + (old(low + 1) - old(low)) * (from - low);
        expect(Math.abs(motion.rings[cell * 2 + 1] - moved)).toBeLessThan(0.06);
      }
      before = Array.from(motion.rings);
    }
  });

  it("answers claps with flares and downbeats with the jets", () => {
    const { motion, events, step } = setUp();
    events.snareHit = true;
    events.snare.strength = 1;
    step();
    events.snareHit = false;
    step(6);
    expect(motion.flares.filter(({ z }) => z > 0.5)).toHaveLength(1);
    expect(motion.waves.every(({ y }) => y === 0)).toBe(true);
    expect(motion.jet).toBe(0);
    events.downbeat = true;
    step();
    events.downbeat = false;
    expect(motion.jetAge).toBe(0);
    step(8);
    expect(motion.jet).toBeGreaterThan(0.3);
    step(120);
    expect(motion.jet).toBeLessThan(0.05);
    expect(motion.flares.every(({ z }) => z === 0)).toBe(true);
  });

  it("swells every hit in and fades it out over several frames", () => {
    const { motion, events, step } = setUp();
    events.drive = 1;
    events.kickHit = events.snareHit = events.hatHit = events.downbeat = true;
    events.kick.strength = events.snare.strength = events.hat.strength = 1;
    step();
    events.kickHit = events.snareHit = events.hatHit = events.downbeat = false;
    const light = () => [
      motion.waves[0].y,
      motion.flares[0].z,
      motion.glints[0].y,
      motion.jet,
    ];
    let last = light();
    for (const value of last) expect(value).toBeLessThan(0.3);
    for (let i = 0; i < 120; i += 1) {
      step();
      const now = light();
      now.forEach((value, k) =>
        expect(Math.abs(value - last[k])).toBeLessThan(0.4),
      );
      last = now;
    }
  });

  it("drains the disk through a build and floods it on the drop", () => {
    const calm = setUp();
    const tense = setUp();
    tense.events.tension = 1;
    calm.step(180);
    tense.step(180);
    expect(tense.motion.drain).toBeGreaterThan(0.95);
    expect(tense.motion.infall).toBeGreaterThan(calm.motion.infall * 5);
    expect(tense.motion.zoom).toBeGreaterThan(calm.motion.zoom + 0.25);

    const { motion, events, step } = tense;
    events.tension = 0;
    events.drop = 1;
    events.dropAge = 0;
    events.dropStrength = 1;
    step();
    events.drop = 0;
    for (let i = 0; i < 40; i += 1) {
      events.dropAge += DT;
      step();
    }
    expect(motion.drain).toBeLessThan(0.05);
    expect(motion.drop.y).toBe(1);
  });

  it("never twitches: hits and drops only ever glide the camera", () => {
    const { motion, events, step } = setUp(() => 0.95);
    step(60);
    events.kickHit = events.snareHit = true;
    events.kick.strength = events.snare.strength = 1;
    events.drop = events.dropStrength = 1;
    events.dropAge = 0;
    const before = motion.axis.clone();
    for (let i = 0; i < 240; i += 1) {
      const zoom = motion.zoom;
      step();
      events.kickHit = events.snareHit = false;
      events.drop = 0;
      events.dropAge += DT;
      expect(motion.axis.distanceTo(before)).toBeLessThan(0.003);
      expect(Math.abs(motion.zoom - zoom)).toBeLessThan(0.02);
      before.copy(motion.axis);
    }
  });

  it("keeps the camera above the disk in every look", () => {
    const { motion, step } = setUp(() => 0);
    motion.reseed();
    for (const looks of LOOKS) {
      for (let i = 0; i < 40; i += 1) {
        step(15, looks);
        expect(motion.axis.length()).toBeCloseTo(1, 5);
        expect(motion.axis.z).toBeGreaterThan(0.04);
      }
    }
  });
});
