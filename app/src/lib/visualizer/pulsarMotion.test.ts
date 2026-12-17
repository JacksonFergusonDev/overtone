import { Vector3 } from "three";
import { describe, expect, it } from "vitest";
import {
  createEmptyFrame,
  evaluateBeatState,
  type LiveBeatState,
  WAVEFORM_SAMPLES,
} from "./frame";
import { AudioLevelTracker } from "./loudness";
import { MusicEvents } from "./musicEvents";
import { PulsarMotion } from "./pulsarMotion";

const DT = 1 / 60;
const LIGHTHOUSE = new Vector3(1, 0, 0);
const NO_GRID = evaluateBeatState(undefined, 0);

function beat(position: number, barSeconds: number): LiveBeatState {
  const bars = position / barSeconds;
  return {
    ...NO_GRID,
    barNumber: Math.floor(bars) + 1,
    barPhase: bars % 1,
    barSeconds,
  };
}

function setUp() {
  const motion = new PulsarMotion(() => 0.5);
  const events = new MusicEvents();
  const levels = new AudioLevelTracker();
  const frame = createEmptyFrame();
  const step = (state: LiveBeatState = NO_GRID, looks = LIGHTHOUSE) =>
    motion.update(DT, events, state, levels, frame.waveform, looks);
  return { motion, events, levels, frame, step };
}

describe("PulsarMotion", () => {
  it("gives each kick its own ring, shaped by its waveform", () => {
    const { motion, events, frame, step } = setUp();
    events.kickHit = true;
    events.kick.strength = 0.9;
    frame.waveform.fill(0.4, 0, WAVEFORM_SAMPLES / 2);
    expect(step()).toBe(true);
    const first = motion.hits.bytes.slice(0, WAVEFORM_SAMPLES);
    expect(first[10]).toBe(255);
    frame.waveform.fill(-0.4);
    step();
    events.kickHit = false;
    expect(step()).toBe(false);

    expect(motion.hits.bytes.slice(0, WAVEFORM_SAMPLES)).toEqual(first);
    expect(motion.hits.bytes[WAVEFORM_SAMPLES + 10]).toBe(0);
    expect(motion.hits.kicks[0].x).toBeCloseTo(DT * 2);
    expect(motion.hits.kicks[1].x).toBeCloseTo(DT);
    expect(motion.hits.kicks[1].z).toBe(1);
  });

  it("keeps claps and hats out of the kick rings", () => {
    const { motion, events, step } = setUp();
    events.snareHit = true;
    events.snare.strength = 1;
    step();
    events.snareHit = false;
    events.hatHit = true;
    events.hat.strength = 1;
    step();
    expect(motion.hits.snares.filter((slot) => slot.x < 1)).toHaveLength(1);
    expect(motion.hits.hats.filter((slot) => slot.x < 1)).toHaveLength(1);
    expect(motion.hits.kicks.filter((slot) => slot.x < 1)).toHaveLength(0);
  });

  it("fades rings and ejecta to nothing so the shader can skip them", () => {
    const { motion, events, levels, step } = setUp();
    levels.loudness = 1;
    events.drive = 1;
    for (let i = 0; i < 300; i += 1) step();
    events.kickHit = events.snareHit = true;
    events.kick.strength = events.snare.strength = 1;
    step();
    events.kickHit = events.snareHit = false;
    for (let i = 0; i < 4; i += 1) step();
    expect(motion.rings[0].y).toBeGreaterThan(0.75);
    expect(motion.rings[1].y).toBe(0);
    expect(motion.shards[0].z).toBeGreaterThan(0.6);
    expect(motion.quake).toBeGreaterThan(0.5);
    const radius = motion.rings[0].x;
    for (let i = 0; i < 30; i += 1) step();
    expect(motion.rings[0].x).toBeGreaterThan(radius + 0.2);
    expect(motion.shards[0].y).toBeGreaterThan(0.5);
    expect(motion.quake).toBeLessThan(0.1);
    for (let i = 0; i < 120; i += 1) step();
    expect(motion.rings[0].y).toBe(0);
    expect(motion.shards[0].z).toBe(0);
  });

  it("swells hits in over several frames, and keeps them soft when the music is quiet", () => {
    const light = (loud: boolean) => {
      const { motion, events, levels, step } = setUp();
      levels.loudness = loud ? 1 : 0.2;
      events.drive = loud ? 1 : 0;
      for (let i = 0; i < 300; i += 1) step();
      events.kickHit = events.snareHit = events.hatHit = events.downbeat = true;
      events.kick.strength = events.snare.strength = events.hat.strength = 1;
      step();
      events.kickHit =
        events.snareHit =
        events.hatHit =
        events.downbeat =
          false;
      const now = () => [
        motion.rings[0].y,
        motion.shards[0].z,
        motion.glints[0].y,
        motion.kick.y,
        motion.flare,
      ];
      let last = now();
      for (const value of last.slice(0, 3)) expect(value).toBeLessThan(0.3);
      let peak = 0;
      for (let i = 0; i < 90; i += 1) {
        step();
        const next = now();
        next.forEach((value, k) =>
          expect(Math.abs(value - last[k])).toBeLessThan(0.4),
        );
        peak = Math.max(peak, next[0]);
        last = next;
      }
      return peak;
    };
    const quiet = light(false);
    const loud = light(true);
    expect(quiet).toBeLessThan(loud * 0.5);
    expect(quiet).toBeGreaterThan(0.1);
  });

  it("turns a beam toward the viewer on every other downbeat", () => {
    const { motion, step } = setUp();
    const bar = 1.875;
    let position = 0.7;
    for (; position < bar * 8; position += DT) step(beat(position, bar));
    const facing: number[] = [];
    for (; position < bar * 12.5; position += DT) {
      step(beat(position, bar));
      facing.push(Math.abs((motion.turns * 2) % 1));
    }
    // Half a turn every two bars: the phase wraps on every other downbeat,
    // starting with the one at bar 8.
    const wraps = facing.flatMap((v, i) =>
      i > 0 && v < facing[i - 1] - 0.5 ? [i] : [],
    );
    const twoBars = (bar * 2) / DT;
    expect(wraps).toHaveLength(3);
    expect(wraps[0]).toBeLessThan(3);
    expect(Math.abs(wraps[1] - wraps[0] - twoBars)).toBeLessThan(2);
    expect(Math.abs(wraps[2] - wraps[1] - twoBars)).toBeLessThan(2);
    motion.turns = 0;
    step(beat(0, bar));
    expect(motion.magneticAxis.z).toBeGreaterThan(0.95);
  });

  it("spins faster and pushes in as tension builds", () => {
    const calm = setUp();
    const tense = setUp();
    tense.events.tension = 1;
    for (let i = 0; i < 120; i += 1) {
      calm.step(beat(i * DT, 2));
      tense.step(beat(i * DT, 2));
    }
    expect(tense.motion.turns).toBeGreaterThan(calm.motion.turns * 1.5);
    expect(tense.motion.zoom).toBeGreaterThan(calm.motion.zoom + 0.3);
    expect(tense.motion.diskTurns).toBeGreaterThan(calm.motion.diskTurns * 1.5);
    expect(tense.motion.infall).toBeGreaterThan(calm.motion.infall * 3);
  });

  it("spins slowly, and at most three times as fast in a build", () => {
    const bar = 1.875;
    for (const tension of [0, 1]) {
      const { motion, events, step } = setUp();
      events.tension = tension;
      for (let i = 0; i < 600; i += 1) step(beat(i * DT, bar));
      const before = motion.turns;
      for (let i = 0; i < 60; i += 1) step(beat((600 + i) * DT, bar));
      const perSecond = motion.turns - before;
      expect(perSecond).toBeLessThan((tension ? 3.05 : 1.05) * (0.25 / bar));
    }
  });

  it("throws the camera back on a drop and picks a new angle", () => {
    const { motion, events, step } = setUp();
    const angled = new PulsarMotion(() => 0.9);
    for (let i = 0; i < 60; i += 1) step();
    events.drop = 1;
    events.dropAge = 0;
    events.dropStrength = 1;
    step();
    events.drop = 0;
    for (let i = 0; i < 20; i += 1) {
      events.dropAge += DT;
      step();
    }
    expect(motion.zoom).toBeLessThan(0.85);
    expect(motion.drop.y).toBe(1);

    const before = angled.spinAxis.clone();
    angled.reseed();
    for (let i = 0; i < 240; i += 1) {
      angled.update(
        DT,
        new MusicEvents(),
        NO_GRID,
        new AudioLevelTracker(),
        createEmptyFrame().waveform,
        LIGHTHOUSE,
      );
    }
    expect(angled.spinAxis.distanceTo(before)).toBeGreaterThan(0.2);
  });

  it("keeps its axes unit length and its disk visible in every look", () => {
    const { motion, step } = setUp();
    motion.reseed();
    for (const looks of [
      new Vector3(1, 0, 0),
      new Vector3(0, 1, 0),
      new Vector3(0, 0.5, 0.5),
      new Vector3(0, 0, 1),
    ]) {
      for (let i = 0; i < 600; i += 1) step(NO_GRID, looks);
      for (const axis of [motion.spinAxis, motion.magneticAxis]) {
        expect(axis.length()).toBeCloseTo(1, 5);
      }
      expect(motion.spinAxis.z).toBeGreaterThan(0.3);
    }
  });
});
