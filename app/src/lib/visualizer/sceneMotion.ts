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

/** Latch one impact per low-frequency attack for effects that travel over time. */
export class BassImpact {
  age = 1;
  strength = 0;
  private previous = 0;
  private position = 0;

  update(dt: number, frame: ParsedVisualizerFrame): void {
    const jumped =
      frame.position < this.position || frame.position - this.position > 0.35;
    this.position = frame.position;
    if (!frame.playing || jumped) {
      this.age = 1;
      this.strength = 0;
      this.previous = 0;
      if (!frame.playing) return;
    }
    this.age += dt;
    const kick = frame.kick;
    if (this.age >= 0.08 && kick > 0.12 && kick - this.previous > 0.035) {
      this.age = 0;
      this.strength = kick;
    }
    this.previous = kick;
  }
}
