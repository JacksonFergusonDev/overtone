import * as THREE from "three";
import { WAVEFORM_SAMPLES } from "./frame";
import type { MusicEvents } from "./musicEvents";

export const KICK_SLOTS = 6;
export const SNARE_SLOTS = 3;
export const HAT_SLOTS = 4;

/** A hit this many seconds old has faded from every scene. */
export const SPENT = 10;

/**
 * How strongly a hit `age` seconds old still shows: it swells in over `rise`
 * seconds and fades with time constant `fall`, so nothing appears or vanishes
 * in a single frame. `levels.rs` has the same function for the GPU scenes.
 */
export function envelope(age: number, rise: number, fall: number): number {
  return THREE.MathUtils.smoothstep(age, 0, rise) * Math.exp(-age / fall);
}

/**
 * Fills `out` with each hat's glint, seed then brightness, as
 * `HitHistory.glints` does, but swelling in with `envelope`.
 */
export function softGlints(
  hats: readonly THREE.Vector3[],
  out: readonly THREE.Vector2[],
  scale = 1,
): void {
  hats.forEach(({ x: age, y: strength, z: seed }, i) => {
    const level = strength * scale * envelope(age, 0.06, 0.14);
    out[i].set(Math.floor(seed * 37), level > 0.01 ? level : 0);
  });
}

function slots(count: number): THREE.Vector3[] {
  return Array.from({ length: count }, () => new THREE.Vector3(SPENT, 0, 0));
}

/** The latest hits of each drum, for scenes that draw several at once. */
export class HitHistory {
  /** One kick's waveform per row, so every ring has its own shape. */
  readonly bytes = new Uint8Array(WAVEFORM_SAMPLES * KICK_SLOTS).fill(128);
  /** Age, strength, and a seed (or texture row) for the latest hits. */
  readonly kicks = slots(KICK_SLOTS);
  readonly snares = slots(SNARE_SLOTS);
  readonly hats = slots(HAT_SLOTS);
  /** Per hat: seed and brightness, 0 once it has faded. */
  readonly glints = Array.from(
    { length: HAT_SLOTS },
    () => new THREE.Vector2(),
  );
  private nextKick = 0;
  private nextSnare = 0;
  private nextHat = 0;

  constructor(private readonly random: () => number) {}

  reset(): void {
    for (const slot of [...this.kicks, ...this.snares, ...this.hats]) {
      slot.set(SPENT, 0, 0);
    }
    for (const glint of this.glints) glint.set(0, 0);
  }

  /** Returns true when a kick stored a new waveform. */
  update(dt: number, events: MusicEvents, waveform: Float32Array): boolean {
    for (const slot of [...this.kicks, ...this.snares, ...this.hats]) {
      slot.x = Math.min(SPENT, slot.x + dt);
    }
    if (events.kickHit) {
      this.kicks[this.nextKick].set(0, events.kick.strength, this.nextKick);
      this.storeWaveform(this.nextKick, waveform);
      this.nextKick = (this.nextKick + 1) % KICK_SLOTS;
    }
    if (events.snareHit) {
      const seed = this.random() * 100;
      this.snares[this.nextSnare].set(0, events.snare.strength, seed);
      this.nextSnare = (this.nextSnare + 1) % SNARE_SLOTS;
    }
    if (events.hatHit) {
      this.hats[this.nextHat].set(0, events.hat.strength, this.random() * 100);
      this.nextHat = (this.nextHat + 1) % HAT_SLOTS;
    }
    this.hats.forEach(({ x: age, y: strength, z: seed }, i) => {
      const level = strength * Math.exp(-age * 8.5);
      this.glints[i].set(Math.floor(seed * 37), level > 0.01 ? level : 0);
    });
    return events.kickHit;
  }

  /** Smooths the hit's waveform and scales it to its own peak. */
  private storeWaveform(row: number, waveform: Float32Array): void {
    const at = (i: number) => {
      const sample = waveform[Math.max(0, Math.min(WAVEFORM_SAMPLES - 1, i))];
      return Number.isFinite(sample) ? sample : 0;
    };
    const smooth = (i: number) =>
      (at(i - 2) + at(i - 1) * 2 + at(i) * 3 + at(i + 1) * 2 + at(i + 2)) / 9;
    let peak = 0.02;
    for (let i = 0; i < WAVEFORM_SAMPLES; i += 1) {
      peak = Math.max(peak, Math.abs(smooth(i)));
    }
    for (let i = 0; i < WAVEFORM_SAMPLES; i += 1) {
      this.bytes[row * WAVEFORM_SAMPLES + i] = Math.round(
        127.5 + (smooth(i) / peak) * 127.5,
      );
    }
  }
}
