import { useEffect, useMemo, useRef, useState, type PointerEvent } from "react";
import { cssVar } from "../../lib/cssVar";
import { isSkipped, moveKey } from "../../lib/deckCaptions";
import { timelineToTrackSec } from "../../lib/quickDouble";
import type {
  DeckSide,
  DoubleDeckSummary,
  DoublePlan,
  DoubleTransitionConfig,
} from "../../lib/types";
import { canvasSize, clampTime, timeToX, xToTime } from "../../lib/waveform";
import { useLibrary } from "../../store/library";
import { useMusicMap } from "../../store/musicMaps";
import {
  doublePlaybackClock,
  seekDouble,
  useQuickDouble,
} from "../../store/quickDouble";
import { useTheme } from "../../store/theme";
import {
  COL_GAP,
  COL_W,
  drawDeckLayer,
  drawTransitionOverlay,
  LANES_TOTAL_H,
  samplePeakAt,
  SECTION_STRIP_H,
} from "./waveformCanvas";

export function DropLockedWaveform({
  side,
  plan,
  deck,
  transition,
  bassOwner,
  solo,
  muted,
  ownsBass,
}: {
  side: DeckSide;
  plan: DoublePlan;
  deck: DoubleDeckSummary;
  transition: DoubleTransitionConfig;
  bassOwner: DeckSide;
  solo: DeckSide | null;
  muted: boolean;
  ownsBass: boolean;
}) {
  const peaks = useLibrary((s) => s.waveforms.get(deck.track_id));
  const map = useMusicMap(deck.track_id);
  const playing = useQuickDouble((s) => s.playing);
  const pausedPosition = useQuickDouble((s) => (s.playing ? 0 : s.position));
  const duration = useQuickDouble((s) => s.duration);
  const wrapRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const dragging = useRef(false);
  const theme = useTheme((s) => s.theme);
  const moves = useQuickDouble((s) => (s.deckOpen ? s.deckMoves : null));
  const skipped = useQuickDouble((s) => s.without);
  // What Rust holds still in place of the move left out.
  const held = useMemo(
    () => moves?.find((m) => isSkipped(m, skipped))?.held,
    [moves, skipped],
  );
  const [size, setSize] = useState({ width: 0, height: 0 });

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

  const barOffset = side === "b" ? plan.bar_offset_b : 0;
  const nudge = side === "b" ? plan.nudge_ms : 0;
  const timelineDurationSec = plan.timeline_duration_sec;
  const dropTimelineSec = plan.drop_timeline_sec;
  const barDurationSec = plan.bar_duration_sec;
  const vocalClashSpans = plan.compatibility.vocal_clash_spans;

  const columns = useMemo(() => {
    if (!peaks || size.width <= 0 || timelineDurationSec <= 0) {
      return null;
    }
    const count = Math.max(1, Math.floor(size.width / (COL_W + COL_GAP)));
    const out: [number, number][] = [];
    for (let i = 0; i < count; i += 1) {
      const tTimeline = ((i + 0.5) / count) * timelineDurationSec;
      const origSec = timelineToTrackSec(
        tTimeline,
        dropTimelineSec,
        deck.anchor_sec,
        barDurationSec,
        deck.bar_sec,
        barOffset,
        nudge,
      );
      out.push(samplePeakAt(peaks, deck.duration_sec, origSec) ?? [0, 0]);
    }
    return out;
  }, [
    peaks,
    size.width,
    timelineDurationSec,
    dropTimelineSec,
    barDurationSec,
    deck,
    barOffset,
    nudge,
  ]);

  const layer = useMemo(() => {
    if (
      size.width <= 0 ||
      size.height <= 0 ||
      typeof document === "undefined"
    ) {
      return null;
    }
    const ratio = window.devicePixelRatio || 1;
    const backing = canvasSize(size.width, size.height, ratio);
    const offscreen = document.createElement("canvas");
    offscreen.width = backing.width;
    offscreen.height = backing.height;
    drawDeckLayer(
      offscreen,
      size.width,
      size.height,
      ratio,
      plan,
      deck,
      side,
      map ?? null,
      vocalClashSpans,
    );
    return offscreen;
    // eslint-disable-next-line react-hooks/exhaustive-deps -- keyed on plan fields used by drawDeckLayer so live transition tweaks don't rebuild the static layer
  }, [
    size,
    timelineDurationSec,
    dropTimelineSec,
    barDurationSec,
    barOffset,
    nudge,
    vocalClashSpans,
    deck,
    side,
    map,
    theme,
  ]);

  const overlayLayer = useMemo(() => {
    if (
      size.width <= 0 ||
      size.height <= 0 ||
      typeof document === "undefined"
    ) {
      return null;
    }
    const ratio = window.devicePixelRatio || 1;
    const backing = canvasSize(size.width, size.height, ratio);
    const offscreen = document.createElement("canvas");
    offscreen.width = backing.width;
    offscreen.height = backing.height;
    drawTransitionOverlay(
      offscreen,
      size.width,
      size.height,
      ratio,
      plan,
      side,
      map ?? null,
      transition,
      bassOwner,
      solo,
      held,
    );
    return offscreen;
    // eslint-disable-next-line react-hooks/exhaustive-deps -- keyed on plan timing fields + transition state
  }, [
    size,
    timelineDurationSec,
    dropTimelineSec,
    barDurationSec,
    side,
    map,
    transition,
    bassOwner,
    solo,
    held,
    theme,
  ]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || size.width <= 0 || size.height <= 0) return;
    const ratio = window.devicePixelRatio || 1;
    const backing = canvasSize(size.width, size.height, ratio);
    if (canvas.width !== backing.width) canvas.width = backing.width;
    if (canvas.height !== backing.height) canvas.height = backing.height;

    const playedColor = ownsBass
      ? cssVar("--wave-played", "#f472b6")
      : cssVar("--deck-b", "#38bdf8");
    const restColor = cssVar("--wave", "#475569");
    const playheadColor = cssVar("--text", "#e5e7eb");

    const render = () => {
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      const clock = doublePlaybackClock();
      const total = timelineDurationSec || clock.duration || 1;
      const playedX = timeToX(clock.position, total, size.width);

      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.clearRect(0, 0, canvas.width, canvas.height);
      if (layer) ctx.drawImage(layer, 0, 0);
      ctx.setTransform(ratio, 0, 0, ratio, 0, 0);

      const top = SECTION_STRIP_H + 2;
      const bottom = map ? size.height - LANES_TOTAL_H - 3 : size.height - 2;
      const mid = (top + bottom) / 2;
      const half = Math.max(4, (bottom - top) / 2);

      ctx.globalAlpha = muted ? 0.28 : 1;
      if (!columns) {
        ctx.fillStyle = restColor;
        ctx.fillRect(0, mid - 0.5, size.width, 1);
        ctx.fillStyle = playedColor;
        ctx.fillRect(0, mid - 0.5, playedX, 1);
      } else {
        for (let i = 0; i < columns.length; i += 1) {
          const [mn, mx] = columns[i];
          const x = i * (COL_W + COL_GAP);
          const y0 = mid - Math.max(mx, 0.02) * half;
          const y1 = mid - Math.min(mn, -0.02) * half;
          ctx.fillStyle = x + COL_W <= playedX ? playedColor : restColor;
          ctx.fillRect(x, y0, COL_W, Math.max(1, y1 - y0));
        }
      }
      ctx.globalAlpha = 1;
      if (overlayLayer) {
        ctx.setTransform(1, 0, 0, 1, 0, 0);
        ctx.drawImage(overlayLayer, 0, 0);
        ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
      }
      ctx.fillStyle = playheadColor;
      ctx.fillRect(Math.min(size.width - 1, playedX), 0, 1.5, size.height);
    };

    render();
    if (!playing) return;
    let raf = requestAnimationFrame(function tick() {
      render();
      raf = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(raf);
  }, [
    columns,
    size,
    playing,
    pausedPosition,
    duration,
    timelineDurationSec,
    layer,
    overlayLayer,
    map,
    muted,
    ownsBass,
    theme,
  ]);

  const scrubAt = (event: PointerEvent<HTMLDivElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    const total = timelineDurationSec || duration;
    return clampTime(
      xToTime(event.clientX - rect.left, rect.width, total),
      total,
    );
  };

  return (
    <div
      ref={wrapRef}
      className={`qd-waveform${muted ? " muted" : ""}`}
      role="slider"
      aria-label={`Deck ${side.toUpperCase()} drop-locked timeline`}
      aria-valuemin={0}
      aria-valuemax={Math.round(timelineDurationSec)}
      aria-valuenow={Math.round(
        playing ? doublePlaybackClock().position : pausedPosition,
      )}
      onPointerDown={(event) => {
        dragging.current = true;
        event.currentTarget.setPointerCapture?.(event.pointerId);
        seekDouble(scrubAt(event));
      }}
      onPointerMove={(event) => {
        if (dragging.current) {
          seekDouble(scrubAt(event));
        }
      }}
      onPointerUp={(event) => {
        dragging.current = false;
        event.currentTarget.releasePointerCapture?.(event.pointerId);
      }}
      onPointerCancel={() => {
        dragging.current = false;
      }}
    >
      <canvas ref={canvasRef} aria-hidden="true" />
      <span
        className="qd-drop-tag"
        style={{
          left: `${
            plan.timeline_duration_sec > 0
              ? (plan.drop_timeline_sec / plan.timeline_duration_sec) * 100
              : 33.3
          }%`,
        }}
      >
        DROP
      </span>
      {/* Where this deck's controls move, while the deck view is open. */}
      {moves
        ?.filter((move) => move.targets.some((t) => t.deck === side))
        .map((move) => (
          <span
            key={moveKey(move)}
            className={`qd-move-tick deck-${side}`}
            aria-hidden="true"
            style={{
              left: `${(100 * (dropTimelineSec + move.start_bar * barDurationSec)) / (timelineDurationSec || 1)}%`,
            }}
          />
        ))}
    </div>
  );
}
