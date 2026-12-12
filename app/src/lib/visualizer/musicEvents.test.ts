import { describe, expect, it } from "vitest";
import type { SectionKind, TrackSection } from "../types";
import {
  createEmptyFrame,
  type LiveBeatState,
  type ParsedVisualizerFrame,
} from "./frame";
import { HitLatch, MusicEvents } from "./musicEvents";

const DT = 1 / 60;

function section(
  start_sec: number,
  end_sec: number,
  kind: SectionKind = "verse",
): TrackSection {
  return { start_sec, end_sec, kind, energy: 0.5 };
}

function beatAt(overrides: Partial<LiveBeatState> = {}): LiveBeatState {
  return {
    beatPulse: 0,
    downbeatPulse: 0,
    beatInBar: 1,
    barNumber: 1,
    barPhase: 0,
    barSeconds: 2,
    section: null,
    ...overrides,
  };
}

/** Plays `seconds` of steady music and lists the drops it heard. */
function play(
  events: MusicEvents,
  frame: ParsedVisualizerFrame,
  seconds: number,
  beat: LiveBeatState = beatAt(),
): number[] {
  const drops: number[] = [];
  for (let i = 0; i < Math.round(seconds / DT); i += 1) {
    frame.position += DT;
    events.update(DT, frame, beat, null);
    if (events.drop > 0) drops.push(frame.position);
  }
  return drops;
}

function quiet(frame: ParsedVisualizerFrame): void {
  frame.playing = true;
  frame.subBass = 0.12;
  frame.momentaryLufs = -15;
}

function full(frame: ParsedVisualizerFrame): void {
  frame.playing = true;
  frame.subBass = 0.7;
  frame.momentaryLufs = -7;
}

describe("HitLatch", () => {
  it("fires once per attack, however many frames the attack spans", () => {
    const latch = new HitLatch(0.5, 0.1);
    const levels = [0, 0.6, 0.9, 0.7, 0.1, 0, 0, 0, 0, 0, 0.8];
    expect(levels.map((level) => latch.update(0.017, level))).toEqual(
      levels.map((_, i) => i === 1 || i === 10),
    );
    expect(latch.count).toBe(2);
  });

  it("takes the strength of the attack's peak", () => {
    const latch = new HitLatch(0.5, 0.1);
    latch.update(0.017, 0.6);
    latch.update(0.017, 0.95);
    expect(latch.strength).toBeCloseTo(0.95);
  });
});

describe("MusicEvents", () => {
  it("separates kicks, claps, and hats, and ignores a kick's click", () => {
    const events = new MusicEvents();
    const frame = createEmptyFrame();
    full(frame);
    play(events, frame, 1);
    const hit = (kick: number, snare: number, hat: number) => {
      Object.assign(frame, { kickHit: 0, snareHit: 0, hatHit: 0 });
      play(events, frame, 0.3);
      Object.assign(frame, { kickHit: kick, snareHit: snare, hatHit: hat });
      play(events, frame, DT);
      return [events.kickHit, events.snareHit, events.hatHit];
    };
    expect(hit(1, 0.65, 0.2)).toEqual([true, false, false]);
    expect(hit(0.1, 0.9, 0.2)).toEqual([false, true, false]);
    expect(hit(0, 0.1, 0.8)).toEqual([false, false, true]);
    expect(hit(1, 0.95, 0)).toEqual([true, true, false]);
  });

  it("ignores kick-band bleed without any low end behind it", () => {
    const events = new MusicEvents();
    const frame = createEmptyFrame();
    quiet(frame);
    frame.subBass = 0.05;
    frame.kickHit = 1;
    play(events, frame, 0.5);
    expect(events.kick.count).toBe(0);
  });

  it("hears a drop in the audio without any section labels", () => {
    const events = new MusicEvents();
    const frame = createEmptyFrame();
    quiet(frame);
    expect(play(events, frame, 8)).toEqual([]);
    expect(events.drive).toBeLessThan(0.1);
    full(frame);
    const landed = frame.position;
    const drops = play(events, frame, 10);
    expect(drops).toHaveLength(1);
    expect(drops[0] - landed).toBeLessThan(0.3);
    expect(events.dropStrength).toBeGreaterThan(0.8);
    expect(events.drive).toBeGreaterThan(0.9);
  });

  it("doesn't call a steady groove or a track's first beat a drop", () => {
    const events = new MusicEvents();
    const frame = createEmptyFrame();
    full(frame);
    expect(play(events, frame, 20)).toEqual([]);
  });

  it("doesn't call a loud riser without bass a drop", () => {
    const events = new MusicEvents();
    const frame = createEmptyFrame();
    quiet(frame);
    play(events, frame, 8);
    frame.momentaryLufs = -6;
    expect(play(events, frame, 5)).toEqual([]);
  });

  it("waits out a pickup fill and lands on the section start", () => {
    const events = new MusicEvents();
    const frame = createEmptyFrame();
    quiet(frame);
    const before = beatAt({ section: section(0, 10, "breakdown") });
    play(events, frame, 9.3, before);
    full(frame);
    expect(play(events, frame, 0.6, before)).toEqual([]);
    const after = beatAt({ section: section(10, 40) });
    const drops = play(events, frame, 3, after);
    expect(drops).toHaveLength(1);
    expect(drops[0]).toBeGreaterThan(9.9);
    expect(drops[0]).toBeLessThan(10.2);
  });

  it("builds tension toward the end of a breakdown and lets go on the drop", () => {
    const events = new MusicEvents();
    const frame = createEmptyFrame();
    quiet(frame);
    const before = beatAt({ section: section(0, 16, "breakdown") });
    play(events, frame, 6, before);
    expect(events.tension).toBeLessThan(0.05);
    play(events, frame, 9.9, before);
    expect(events.tension).toBeGreaterThan(0.7);
    full(frame);
    play(events, frame, 1.5, beatAt({ section: section(16, 60) }));
    expect(events.dropAge).toBeLessThan(1.5);
    expect(events.tension).toBeLessThan(0.1);
  });

  it("marks each downbeat once, and none after a seek", () => {
    const events = new MusicEvents();
    const frame = createEmptyFrame();
    full(frame);
    play(events, frame, 0.5, beatAt({ barNumber: 4 }));
    play(events, frame, DT, beatAt({ barNumber: 5 }));
    expect(events.downbeat).toBe(true);
    play(events, frame, DT, beatAt({ barNumber: 5 }));
    expect(events.downbeat).toBe(false);
    frame.position = 60;
    play(events, frame, DT, beatAt({ barNumber: 6 }));
    expect(events.downbeat).toBe(false);
  });

  it("stays finite on bad input", () => {
    const events = new MusicEvents();
    const frame = createEmptyFrame();
    full(frame);
    frame.subBass = NaN;
    frame.momentaryLufs = -Infinity;
    frame.partials[0] = NaN;
    play(events, frame, 4);
    for (const value of [events.drive, events.tension, events.bassPitch]) {
      expect(Number.isFinite(value)).toBe(true);
    }
  });
});
