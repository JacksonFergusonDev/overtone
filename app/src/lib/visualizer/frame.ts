import type { BeatStructure, SectionKind, TrackSection } from "../types";

export const HEADER_FLOATS = 23;
/** Loudness Rust reports for silence, pauses, and the meter's first 400 ms. */
export const SILENT_LUFS = -70;
export const SPECTRUM_BINS = 128;
export const WAVEFORM_SAMPLES = 128;
export const DECON_BANDS = 4;
export const FOURIER_PARTIALS = 5;
export const PARTIAL_FLOATS = 3;
export const FRAME_FLOATS =
  HEADER_FLOATS +
  SPECTRUM_BINS +
  WAVEFORM_SAMPLES +
  DECON_BANDS * WAVEFORM_SAMPLES +
  FOURIER_PARTIALS * PARTIAL_FLOATS;

export interface ParsedVisualizerFrame {
  playing: boolean;
  position: number;
  duration: number;
  rmsLeft: number;
  rmsRight: number;
  peakLeft: number;
  peakRight: number;
  correlation: number;
  subBass: number;
  bass: number;
  mids: number;
  highs: number;
  /** Low (35–160 Hz) and treble (6–16 kHz) attack estimates from the mix. */
  kick: number;
  hiHat: number;
  /**
   * Strongest kick, snare or clap, and hat attack since the last frame, each
   * 0 to 1 against that voice's own peak over the last few seconds.
   */
  kickHit: number;
  snareHit: number;
  hatHit: number;
  onsetFlux: number;
  centroid: number;
  ended: boolean;
  /** K-weighted EBU R128 momentary (400 ms) loudness, in LUFS. */
  momentaryLufs: number;
  /** K-weighted EBU R128 short-term (3 s) loudness, in LUFS. */
  shortTermLufs: number;
  spectrum: Float32Array;
  waveform: Float32Array;
  /** Exact additive IFFT band waveforms (`DECON_BANDS` x `WAVEFORM_SAMPLES`). */
  bandWaves: Float32Array;
  /** The strongest sine in each of five frequency zones, lowest first (`FOURIER_PARTIALS` x `[cycles, amp, phase]`). */
  partials: Float32Array;
}

/** Decode the versioned binary frame into reusable scene buffers. */
export function parseVisualizerFrame(
  buffer: ArrayBuffer,
  out: ParsedVisualizerFrame,
): boolean {
  if (buffer.byteLength !== FRAME_FLOATS * 4) return false;
  const view = new Float32Array(buffer);
  if (view[0] !== 5) return false;
  out.playing = view[1] > 0.5;
  out.position = view[2];
  out.duration = view[3];
  out.rmsLeft = view[4];
  out.rmsRight = view[5];
  out.peakLeft = view[6];
  out.peakRight = view[7];
  out.correlation = view[8];
  out.subBass = view[9];
  out.bass = view[10];
  out.mids = view[11];
  out.highs = view[12];
  out.onsetFlux = view[13];
  out.centroid = view[14];
  out.ended = view[15] > 0.5;
  out.momentaryLufs = view[16];
  out.shortTermLufs = view[17];
  out.kick = view[18];
  out.hiHat = view[19];
  out.kickHit = view[20];
  out.snareHit = view[21];
  out.hatHit = view[22];
  const waveStart = HEADER_FLOATS + SPECTRUM_BINS;
  const bandsStart = waveStart + WAVEFORM_SAMPLES;
  const partialsStart = bandsStart + DECON_BANDS * WAVEFORM_SAMPLES;
  out.spectrum.set(view.subarray(HEADER_FLOATS, waveStart));
  out.waveform.set(view.subarray(waveStart, bandsStart));
  out.bandWaves.set(view.subarray(bandsStart, partialsStart));
  out.partials.set(view.subarray(partialsStart, FRAME_FLOATS));
  return true;
}

export function createEmptyFrame(): ParsedVisualizerFrame {
  return {
    playing: false,
    position: 0,
    duration: 0,
    rmsLeft: 0,
    rmsRight: 0,
    peakLeft: 0,
    peakRight: 0,
    correlation: 1,
    subBass: 0,
    bass: 0,
    mids: 0,
    highs: 0,
    onsetFlux: 0,
    kick: 0,
    hiHat: 0,
    kickHit: 0,
    snareHit: 0,
    hatHit: 0,
    centroid: 0,
    ended: false,
    momentaryLufs: SILENT_LUFS,
    shortTermLufs: SILENT_LUFS,
    spectrum: new Float32Array(SPECTRUM_BINS),
    waveform: new Float32Array(WAVEFORM_SAMPLES),
    bandWaves: new Float32Array(DECON_BANDS * WAVEFORM_SAMPLES),
    partials: new Float32Array(FOURIER_PARTIALS * PARTIAL_FLOATS),
  };
}

export interface LiveBeatState {
  beatPulse: number;
  downbeatPulse: number;
  beatInBar: number;
  barNumber: number;
  /** How far through the bar the playhead is, 0 to 1; null without a grid. */
  barPhase: number | null;
  /** Length of the bar playing now; null without a grid. */
  barSeconds: number | null;
  section: TrackSection | null;
}

/** Binary search for the largest index `i` with `sorted[i] <= value`, or -1. */
function lastIndexAtOrBefore(sorted: readonly number[], value: number): number {
  let lo = 0;
  let hi = sorted.length - 1;
  let ans = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >>> 1;
    if (sorted[mid] <= value) {
      ans = mid;
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }
  return ans;
}

/** Gaps between downbeats outside 40 to 240 BPM aren't bars. */
const MIN_BAR_SECONDS = 1;
const MAX_BAR_SECONDS = 6;

/** Evaluates beat/downbeat pulses and active structural section at `positionSec`. */
export function evaluateBeatState(
  structure: BeatStructure | undefined,
  positionSec: number,
): LiveBeatState {
  if (!structure) {
    return {
      beatPulse: 0,
      downbeatPulse: 0,
      beatInBar: 1,
      barNumber: 1,
      barPhase: null,
      barSeconds: null,
      section: null,
    };
  }

  const beatIdx = lastIndexAtOrBefore(structure.beats, positionSec);
  const downIdx = lastIndexAtOrBefore(structure.downbeats, positionSec);

  const beatDt = beatIdx >= 0 ? positionSec - structure.beats[beatIdx] : 99;
  const downDt = downIdx >= 0 ? positionSec - structure.downbeats[downIdx] : 99;

  // Sharp exponential decay: punchy on each beat, longer shockwave on downbeat "1".
  const beatPulse = beatDt >= 0 && beatDt < 0.45 ? Math.exp(-beatDt * 11) : 0;
  const downbeatPulse =
    downDt >= 0 && downDt < 0.9 ? Math.exp(-downDt * 5.2) : 0;

  let beatInBar = 1;
  if (beatIdx >= 0 && downIdx >= 0) {
    const downTime = structure.downbeats[downIdx];
    const downBeatIdx = lastIndexAtOrBefore(structure.beats, downTime + 0.03);
    if (downBeatIdx >= 0 && beatIdx >= downBeatIdx) {
      beatInBar = ((beatIdx - downBeatIdx) % 4) + 1;
    }
  } else if (beatIdx >= 0) {
    beatInBar = (beatIdx % 4) + 1;
  }

  const barNumber =
    downIdx >= 0 ? downIdx + 1 : Math.floor(Math.max(0, beatIdx) / 4) + 1;

  let barPhase: number | null = null;
  let barSeconds: number | null = null;
  const { downbeats } = structure;
  if (downIdx >= 0 && downbeats.length > 1) {
    // The last bar has no following downbeat, so it borrows the one before.
    const from = Math.min(downIdx, downbeats.length - 2);
    const length = downbeats[from + 1] - downbeats[from];
    // A beatless intro isn't one long bar, and a confused grid isn't many.
    if (length >= MIN_BAR_SECONDS && length <= MAX_BAR_SECONDS) {
      barSeconds = length;
      barPhase = (downDt / length) % 1;
    }
  }

  let section: TrackSection | null = null;
  for (const s of structure.sections) {
    if (positionSec >= s.start_sec && positionSec <= s.end_sec) {
      section = s;
      break;
    }
  }

  return {
    beatPulse,
    downbeatPulse,
    beatInBar,
    barNumber,
    barPhase,
    barSeconds,
    section,
  };
}

/** The bar number playing at `positionSec`, counted as `evaluateBeatState` does. */
export function barNumberAt(
  structure: BeatStructure,
  positionSec: number,
): number {
  // Section starts sit on downbeats; allow for rounding in the stored times.
  const at = positionSec + 1e-3;
  const downIdx = lastIndexAtOrBefore(structure.downbeats, at);
  if (downIdx >= 0) return downIdx + 1;
  const beatIdx = lastIndexAtOrBefore(structure.beats, at);
  return Math.floor(Math.max(0, beatIdx) / 4) + 1;
}

const sectionStartBarCache = new WeakMap<BeatStructure, number[]>();

/** The first bar of each of `structure.sections`, in the same order. */
export function sectionStartBars(structure: BeatStructure): number[] {
  let bars = sectionStartBarCache.get(structure);
  if (!bars) {
    bars = structure.sections.map((section) =>
      barNumberAt(structure, section.start_sec),
    );
    sectionStartBarCache.set(structure, bars);
  }
  return bars;
}

export interface SectionPalette {
  primary: number;
  secondary: number;
  accent: number;
  intensity: number;
}

export const SECTION_PALETTES: Record<SectionKind, SectionPalette> = {
  intro: {
    primary: 0x38bdf8,
    secondary: 0x1e3a8a,
    accent: 0x7dd3fc,
    intensity: 0.72,
  },
  verse: {
    primary: 0x22d3ee,
    secondary: 0x6366f1,
    accent: 0xa5f3fc,
    intensity: 0.9,
  },
  buildup: {
    primary: 0xf59e0b,
    secondary: 0xec4899,
    accent: 0xfde68a,
    intensity: 1.12,
  },
  drop: {
    primary: 0xf43f5e,
    secondary: 0x06b6d4,
    accent: 0xffffff,
    intensity: 1.35,
  },
  breakdown: {
    primary: 0xa855f7,
    secondary: 0x14b8a6,
    accent: 0xe9d5ff,
    intensity: 0.8,
  },
  outro: {
    primary: 0x60a5fa,
    secondary: 0x334155,
    accent: 0x93c5fd,
    intensity: 0.65,
  },
};

export const SECTION_COLORS_CSS: Record<SectionKind, string> = {
  intro: "#38bdf8",
  verse: "#22d3ee",
  buildup: "#f59e0b",
  drop: "#f43f5e",
  breakdown: "#a855f7",
  outro: "#64748b",
};
