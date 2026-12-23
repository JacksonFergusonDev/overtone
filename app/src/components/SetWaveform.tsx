import { useEffect, useRef } from "react";
import type { SetChapter } from "../bindings/SetChapter";
import { cssVar } from "../lib/cssVar";
import { formatClock } from "../lib/format";
import { canvasSize, resamplePeaks } from "../lib/waveform";
import { useTheme } from "../store/theme";

export function SetWaveform({
  buckets,
  chapters,
  position,
  duration,
  start,
  end,
  onSeek,
}: {
  buckets: [number, number][];
  chapters: SetChapter[];
  position: number;
  duration: number;
  start: number;
  end: number;
  onSeek: (at: number) => void;
}) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const slider = useRef<HTMLInputElement>(null);
  const pointerOrigin = useRef(0);
  const theme = useTheme((state) => state.theme);
  const span = end - start;

  useEffect(() => {
    const element = canvas.current;
    if (!element || span <= 0) return;
    const render = () => {
      const { width, height } = element.getBoundingClientRect();
      if (width <= 0 || height <= 0) return;
      const ctx = element.getContext("2d");
      if (!ctx) return;
      const scale = window.devicePixelRatio || 1;
      const backing = canvasSize(width, height, scale);
      element.width = backing.width;
      element.height = backing.height;
      ctx.setTransform(scale, 0, 0, scale, 0, 0);

      const x = (time: number) => ((time - start) / span) * width;
      const half = height / 2;
      const played = cssVar("--wave-played", "#f472b6");
      const remaining = cssVar("--wave", "#475569");
      const visible = buckets.slice(
        Math.floor((start / duration) * buckets.length),
        Math.ceil((end / duration) * buckets.length),
      );
      if (visible.length > 0) {
        resamplePeaks(visible, Math.max(1, Math.floor(width / 3))).forEach(
          ([low, high], index) => {
            const y = half * (1 - high);
            const size = Math.max(1, half * (high - low));
            ctx.fillStyle = index * 3 < x(position) ? played : remaining;
            ctx.fillRect(index * 3, y, 2, size);
          },
        );
      } else {
        ctx.fillStyle = remaining;
        ctx.fillRect(0, half, width, 1);
      }
      ctx.fillStyle = cssVar("--accent", "#f472b6");
      for (const chapter of chapters) {
        if (chapter.start_sec >= start && chapter.start_sec < end) {
          ctx.fillRect(x(chapter.start_sec), 0, 1, height / 4);
        }
      }
      ctx.fillStyle = cssVar("--text", "#eee");
      ctx.fillRect(Math.min(width - 1, Math.max(0, x(position))), 0, 1, height);
    };
    render();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(render);
    observer.observe(element);
    return () => observer.disconnect();
    // The canvas reads CSS colors after a theme change.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [buckets, chapters, position, duration, start, end, span, theme]);

  return (
    <div
      className="sets-waveform"
      onPointerDown={(event) => {
        if (duration <= 0 || event.button !== 0) return;
        pointerOrigin.current = event.clientX;
        event.currentTarget.setPointerCapture?.(event.pointerId);
        slider.current?.focus({ preventScroll: true });
        const rect = event.currentTarget.getBoundingClientRect();
        if (rect.width > 0)
          onSeek(
            start +
              span *
                Math.max(
                  0,
                  Math.min(1, (event.clientX - rect.left) / rect.width),
                ),
          );
      }}
      onPointerUp={(event) => {
        if (!event.currentTarget.hasPointerCapture?.(event.pointerId)) return;
        event.currentTarget.releasePointerCapture(event.pointerId);
        if (Math.abs(event.clientX - pointerOrigin.current) < 3) return;
        const rect = event.currentTarget.getBoundingClientRect();
        if (rect.width > 0) {
          const target =
            start +
            span *
              Math.max(
                0,
                Math.min(1, (event.clientX - rect.left) / rect.width),
              );
          if (Math.abs(target - position) > 0.1) onSeek(target);
        }
      }}
    >
      <canvas ref={canvas} aria-hidden="true" />
      <input
        ref={slider}
        type="range"
        aria-label="Seek in set"
        aria-valuetext={formatClock(position)}
        min={start}
        max={Math.max(start + 0.1, end)}
        step={0.1}
        value={Math.max(start, Math.min(end, position))}
        disabled={duration <= 0}
        onChange={(event) => onSeek(Number(event.target.value))}
      />
    </div>
  );
}
