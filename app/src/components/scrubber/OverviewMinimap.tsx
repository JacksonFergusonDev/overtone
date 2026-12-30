import { useEffect, useMemo, useRef, useState, type PointerEvent } from "react";
import { cssVar } from "../../lib/cssVar";
import { formatClock } from "../../lib/format";
import {
  isTimeZoomed,
  MIN_TIME_SPAN,
  setTimeWindow,
  type InspectViewport,
} from "../../lib/inspectViewport";
import type { MusicMap, Track, WaveformPeaks } from "../../lib/types";
import { canvasSize, clamp, resamplePeaks } from "../../lib/waveform";
import { playbackClock, playTrackAt, usePlayer } from "../../store/player";
import { useTheme } from "../../store/theme";
import { drawOverviewCanvas } from "./scrubberDraw";

export function OverviewMinimap({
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

    const colors = {
      rest: cssVar("--wave", "#475569"),
      played: cssVar("--wave-played", "#f472b6"),
      playhead: cssVar("--text", "#e5e7eb"),
    };

    const render = () => {
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      drawOverviewCanvas(ctx, {
        width: size.width,
        height: size.height,
        ratio,
        duration,
        columns,
        map,
        playheadSec: isPlayingThis ? playbackClock().position : null,
        colors,
      });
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
