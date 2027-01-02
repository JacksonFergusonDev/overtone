import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { cssVar } from "../../lib/cssVar";
import { formatClock } from "../../lib/format";
import {
  freePointId,
  freePointSec,
  snapPoint,
  stepPoint,
  type BarGrid,
} from "../../lib/pointGrid";
import {
  barKeyStep,
  timelineToTrackSec,
  transitionWindowBars,
} from "../../lib/quickDouble";
import type {
  DeckSide,
  DoubleDeckSummary,
  DoublePlan,
  DoubleTransitionConfig,
} from "../../lib/types";
import { SECTION_COLORS_CSS } from "../../lib/visualizer/beatState";
import { canvasSize } from "../../lib/waveform";
import { useLibrary } from "../../store/library";
import { selectDeckAnchor, useQuickDouble } from "../../store/quickDouble";
import { useTheme } from "../../store/theme";
import { COL_GAP, COL_W, samplePeakAt } from "./waveformCanvas";

const STEPS = [
  { bars: -8, label: "−8", name: "8 bars earlier" },
  { bars: -1, label: "−1", name: "1 bar earlier" },
  { bars: -0.25, label: "−¼", name: "1 beat earlier" },
  { bars: 0.25, label: "+¼", name: "1 beat later" },
  { bars: 1, label: "+1", name: "1 bar later" },
  { bars: 8, label: "+8", name: "8 bars later" },
];

/**
 * A deck's whole track, where you choose the place that lines up: click or
 * drag, or step it by beats and bars.
 */
export function PointOverview({
  side,
  plan,
  deck,
  transition,
}: {
  side: DeckSide;
  plan: DoublePlan;
  deck: DoubleDeckSummary;
  transition: DoubleTransitionConfig;
}) {
  const peaks = useLibrary((s) => s.waveforms.get(deck.track_id));
  // The point asked for, which is ahead of the plan while it prepares.
  const requested = useQuickDouble((s) =>
    side === "a" ? s.anchorAId : s.anchorBId,
  );
  const snap = useQuickDouble((s) => s.snap);
  const theme = useTheme((s) => s.theme);
  const [dragSec, setDragSec] = useState<number | null>(null);
  const [width, setWidth] = useState(0);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  const grid: BarGrid = {
    downbeats: deck.downbeats,
    // The track's own bar: `deck.bar_sec` is folded to Deck A's tempo, and
    // the grid is in this track's time.
    barSec: deck.bpm > 0 ? 240 / deck.bpm : deck.bar_sec,
    durationSec: deck.duration_sec,
  };
  const pointSec =
    (requested === null ? null : freePointSec(requested)) ??
    deck.anchors.find(({ id }) => id === requested)?.snapped_sec ??
    deck.anchor_sec;
  const shownSec = dragSec ?? pointSec;

  const choose = (sec: number) => {
    // A place the list already names keeps its name.
    const named = deck.anchors.find(
      (anchor) =>
        anchor.kind !== "free" && Math.abs(anchor.snapped_sec - sec) < 0.001,
    );
    const id = named?.id ?? freePointId(sec);
    if (id !== requested) selectDeckAnchor(side, id);
  };

  // The window in this track's own time, as the timeline shows it.
  const [startBar, endBar] = transitionWindowBars(transition);
  const trackSecAt = (bar: number) =>
    timelineToTrackSec(
      plan.drop_timeline_sec + bar * plan.bar_duration_sec,
      plan.drop_timeline_sec,
      shownSec,
      plan.bar_duration_sec,
      deck.bar_sec,
      side === "b" ? plan.bar_offset_b : 0,
      side === "b" ? plan.nudge_ms : 0,
    );
  const windowStart = trackSecAt(startBar);
  const windowEnd = trackSecAt(endBar);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      setWidth(entries[0]?.contentRect.width ?? 0);
    });
    observer.observe(canvas);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    const canvas = canvasRef.current;
    const height = canvas?.clientHeight ?? 0;
    if (!canvas || width <= 0 || height <= 0 || deck.duration_sec <= 0) return;
    const ratio = window.devicePixelRatio || 1;
    const backing = canvasSize(width, height, ratio);
    canvas.width = backing.width;
    canvas.height = backing.height;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    const x = (sec: number) => (sec / deck.duration_sec) * width;

    for (const section of deck.sections) {
      ctx.fillStyle = SECTION_COLORS_CSS[section.kind];
      ctx.fillRect(
        x(section.start_sec),
        0,
        Math.max(1, x(section.end_sec) - x(section.start_sec) - 1),
        3,
      );
    }
    ctx.fillStyle = cssVar("--wave", "#475569");
    const mid = (height + 3) / 2;
    for (let left = 0; left < width; left += COL_W + COL_GAP) {
      const sec = ((left + COL_W / 2) / width) * deck.duration_sec;
      const [min, max] = samplePeakAt(peaks, deck.duration_sec, sec) ?? [0, 0];
      const top = mid - Math.max(max, 0.04) * (mid - 4);
      const bottom = mid - Math.min(min, -0.04) * (mid - 4);
      ctx.fillRect(left, top, COL_W, bottom - top);
    }
    const color =
      side === "a"
        ? cssVar("--accent", "#f472b6")
        : cssVar("--deck-b", "#38bdf8");
    ctx.fillStyle = color;
    ctx.globalAlpha = 0.25;
    const left = Math.max(0, x(windowStart));
    ctx.fillRect(
      left,
      3,
      Math.max(1, Math.min(width, x(windowEnd)) - left),
      height,
    );
    ctx.globalAlpha = 1;
    ctx.fillRect(Math.min(width - 2, x(shownSec)), 0, 2, height);
  }, [peaks, deck, side, width, shownSec, windowStart, windowEnd, theme]);

  const secAt = (clientX: number, element: Element) => {
    const rect = element.getBoundingClientRect();
    const across = rect.width > 0 ? (clientX - rect.left) / rect.width : 0;
    return snapPoint(grid, across * deck.duration_sec, snap);
  };

  const onKeyDown = (event: KeyboardEvent) => {
    const step = barKeyStep(event);
    if (step === null) return;
    event.preventDefault();
    event.stopPropagation();
    choose(stepPoint(grid, pointSec, step));
  };

  const name = side.toUpperCase();
  const label =
    deck.anchors.find(({ id }) => id === requested)?.label ?? "Point";
  const button = ({
    bars,
    label: text,
    name: what,
  }: (typeof STEPS)[number]) => (
    <button
      key={bars}
      type="button"
      className="chip qd-step num"
      aria-label={`Move Deck ${name} point ${what}`}
      title={`Move ${what}`}
      onClick={() => choose(stepPoint(grid, pointSec, bars))}
    >
      {text}
    </button>
  );

  return (
    <div className="qd-overview">
      <span className="qd-steps">{STEPS.slice(0, 3).map(button)}</span>
      <div
        className="qd-overview-track"
        role="slider"
        tabIndex={0}
        aria-label={`Deck ${name} point in the track`}
        aria-valuemin={0}
        aria-valuemax={Math.round(deck.duration_sec)}
        aria-valuenow={Math.round(shownSec)}
        aria-valuetext={`${label}, ${formatClock(shownSec)}`}
        title="Click or drag to choose the place. Arrows move a beat, Shift a bar, Page Up and Down 8 bars."
        onKeyDown={onKeyDown}
        onPointerDown={(event) => {
          if (event.button > 0) return;
          event.currentTarget.setPointerCapture?.(event.pointerId);
          setDragSec(secAt(event.clientX, event.currentTarget));
        }}
        onPointerMove={(event) => {
          if (dragSec !== null)
            setDragSec(secAt(event.clientX, event.currentTarget));
        }}
        onPointerUp={(event) => {
          if (dragSec === null) return;
          setDragSec(null);
          choose(secAt(event.clientX, event.currentTarget));
        }}
        onPointerCancel={() => setDragSec(null)}
      >
        <canvas ref={canvasRef} aria-hidden="true" />
      </div>
      <span className="qd-steps">{STEPS.slice(3).map(button)}</span>
    </div>
  );
}
