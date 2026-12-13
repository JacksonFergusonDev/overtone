import { describe, expect, it } from "vitest";
import {
  convertFreqScale,
  formatPreciseTime,
  fractionToHz,
  freqZoomFactor,
  FULL_VIEWPORT,
  highEndViewport,
  isViewportZoomed,
  MIN_FREQ_SPAN,
  MIN_TIME_SPAN,
  panViewport,
  setTimeWindow,
  slicePeaksForViewport,
  timeZoomFactor,
  visibleFrequencyTicks,
  visibleTimeTicks,
  zoomViewport,
} from "./inspectViewport";

describe("inspectViewport", () => {
  it("zooms around an anchor and clamps within [0, 1]", () => {
    const zoomed = zoomViewport(FULL_VIEWPORT, {
      timeFactor: 2,
      freqFactor: 2,
      anchorX: 0.25,
      anchorY: 0.75,
    });
    expect(zoomed.timeEnd - zoomed.timeStart).toBeCloseTo(0.5);
    expect(zoomed.timeStart).toBeCloseTo(0.125);
    expect(zoomed.timeEnd).toBeCloseTo(0.625);
    expect(zoomed.freqEnd - zoomed.freqStart).toBeCloseTo(0.5);
    expect(zoomed.freqStart).toBeCloseTo(0.375);
    expect(zoomed.freqEnd).toBeCloseTo(0.875);
    expect(timeZoomFactor(zoomed)).toBeCloseTo(2);
    expect(freqZoomFactor(zoomed)).toBeCloseTo(2);
    expect(isViewportZoomed(zoomed)).toBe(true);

    // Zooming out past 1x snaps cleanly back to full range.
    const back = zoomViewport(zoomed, { timeFactor: 0.25, freqFactor: 0.25 });
    expect(back).toEqual(FULL_VIEWPORT);
    expect(isViewportZoomed(back)).toBe(false);
  });

  it("caps zoom at the configured maximum factors", () => {
    const deep = zoomViewport(FULL_VIEWPORT, {
      timeFactor: 1000,
      freqFactor: 1000,
      anchorX: 0.5,
      anchorY: 0.5,
    });
    expect(deep.timeEnd - deep.timeStart).toBeCloseTo(MIN_TIME_SPAN);
    expect(deep.freqEnd - deep.freqStart).toBeCloseTo(MIN_FREQ_SPAN);
  });

  it("pans within bounds without changing span", () => {
    const zoomed = setTimeWindow(FULL_VIEWPORT, 0.2, 0.6);
    const pannedRight = panViewport(zoomed, 0.5, 0);
    expect(pannedRight.timeStart).toBeCloseTo(0.4);
    expect(pannedRight.timeEnd).toBeCloseTo(0.8);

    const clampedRight = panViewport(zoomed, 5, 0);
    expect(clampedRight.timeStart).toBeCloseTo(0.6);
    expect(clampedRight.timeEnd).toBeCloseTo(1.0);

    const clampedLeft = panViewport(zoomed, -5, 0);
    expect(clampedLeft.timeStart).toBeCloseTo(0);
    expect(clampedLeft.timeEnd).toBeCloseTo(0.4);
  });

  it("focuses the high-end preset and preserves Hz band across scale switches", () => {
    const high = highEndViewport(FULL_VIEWPORT, 44_100, false, 14_000);
    expect(fractionToHz(high.freqStart, 44_100, false)).toBeCloseTo(14_000, 0);
    expect(high.freqEnd).toBe(1);

    const asLog = convertFreqScale(high, 44_100, false, true);
    expect(fractionToHz(asLog.freqStart, 44_100, true)).toBeCloseTo(14_000, -1);
    expect(asLog.freqEnd).toBeCloseTo(1, 3);
  });

  it("produces denser frequency ticks when zoomed in", () => {
    const full = visibleFrequencyTicks(44_100, false, 0, 1, 320);
    const high = highEndViewport(FULL_VIEWPORT, 44_100, false, 14_000);
    const zoomed = visibleFrequencyTicks(
      44_100,
      false,
      high.freqStart,
      high.freqEnd,
      320,
    );
    expect(full.some((t) => t.hz === 0)).toBe(true);
    expect(zoomed.every((t) => t.hz >= 14_000)).toBe(true);
    expect(zoomed.some((t) => t.hz === 16_000)).toBe(true);
    expect(zoomed.some((t) => t.hz === 18_000)).toBe(true);

    const logTicks = visibleFrequencyTicks(44_100, true, 0, 1, 320);
    expect(logTicks.some((t) => t.hz === 1000)).toBe(true);
    expect(logTicks.some((t) => t.hz === 10_000)).toBe(true);
  });

  it("formats zoomed time ticks with sub-second precision when tight", () => {
    const wide = visibleTimeTicks(300, 0, 1, 800);
    expect(wide.length).toBeGreaterThan(3);
    expect(wide[0].label).toBe("0:00");

    const tight = visibleTimeTicks(100, 0.5, 0.54, 800); // 4 s across 800px
    expect(tight.some((t) => t.label.includes("."))).toBe(true);
    expect(formatPreciseTime(65.25)).toBe("1:05.25");
  });

  it("slices and resamples waveform peaks to the visible time window", () => {
    const buckets: [number, number][] = Array.from({ length: 100 }, (_, i) => [
      -i / 100,
      i / 100,
    ]);
    const sliced = slicePeaksForViewport(buckets, 0.5, 1.0, 10);
    expect(sliced).toHaveLength(10);
    expect(sliced[0][1]).toBeGreaterThanOrEqual(0.5);
    expect(sliced[9][1]).toBeCloseTo(0.99);
  });
});
