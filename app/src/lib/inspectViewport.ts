/**
 * Pure pan/zoom viewport geometry, zoomed time/frequency rulers, and zoomed
 * waveform peak slicing for the dedicated track inspection page.
 */
import {
  DEFAULT_FRAME_HEIGHT,
  frequencyFraction,
  LABEL_PX,
  LOG_MIN_HZ,
  nyquist,
  type FrequencyTick,
} from "./frequency";
import { clockLabel, type Tick } from "./spectrogramAxes";
import { clamp } from "./waveform";

export interface InspectViewport {
  /** Visible time window as fractions of track duration in [0, 1]. */
  timeStart: number;
  timeEnd: number;
  /**
   * Visible frequency window as fractions of the spectrogram's vertical axis
   * in [0, 1], where 0 is the bottom (0 Hz linear / 20 Hz log) and 1 is
   * Nyquist (top of the spectrogram image).
   */
  freqStart: number;
  freqEnd: number;
}

export const FULL_VIEWPORT: InspectViewport = {
  timeStart: 0,
  timeEnd: 1,
  freqStart: 0,
  freqEnd: 1,
};

/** Up to 32x horizontal (time) zoom and 16x vertical (frequency) zoom. */
export const MIN_TIME_SPAN = 1 / 32;
export const MIN_FREQ_SPAN = 1 / 16;

const EPS = 1e-4;

export function isViewportZoomed(vp: InspectViewport): boolean {
  return (
    vp.timeStart > EPS ||
    vp.timeEnd < 1 - EPS ||
    vp.freqStart > EPS ||
    vp.freqEnd < 1 - EPS
  );
}

export function isTimeZoomed(vp: InspectViewport): boolean {
  return vp.timeStart > EPS || vp.timeEnd < 1 - EPS;
}

export function isFreqZoomed(vp: InspectViewport): boolean {
  return vp.freqStart > EPS || vp.freqEnd < 1 - EPS;
}

export function timeZoomFactor(vp: InspectViewport): number {
  return 1 / Math.max(MIN_TIME_SPAN, vp.timeEnd - vp.timeStart);
}

export function freqZoomFactor(vp: InspectViewport): number {
  return 1 / Math.max(MIN_FREQ_SPAN, vp.freqEnd - vp.freqStart);
}

export function clampRange(
  start: number,
  end: number,
  minSpan: number,
): [number, number] {
  const lo = Math.min(start, end);
  const hi = Math.max(start, end);
  const span = clamp(hi - lo, minSpan, 1);
  if (span >= 1 - EPS) return [0, 1];
  const clampedStart = clamp(lo, 0, 1 - span);
  return [clampedStart, clampedStart + span];
}

export function zoomRange(
  start: number,
  end: number,
  factor: number,
  anchor: number,
  minSpan: number,
): [number, number] {
  if (!(factor > 0) || !Number.isFinite(factor)) return [start, end];
  const a = clamp(anchor, 0, 1);
  const span = Math.max(minSpan, end - start);
  const nextSpan = clamp(span / factor, minSpan, 1);
  if (nextSpan >= 1 - EPS) return [0, 1];
  const pivot = start + a * span;
  const nextStart = clamp(pivot - a * nextSpan, 0, 1 - nextSpan);
  return [nextStart, nextStart + nextSpan];
}

export function panRange(
  start: number,
  end: number,
  deltaOfVisibleSpan: number,
): [number, number] {
  const span = end - start;
  if (span >= 1 - EPS) return [0, 1];
  const nextStart = clamp(start + deltaOfVisibleSpan * span, 0, 1 - span);
  return [nextStart, nextStart + span];
}

export function zoomViewport(
  vp: InspectViewport,
  options: {
    timeFactor?: number;
    freqFactor?: number;
    anchorX?: number;
    anchorY?: number;
  },
): InspectViewport {
  const [timeStart, timeEnd] = options.timeFactor
    ? zoomRange(
        vp.timeStart,
        vp.timeEnd,
        options.timeFactor,
        options.anchorX ?? 0.5,
        MIN_TIME_SPAN,
      )
    : [vp.timeStart, vp.timeEnd];
  const [freqStart, freqEnd] = options.freqFactor
    ? zoomRange(
        vp.freqStart,
        vp.freqEnd,
        options.freqFactor,
        options.anchorY ?? 0.5,
        MIN_FREQ_SPAN,
      )
    : [vp.freqStart, vp.freqEnd];
  return { timeStart, timeEnd, freqStart, freqEnd };
}

export function panViewport(
  vp: InspectViewport,
  deltaTimeFrac: number,
  deltaFreqFrac: number,
): InspectViewport {
  const [timeStart, timeEnd] = panRange(
    vp.timeStart,
    vp.timeEnd,
    deltaTimeFrac,
  );
  const [freqStart, freqEnd] = panRange(
    vp.freqStart,
    vp.freqEnd,
    deltaFreqFrac,
  );
  return { timeStart, timeEnd, freqStart, freqEnd };
}

export function setTimeWindow(
  vp: InspectViewport,
  start: number,
  end: number,
): InspectViewport {
  const [timeStart, timeEnd] = clampRange(start, end, MIN_TIME_SPAN);
  return { ...vp, timeStart, timeEnd };
}

/** Inverse of `frequencyFraction`: maps axis fraction [0, 1] back to Hz. */
export function fractionToHz(
  fraction: number,
  sampleRateHz: number,
  log: boolean,
): number {
  const f = clamp(fraction, 0, 1);
  const top = nyquist(sampleRateHz);
  if (log) {
    if (top <= LOG_MIN_HZ) return top;
    return LOG_MIN_HZ * Math.pow(top / LOG_MIN_HZ, f);
  }
  return f * top;
}

/**
 * Preserves the visible frequency band in Hz when toggling between Linear
 * and Log scales, keeping a full-range viewport untouched.
 */
export function convertFreqScale(
  vp: InspectViewport,
  sampleRateHz: number,
  fromLog: boolean,
  toLog: boolean,
): InspectViewport {
  if (fromLog === toLog || !isFreqZoomed(vp)) return vp;
  const hzLo = fractionToHz(vp.freqStart, sampleRateHz, fromLog);
  const hzHi = fractionToHz(vp.freqEnd, sampleRateHz, fromLog);
  const nextLo = frequencyFraction(hzLo, sampleRateHz, toLog);
  const nextHi = frequencyFraction(hzHi, sampleRateHz, toLog);
  const [freqStart, freqEnd] = clampRange(nextLo, nextHi, MIN_FREQ_SPAN);
  return { ...vp, freqStart, freqEnd };
}

/** Focuses the spectrogram's vertical axis on the upper treble shelf (default 14 kHz to Nyquist). */
export function highEndViewport(
  vp: InspectViewport,
  sampleRateHz: number,
  log: boolean,
  lowHz = 14_000,
): InspectViewport {
  const top = nyquist(sampleRateHz);
  if (top <= lowHz + 1_000) {
    return { ...vp, freqStart: 0, freqEnd: 1 };
  }
  const start = frequencyFraction(lowHz, sampleRateHz, log);
  const [freqStart, freqEnd] = clampRange(start, 1, MIN_FREQ_SPAN);
  return { ...vp, freqStart, freqEnd };
}

function kHzLabel(hz: number): string {
  const khz = hz / 1000;
  if (khz === 0) return "0";
  if (Number.isInteger(khz)) return String(khz);
  return String(Number(khz.toFixed(2)));
}

const LINEAR_STEPS_HZ = [100, 200, 500, 1000, 2000, 5000, 10_000, 20_000];
const LOG_PRIMARY_HZ = [
  20, 50, 100, 200, 500, 1000, 2000, 5000, 10_000, 20_000, 50_000,
];
const LOG_SECONDARY_HZ = [
  30, 75, 150, 300, 750, 1500, 3000, 4000, 6000, 8000, 12_000, 14_000, 16_000,
  18_000, 22_000, 24_000, 30_000, 40_000, 48_000, 60_000, 80_000, 96_000,
];

/**
 * Frequency axis ticks for the currently visible `[freqStart, freqEnd]` band.
 * `fraction` is 0 at the bottom of the frame and 1 at the top.
 */
export function visibleFrequencyTicks(
  sampleRateHz: number,
  log: boolean,
  freqStart: number,
  freqEnd: number,
  heightPx: number = DEFAULT_FRAME_HEIGHT,
): FrequencyTick[] {
  const span = freqEnd - freqStart;
  if (!(span > 0) || !(heightPx > 0)) return [];
  const top = nyquist(sampleRateHz);
  const hzLo = fractionToHz(freqStart, sampleRateHz, log);
  const hzHi = fractionToHz(freqEnd, sampleRateHz, log);

  const toLocal = (hz: number): number =>
    (frequencyFraction(hz, sampleRateHz, log) - freqStart) / span;

  if (!log) {
    const hzSpan = Math.max(1, hzHi - hzLo);
    const pxPerHz = heightPx / hzSpan;
    const minSpacingPx = 2.8 * LABEL_PX;
    const step =
      LINEAR_STEPS_HZ.find((s) => pxPerHz * s >= minSpacingPx) ??
      LINEAR_STEPS_HZ[LINEAR_STEPS_HZ.length - 1];
    const hzList: number[] = [];
    const first = Math.ceil(hzLo / step) * step;
    for (let hz = first; hz <= hzHi + 1e-3; hz += step) {
      if (hz >= hzLo - 1e-3 && hz <= top + 1e-3) {
        hzList.push(Math.min(top, Math.round(hz)));
      }
    }
    // Include Nyquist at the top edge if it clears the previous tick.
    if (freqEnd >= 1 - EPS) {
      const last = hzList[hzList.length - 1];
      if (last === undefined || (top - last) * pxPerHz >= LABEL_PX * 1.4) {
        if (last !== top) hzList.push(top);
      }
    }
    return hzList.map((hz) => ({
      hz,
      label: kHzLabel(hz),
      fraction: clamp(toLocal(hz), 0, 1),
    }));
  }

  // Logarithmic axis: place primary ticks first, then fill gaps with secondary ticks.
  const minSpacingPx = 2.4 * LABEL_PX;
  const accepted: { hz: number; px: number }[] = [];
  const tryAdd = (hz: number) => {
    if (hz < hzLo * 0.999 || hz > hzHi * 1.001 || hz > top) return;
    const frac = toLocal(hz);
    if (frac < -EPS || frac > 1 + EPS) return;
    const px = frac * heightPx;
    if (accepted.some((a) => Math.abs(a.px - px) < minSpacingPx)) return;
    accepted.push({ hz, px });
  };
  for (const hz of LOG_PRIMARY_HZ) tryAdd(hz);
  for (const hz of LOG_SECONDARY_HZ) tryAdd(hz);
  accepted.sort((a, b) => a.hz - b.hz);
  return accepted.map(({ hz }) => ({
    hz,
    label: kHzLabel(hz),
    fraction: clamp(toLocal(hz), 0, 1),
  }));
}

const ZOOMED_TIME_STEPS = [
  0.25, 0.5, 1, 2, 5, 10, 15, 20, 30, 60, 120, 300, 600, 1200, 1800,
];
const TIME_LABEL_PX = 34;

export function formatTimeTick(seconds: number, subSecond: boolean): string {
  if (!subSecond) return clockLabel(seconds);
  const clamped = Math.max(0, seconds);
  const mins = Math.floor(clamped / 60);
  const secs = clamped - mins * 60;
  return `${mins}:${secs.toFixed(1).padStart(4, "0")}`;
}

export function formatPreciseTime(seconds: number): string {
  const clamped = Math.max(0, seconds);
  const mins = Math.floor(clamped / 60);
  const secs = clamped - mins * 60;
  return `${mins}:${secs.toFixed(2).padStart(5, "0")}`;
}

export interface TimeTick extends Tick {
  seconds: number;
}

/** Time ticks for the visible `[timeStart, timeEnd]` window across `widthPx`. */
export function visibleTimeTicks(
  durationSec: number,
  timeStart: number,
  timeEnd: number,
  widthPx: number,
): TimeTick[] {
  const spanFrac = timeEnd - timeStart;
  const startSec = timeStart * durationSec;
  const endSec = timeEnd * durationSec;
  const spanSec = endSec - startSec;
  if (
    !(durationSec > 0) ||
    !(spanFrac > 0) ||
    !(spanSec > 0) ||
    !(widthPx > 0)
  ) {
    return [];
  }
  const pxPerSec = widthPx / spanSec;
  const step =
    ZOOMED_TIME_STEPS.find((s) => pxPerSec * s >= TIME_LABEL_PX * 1.6) ??
    ZOOMED_TIME_STEPS[ZOOMED_TIME_STEPS.length - 1];
  const subSecond = step < 1;
  const ticks: TimeTick[] = [];
  const first = Math.ceil(startSec / step) * step;
  for (let t = first; t <= endSec + 1e-6; t += step) {
    const frac = (t - startSec) / spanSec;
    if (frac >= -EPS && frac <= 1 + EPS) {
      ticks.push({
        seconds: t,
        fraction: clamp(frac, 0, 1),
        label: formatTimeTick(t, subSecond),
      });
    }
  }
  return ticks;
}

/**
 * Resamples only the `[timeStart, timeEnd]` portion of `buckets` into
 * `columns` min/max bars, keeping the zoomed waveform aligned with the
 * spectrogram's horizontal window.
 */
export function slicePeaksForViewport(
  buckets: readonly (readonly [number, number])[],
  timeStart: number,
  timeEnd: number,
  columns: number,
): [number, number][] {
  const count = buckets.length;
  const n = Math.max(0, Math.floor(columns));
  if (count === 0 || n === 0) return [];
  const startIdx = clamp(timeStart, 0, 1) * count;
  const endIdx = clamp(timeEnd, 0, 1) * count;
  const span = endIdx - startIdx;
  if (!(span > 0)) return [];
  const out: [number, number][] = new Array(n);
  for (let col = 0; col < n; col += 1) {
    const lo = Math.floor(startIdx + (col * span) / n);
    const hi = Math.max(lo + 1, Math.floor(startIdx + ((col + 1) * span) / n));
    let min = 1;
    let max = -1;
    const clampedLo = clamp(lo, 0, count - 1);
    const clampedHi = clamp(hi, clampedLo + 1, count);
    for (let i = clampedLo; i < clampedHi; i += 1) {
      const [bMin, bMax] = buckets[i];
      if (bMin < min) min = bMin;
      if (bMax > max) max = bMax;
    }
    out[col] = [clamp(min, -1, 1), clamp(max, -1, 1)];
  }
  return out;
}
