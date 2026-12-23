import { useEffect, useMemo, useRef, useState, type PointerEvent } from "react";
import {
  describeMoment,
  INSTRUMENTS,
  kindName,
  sectionAt,
} from "../lib/arrangement";
import { formatClock } from "../lib/format";
import type { Instrument, MusicMap, TrackId } from "../lib/types";
import { SECTION_COLORS_CSS } from "../lib/visualizer/beatState";
import { curveLevel } from "../lib/visualizer/musicMap";
import { canvasSize, resamplePeaks, timeToX, xToTime } from "../lib/waveform";
import { useSets } from "../store/sets";
import { loadCheckWaveform, useCheck } from "../store/check";
import { loadWaveform, useLibrary } from "../store/library";
import { useMusicMap } from "../store/musicMaps";
import { playbackClock, seek, usePlayer } from "../store/player";
import { cssVar } from "../lib/cssVar";
import { useTheme } from "../store/theme";

const BAR = 2;
const GAP = 1;

/** With a track map: the section strip on top and the instrument lanes below. */
const BAND_H = 3;
const LANE_H = 2;
const LANE_GAP = 1;
const LANES_H =
  INSTRUMENTS.length * LANE_H + (INSTRUMENTS.length - 1) * LANE_GAP;
const WAVE_TOP = BAND_H + 2;
const WAVE_BOTTOM_GAP = LANES_H + 3;

export const LANE_COLORS: Record<Instrument, string> = {
  vocal: "#f472b6",
  drum: "#f59e0b",
  bass: "#38bdf8",
  other: "#a3e635",
};

/**
 * Draws what doesn't change while playing: section tints and strip, phrase
 * ticks, and instrument lanes. Kept on its own canvas and copied each frame.
 */
function drawMap(
  layer: HTMLCanvasElement,
  map: MusicMap,
  cssWidth: number,
  cssHeight: number,
  duration: number,
  ratio: number,
): void {
  const context = layer.getContext("2d");
  if (!context) return;
  context.setTransform(ratio, 0, 0, ratio, 0, 0);
  context.clearRect(0, 0, cssWidth, cssHeight);
  const x = (sec: number) => timeToX(sec, duration, cssWidth);

  for (const section of map.sections) {
    const left = x(section.start_sec);
    const width = Math.max(1, x(section.end_sec) - left);
    context.fillStyle = SECTION_COLORS_CSS[section.kind];
    context.globalAlpha = 0.09;
    context.fillRect(left, 0, width, cssHeight - WAVE_BOTTOM_GAP);
    context.globalAlpha = 0.9;
    context.fillRect(left, 0, Math.max(1, width - 1), BAND_H);
  }

  context.fillStyle = cssVar("--muted", "#94a3b8");
  context.globalAlpha = 0.45;
  for (const start of map.phrase_starts) {
    context.fillRect(Math.round(x(start)), BAND_H, 1, 2);
  }

  const columns = Math.max(1, Math.floor(cssWidth / (BAR + GAP)));
  const step = duration / columns;
  INSTRUMENTS.forEach((instrument, row) => {
    const lane = map.instruments.find((l) => l.instrument === instrument);
    if (!lane) return;
    const top = cssHeight - LANES_H + row * (LANE_H + LANE_GAP);
    context.fillStyle = LANE_COLORS[instrument];
    for (let column = 0; column < columns; column += 1) {
      const level = curveLevel(map, lane.activity, (column + 0.5) * step);
      if (level < 0.08) continue;
      context.globalAlpha = 0.25 + 0.75 * level;
      context.fillRect(column * (BAR + GAP), top, BAR + GAP, LANE_H);
    }
  });
  context.globalAlpha = 1;
}

function draw(
  canvas: HTMLCanvasElement,
  columns: [number, number][] | null,
  cssWidth: number,
  cssHeight: number,
  playedX: number,
  layer: HTMLCanvasElement | null,
): void {
  const context = canvas.getContext("2d");
  if (!context) return;
  const ratio = canvas.width / Math.max(1, cssWidth);
  context.setTransform(1, 0, 0, 1, 0, 0);
  context.clearRect(0, 0, canvas.width, canvas.height);
  if (layer) context.drawImage(layer, 0, 0);
  context.setTransform(ratio, 0, 0, ratio, 0, 0);
  const played = cssVar("--wave-played", "#f472b6");
  const rest = cssVar("--wave", "#475569");
  const top = layer ? WAVE_TOP : 0;
  const bottom = layer ? cssHeight - WAVE_BOTTOM_GAP : cssHeight;
  const mid = (top + bottom) / 2;
  const half = (bottom - top) / 2;
  if (!columns) {
    // No peaks yet: a flat line still shows progress.
    context.fillStyle = rest;
    context.fillRect(0, mid - 0.5, cssWidth, 1);
    context.fillStyle = played;
    context.fillRect(0, mid - 0.5, playedX, 1);
  } else {
    columns.forEach(([min, max], index) => {
      const x = index * (BAR + GAP);
      const y0 = mid - Math.max(max, 0.02) * half;
      const y1 = mid - Math.min(min, -0.02) * half;
      context.fillStyle = x + BAR <= playedX ? played : rest;
      context.fillRect(x, y0, BAR, Math.max(1, y1 - y0));
    });
  }
  context.fillStyle = cssVar("--text", "#e5e7eb");
  context.fillRect(Math.min(cssWidth - 1, playedX), 0, 1, cssHeight);
}

/**
 * Canvas scrubber: click or drag to seek; the played part is tinted. With
 * a track map it also shows the sections, phrase starts, and where each
 * instrument plays, and hovering names the moment under the pointer.
 */
export function Waveform({
  trackId,
  checkId = null,
  setPath,
}: {
  trackId: TrackId | null;
  checkId?: number | null;
  setPath?: string;
}) {
  const libraryPeaks = useLibrary((s) =>
    trackId === null ? undefined : s.waveforms.get(trackId),
  );
  const checkPeaks = useCheck((s) =>
    checkId === null ? undefined : s.waveforms.get(checkId),
  );
  const analysis = useSets((state) =>
    setPath ? state.analyses.get(setPath) : undefined,
  );
  const peaks = trackId !== null ? libraryPeaks : checkPeaks;
  const buckets =
    typeof analysis === "object" ? analysis.waveform : peaks?.buckets;
  const map = useMusicMap(trackId);
  const theme = useTheme((s) => s.theme);
  const playing = usePlayer((s) => s.playing);
  const duration = usePlayer((s) => s.duration);
  const position = usePlayer((s) => s.position);
  const wrapRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const dragging = useRef(false);
  const [size, setSize] = useState({ width: 0, height: 0 });
  const [hover, setHover] = useState<{ x: number; text: string } | null>(null);

  // Loads it again once the cache has dropped it, or when a reload replaces
  // the track after a failed load.
  const missing = trackId !== null && libraryPeaks === undefined;
  const track = useLibrary((s) =>
    trackId === null ? undefined : s.tracks.get(trackId),
  );
  useEffect(() => {
    if (trackId !== null) void loadWaveform(trackId);
    else if (checkId !== null) void loadCheckWaveform(checkId);
  }, [trackId, checkId, missing, track]);

  useEffect(() => {
    const element = wrapRef.current;
    if (!element || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (rect) setSize({ width: rect.width, height: rect.height });
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const columns = useMemo(
    () =>
      buckets && size.width > 0
        ? resamplePeaks(buckets, Math.floor(size.width / (BAR + GAP)))
        : null,
    [buckets, size.width],
  );

  const length = duration > 0 ? duration : (map?.duration_sec ?? 0);
  const layer = useMemo(() => {
    if (!map || size.width === 0 || length <= 0) return null;
    if (typeof document === "undefined") return null;
    const ratio = window.devicePixelRatio || 1;
    const backing = canvasSize(size.width, size.height, ratio);
    const canvas = document.createElement("canvas");
    canvas.width = backing.width;
    canvas.height = backing.height;
    drawMap(canvas, map, size.width, size.height, length, ratio);
    return canvas;
    // eslint-disable-next-line react-hooks/exhaustive-deps -- drawMap reads the theme's colors
  }, [map, size, length, theme]);

  // Redraw on resize, new peaks, or seeks; while playing, every frame.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || size.width === 0) return;
    const backing = canvasSize(
      size.width,
      size.height,
      window.devicePixelRatio || 1,
    );
    if (canvas.width !== backing.width) canvas.width = backing.width;
    if (canvas.height !== backing.height) canvas.height = backing.height;
    const render = () => {
      const clock = playbackClock();
      const now =
        trackId !== null || checkId !== null || setPath
          ? clock.position
          : position;
      const total = clock.duration > 0 ? clock.duration : duration;
      draw(
        canvas,
        columns,
        size.width,
        size.height,
        timeToX(now, total, size.width),
        layer,
      );
    };
    render();
    if (!playing) return;
    let frame = requestAnimationFrame(function tick() {
      render();
      frame = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(frame);
  }, [
    columns,
    size,
    playing,
    position,
    duration,
    trackId,
    checkId,
    setPath,
    layer,
    theme,
  ]);

  const timeAt = (event: PointerEvent<HTMLDivElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    const clock = playbackClock();
    const total = clock.duration > 0 ? clock.duration : duration;
    return {
      x: event.clientX - rect.left,
      sec: xToTime(event.clientX - rect.left, rect.width, total),
    };
  };

  const canSeek = trackId !== null || !!setPath;
  const section = map ? sectionAt(map, position) : null;
  const valueText = `${formatClock(position)} of ${formatClock(duration)}${
    section ? `, ${kindName(section.kind)}` : ""
  }`;

  return (
    <div
      ref={wrapRef}
      className={`waveform${!canSeek ? " disabled" : ""}${
        map ? " mapped" : ""
      }`}
      role="slider"
      aria-label="Seek"
      aria-valuemin={0}
      aria-valuemax={Math.round(duration)}
      aria-valuenow={Math.round(position)}
      aria-valuetext={valueText}
      aria-disabled={!canSeek}
      onPointerDown={(event) => {
        if (!canSeek) return;
        dragging.current = true;
        event.currentTarget.setPointerCapture?.(event.pointerId);
        seek(timeAt(event).sec);
      }}
      onPointerMove={(event) => {
        if (dragging.current) {
          seek(timeAt(event).sec);
          return;
        }
        if (map) {
          const { x, sec } = timeAt(event);
          setHover({ x, text: describeMoment(map, sec) });
        }
      }}
      onPointerUp={(event) => {
        dragging.current = false;
        event.currentTarget.releasePointerCapture?.(event.pointerId);
      }}
      onPointerLeave={() => setHover(null)}
    >
      <canvas ref={canvasRef} aria-hidden="true" />
      {hover && map && (
        <span
          className="waveform-tip"
          aria-hidden="true"
          style={{
            left: `${Math.min(Math.max(hover.x, 70), size.width - 70)}px`,
          }}
        >
          {hover.text}
        </span>
      )}
    </div>
  );
}
