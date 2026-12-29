import { useEffect, useMemo, useRef, useState, type PointerEvent } from "react";
import {
  barAt,
  describeMoment,
  drumBreaks,
  INSTRUMENTS,
  kindName,
} from "../lib/arrangement";
import { formatClock } from "../lib/format";
import {
  formatPreciseTime,
  isTimeZoomed,
  MIN_TIME_SPAN,
  setTimeWindow,
  slicePeaksForViewport,
  zoomViewport,
  type InspectViewport,
} from "../lib/inspectViewport";
import type { Instrument, MusicMap, Track, WaveformPeaks } from "../lib/types";
import { SECTION_COLORS_CSS } from "../lib/visualizer/beatState";
import { curveLevel } from "../lib/visualizer/musicMap";
import { canvasSize, clamp, resamplePeaks, timeToX } from "../lib/waveform";
import { useLibrary } from "../store/library";
import { useMusicMap } from "../store/musicMaps";
import {
  playbackClock,
  playingTrackId,
  playTrackAt,
  seek,
  usePlayer,
} from "../store/player";
import { LANE_COLORS } from "./Waveform";
import { cssVar } from "../lib/cssVar";
import { useTheme } from "../store/theme";

export interface ScrubberLayers {
  sections: boolean;
  beats: boolean;
  instruments: boolean;
  loudness: boolean;
}

export const DEFAULT_SCRUBBER_LAYERS: ScrubberLayers = {
  sections: true,
  beats: true,
  instruments: true,
  loudness: false,
};

const INSTRUMENT_LABELS: Record<Instrument, string> = {
  vocal: "Vocals",
  drum: "Drums",
  bass: "Bass",
  other: "Other",
};

const BAR = 2;
const GAP = 1;
const LANE_ROW_H = 20;
const LANE_GAP = 2;
const LANES_TOTAL_H =
  INSTRUMENTS.length * LANE_ROW_H + (INSTRUMENTS.length - 1) * LANE_GAP;

/** Quantization matching `crates/model/src/music_map.rs` (`loudness_lufs`). */
const LOUDNESS_FLOOR_LUFS = -70;
const LOUDNESS_STEPS_PER_LU = 3;

function loudnessLufsAt(map: MusicMap, sec: number): number {
  const norm = curveLevel(map, map.loudness, sec);
  return LOUDNESS_FLOOR_LUFS + (norm * 255) / LOUDNESS_STEPS_PER_LU;
}

function barsInRange(map: MusicMap, start: number, end: number): number {
  return map.bars.filter((b) => b >= start - 0.01 && b < end - 0.01).length;
}

function OverviewMinimap({
  track,
  duration,
  peaks,
  map,
  viewport,
  onViewportChange,
  isPlayingThis,
}: {
  track: Track;
  duration: number;
  peaks: WaveformPeaks | null | undefined;
  map: MusicMap | undefined;
  viewport: InspectViewport;
  onViewportChange: (next: InspectViewport) => void;
  isPlayingThis: boolean;
}) {
  const playing = usePlayer((s) => s.playing);
  const position = usePlayer((s) => s.position);
  const wrapRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const theme = useTheme((s) => s.theme);
  const [size, setSize] = useState({ width: 0, height: 0 });
  const dragMode = useRef<null | {
    kind: "move" | "left" | "right";
    originX: number;
    origStart: number;
    origEnd: number;
  }>(null);

  useEffect(() => {
    const el = wrapRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (rect) setSize({ width: rect.width, height: rect.height });
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const columns = useMemo(
    () =>
      peaks && size.width > 0
        ? resamplePeaks(peaks.buckets, Math.max(1, Math.floor(size.width / 2)))
        : null,
    [peaks, size.width],
  );

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || size.width === 0 || size.height === 0) return;
    const ratio = window.devicePixelRatio || 1;
    const backing = canvasSize(size.width, size.height, ratio);
    if (canvas.width !== backing.width) canvas.width = backing.width;
    if (canvas.height !== backing.height) canvas.height = backing.height;

    const rest = cssVar("--wave", "#475569");
    const played = cssVar("--wave-played", "#f472b6");
    const playheadColor = cssVar("--text", "#e5e7eb");

    const render = () => {
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
      ctx.clearRect(0, 0, size.width, size.height);

      if (map && duration > 0) {
        for (const section of map.sections) {
          const left = timeToX(section.start_sec, duration, size.width);
          const right = timeToX(section.end_sec, duration, size.width);
          const w = Math.max(1, right - left);
          ctx.fillStyle = SECTION_COLORS_CSS[section.kind];
          ctx.globalAlpha = 0.14;
          ctx.fillRect(left, 0, w, size.height);
          ctx.globalAlpha = 0.85;
          ctx.fillRect(left, 0, Math.max(1, w - 1), 3);
        }
        ctx.globalAlpha = 1;
      }

      const mid = (size.height + 3) / 2;
      const half = (size.height - 5) / 2;
      const now = isPlayingThis ? playbackClock().position : -1;
      const playedX =
        isPlayingThis && duration > 0 ? timeToX(now, duration, size.width) : -1;

      if (columns) {
        columns.forEach(([min, max], index) => {
          const x = index * 2;
          const y0 = mid - Math.max(max, 0.03) * half;
          const y1 = mid - Math.min(min, -0.03) * half;
          ctx.fillStyle = playedX >= 0 && x <= playedX ? played : rest;
          ctx.fillRect(x, y0, 1.5, Math.max(1, y1 - y0));
        });
      } else {
        ctx.fillStyle = rest;
        ctx.fillRect(0, mid - 0.5, size.width, 1);
      }

      if (playedX >= 0) {
        ctx.fillStyle = playheadColor;
        ctx.fillRect(Math.min(size.width - 1, playedX), 0, 1.5, size.height);
      }
    };

    render();
    if (!playing || !isPlayingThis) return;
    let frame = requestAnimationFrame(function tick() {
      render();
      frame = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(frame);
  }, [columns, size, map, duration, isPlayingThis, playing, position, theme]);

  const zoomed = isTimeZoomed(viewport);
  const startSec = viewport.timeStart * duration;
  const endSec = viewport.timeEnd * duration;

  const fracFromClientX = (clientX: number): number => {
    const rect = wrapRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return 0;
    return clamp((clientX - rect.left) / rect.width, 0, 1);
  };

  const onDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    const rect = wrapRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return;
    const x = event.clientX - rect.left;
    const frac = clamp(x / rect.width, 0, 1);
    const leftPx = viewport.timeStart * rect.width;
    const rightPx = viewport.timeEnd * rect.width;
    const HANDLE_PX = 8;

    if (zoomed && Math.abs(x - leftPx) <= HANDLE_PX) {
      dragMode.current = {
        kind: "left",
        originX: event.clientX,
        origStart: viewport.timeStart,
        origEnd: viewport.timeEnd,
      };
    } else if (zoomed && Math.abs(x - rightPx) <= HANDLE_PX) {
      dragMode.current = {
        kind: "right",
        originX: event.clientX,
        origStart: viewport.timeStart,
        origEnd: viewport.timeEnd,
      };
    } else if (zoomed && x >= leftPx && x <= rightPx) {
      dragMode.current = {
        kind: "move",
        originX: event.clientX,
        origStart: viewport.timeStart,
        origEnd: viewport.timeEnd,
      };
    } else if (zoomed) {
      // Clicking outside the zoomed window recenters it there.
      const span = viewport.timeEnd - viewport.timeStart;
      const nextStart = clamp(frac - span / 2, 0, 1 - span);
      onViewportChange(setTimeWindow(viewport, nextStart, nextStart + span));
      dragMode.current = {
        kind: "move",
        originX: event.clientX,
        origStart: nextStart,
        origEnd: nextStart + span,
      };
    } else {
      // At 1x, clicking the overview seeks playback.
      playTrackAt(track.id, frac * duration);
      return;
    }
    event.currentTarget.setPointerCapture?.(event.pointerId);
  };

  const onMove = (event: PointerEvent<HTMLDivElement>) => {
    const drag = dragMode.current;
    if (!drag) return;
    const rect = wrapRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return;
    const dxFrac = (event.clientX - drag.originX) / rect.width;
    if (drag.kind === "move") {
      const span = drag.origEnd - drag.origStart;
      const nextStart = clamp(drag.origStart + dxFrac, 0, 1 - span);
      onViewportChange(setTimeWindow(viewport, nextStart, nextStart + span));
    } else if (drag.kind === "left") {
      const frac = fracFromClientX(event.clientX);
      onViewportChange(
        setTimeWindow(
          viewport,
          Math.min(frac, drag.origEnd - MIN_TIME_SPAN),
          drag.origEnd,
        ),
      );
    } else if (drag.kind === "right") {
      const frac = fracFromClientX(event.clientX);
      onViewportChange(
        setTimeWindow(
          viewport,
          drag.origStart,
          Math.max(frac, drag.origStart + MIN_TIME_SPAN),
        ),
      );
    }
  };

  const onUp = (event: PointerEvent<HTMLDivElement>) => {
    if (dragMode.current) {
      dragMode.current = null;
      event.currentTarget.releasePointerCapture?.(event.pointerId);
    }
  };

  return (
    <div className="inspect-row overview-row">
      <span className="inspect-gutter-label">Overview</span>
      <div
        ref={wrapRef}
        className={`overview-track${zoomed ? " zoomed" : ""}`}
        role="region"
        aria-label="Track overview minimap"
        onPointerDown={onDown}
        onPointerMove={onMove}
        onPointerUp={onUp}
        onPointerCancel={onUp}
        onDoubleClick={() => onViewportChange(setTimeWindow(viewport, 0, 1))}
      >
        <canvas ref={canvasRef} aria-hidden="true" />
        {zoomed && (
          <>
            <div
              className="overview-scrim"
              style={{ left: 0, width: `${viewport.timeStart * 100}%` }}
            />
            <div
              className="overview-scrim"
              style={{
                left: `${viewport.timeEnd * 100}%`,
                width: `${(1 - viewport.timeEnd) * 100}%`,
              }}
            />
            <div
              className="overview-window"
              style={{
                left: `${viewport.timeStart * 100}%`,
                width: `${(viewport.timeEnd - viewport.timeStart) * 100}%`,
              }}
            >
              <span className="overview-handle left" aria-hidden="true" />
              <span className="overview-handle right" aria-hidden="true" />
            </div>
          </>
        )}
      </div>
      <span className="inspect-gutter-right num">
        {duration > 0
          ? zoomed
            ? `${formatClock(startSec)}–${formatClock(endSec)}`
            : formatClock(duration)
          : "—"}
      </span>
    </div>
  );
}

/**
 * Expanded timeline scrubber locked to the spectrogram's horizontal time
 * window: full-track minimap, labeled sections, waveform + beat/bar grid +
 * optional short-term loudness curve, and labeled instrument lanes.
 */
export function ExpandedScrubber({
  track,
  viewport,
  onViewportChange,
  layers,
  hoverSec,
  onHoverSec,
  leadingSilenceMs,
}: {
  track: Track;
  viewport: InspectViewport;
  onViewportChange: (next: InspectViewport) => void;
  layers: ScrubberLayers;
  hoverSec: number | null;
  onHoverSec: (sec: number | null) => void;
  leadingSilenceMs: number | null;
}) {
  const peaks = useLibrary((s) => s.waveforms.get(track.id));
  const map = useMusicMap(track.id);
  const currentId = usePlayer(playingTrackId);
  const playing = usePlayer((s) => s.playing);
  const playerPos = usePlayer((s) => s.position);
  const playerDur = usePlayer((s) => s.duration);
  const isPlayingThis = currentId === track.id;

  const duration =
    (isPlayingThis && playerDur > 0 ? playerDur : 0) ||
    (track.properties.duration_ms ? track.properties.duration_ms / 1000 : 0) ||
    (map?.duration_sec ?? 0);

  const startSec = viewport.timeStart * duration;
  const endSec = viewport.timeEnd * duration;
  const spanSec = Math.max(1e-6, endSec - startSec);

  const sectionsRef = useRef<HTMLDivElement | null>(null);
  const waveWrapRef = useRef<HTMLDivElement | null>(null);
  const waveCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const lanesWrapRef = useRef<HTMLDivElement | null>(null);
  const lanesCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const theme = useTheme((s) => s.theme);
  const [waveSize, setWaveSize] = useState({ width: 0, height: 0 });
  const scrubbing = useRef(false);

  useEffect(() => {
    const el = waveWrapRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (rect) setWaveSize({ width: rect.width, height: rect.height });
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const visibleColumns = useMemo(
    () =>
      peaks && waveSize.width > 0
        ? slicePeaksForViewport(
            peaks.buckets,
            viewport.timeStart,
            viewport.timeEnd,
            Math.max(1, Math.floor(waveSize.width / (BAR + GAP))),
          )
        : null,
    [peaks, waveSize.width, viewport.timeStart, viewport.timeEnd],
  );

  const breaks = useMemo(() => (map ? drumBreaks(map) : []), [map]);

  // Draw the expanded waveform + beat/bar/phrase grid + loudness curve.
  useEffect(() => {
    const canvas = waveCanvasRef.current;
    if (!canvas || waveSize.width === 0 || waveSize.height === 0) return;
    const ratio = window.devicePixelRatio || 1;
    const backing = canvasSize(waveSize.width, waveSize.height, ratio);
    if (canvas.width !== backing.width) canvas.width = backing.width;
    if (canvas.height !== backing.height) canvas.height = backing.height;

    const secToX = (sec: number) =>
      ((sec - startSec) / spanSec) * waveSize.width;
    const playedColor = cssVar("--wave-played", "#f472b6");
    const restColor = cssVar("--wave", "#475569");
    const playheadColor = cssVar("--text", "#e5e7eb");
    const ink = cssVar("--ink-rgb", "248, 250, 252");

    const render = () => {
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
      ctx.clearRect(0, 0, waveSize.width, waveSize.height);
      const w = waveSize.width;
      const h = waveSize.height;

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
      if (
        leadingSilenceMs !== null &&
        leadingSilenceMs >= 500 &&
        duration > 0
      ) {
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
        const phraseSet = new Set(
          map.phrase_starts.map((t) => Math.round(t * 20)),
        );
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
        ctx.font = `10px ${cssVar("--mono", "ui-monospace, monospace")}`;
        ctx.textBaseline = "top";
        let lastLabelX = -100;
        for (let i = 0; i < map.bars.length; i += 1) {
          const barSec = map.bars[i];
          if (barSec < startSec) continue;
          if (barSec > endSec) break;
          const x = Math.round(secToX(barSec));
          const isPhrase = phraseSet.has(Math.round(barSec * 20));
          ctx.fillStyle = isPhrase
            ? `rgba(${ink}, 0.28)`
            : "rgba(148, 163, 184, 0.14)";
          ctx.fillRect(
            x,
            isPhrase ? 0 : gridTop,
            1,
            isPhrase ? h : h - gridTop,
          );
          const barNum = i + 1;
          if ((isPhrase || x - lastLabelX >= 34) && x - lastLabelX >= 26) {
            ctx.fillStyle = isPhrase
              ? `rgba(${ink}, 0.72)`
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
      const now = isPlayingThis ? playbackClock().position : -1;
      const playX = isPlayingThis && duration > 0 ? secToX(now) : -1;

      if (!visibleColumns) {
        ctx.fillStyle = restColor;
        ctx.fillRect(0, mid - 0.5, w, 1);
      } else {
        visibleColumns.forEach(([min, max], index) => {
          const x = index * (BAR + GAP);
          const y0 = mid - Math.max(max, 0.02) * half;
          const y1 = mid - Math.min(min, -0.02) * half;
          ctx.fillStyle =
            playX >= 0 && x + BAR <= playX ? playedColor : restColor;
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
        ctx.fillStyle = `rgba(${ink}, 0.45)`;
        ctx.fillRect(hx, 0, 1, h);
      }

      // Live playhead.
      if (playX >= 0 && playX <= w) {
        ctx.fillStyle = playheadColor;
        ctx.fillRect(Math.min(w - 1.5, playX), 0, 1.5, h);
      }
    };

    render();
    if (!playing || !isPlayingThis) return;
    let frame = requestAnimationFrame(function tick() {
      render();
      frame = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(frame);
  }, [
    visibleColumns,
    waveSize,
    map,
    layers,
    duration,
    startSec,
    endSec,
    spanSec,
    isPlayingThis,
    playing,
    playerPos,
    hoverSec,
    leadingSilenceMs,
    theme,
  ]);

  // Draw the labeled instrument lanes canvas (synced 1:1 to timeStart..timeEnd).
  useEffect(() => {
    const canvas = lanesCanvasRef.current;
    if (!canvas || !map || !layers.instruments || waveSize.width === 0) return;
    const ratio = window.devicePixelRatio || 1;
    const backing = canvasSize(waveSize.width, LANES_TOTAL_H, ratio);
    if (canvas.width !== backing.width) canvas.width = backing.width;
    if (canvas.height !== backing.height) canvas.height = backing.height;

    const secToX = (sec: number) =>
      ((sec - startSec) / spanSec) * waveSize.width;
    const playheadColor = cssVar("--text", "#e5e7eb");
    const ink = cssVar("--ink-rgb", "248, 250, 252");

    const render = () => {
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
      ctx.clearRect(0, 0, waveSize.width, LANES_TOTAL_H);
      const w = waveSize.width;

      // Subtle row backgrounds.
      INSTRUMENTS.forEach((instrument, row) => {
        const top = row * (LANE_ROW_H + LANE_GAP);
        ctx.fillStyle = `rgba(${ink}, 0.025)`;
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
          ctx.fillStyle = `rgba(${ink}, 0.28)`;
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
      if (layers.beats && duration > 0) {
        ctx.fillStyle = `rgba(${ink}, 0.14)`;
        for (const p of map.phrase_starts) {
          if (p < startSec) continue;
          if (p > endSec) break;
          ctx.fillRect(Math.round(secToX(p)), 0, 1, LANES_TOTAL_H);
        }
      }

      // Synced hover hairline.
      if (hoverSec !== null && hoverSec >= startSec && hoverSec <= endSec) {
        ctx.fillStyle = `rgba(${ink}, 0.45)`;
        ctx.fillRect(Math.round(secToX(hoverSec)), 0, 1, LANES_TOTAL_H);
      }

      // Live playhead.
      if (isPlayingThis && duration > 0) {
        const playX = secToX(playbackClock().position);
        if (playX >= 0 && playX <= w) {
          ctx.fillStyle = playheadColor;
          ctx.fillRect(Math.min(w - 1.5, playX), 0, 1.5, LANES_TOTAL_H);
        }
      }
    };

    render();
    if (!playing || !isPlayingThis) return;
    let frame = requestAnimationFrame(function tick() {
      render();
      frame = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(frame);
  }, [
    map,
    layers.instruments,
    layers.beats,
    waveSize.width,
    duration,
    startSec,
    endSec,
    spanSec,
    isPlayingThis,
    playing,
    playerPos,
    hoverSec,
    breaks,
    theme,
  ]);

  const timeFromClientX = (
    clientX: number,
    element: HTMLElement,
  ): { sec: number; anchorX: number } => {
    const rect = element.getBoundingClientRect();
    const anchorX =
      rect.width > 0 ? clamp((clientX - rect.left) / rect.width, 0, 1) : 0;
    return { sec: startSec + anchorX * spanSec, anchorX };
  };

  const handleTimelineWheelRef = useRef<
    (event: WheelEvent, el: HTMLElement) => void
  >(() => {});
  handleTimelineWheelRef.current = (event: WheelEvent, el: HTMLElement) => {
    if (duration <= 0) return;
    const absX = Math.abs(event.deltaX);
    const absY = Math.abs(event.deltaY);
    if (absY >= absX && absY > 0) {
      event.preventDefault();
      const { anchorX } = timeFromClientX(event.clientX, el);
      const factor = Math.exp(-event.deltaY * 0.0025);
      onViewportChange(zoomViewport(viewport, { timeFactor: factor, anchorX }));
    } else if (absX > 0 && isTimeZoomed(viewport)) {
      event.preventDefault();
      const rect = el.getBoundingClientRect();
      const deltaFrac = rect.width > 0 ? event.deltaX / rect.width : 0;
      const span = viewport.timeEnd - viewport.timeStart;
      const nextStart = clamp(
        viewport.timeStart + deltaFrac * span,
        0,
        1 - span,
      );
      onViewportChange(setTimeWindow(viewport, nextStart, nextStart + span));
    }
  };

  const hasMap = Boolean(map);
  useEffect(() => {
    const targets = [
      sectionsRef.current,
      waveWrapRef.current,
      lanesWrapRef.current,
    ].filter((el): el is HTMLDivElement => el !== null);
    if (targets.length === 0) return;
    const listeners = targets.map((el) => {
      const handler = (event: WheelEvent) =>
        handleTimelineWheelRef.current(event, el);
      el.addEventListener("wheel", handler, { passive: false });
      return () => el.removeEventListener("wheel", handler);
    });
    return () => {
      for (const cleanup of listeners) cleanup();
    };
  }, [hasMap, layers.sections, layers.instruments]);

  const hoverDescription = useMemo(() => {
    if (hoverSec === null || duration <= 0) return null;
    const parts = [formatPreciseTime(hoverSec)];
    if (map) {
      parts.push(describeMoment(map, hoverSec));
      if (layers.loudness && map.loudness.length > 0) {
        parts.push(`${loudnessLufsAt(map, hoverSec).toFixed(1)} LUFS`);
      }
    }
    return parts.join(" · ");
  }, [hoverSec, duration, map, layers.loudness]);

  const visibleSections = useMemo(() => {
    if (!map || !layers.sections || duration <= 0) return [];
    return map.sections
      .filter((s) => s.end_sec > startSec && s.start_sec < endSec)
      .map((s, idx) => {
        const clampedStart = Math.max(s.start_sec, startSec);
        const clampedEnd = Math.min(s.end_sec, endSec);
        const leftPct = ((clampedStart - startSec) / spanSec) * 100;
        const widthPct = ((clampedEnd - clampedStart) / spanSec) * 100;
        const barCount = barsInRange(map, s.start_sec, s.end_sec);
        const startBar = barAt(map, s.start_sec);
        return {
          key: `${s.start_sec}-${idx}`,
          section: s,
          leftPct,
          widthPct,
          barCount,
          startBar,
        };
      });
  }, [map, layers.sections, duration, startSec, endSec, spanSec]);

  return (
    <div className="expanded-scrubber" aria-label="Expanded timeline">
      <OverviewMinimap
        track={track}
        duration={duration}
        peaks={peaks}
        map={map}
        viewport={viewport}
        onViewportChange={onViewportChange}
        isPlayingThis={isPlayingThis}
      />

      {map && layers.sections && (
        <div className="inspect-row sections-row">
          <span className="inspect-gutter-label">Sections</span>
          <div
            ref={sectionsRef}
            className="sections-strip"
            role="group"
            aria-label="Song sections"
            onPointerMove={(event) => {
              const { sec } = timeFromClientX(
                event.clientX,
                event.currentTarget,
              );
              onHoverSec(sec);
            }}
            onPointerLeave={() => onHoverSec(null)}
          >
            {visibleSections.map(
              ({ key, section, leftPct, widthPct, barCount, startBar }) => {
                const label =
                  barCount > 0
                    ? `${kindName(section.kind)} · ${barCount}b`
                    : kindName(section.kind);
                const title = [
                  kindName(section.kind),
                  startBar !== null && barCount > 0
                    ? `bars ${startBar}–${startBar + barCount - 1}`
                    : null,
                  `${formatClock(section.start_sec)}–${formatClock(section.end_sec)}`,
                  "Click to seek, double-click to zoom",
                ]
                  .filter(Boolean)
                  .join(" · ");
                return (
                  <button
                    key={key}
                    type="button"
                    className="section-block"
                    style={{
                      left: `${leftPct}%`,
                      width: `${widthPct}%`,
                      borderTopColor: SECTION_COLORS_CSS[section.kind],
                      backgroundColor: `${SECTION_COLORS_CSS[section.kind]}22`,
                    }}
                    title={title}
                    onClick={() => playTrackAt(track.id, section.start_sec)}
                    onDoubleClick={() => {
                      if (duration > 0) {
                        onViewportChange(
                          setTimeWindow(
                            viewport,
                            section.start_sec / duration,
                            section.end_sec / duration,
                          ),
                        );
                      }
                    }}
                  >
                    <span className="truncate">{label}</span>
                  </button>
                );
              },
            )}
          </div>
          <span className="inspect-gutter-right num">
            {map.sections.length} parts
          </span>
        </div>
      )}

      <div className="inspect-row wave-row">
        <span className="inspect-gutter-label">
          Wave
          {map && layers.loudness && (
            <span className="lufs-badge" title="Short-term 3 s LUFS curve">
              LUFS
            </span>
          )}
        </span>
        <div
          ref={waveWrapRef}
          className="expanded-wave-frame"
          role="slider"
          aria-label="Expanded waveform scrubber"
          aria-valuemin={0}
          aria-valuemax={Math.round(duration)}
          aria-valuenow={Math.round(isPlayingThis ? playerPos : 0)}
          aria-valuetext={hoverDescription ?? `${formatClock(duration)} track`}
          onPointerDown={(event) => {
            if (event.button !== 0 || duration <= 0) return;
            scrubbing.current = true;
            event.currentTarget.setPointerCapture?.(event.pointerId);
            const { sec } = timeFromClientX(event.clientX, event.currentTarget);
            playTrackAt(track.id, sec);
          }}
          onPointerMove={(event) => {
            if (duration <= 0) return;
            const { sec } = timeFromClientX(event.clientX, event.currentTarget);
            onHoverSec(sec);
            if (scrubbing.current) {
              if (playingTrackId(usePlayer.getState()) === track.id) seek(sec);
            }
          }}
          onPointerUp={(event) => {
            scrubbing.current = false;
            event.currentTarget.releasePointerCapture?.(event.pointerId);
          }}
          onPointerCancel={(event) => {
            scrubbing.current = false;
            event.currentTarget.releasePointerCapture?.(event.pointerId);
          }}
          onPointerLeave={() => {
            if (!scrubbing.current) onHoverSec(null);
          }}
        >
          <canvas ref={waveCanvasRef} aria-hidden="true" />
          {hoverDescription && (
            <span className="inspect-moment-pill" aria-hidden="true">
              {hoverDescription}
            </span>
          )}
        </div>
        <span className="inspect-gutter-right num">
          {map?.bpm ? `${Math.round(map.bpm)} BPM` : ""}
        </span>
      </div>

      {map && layers.instruments && (
        <div className="inspect-row lanes-row">
          <div className="lane-labels" aria-hidden="true">
            {INSTRUMENTS.map((inst) => (
              <span key={inst} className="lane-label">
                <span
                  className="lane-dot"
                  style={{ backgroundColor: LANE_COLORS[inst] }}
                />
                {INSTRUMENT_LABELS[inst]}
              </span>
            ))}
          </div>
          <div
            ref={lanesWrapRef}
            className="expanded-lanes-frame"
            role="group"
            aria-label="Instrument activity lanes"
            onPointerDown={(event) => {
              if (event.button !== 0 || duration <= 0) return;
              const { sec } = timeFromClientX(
                event.clientX,
                event.currentTarget,
              );
              playTrackAt(track.id, sec);
            }}
            onPointerMove={(event) => {
              if (duration <= 0) return;
              const { sec } = timeFromClientX(
                event.clientX,
                event.currentTarget,
              );
              onHoverSec(sec);
            }}
            onPointerLeave={() => onHoverSec(null)}
          >
            <canvas ref={lanesCanvasRef} aria-hidden="true" />
          </div>
          <span className="inspect-gutter-right num">
            {breaks.length > 0
              ? `${breaks.length} ${breaks.length === 1 ? "break" : "breaks"}`
              : ""}
          </span>
        </div>
      )}
    </div>
  );
}
