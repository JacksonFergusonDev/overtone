import type { LiveBeatState, ParsedVisualizerFrame } from "./frame";

export const VARIATION_COUNT = 3;
const TRANSITION_SECONDS = 2.2;

export class SceneVariations {
  current = 0;
  next = 0;
  blend = 0;
  private age = 0;
  private transition = 0;
  private lastBar = 0;
  private lastSectionStart: number | undefined;

  update(dt: number, playing: boolean, beat: LiveBeatState): void {
    this.age += dt;
    const sectionStart = beat.section?.start_sec;
    const sectionChanged =
      this.lastSectionStart !== undefined &&
      sectionStart !== undefined &&
      sectionStart !== this.lastSectionStart;
    this.lastSectionStart = sectionStart;
    const phraseStart =
      beat.downbeatPulse > 0.55 &&
      this.lastBar !== beat.barNumber &&
      beat.barNumber > 1 &&
      (beat.barNumber - 1) % 8 === 0;
    if (beat.downbeatPulse > 0.55) this.lastBar = beat.barNumber;

    if (
      this.next === this.current &&
      (this.age >= 17 ||
        (playing && this.age >= 6 && (sectionChanged || phraseStart)))
    ) {
      this.next = (this.current + 1) % VARIATION_COUNT;
      this.transition = 0;
    }
    if (this.next !== this.current) {
      this.transition = Math.min(1, this.transition + dt / TRANSITION_SECONDS);
      this.blend =
        this.transition * this.transition * (3 - 2 * this.transition);
      if (this.transition === 1) {
        this.current = this.next;
        this.blend = 0;
        this.age = 0;
      }
    }
  }
}

/** A brief impact from low-frequency attacks, with no dependency on beat analysis. */
export class TunnelImpact {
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
