import { describe, expect, it } from "vitest";
import {
  FRACTAL_LOOKS,
  FRACTAL_LOOK_SPECS,
  FractalMotion,
} from "./fractalMotion";
import {
  createEmptyFrame,
  evaluateBeatState,
  type LiveBeatState,
} from "./frame";
import { AudioLevelTracker } from "./loudness";
import { MusicEvents } from "./musicEvents";
import type { MusicState } from "./musicMap";

const DT = 1 / 60;
const NO_GRID = evaluateBeatState(undefined, 0);

function setUp(random = () => 0.5) {
  const motion = new FractalMotion(random);
  const events = new MusicEvents();
  const levels = new AudioLevelTracker();
  const frame = createEmptyFrame();
  frame.playing = true;
  let music: MusicState | null = null;

  const step = (
    count = 1,
    opts?: {
      beat?: LiveBeatState;
      music?: MusicState | null;
      currentLook?: number;
      nextLook?: number;
      lookBlend?: number;
    },
  ) => {
    const beat = opts?.beat ?? NO_GRID;
    const m = opts?.music !== undefined ? opts.music : music;
    const currentLook = opts?.currentLook ?? 0;
    const nextLook = opts?.nextLook ?? currentLook;
    const lookBlend = opts?.lookBlend ?? 0;
    let stored = false;
    for (let i = 0; i < count; i += 1) {
      stored =
        motion.update(
          DT,
          events,
          beat,
          levels,
          frame,
          m,
          currentLook,
          nextLook,
          lookBlend,
        ) || stored;
    }
    return stored;
  };

  return {
    motion,
    events,
    levels,
    frame,
    setMusic: (m: MusicState | null) => {
      music = m;
    },
    step,
  };
}

describe("FractalMotion", () => {
  it("propagates kick shockwaves outward and decays them cleanly to zero", () => {
    const { motion, events, step } = setUp();
    events.kickHit = true;
    events.kick.strength = 0.95;
    expect(step()).toBe(true);
    events.kickHit = false;

    const startRadius = motion.shocks[0].x;
    expect(motion.shocks[0].y).toBeGreaterThan(0.85);
    expect(motion.shocks[1].y).toBe(0);

    step(25);
    expect(motion.shocks[0].x).toBeGreaterThan(startRadius + 0.8);
    expect(motion.shocks[0].y).toBeGreaterThan(0.1);

    // After 1.5s the shockwave fades completely so the shader can skip it
    step(75);
    expect(motion.shocks[0].y).toBe(0);
  });

  it("merges very rapid double kicks and keeps snares/hats out of kick shocks", () => {
    const { motion, events, step } = setUp();
    events.kickHit = true;
    events.kick.strength = 0.7;
    step();
    events.kickHit = false;
    step(3); // 50ms later, below SHOCK_GAP
    events.kickHit = true;
    events.kick.strength = 1;
    step();
    events.kickHit = false;
    expect(motion.shocks[1].y).toBe(0);

    step(90);
    events.snareHit = true;
    events.snare.strength = 1;
    events.hatHit = true;
    events.hat.strength = 1;
    step();
    events.snareHit = false;
    events.hatHit = false;
    expect(motion.shocks.every((s) => s.y === 0)).toBe(true);
    expect(motion.arcs.filter((a) => a.z > 0.5)).toHaveLength(1);
    expect(motion.hits.glints.filter((g) => g.y > 0.5)).toHaveLength(1);
  });

  it("sustains bass structural breathing while a bass note holds and releases when it stops", () => {
    const { motion, events, levels, step } = setUp();
    events.drive = 1;
    levels.subBass = 0.9;
    levels.bass = 0.85;
    const restScale = motion.foldScale;

    step(30);
    const heldSwell = motion.bassSwell;
    expect(heldSwell).toBeGreaterThan(0.75);
    expect(motion.foldScale).toBeLessThan(restScale - 0.04);

    // Remains sustained across another half second of held bass
    step(30);
    expect(motion.bassSwell).toBeGreaterThan(0.8);

    // Releases smoothly once the bass stops
    levels.subBass = 0;
    levels.bass = 0;
    step(60);
    expect(motion.bassSwell).toBeLessThan(0.08);
  });

  it("snaps snare ridge arcs quickly and glints on hats and highs", () => {
    const { motion, events, levels, step } = setUp();
    events.snareHit = true;
    events.snare.strength = 1;
    step();
    events.snareHit = false;
    expect(motion.arcs[0].z).toBeGreaterThan(0.85);
    step(20); // ~0.33s: fast decay
    expect(motion.arcs[0].z).toBeLessThan(0.15);
    step(40);
    expect(motion.arcs[0].z).toBe(0);

    events.hatHit = true;
    events.hat.strength = 0.9;
    levels.highs = 0.85;
    levels.hiHat = 0.9;
    step(5);
    events.hatHit = false;
    expect(motion.highShimmer).toBeGreaterThan(0.7);
    expect(motion.hits.glints[0].y).toBeGreaterThan(0.3);

    levels.highs = 0;
    levels.hiHat = 0;
    step(45);
    expect(motion.highShimmer).toBeLessThan(0.05);
    expect(motion.hits.glints[0].y).toBe(0);
  });

  it("articulates fold angles and melody shift with mids, vocals, other instruments, and flux", () => {
    const calm = setUp();
    const melodic = setUp();
    melodic.levels.mids = 0.85;
    melodic.levels.brightness = 0.8;
    melodic.levels.onset = 0.7;
    melodic.setMusic({
      vocal: 0.9,
      drums: 0.4,
      bass: 0.2,
      other: 0.8,
      section: null,
      next: null,
      secondsToNext: Infinity,
      barsToNext: null,
      anticipation: 0,
      release: 0,
    });

    calm.step(40);
    melodic.step(40);

    expect(melodic.motion.midArticulation).toBeGreaterThan(0.75);
    expect(melodic.motion.melodyShift).toBeGreaterThan(0.65);
    expect(melodic.motion.fluxEnergy).toBeGreaterThan(0.5);
    expect(melodic.motion.foldDrift).toBeGreaterThan(calm.motion.foldDrift * 2);
    expect(
      melodic.motion.foldAngles.distanceTo(calm.motion.foldAngles),
    ).toBeGreaterThan(0.05);
  });

  it("pulses on downbeats and decays smoothly", () => {
    const { motion, events, step } = setUp();
    events.drive = 1;
    events.downbeat = true;
    step();
    events.downbeat = false;
    expect(motion.downbeatPulse).toBeGreaterThan(0.9);
    expect(motion.downbeatAge).toBe(0);

    step(90);
    expect(motion.downbeatPulse).toBeLessThan(0.06);
  });

  it("tightens on builds, releases on drops without shaking, and relaxes in breakdowns", () => {
    const breakdown = setUp();
    const build = setUp();
    breakdown.events.drive = 0;
    build.events.drive = 0.3;
    build.events.tension = 1;

    breakdown.step(120);
    build.step(120);

    expect(build.motion.tension).toBeGreaterThan(0.95);
    expect(build.motion.chamberOpen).toBeLessThan(-0.45);
    expect(build.motion.zoom).toBeGreaterThan(breakdown.motion.zoom + 0.18);
    expect(build.motion.foldScale).toBeGreaterThan(
      breakdown.motion.foldScale + 0.12,
    );
    expect(build.motion.depthFlow).toBeGreaterThan(
      breakdown.motion.depthFlow * 2.5,
    );
    expect(breakdown.motion.chamberOpen).toBeGreaterThan(0.1);

    // Drop lands: releases tension, opens chambers, glides camera smoothly (never twitches)
    const { motion, events, step } = build;
    events.tension = 0;
    events.drive = 1;
    events.drop = 1;
    events.dropAge = 0;
    events.dropStrength = 1;
    step();
    events.drop = 0;

    let prevPos = motion.camPos.clone();
    let prevZoom = motion.zoom;
    for (let i = 0; i < 45; i += 1) {
      events.dropAge += DT;
      step();
      // Camera glides smoothly: no abrupt shake or teleport
      expect(motion.camPos.distanceTo(prevPos)).toBeLessThan(0.06);
      expect(Math.abs(motion.zoom - prevZoom)).toBeLessThan(0.025);
      prevPos = motion.camPos.clone();
      prevZoom = motion.zoom;
    }
    expect(motion.chamberOpen).toBeGreaterThan(0.35);
    expect(motion.drop.y).toBe(1);
    expect(motion.zoom).toBeLessThan(1.0);
  });

  it("settles smoothly when playback pauses and never freezes mid-flash", () => {
    const { motion, events, levels, frame, step } = setUp();
    events.drive = 1;
    events.tension = 0.8;
    events.kickHit = true;
    events.kick.strength = 1;
    events.snareHit = true;
    events.snare.strength = 1;
    events.downbeat = true;
    levels.subBass = 1;
    levels.bass = 1;
    levels.mids = 1;
    levels.highs = 1;
    step(10);
    events.kickHit = events.snareHit = events.downbeat = false;

    // Pause playback
    frame.playing = false;
    events.drive = 0;
    events.tension = 0;
    levels.subBass = levels.bass = levels.mids = levels.highs = 0;

    step(150);
    expect(motion.bassSwell).toBeLessThan(0.02);
    expect(motion.midArticulation).toBeLessThan(0.02);
    expect(motion.highShimmer).toBeLessThan(0.02);
    expect(motion.downbeatPulse).toBeLessThan(0.02);
    expect(motion.tension).toBeLessThan(0.02);
    expect(motion.shocks.every((s) => s.y === 0)).toBe(true);
    expect(motion.arcs.every((a) => a.z === 0)).toBe(true);
  });

  it("integrates all continuous phases monotonically even when levels drop abruptly", () => {
    const { motion, events, levels, step } = setUp();
    let prevOrbit = motion.orbitAngle;
    let prevFlow = motion.depthFlow;
    let prevDrift = motion.foldDrift;
    let prevBass = motion.bassPhase;

    for (let i = 0; i < 120; i += 1) {
      const loud = i % 20 < 10 ? 1 : 0;
      events.drive = loud;
      events.tension = loud;
      levels.subBass = loud;
      levels.mids = loud;
      levels.onset = loud;
      step();

      expect(motion.orbitAngle).toBeGreaterThan(prevOrbit);
      expect(motion.depthFlow).toBeGreaterThan(prevFlow);
      expect(motion.foldDrift).toBeGreaterThan(prevDrift);
      expect(motion.bassPhase).toBeGreaterThan(prevBass);

      prevOrbit = motion.orbitAngle;
      prevFlow = motion.depthFlow;
      prevDrift = motion.foldDrift;
      prevBass = motion.bassPhase;
    }
  });

  it("morphs smoothly across all 5 distinct architectural looks and reseeds variation", () => {
    expect(FRACTAL_LOOKS).toBe(5);
    // Verify looks genuinely differ in 3D topology weights, not just color
    for (let i = 0; i < FRACTAL_LOOKS; i += 1) {
      for (let j = i + 1; j < FRACTAL_LOOKS; j += 1) {
        const a = FRACTAL_LOOK_SPECS[i];
        const b = FRACTAL_LOOK_SPECS[j];
        const topoDiff =
          Math.abs(a.boxFold - b.boxFold) +
          Math.abs(a.sphereFold - b.sphereFold) +
          Math.abs(a.planeFold - b.planeFold) +
          Math.abs(a.primitiveMix - b.primitiveMix) +
          Math.abs(a.rotXY - b.rotXY) +
          Math.abs(a.rotYZ - b.rotYZ);
        expect(topoDiff).toBeGreaterThan(0.5);
      }
    }

    const { motion, step } = setUp(() => 0.85);
    step(1, { currentLook: 0, nextLook: 1, lookBlend: 0 });
    const startWeights = motion.shapeWeights.clone();
    const startColor = motion.midColor.clone();

    step(1, { currentLook: 0, nextLook: 1, lookBlend: 0.5 });
    const midWeights = motion.shapeWeights.clone();

    step(1, { currentLook: 0, nextLook: 1, lookBlend: 1 });
    const endWeights = motion.shapeWeights.clone();

    // Midpoint lies smoothly between look 0 and look 1
    expect(midWeights.x).toBeCloseTo((startWeights.x + endWeights.x) * 0.5, 4);
    expect(midWeights.y).toBeCloseTo((startWeights.y + endWeights.y) * 0.5, 4);
    expect(midWeights.w).toBeCloseTo((startWeights.w + endWeights.w) * 0.5, 4);
    expect(motion.midColor.equals(startColor)).toBe(false);

    // Reseeding introduces subtle geometric variation when returning to a look
    const beforeAngles = motion.foldAngles.clone();
    motion.reseed();
    step(180, { currentLook: 0, nextLook: 0, lookBlend: 0 });
    expect(motion.foldAngles.distanceTo(beforeAngles)).toBeGreaterThan(0.05);

    // Camera basis remains orthonormal and aimed at origin across every look
    for (let look = 0; look < FRACTAL_LOOKS; look += 1) {
      step(30, { currentLook: look, nextLook: look, lookBlend: 0 });
      expect(motion.camForward.length()).toBeCloseTo(1, 5);
      expect(motion.camRight.length()).toBeCloseTo(1, 5);
      expect(motion.camUp.length()).toBeCloseTo(1, 5);
      expect(Math.abs(motion.camForward.dot(motion.camRight))).toBeLessThan(
        1e-5,
      );
      expect(Math.abs(motion.camForward.dot(motion.camUp))).toBeLessThan(1e-5);
      expect(Math.abs(motion.camRight.dot(motion.camUp))).toBeLessThan(1e-5);
      // Camera aims directly at the centered fractal origin
      const toOrigin = motion.camPos.clone().negate().normalize();
      expect(motion.camForward.distanceTo(toOrigin)).toBeLessThan(1e-5);
    }
  });
});
