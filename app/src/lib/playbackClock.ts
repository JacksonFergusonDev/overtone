/**
 * Sub-frame playback clock anchor synced from the native Rust audio engine so
 * waveform scrubbers and visualizers can interpolate smooth positions inside
 * `requestAnimationFrame` without triggering React or Zustand re-renders.
 */
export interface PlaybackClockSnapshot {
  position: number;
  duration: number;
  playing: boolean;
  /** Suppresses interpolation even if `playing` is true (e.g. downloading). */
  paused?: boolean;
}

export interface PlaybackClockReading {
  position: number;
  duration: number;
}

function defaultNowMs(): number {
  return typeof performance !== "undefined" ? performance.now() : Date.now();
}

export class PlaybackClock {
  private anchorPosition = 0;
  private anchorDuration = 0;
  private anchorPlaying = false;
  private anchorTimeMs = 0;
  private readonly now: () => number;

  constructor(now: () => number = defaultNowMs) {
    this.now = now;
  }

  /** Anchors the clock to a freshly reported playback state. */
  sync(position: number, duration: number, playing: boolean): void {
    this.anchorPosition = position;
    this.anchorDuration = duration;
    this.anchorPlaying = playing;
    this.anchorTimeMs = this.now();
  }

  /** Resets the anchor back to zero and stopped. */
  reset(): void {
    this.sync(0, 0, false);
  }

  /** Returns the anchored duration when positive, otherwise `fallback`. */
  duration(fallback: number): number {
    return this.anchorDuration > 0 ? this.anchorDuration : fallback;
  }

  /** Interpolates current position and duration relative to the last anchor. */
  read(snapshot: PlaybackClockSnapshot): PlaybackClockReading {
    const duration = this.duration(snapshot.duration);
    if ((!snapshot.playing && !this.anchorPlaying) || snapshot.paused) {
      return { position: snapshot.position, duration };
    }
    const elapsed = Math.max(0, (this.now() - this.anchorTimeMs) / 1000);
    const interpolated = this.anchorPosition + elapsed;
    return {
      position: duration > 0 ? Math.min(duration, interpolated) : interpolated,
      duration,
    };
  }
}

/**
 * Interval-based poller for native playback transport state. Idempotent to
 * start and stop, and safe to reset in tests.
 */
export class TransportPoller {
  private timer: ReturnType<typeof setInterval> | null = null;
  private readonly intervalMs: number;
  private readonly onTick: () => void;

  constructor(intervalMs: number, onTick: () => void) {
    this.intervalMs = intervalMs;
    this.onTick = onTick;
  }

  start(): void {
    if (this.timer !== null) return;
    this.timer = setInterval(() => {
      this.onTick();
    }, this.intervalMs);
  }

  stop(): void {
    if (this.timer !== null) {
      clearInterval(this.timer);
      this.timer = null;
    }
  }

  isRunning(): boolean {
    return this.timer !== null;
  }
}
