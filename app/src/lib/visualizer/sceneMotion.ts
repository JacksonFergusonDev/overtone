import type { ParsedVisualizerFrame } from "./frame";

export type SceneBars = 8 | 16;
const TRANSITION_SECONDS = 1.2;

export interface SceneClock {
  bar: number;
  playbackRevision: number;
}

/** Fire at track-aligned phrase boundaries, skipping seeks and missed bars. */
export class BarCadence {
  private previous: SceneClock | null = null;

  reset(): void {
    this.previous = null;
  }

  advance(clock: SceneClock | null, bars: SceneBars): boolean {
    if (!clock) return false;
    const previous = this.previous;
    this.previous = clock;
    return (
      previous !== null &&
      previous.playbackRevision === clock.playbackRevision &&
      clock.bar === previous.bar + 1 &&
      (clock.bar - 1) % bars === 0
    );
  }
}

export class SceneVariations {
  current = 0;
  next = 0;
  blend = 0;
  private transition = 0;

  constructor(private readonly count = 3) {}

  update(dt: number, advance: boolean): void {
    if (advance) {
      this.current = this.next;
      this.next = (this.current + 1) % this.count;
      this.transition = 0;
    }
    if (this.next !== this.current) {
      this.transition = Math.min(1, this.transition + dt / TRANSITION_SECONDS);
      this.blend =
        this.transition * this.transition * (3 - 2 * this.transition);
      if (this.transition === 1) {
        this.current = this.next;
        this.blend = 0;
      }
    }
  }
}

export class SceneShuffle<T> {
  private remaining: T[] = [];

  constructor(private readonly scenes: readonly T[]) {}

  reset(): void {
    this.remaining = [];
  }

  next(current: T): T {
    if (this.remaining.length === 0) this.remaining = [...this.scenes];
    // Keep the bag exhaustive and avoid an immediate repeat across refills.
    const eligible = this.remaining.filter((scene) => scene !== current);
    const choices = eligible.length > 0 ? eligible : this.remaining;
    const selected = choices[Math.floor(Math.random() * choices.length)];
    this.remaining.splice(this.remaining.indexOf(selected), 1);
    return selected;
  }
}

/** A brief impact from low-frequency attacks, with no dependency on beat analysis. */
export class BassImpact {
  age = 1;
  strength = 0;
  private lastBass = 0;
  private backgroundBass = 0;
  private lastBeat = 0;

  update(dt: number, frame: ParsedVisualizerFrame, beatPulse: number): void {
    this.age = Math.min(1, this.age + dt);
    if (!frame.playing) {
      this.lastBass = 0;
      this.lastBeat = 0;
      this.backgroundBass = 0;
      return;
    }

    const bass = frame.subBass * 0.76 + frame.bass * 0.24;
    const rise = bass - this.lastBass;
    const contrast = bass - this.backgroundBass;
    const lowAttack =
      rise > 0.027 ||
      (rise > 0.004 && contrast > 0.04 && frame.onsetFlux > 0.09);
    const beatAttack =
      beatPulse - this.lastBeat > 0.16 && bass >= this.backgroundBass * 0.86;
    if (this.age >= 0.1 && bass > 0.09 && (lowAttack || beatAttack)) {
      this.age = 0;
      this.strength = Math.min(
        1,
        0.22 + bass * 0.48 + Math.max(0, contrast) * 0.85,
      );
    }
    this.lastBass = bass;
    this.lastBeat = beatPulse;
    this.backgroundBass +=
      (bass - this.backgroundBass) * (1 - Math.exp(-dt * 4));
  }
}
