export type SceneBars = 8 | 16;

export interface SceneClock {
  bar: number;
  playbackRevision: number;
  /** First bar of the structural section playing now, when it is known. */
  sectionStartBar?: number | null;
  /** First bar of the section after this one, when there is one. */
  nextSectionStartBar?: number | null;
}

/**
 * Bars before a section boundary in which a phrase change is skipped, so the
 * scene doesn't change twice in quick succession around a drop.
 */
const SECTION_LEAD_BARS = 4;

/**
 * Fires at the start of each new structural section (a drop, a breakdown) and
 * at phrase boundaries counted from that section's first bar, skipping seeks
 * and missed bars. Without sections, phrases count from the track's first bar.
 */
export class BarCadence {
  private previous: SceneClock | null = null;

  reset(): void {
    this.previous = null;
  }

  advance(clock: SceneClock | null, bars: SceneBars): boolean {
    if (!clock) return false;
    const previous = this.previous;
    this.previous = clock;
    if (
      previous === null ||
      previous.playbackRevision !== clock.playbackRevision
    ) {
      return false;
    }
    const step = clock.bar - previous.bar;
    if (step !== 0 && step !== 1) return false;

    const sectionStart = clock.sectionStartBar ?? null;
    if (
      sectionStart !== null &&
      previous.sectionStartBar != null &&
      sectionStart !== previous.sectionStartBar
    ) {
      return true;
    }
    if (step !== 1) return false;

    const anchor = sectionStart ?? 1;
    const offset = clock.bar - anchor;
    if (offset <= 0 || offset % bars !== 0) return false;
    const next = clock.nextSectionStartBar ?? null;
    return next === null || next - clock.bar >= SECTION_LEAD_BARS;
  }
}

export class SceneShuffle<T> {
  private remaining: T[] = [];

  constructor(private readonly scenes: readonly T[]) {}

  reset(): void {
    this.remaining = [];
  }

  /** Picks the next scene, skipping any that aren't `usable` if it can. */
  next(current: T, usable: (scene: T) => boolean = () => true): T {
    if (!this.remaining.some(usable)) this.remaining = [...this.scenes];
    const usableLeft = this.remaining.filter(usable);
    const pool = usableLeft.length > 0 ? usableLeft : this.remaining;
    // Keep the bag exhaustive and avoid an immediate repeat across refills.
    const eligible = pool.filter((scene) => scene !== current);
    const choices = eligible.length > 0 ? eligible : pool;
    const selected = choices[Math.floor(Math.random() * choices.length)];
    this.remaining.splice(this.remaining.indexOf(selected), 1);
    return selected;
  }
}
