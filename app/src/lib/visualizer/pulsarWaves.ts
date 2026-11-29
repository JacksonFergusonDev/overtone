import { WAVEFORM_SAMPLES, type ParsedVisualizerFrame } from "./frame";

export const PULSAR_WAVE_ROWS = 28;
export const PULSAR_WAVE_WIDTH = WAVEFORM_SAMPLES + 1;
const EMISSION_INTERVAL = 0.075;

/** Each row holds the loudness and waveform of one outgoing front. */
export class PulsarWaves {
  readonly bytes = new Uint8Array(PULSAR_WAVE_WIDTH * PULSAR_WAVE_ROWS);
  head = -1;
  private time = 0;
  private lastPosition: number | null = null;

  get phase(): number {
    return this.time / EMISSION_INTERVAL;
  }

  reset(): void {
    this.bytes.fill(0);
    this.head = -1;
    this.time = 0;
    this.lastPosition = null;
  }

  /** Returns true when there is new history to upload. */
  update(dt: number, frame: ParsedVisualizerFrame): boolean {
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
    while (this.time >= EMISSION_INTERVAL || this.head === -1) {
      this.time = Math.max(0, this.time - EMISSION_INTERVAL);
      this.head = (this.head + 1) % PULSAR_WAVE_ROWS;
      const start = this.head * PULSAR_WAVE_WIDTH;
      const rms = (frame.rmsLeft + frame.rmsRight) * 0.5;
      const peak = Math.max(frame.peakLeft, frame.peakRight);
      const energy = frame.playing
        ? Math.min(1, rms * (2.8 + frame.onsetFlux) + peak * 0.18)
        : 0;
      this.bytes[start] = Math.round(energy * 255);
      if (this.bytes[start] > 0) {
        for (let i = 0; i < WAVEFORM_SAMPLES; i += 1) {
          const sample = Math.max(-1, Math.min(frame.waveform[i], 1));
          this.bytes[start + i + 1] = Math.round(127.5 + sample * 127.5);
        }
      }
      changed = true;
    }
    return changed;
  }
}
