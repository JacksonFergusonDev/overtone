import { INSTRUMENTS } from "../../lib/arrangement";
import type { MusicMap } from "../../lib/types";
import { SECTION_COLORS_CSS } from "../../lib/visualizer/beatState";
import { curveLevel } from "../../lib/visualizer/musicMap";
import { canvasSize, clamp, timeToX } from "../../lib/waveform";
import { LANE_COLORS } from "../Waveform";

export const BAR = 2;
export const GAP = 1;
export const LANE_ROW_H = 20;
export const LANE_GAP = 2;
export const LANES_TOTAL_H =
  INSTRUMENTS.length * LANE_ROW_H + (INSTRUMENTS.length - 1) * LANE_GAP;

/** Quantization matching `crates/model/src/music_map.rs` (`loudness_lufs`). */
const LOUDNESS_FLOOR_LUFS = -70;
const LOUDNESS_STEPS_PER_LU = 3;

export function loudnessLufsAt(map: MusicMap, sec: number): number {
  const norm = curveLevel(map, map.loudness, sec);
  return LOUDNESS_FLOOR_LUFS + (norm * 255) / LOUDNESS_STEPS_PER_LU;
}

export function barsInRange(map: MusicMap, start: number, end: number): number {
  return map.bars.filter((b) => b >= start - 0.01 && b < end - 0.01).length;
}

export interface OverviewDrawParams {
  width: number;
  height: number;
  ratio: number;
  duration: number;
  columns: readonly [number, number][] | null;
  map: MusicMap | undefined;
  playheadSec: number | null;
  colors: {
    rest: string;
    played: string;
    playhead: string;
  };
}

export function drawOverviewCanvas(
  ctx: CanvasRenderingContext2D,
  params: OverviewDrawParams,
): void {
  const { width, height, ratio, duration, columns, map, playheadSec, colors } =
    params;
  ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
  ctx.clearRect(0, 0, width, height);

  if (map && duration > 0) {
    for (const section of map.sections) {
      const left = timeToX(section.start_sec, duration, width);
      const right = timeToX(section.end_sec, duration, width);
      const w = Math.max(1, right - left);
      ctx.fillStyle = SECTION_COLORS_CSS[section.kind];
      ctx.globalAlpha = 0.14;
      ctx.fillRect(left, 0, w, height);
      ctx.globalAlpha = 0.85;
      ctx.fillRect(left, 0, Math.max(1, w - 1), 3);
    }
    ctx.globalAlpha = 1;
  }

  const mid = (height + 3) / 2;
  const half = (height - 5) / 2;
  const playedX =
    playheadSec !== null && duration > 0
      ? timeToX(playheadSec, duration, width)
      : -1;

  if (columns) {
    columns.forEach(([min, max], index) => {
      const x = index * 2;
      const y0 = mid - Math.max(max, 0.03) * half;
      const y1 = mid - Math.min(min, -0.03) * half;
      ctx.fillStyle =
        playedX >= 0 && x <= playedX ? colors.played : colors.rest;
      ctx.fillRect(x, y0, 1.5, Math.max(1, y1 - y0));
    });
  } else {
    ctx.fillStyle = colors.rest;
    ctx.fillRect(0, mid - 0.5, width, 1);
  }

  if (playedX >= 0) {
    ctx.fillStyle = colors.playhead;
    ctx.fillRect(Math.min(width - 1, playedX), 0, 1.5, height);
  }
}

export interface ExpandedWaveDrawParams {
  width: number;
  height: number;
  ratio: number;
  duration: number;
  startSec: number;
  endSec: number;
  spanSec: number;
  visibleColumns: readonly [number, number][] | null;
  map: MusicMap | undefined;
  layers: {
    sections: boolean;
    beats: boolean;
    loudness: boolean;
  };
  leadingSilenceMs: number | null;
  hoverSec: number | null;
  playheadSec: number | null;
  colors: {
    played: string;
    rest: string;
    playhead: string;
    ink: string;
    monoFont: string;
  };
}

export function drawExpandedWaveCanvas(
  ctx: CanvasRenderingContext2D,
  params: ExpandedWaveDrawParams,
): void {
  const {
    width: w,
    height: h,
    ratio,
    duration,
    startSec,
    endSec,
    spanSec,
    visibleColumns,
    map,
    layers,
    leadingSilenceMs,
    hoverSec,
    playheadSec,
    colors,
  } = params;
  const secToX = (sec: number) => ((sec - startSec) / spanSec) * w;

  ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
  ctx.clearRect(0, 0, w, h);

  // Section background tint.
  if (map && layers.sections && duration > 0) {
    for (const section of map.sections) {
      if (section.end_sec < startSec || section.start_sec > endSec) {
        continue;
      }
      const x0 = Math.max(0, secToX(section.start_sec));
      const x1 = Math.min(w, secToX(section.end_sec));
      ctx.fillStyle = SECTION_COLORS_CSS[section.kind];
      ctx.globalAlpha = 0.08;
      ctx.fillRect(x0, 0, Math.max(1, x1 - x0), h);
    }
    ctx.globalAlpha = 1;
  }

  // Leading silence marker if >= 500 ms.
  if (leadingSilenceMs !== null && leadingSilenceMs >= 500 && duration > 0) {
    const silenceEndSec = leadingSilenceMs / 1000;
    if (silenceEndSec > startSec) {
      const x0 = Math.max(0, secToX(0));
      const x1 = Math.min(w, secToX(silenceEndSec));
      if (x1 > x0) {
        ctx.fillStyle = "rgba(245, 158, 11, 0.14)";
        ctx.fillRect(x0, 0, x1 - x0, h);
        ctx.fillStyle = "rgba(245, 158, 11, 0.7)";
        ctx.fillRect(x1 - 1, 0, 1, h);
      }
    }
  }

  // Beat, bar, and phrase grid.
  const gridTop = map && layers.beats ? 16 : 0;
  if (map && layers.beats && duration > 0) {
    const phraseSet = new Set(map.phrase_starts.map((t) => Math.round(t * 20)));
    // Individual beats when zoomed enough that beats are >= 12px apart.
    if (map.beats.length > 1) {
      const avgBeatSec = duration / map.beats.length;
      const pxPerBeat = (avgBeatSec / spanSec) * w;
      if (pxPerBeat >= 12) {
        ctx.fillStyle = "rgba(148, 163, 184, 0.12)";
        for (const beat of map.beats) {
          if (beat < startSec) continue;
          if (beat > endSec) break;
          ctx.fillRect(Math.round(secToX(beat)), gridTop, 1, h - gridTop);
        }
      }
    }

    // Bars + bar numbers + stronger phrase starts.
    ctx.font = `10px ${colors.monoFont}`;
    ctx.textBaseline = "top";
    let lastLabelX = -100;
    for (let i = 0; i < map.bars.length; i += 1) {
      const barSec = map.bars[i];
      if (barSec < startSec) continue;
      if (barSec > endSec) break;
      const x = Math.round(secToX(barSec));
      const isPhrase = phraseSet.has(Math.round(barSec * 20));
      ctx.fillStyle = isPhrase
        ? `rgba(${colors.ink}, 0.28)`
        : "rgba(148, 163, 184, 0.14)";
      ctx.fillRect(x, isPhrase ? 0 : gridTop, 1, isPhrase ? h : h - gridTop);
      const barNum = i + 1;
      if ((isPhrase || x - lastLabelX >= 34) && x - lastLabelX >= 26) {
        ctx.fillStyle = isPhrase
          ? `rgba(${colors.ink}, 0.72)`
          : "rgba(148, 163, 184, 0.55)";
        ctx.fillText(String(barNum), x + 3, 2);
        lastLabelX = x;
      }
    }
  }

  // Waveform bars.
  const waveTop = gridTop + 2;
  const waveBottom = h - 4;
  const mid = (waveTop + waveBottom) / 2;
  const half = (waveBottom - waveTop) / 2;
  const playX = playheadSec !== null && duration > 0 ? secToX(playheadSec) : -1;

  if (!visibleColumns) {
    ctx.fillStyle = colors.rest;
    ctx.fillRect(0, mid - 0.5, w, 1);
  } else {
    visibleColumns.forEach(([min, max], index) => {
      const x = index * (BAR + GAP);
      const y0 = mid - Math.max(max, 0.02) * half;
      const y1 = mid - Math.min(min, -0.02) * half;
      ctx.fillStyle =
        playX >= 0 && x + BAR <= playX ? colors.played : colors.rest;
      ctx.fillRect(x, y0, BAR, Math.max(1, y1 - y0));
    });
  }

  // Optional short-term loudness (3 s LUFS) curve overlay.
  if (map && layers.loudness && map.loudness.length > 0 && duration > 0) {
    const steps = Math.max(2, Math.floor(w / 3));
    ctx.beginPath();
    for (let i = 0; i <= steps; i += 1) {
      const x = (i / steps) * w;
      const sec = startSec + (i / steps) * spanSec;
      const lufs = loudnessLufsAt(map, sec);
      // Map -40..0 LUFS cleanly onto the waveform height.
      const norm = clamp((lufs + 40) / 40, 0, 1);
      const y = waveBottom - norm * (waveBottom - waveTop);
      if (i === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    }
    ctx.strokeStyle = "#fbbf24";
    ctx.lineWidth = 1.5;
    ctx.globalAlpha = 0.88;
    ctx.stroke();
    ctx.globalAlpha = 1;
  }

  // Synced hover hairline.
  if (hoverSec !== null && hoverSec >= startSec && hoverSec <= endSec) {
    const hx = Math.round(secToX(hoverSec));
    ctx.fillStyle = `rgba(${colors.ink}, 0.45)`;
    ctx.fillRect(hx, 0, 1, h);
  }

  // Live playhead.
  if (playX >= 0 && playX <= w) {
    ctx.fillStyle = colors.playhead;
    ctx.fillRect(Math.min(w - 1.5, playX), 0, 1.5, h);
  }
}

export interface InstrumentLanesDrawParams {
  width: number;
  ratio: number;
  duration: number;
  startSec: number;
  endSec: number;
  spanSec: number;
  map: MusicMap;
  breaks: readonly { from: number; to: number }[];
  showBeats: boolean;
  hoverSec: number | null;
  playheadSec: number | null;
  colors: {
    playhead: string;
    ink: string;
  };
}

export function drawInstrumentLanesCanvas(
  ctx: CanvasRenderingContext2D,
  params: InstrumentLanesDrawParams,
): void {
  const {
    width: w,
    ratio,
    duration,
    startSec,
    endSec,
    spanSec,
    map,
    breaks,
    showBeats,
    hoverSec,
    playheadSec,
    colors,
  } = params;
  const secToX = (sec: number) => ((sec - startSec) / spanSec) * w;

  ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
  ctx.clearRect(0, 0, w, LANES_TOTAL_H);

  // Subtle row backgrounds.
  INSTRUMENTS.forEach((instrument, row) => {
    const top = row * (LANE_ROW_H + LANE_GAP);
    ctx.fillStyle = `rgba(${colors.ink}, 0.025)`;
    ctx.fillRect(0, top, w, LANE_ROW_H);

    const lane = map.instruments.find((l) => l.instrument === instrument);
    if (!lane || duration <= 0) return;

    // Active spans as soft tint.
    ctx.fillStyle = LANE_COLORS[instrument];
    ctx.globalAlpha = 0.14;
    for (const span of lane.spans) {
      if (span.end_sec < startSec || span.start_sec > endSec) continue;
      const x0 = Math.max(0, secToX(span.start_sec));
      const x1 = Math.min(w, secToX(span.end_sec));
      ctx.fillRect(x0, top, Math.max(1, x1 - x0), LANE_ROW_H);
    }

    // Continuous activity ribbon.
    const stepPx = 2;
    const cols = Math.max(1, Math.floor(w / stepPx));
    ctx.beginPath();
    ctx.moveTo(0, top + LANE_ROW_H);
    for (let c = 0; c <= cols; c += 1) {
      const x = Math.min(w, c * stepPx);
      const sec = startSec + (x / w) * spanSec;
      const level = curveLevel(map, lane.activity, sec);
      const y = top + LANE_ROW_H - level * (LANE_ROW_H - 3);
      ctx.lineTo(x, y);
    }
    ctx.lineTo(w, top + LANE_ROW_H);
    ctx.closePath();
    ctx.fillStyle = LANE_COLORS[instrument];
    ctx.globalAlpha = 0.65;
    ctx.fill();

    // Crisp top contour.
    ctx.globalAlpha = 0.95;
    ctx.strokeStyle = LANE_COLORS[instrument];
    ctx.lineWidth = 1;
    ctx.beginPath();
    for (let c = 0; c <= cols; c += 1) {
      const x = Math.min(w, c * stepPx);
      const sec = startSec + (x / w) * spanSec;
      const level = curveLevel(map, lane.activity, sec);
      const y = top + LANE_ROW_H - level * (LANE_ROW_H - 3);
      if (c === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    }
    ctx.stroke();
    ctx.globalAlpha = 1;

    // Subtle drum-break marker along the bottom of the drum lane.
    if (instrument === "drum" && breaks.length > 0) {
      ctx.fillStyle = `rgba(${colors.ink}, 0.28)`;
      for (const br of breaks) {
        const bStart = map.bars[br.from - 1];
        const bEnd = map.bars[br.to] ?? duration;
        if (bStart === undefined || bEnd < startSec || bStart > endSec) {
          continue;
        }
        const x0 = Math.max(0, secToX(bStart));
        const x1 = Math.min(w, secToX(bEnd));
        ctx.fillRect(x0, top + LANE_ROW_H - 2, Math.max(1, x1 - x0), 2);
      }
    }
  });

  // Faint phrase grid lines carried down through the lanes.
  if (showBeats && duration > 0) {
    ctx.fillStyle = `rgba(${colors.ink}, 0.14)`;
    for (const p of map.phrase_starts) {
      if (p < startSec) continue;
      if (p > endSec) break;
      ctx.fillRect(Math.round(secToX(p)), 0, 1, LANES_TOTAL_H);
    }
  }

  // Synced hover hairline.
  if (hoverSec !== null && hoverSec >= startSec && hoverSec <= endSec) {
    ctx.fillStyle = `rgba(${colors.ink}, 0.45)`;
    ctx.fillRect(Math.round(secToX(hoverSec)), 0, 1, LANES_TOTAL_H);
  }

  // Live playhead.
  if (playheadSec !== null && duration > 0) {
    const playX = secToX(playheadSec);
    if (playX >= 0 && playX <= w) {
      ctx.fillStyle = colors.playhead;
      ctx.fillRect(Math.min(w - 1.5, playX), 0, 1.5, LANES_TOTAL_H);
    }
  }
}

/**
 * Sizes a canvas for the screen's pixel density and draws it, then again every
 * frame while `playing`. Returns how to stop, for an effect to clean up with.
 */
export function drawCanvas(
  canvas: HTMLCanvasElement,
  { width, height }: { width: number; height: number },
  playing: boolean,
  draw: (ctx: CanvasRenderingContext2D, ratio: number) => void,
): (() => void) | undefined {
  const ratio = window.devicePixelRatio || 1;
  const backing = canvasSize(width, height, ratio);
  if (canvas.width !== backing.width) canvas.width = backing.width;
  if (canvas.height !== backing.height) canvas.height = backing.height;

  const render = () => {
    const ctx = canvas.getContext("2d");
    if (ctx) draw(ctx, ratio);
  };

  render();
  if (!playing) return;
  let frame = requestAnimationFrame(function tick() {
    render();
    frame = requestAnimationFrame(tick);
  });
  return () => cancelAnimationFrame(frame);
}
