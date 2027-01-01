import { afterEach, describe, expect, it, vi } from "vitest";
import { PlaybackClock, TransportPoller } from "./playbackClock";

describe("PlaybackClock", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("interpolates position while playing and clamps to duration", () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-01-01T00:00:00Z"));
    let now = 1000;
    const clock = new PlaybackClock(() => now);

    clock.sync(10, 20, true);
    now = 3500;
    expect(clock.read({ position: 10, duration: 20, playing: true })).toEqual({
      position: 12.5,
      duration: 20,
    });

    now = 50_000;
    expect(clock.read({ position: 10, duration: 20, playing: true })).toEqual({
      position: 20,
      duration: 20,
    });
  });

  it("returns snapshot position without advancing when paused or downloading", () => {
    let now = 1000;
    const clock = new PlaybackClock(() => now);
    clock.sync(10, 120, false);
    now = 5000;
    expect(clock.read({ position: 10, duration: 120, playing: false })).toEqual(
      {
        position: 10,
        duration: 120,
      },
    );

    clock.sync(10, 120, true);
    now = 5000;
    expect(
      clock.read({
        position: 10,
        duration: 120,
        playing: true,
        paused: true,
      }),
    ).toEqual({
      position: 10,
      duration: 120,
    });
  });

  it("falls back to snapshot duration when unanchored or reset", () => {
    let now = 0;
    const clock = new PlaybackClock(() => now);
    expect(clock.duration(180)).toBe(180);

    clock.sync(5, 240, true);
    expect(clock.duration(180)).toBe(240);

    now = 1000;
    clock.reset();
    expect(clock.duration(180)).toBe(180);
    expect(clock.read({ position: 0, duration: 180, playing: false })).toEqual({
      position: 0,
      duration: 180,
    });
  });
});

describe("TransportPoller", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("polls at the configured interval, ignores duplicate starts, and stops cleanly", () => {
    vi.useFakeTimers();
    const onTick = vi.fn();
    const poller = new TransportPoller(150, onTick);

    expect(poller.isRunning()).toBe(false);
    poller.start();
    poller.start();
    expect(poller.isRunning()).toBe(true);

    vi.advanceTimersByTime(450);
    expect(onTick).toHaveBeenCalledTimes(3);

    poller.stop();
    poller.stop();
    expect(poller.isRunning()).toBe(false);

    vi.advanceTimersByTime(600);
    expect(onTick).toHaveBeenCalledTimes(3);
  });
});
