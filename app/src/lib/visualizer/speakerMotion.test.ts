import * as THREE from "three";
import { describe, expect, it } from "vitest";
import { DECON_BANDS, WAVEFORM_SAMPLES } from "./frame";
import {
  DRIVER_TRAVEL,
  SPEAKER_DRIVERS,
  SPEAKER_LOOKS,
  SpeakerCamera,
  SpeakerMotion,
  TRAVEL_TAPS,
} from "./speakerMotion";

/** One frame of band waveforms with a sine of `level` in each listed band. */
function bands(levels: number[], cycles = 1, phase = 0) {
  const waves = new Float32Array(DECON_BANDS * WAVEFORM_SAMPLES);
  const waveform = new Float32Array(WAVEFORM_SAMPLES);
  levels.forEach((level, band) => {
    for (let i = 0; i < WAVEFORM_SAMPLES; i += 1) {
      const value =
        level *
        Math.sin(((i / WAVEFORM_SAMPLES) * cycles + phase) * Math.PI * 2);
      waves[band * WAVEFORM_SAMPLES + i] = value;
      waveform[i] += value;
    }
  });
  return { waves, waveform };
}

function play(
  motion: SpeakerMotion,
  levels: number[],
  seconds: number,
  playing = true,
) {
  const frames = Math.round(seconds * 60);
  for (let f = 0; f < frames; f += 1) {
    const { waves, waveform } = bands(levels, 1.3, f * 0.37);
    motion.update(1 / 60, waveform, waves, playing);
  }
}

function dwellOf(motion: SpeakerMotion, driver: number) {
  return Array.from(
    motion.dwell.subarray(driver * TRAVEL_TAPS, (driver + 1) * TRAVEL_TAPS),
  );
}

describe("speaker motion", () => {
  it("keeps every cone at rest in silence", () => {
    const motion = new SpeakerMotion();
    play(motion, [0, 0, 0, 0], 2);
    for (const travel of motion.travel) {
      expect(travel.x).toBe(0);
      expect(travel.y).toBe(0);
    }
    expect(motion.air).toBe(0);
  });

  it("moves each driver only with its own bands", () => {
    const motion = new SpeakerMotion();
    // Sub-bass only: the subwoofer moves, the woofer and tweeter don't.
    play(motion, [0.4, 0, 0, 0], 3);
    const [sub, woofer, tweeter] = motion.travel;
    expect(sub.y - sub.x).toBeGreaterThan(DRIVER_TRAVEL[0] * 0.8);
    expect(woofer.y - woofer.x).toBe(0);
    expect(tweeter.y - tweeter.x).toBe(0);

    // The woofer plays both the bass and mids bands.
    const mids = new SpeakerMotion();
    play(mids, [0, 0, 0.3, 0], 3);
    expect(mids.travel[0].y - mids.travel[0].x).toBe(0);
    expect(mids.travel[1].y - mids.travel[1].x).toBeGreaterThan(
      DRIVER_TRAVEL[1] * 0.8,
    );
  });

  it("travels as far on a quiet master as on a loud one", () => {
    const loud = new SpeakerMotion();
    const quiet = new SpeakerMotion();
    play(loud, [0.5, 0.2, 0.1, 0.05], 12);
    play(quiet, [0.05, 0.02, 0.01, 0.005], 12);
    for (let d = 0; d < SPEAKER_DRIVERS; d += 1) {
      const a = loud.travel[d];
      const b = quiet.travel[d];
      expect(b.y - b.x).toBeCloseTo(a.y - a.x, 4);
    }
  });

  it("spends a sine's time mostly near the ends of its travel", () => {
    const motion = new SpeakerMotion();
    play(motion, [0.4, 0, 0, 0], 3);
    const dwell = dwellOf(motion, 0);
    expect(dwell.reduce((sum, share) => sum + share, 0)).toBeCloseTo(1, 6);
    expect(dwell[0]).toBeGreaterThan(dwell[1]);
    expect(dwell[TRAVEL_TAPS - 1]).toBeGreaterThan(dwell[TRAVEL_TAPS - 2]);
  });

  it("swells at once on a hit and narrows after it", () => {
    const motion = new SpeakerMotion();
    // The rest of the mix plays while the sub-bass waits for a kick.
    play(motion, [0, 0.2, 0.2, 0.05], 4);
    expect(motion.travel[0].y - motion.travel[0].x).toBe(0);
    play(motion, [0.4, 0.2, 0.2, 0.05], 1 / 60);
    const hit = motion.travel[0].y - motion.travel[0].x;
    expect(hit).toBeGreaterThan(DRIVER_TRAVEL[0]);
    const air = motion.air;
    expect(air).toBeGreaterThan(0.2);
    play(motion, [0, 0.2, 0.2, 0.05], 0.5);
    expect(motion.travel[0].y - motion.travel[0].x).toBeLessThan(hit * 0.5);
    expect(motion.air).toBeLessThan(air);
  });

  it("settles every cone back to rest when playback pauses", () => {
    const motion = new SpeakerMotion();
    play(motion, [0.4, 0.2, 0.2, 0.1], 2);
    play(motion, [0.4, 0.2, 0.2, 0.1], 1.5, false);
    for (const travel of motion.travel) {
      expect(Math.abs(travel.x)).toBeLessThan(1e-4);
      expect(Math.abs(travel.y)).toBeLessThan(1e-4);
    }
  });
});

describe("speaker camera", () => {
  const look = (i: number) =>
    new THREE.Vector3(i === 0 ? 1 : 0, i === 1 ? 1 : 0, i === 2 ? 1 : 0);

  it("starts on the first look, looking at the speaker from in front", () => {
    const camera = new SpeakerCamera();
    camera.update(1 / 60, look(0));
    const [first] = SPEAKER_LOOKS;
    const target = new THREE.Vector3(...first.target);
    expect(camera.position.distanceTo(target)).toBeCloseTo(first.distance, 3);
    expect(camera.position.z).toBeGreaterThan(1);
    expect(camera.forward.length()).toBeCloseTo(1, 6);
    expect(camera.right.dot(camera.forward)).toBeCloseTo(0, 6);
    expect(camera.up.y).toBeGreaterThan(0.9);
  });

  it("glides between looks without jumping", () => {
    const camera = new SpeakerCamera();
    const weights = new THREE.Vector3(1, 0, 0);
    camera.update(1 / 60, weights);
    const previous = camera.position.clone();
    let largest = 0;
    for (let f = 1; f <= 240; f += 1) {
      const blend = Math.min(1, f / 72);
      weights.set(1 - blend, blend, 0);
      camera.update(1 / 60, weights);
      largest = Math.max(largest, camera.position.distanceTo(previous));
      previous.copy(camera.position);
    }
    // Under 4 cm a frame on a move of almost 2 m.
    expect(largest).toBeLessThan(0.04);
    const [, second] = SPEAKER_LOOKS;
    const target = new THREE.Vector3(...second.target);
    expect(camera.position.distanceTo(target)).toBeCloseTo(second.distance, 1);
  });

  it("sees a look from the other side each time it comes back", () => {
    const camera = new SpeakerCamera();
    camera.update(1 / 60, look(0));
    const firstSide = Math.sign(camera.position.x);
    camera.update(1 / 60, look(1));
    camera.update(1 / 60, look(2));
    expect(camera.sides[0]).toBe(-1);
    for (let f = 0; f < 300; f += 1) camera.update(1 / 60, look(0));
    expect(Math.sign(camera.position.x)).toBe(-firstSide);

    camera.reset();
    camera.update(1 / 60, look(0));
    expect(Math.sign(camera.position.x)).toBe(firstSide);
  });
});
