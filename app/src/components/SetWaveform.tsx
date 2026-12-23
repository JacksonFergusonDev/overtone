import { useEffect, useRef, useState } from "react";
import type { SetChapter } from "../bindings/SetChapter";
import { cssVar } from "../lib/cssVar";
import { formatClock } from "../lib/format";
import { canvasSize, clampTime, xToTime } from "../lib/waveform";
import { playbackClock } from "../store/player";
import { useTheme } from "../store/theme";

type Gesture = {
  id: number;
  x: number;
  position: number;
  moved: boolean;
};

export function SetWaveform({
  buckets,
  chapters,
  position,
  duration,
  zoomSpan,
  followPlayback,
  onSeek,
}: {
  buckets: [number, number][];
  chapters: SetChapter[];
  position: number;
  duration: number;
  zoomSpan?: number;
  followPlayback: boolean;
  onSeek: (at: number) => void;
}) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const slider = useRef<HTMLInputElement>(null);
  const gesture = useRef<Gesture | null>(null);
  const [preview, setPreview] = useState<number | null>(null);
  const theme = useTheme((state) => state.theme);
  const span = zoomSpan ?? duration;

  useEffect(() => {
    const element = canvas.current;
    const ctx = element?.getContext("2d");
    if (!element || !ctx || span <= 0) return;
    let width = 0;
    let height = 0;
    let frame = 0;
    const played = cssVar("--wave-played", "#f472b6");
    const remaining = cssVar("--wave", "#475569");
    const marker = cssVar("--text", "#eee");
    const accent = cssVar("--accent", "#f472b6");
    const scroll = zoomSpan !== undefined && followPlayback && preview === null;

    const render = () => {
      if (width <= 0 || height <= 0) return;
      const time = clampTime(
        preview ?? (scroll ? playbackClock().position : position),
        duration,
      );
      // Leave room before and after the recording so its ends can reach center.
      const start = zoomSpan === undefined ? 0 : time - span / 2;
      const end = start + span;
      const x = (seconds: number) => ((seconds - start) / span) * width;
      const cursor = x(time);
      const left = x(Math.max(0, start));
      const right = x(Math.min(duration, end));
      const half = height / 2;

      ctx.clearRect(0, 0, width, height);
      if (buckets.length > 0) {
        const secondsPerBucket = duration / buckets.length;
        const stride = Math.max(
          1,
          Math.round((3 * span) / (width * secondsPerBucket)),
        );
        const first = Math.max(
          0,
          Math.floor(start / secondsPerBucket / stride) * stride,
        );
        const last = Math.min(
          buckets.length,
          Math.ceil(end / secondsPerBucket),
        );
        const barWidth = ((secondsPerBucket * stride) / span) * width;
        // Align bars to the recording so each peak keeps its shape as it scrolls.
        for (let index = first; index < last; index += stride) {
          let low = 1;
          let high = -1;
          for (
            let i = index;
            i < Math.min(index + stride, buckets.length);
            i += 1
          ) {
            low = Math.min(low, buckets[i][0]);
            high = Math.max(high, buckets[i][1]);
          }
          const bar = x(index * secondsPerBucket);
          ctx.fillStyle = bar < cursor ? played : remaining;
          ctx.fillRect(
            bar,
            half * (1 - high),
            Math.min(barWidth * (2 / 3), x(duration) - bar),
            Math.max(1, half * (high - low)),
          );
        }
      } else {
        ctx.fillStyle = remaining;
        ctx.fillRect(left, half, right - left, 1);
      }
      ctx.fillStyle = accent;
      for (const chapter of chapters) {
        if (chapter.start_sec >= start && chapter.start_sec < end)
          ctx.fillRect(x(chapter.start_sec), 0, 1, height / 4);
      }
      ctx.fillStyle = marker;
      ctx.fillRect(Math.min(width - 1, cursor), 0, 1, height);
    };

    const resize = () => {
      ({ width, height } = element.getBoundingClientRect());
      if (width <= 0 || height <= 0) return;
      const scale = window.devicePixelRatio || 1;
      const backing = canvasSize(width, height, scale);
      if (element.width !== backing.width) element.width = backing.width;
      if (element.height !== backing.height) element.height = backing.height;
      ctx.setTransform(scale, 0, 0, scale, 0, 0);
      render();
    };
    const animate = () => {
      render();
      frame = requestAnimationFrame(animate);
    };
    resize();
    if (scroll) frame = requestAnimationFrame(animate);
    const observer =
      typeof ResizeObserver === "undefined" ? null : new ResizeObserver(resize);
    observer?.observe(element);
    return () => {
      observer?.disconnect();
      cancelAnimationFrame(frame);
    };
    // The canvas reads CSS colors after a theme change.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    buckets,
    chapters,
    position,
    duration,
    zoomSpan,
    span,
    followPlayback,
    preview,
    theme,
  ]);

  const cancel = (id: number) => {
    if (gesture.current?.id !== id) return;
    gesture.current = null;
    setPreview(null);
  };

  return (
    <div
      className="sets-waveform"
      data-zoomed={zoomSpan !== undefined || undefined}
      onPointerDown={(event) => {
        if (duration <= 0 || event.button !== 0 || gesture.current) return;
        if (event.pointerType === "mouse") event.preventDefault();
        const at = followPlayback ? playbackClock().position : position;
        gesture.current = {
          id: event.pointerId,
          x: event.clientX,
          position: at,
          moved: false,
        };
        if (zoomSpan !== undefined) setPreview(at);
        event.currentTarget.setPointerCapture?.(event.pointerId);
        slider.current?.focus({ preventScroll: true });
      }}
      onPointerMove={(event) => {
        const drag = gesture.current;
        if (zoomSpan === undefined || drag?.id !== event.pointerId) return;
        const delta = event.clientX - drag.x;
        const width = event.currentTarget.getBoundingClientRect().width;
        if (width <= 0 || (!drag.moved && Math.abs(delta) < 4)) return;
        drag.moved = true;
        setPreview(clampTime(drag.position - (delta / width) * span, duration));
      }}
      onPointerUp={(event) => {
        const drag = gesture.current;
        if (drag?.id !== event.pointerId) return;
        cancel(event.pointerId);
        const { left, width } = event.currentTarget.getBoundingClientRect();
        if (width <= 0) return;
        if (zoomSpan === undefined) {
          onSeek(xToTime(event.clientX - left, width, duration));
          return;
        }
        const delta = event.clientX - drag.x;
        const offset =
          drag.moved || Math.abs(delta) >= 4
            ? -(delta / width) * span
            : ((event.clientX - left) / width - 0.5) * span;
        onSeek(clampTime(drag.position + offset, duration));
      }}
      onLostPointerCapture={(event) => cancel(event.pointerId)}
      onPointerCancel={(event) => cancel(event.pointerId)}
    >
      <canvas ref={canvas} aria-hidden="true" />
      <input
        ref={slider}
        type="range"
        aria-label="Seek in set"
        aria-valuetext={formatClock(preview ?? position)}
        min={0}
        max={duration || 0.1}
        step={0.1}
        value={preview ?? position}
        disabled={duration <= 0}
        onChange={(event) => onSeek(Number(event.target.value))}
      />
    </div>
  );
}
