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
  return { motion, events, step };
}

describe("BlackHoleMotion", () => {
  it("sends each kick across the disk as its own wave, then lets it go", () => {
    const { motion, events, step } = setUp();
    events.kickHit = true;
    events.kick.strength = 1;
    step();
    events.kickHit = false;
    const start = motion.waves[0].x;
    expect(motion.waves[0].y).toBeGreaterThan(0.9);
    expect(motion.waves[1].y).toBe(0);
    step(30);
    expect(motion.waves[0].x).toBeGreaterThan(start + 8);
    step(90);
    expect(motion.waves[0].y).toBe(0);
  });

  it("answers claps with flares and downbeats with the jets", () => {
    const { motion, events, step } = setUp();
    events.snareHit = true;
    events.snare.strength = 1;
    step();
    events.snareHit = false;
    expect(motion.flares.filter(({ z }) => z > 0.5)).toHaveLength(1);
    expect(motion.waves.every(({ y }) => y === 0)).toBe(true);
    expect(motion.jet).toBe(0);
    events.downbeat = true;
    step();
    events.downbeat = false;
    expect(motion.jet).toBeGreaterThan(0.4);
    expect(motion.jetAge).toBe(0);
    step(120);
    expect(motion.jet).toBeLessThan(0.05);
    expect(motion.flares.every(({ z }) => z === 0)).toBe(true);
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
    for (let i = 0; i < 20; i += 1) {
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
