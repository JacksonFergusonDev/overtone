import { WAVEFORM_SAMPLES, type ParsedVisualizerFrame } from "./frame";

export const PULSAR_WAVE_ROWS = 48;
export const PULSAR_WAVE_WIDTH = WAVEFORM_SAMPLES + 1;
const GAPS = [0.055, 0.119, 0.061, 0.098];
const EXPANSION_SPEED = 0.49;
const EMITTER_RADIUS = 0.014;

/** Each row holds the loudness and waveform of one outgoing front. */
export class PulsarWaves {
  readonly bytes = new Uint8Array(PULSAR_WAVE_WIDTH * PULSAR_WAVE_ROWS);
  /** Sorted by age, with unused rings beyond the visible field. */
  readonly radii = new Float32Array(PULSAR_WAVE_ROWS).fill(10);
  head = -1;
  private readonly emissionTimes = new Float64Array(PULSAR_WAVE_ROWS).fill(
    -Infinity,
  );
  private time = 0;
  private nextEmission = 0;
  private pendingKick = 0;
  private gapIndex = 0;
  private lastPosition: number | null = null;

  reset(): void {
    this.bytes.fill(0);
    this.emissionTimes.fill(-Infinity);
    this.radii.fill(10);
    this.head = -1;
    this.time = 0;
    this.nextEmission = 0;
    this.pendingKick = 0;
    this.gapIndex = 0;
    this.lastPosition = null;
  }

  /**
   * Returns true when there is new history to upload. `loudness` is the
   * normalized level in 0..1: loud passages pack rings at half the spacing of
   * a mid-level passage, and quiet ones spread them to double.
   */
  update(dt: number, frame: ParsedVisualizerFrame, loudness = 0.5): boolean {
    if (
      this.lastPosition !== null &&
      (frame.position < this.lastPosition ||
        frame.position - this.lastPosition > 0.2)
    ) {
      this.reset();
    }
    this.lastPosition = frame.position;
    this.time += dt;
    let changed = false;
    const onset = frame.playing ? frame.onsetFlux : 0;
    this.pendingKick = frame.playing
      ? Math.max(this.pendingKick, frame.kick)
      : 0;
    while (this.time >= this.nextEmission) {
      this.head = (this.head + 1) % PULSAR_WAVE_ROWS;
      this.emissionTimes[this.head] = this.nextEmission;
      const spacing = 2 ** (1 - 2 * Math.min(1, Math.max(0, loudness)));
      this.nextEmission += GAPS[this.gapIndex] * spacing * (1 - onset * 0.2);
      this.gapIndex = (this.gapIndex + 1) % GAPS.length;
      const start = this.head * PULSAR_WAVE_WIDTH;
      const rms = (frame.rmsLeft + frame.rmsRight) * 0.5;
      const peak = Math.max(frame.peakLeft, frame.peakRight);
      const energy = frame.playing
        ? Math.min(
            1,
            rms * (2.3 + onset) + peak * 0.18 + this.pendingKick * 0.38,
          )
        : 0;
      this.pendingKick = 0;
      this.bytes[start] = Math.round(energy * 255);
      if (this.bytes[start] > 0) {
        for (let i = 0; i < WAVEFORM_SAMPLES; i += 1) {
          const sample = Math.max(-1, Math.min(frame.waveform[i], 1));
          this.bytes[start + i + 1] = Math.round(127.5 + sample * 127.5);
        }
      }
      changed = true;
    }
    for (let age = 0; age < PULSAR_WAVE_ROWS; age += 1) {
      const row = (this.head - age + PULSAR_WAVE_ROWS) % PULSAR_WAVE_ROWS;
      this.radii[age] = Math.min(
        10,
        EMITTER_RADIUS +
          (this.time - this.emissionTimes[row]) * EXPANSION_SPEED,
      );
    }
    return changed;
  }
}
