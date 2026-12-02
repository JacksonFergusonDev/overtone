/**
 * Time axis, level scale, and palette for the spectrogram, laid out like
 * Spek's rulers (`spek-ruler.cc`) and default palette (`spek-palette.cc`,
 * GPL-3.0, Alexander Kojevnikov; the SoX palette is by Rob Sykes). See
 * `THIRD-PARTY-NOTICES.md`.
 */

import { LABEL_PX } from "./frequency";

/** Top of the colour scale in dBFS; keep equal to `SPECTROGRAM_TOP_DB`. */
export const LEVEL_TOP_DB = 0;
/** Bottom of the colour scale; keep equal to `SPECTROGRAM_BOTTOM_DB`. */
export const LEVEL_BOTTOM_DB = -120;

export interface Tick {
  /** Distance along the axis from its start, from 0 to 1. */
  fraction: number;
  label: string;
}

const TOP_CLEARANCE = 1.2;

/** Seconds as `m:ss`, with minutes unbounded like Spek. */
export function clockLabel(seconds: number): string {
  const whole = Math.round(seconds);
  return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, "0")}`;
}

const TIME_STEPS = [1, 2, 5, 10, 20, 30, 60, 120, 300, 600, 1200, 1800];
/** Width of the longest label, "00:00", in pixels at 10px type. */
const TIME_LABEL_PX = 26;
const TIME_SPACING = 1.5;

/**
 * Ticks along a time axis `widthPx` wide. Both ends are labelled; the step
 * is the smallest of 1, 2, 5, 10, 20, 30 s, then 1, 2, 5, 10, 20, 30 min
 * that leaves 1.5 label widths between labels.
 */
export function timeTicks(durationSeconds: number, widthPx: number): Tick[] {
  const total = Math.floor(durationSeconds);
  if (!(total > 0) || !(widthPx > 0)) return [];
  const pxPerSecond = widthPx / total;
  const step = TIME_STEPS.find(
    (s) => pxPerSecond * s >= TIME_SPACING * TIME_LABEL_PX,
  );
  const seconds = [0];
  if (step !== undefined) {
    for (let t = step; t < total; t += step) {
      if (pxPerSecond * (total - t) < TIME_LABEL_PX * TOP_CLEARANCE) break;
      seconds.push(t);
    }
  }
  seconds.push(total);
  return seconds.map((t) => ({ fraction: t / total, label: clockLabel(t) }));
}

const LEVEL_STEPS = [1, 2, 5, 10, 20, 50];
const LEVEL_SPACING = 3;

/**
 * Ticks beside the colour bar, `heightPx` tall. `fraction` runs from the top
 * (0 dB) down. The step is the smallest of 1, 2, 5, 10, 20, 50 dB with
 * enough room between labels.
 */
export function levelTicks(heightPx: number): Tick[] {
  const span = LEVEL_TOP_DB - LEVEL_BOTTOM_DB;
  if (!(heightPx > 0)) return [];
  const pxPerDb = heightPx / span;
  const step = LEVEL_STEPS.find((s) => pxPerDb * s >= LEVEL_SPACING * LABEL_PX);
  const db = [0];
  if (step !== undefined) {
    for (let d = step; d < span; d += step) {
      if (pxPerDb * (span - d) < LABEL_PX * TOP_CLEARANCE) break;
      db.push(d);
    }
  }
  db.push(span);
  return db.map((d) => ({ fraction: d / span, label: `${-d} dB` }));
}

/** Spek's SoX palette: RGB (0 to 255) for a level from 0 (silence) to 1. */
export function soxColour(level: number): [number, number, number] {
  let r = 0;
  if (level >= 0.13 && level < 0.73) {
    r = Math.sin(((level - 0.13) / 0.6) * (Math.PI / 2));
  } else if (level >= 0.73) {
    r = 1;
  }
  let g = 0;
  if (level >= 0.6 && level < 0.91) {
    g = Math.sin(((level - 0.6) / 0.31) * (Math.PI / 2));
  } else if (level >= 0.91) {
    g = 1;
  }
  let b = 0;
  if (level < 0.6) {
    b = 0.5 * Math.sin((level / 0.6) * Math.PI);
  } else if (level >= 0.78) {
    b = (level - 0.78) / 0.22;
  }
  const byte = (v: number) => Math.floor(v * 255 + 0.5);
  return [byte(r), byte(g), byte(b)];
}

/** Colour at a level in dBFS, clamped to the scale. */
export function levelColour(db: number): [number, number, number] {
  const t = (db - LEVEL_BOTTOM_DB) / (LEVEL_TOP_DB - LEVEL_BOTTOM_DB);
  return soxColour(Math.min(1, Math.max(0, t)));
}

/** CSS gradient of the palette, loudest at the top like the colour bar. */
export function paletteGradient(): string {
  const stops: string[] = [];
  for (let i = 0; i <= 32; i += 1) {
    const [r, g, b] = soxColour(1 - i / 32);
    stops.push(`rgb(${r} ${g} ${b}) ${((i / 32) * 100).toFixed(1)}%`);
  }
  return `linear-gradient(to bottom, ${stops.join(", ")})`;
}
