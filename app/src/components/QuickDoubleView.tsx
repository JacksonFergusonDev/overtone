import {
  AlertTriangle,
  ArrowUpDown,
  ChevronDown,
  ChevronUp,
  Pause,
  Play,
  RotateCcw,
  Search,
  SlidersHorizontal,
} from "lucide-react";
import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type DragEvent,
  type MouseEvent,
  type PointerEvent,
} from "react";
import { useHotkeys } from "react-hotkeys-hook";
import { PHONE_LAYOUT, useMediaQuery } from "../hooks/useMediaQuery";
import { INSTRUMENTS } from "../lib/arrangement";
import { formatBpm, formatClock, trackTitle } from "../lib/format";
import {
  ANCHOR_OPTIONS,
  CURVE_OPTIONS,
  DURATION_OPTIONS,
  ECHO_DIVISION_OPTIONS,
  TRANSITION_PRESET_DESCRIPTIONS,
  TRANSITION_PRESET_LABELS,
  TRANSITION_PRESET_ORDER,
  echoDivisionBarFraction,
  evaluateTransition,
  formatStretchPct,
  formatTransitionDuration,
  isTransitionCustomized,
  rankDeckBCandidates,
  timelineToTrackSec,
  transitionWindowBars,
} from "../lib/quickDouble";
import type {
  DeckSide,
  DoubleDeckSummary,
  DoublePlan,
  DoubleTransitionConfig,
  EchoDivision,
  MusicMap,
  TimeRange,
  Track,
  WaveformPeaks,
} from "../lib/types";
import { SECTION_COLORS_CSS } from "../lib/visualizer/beatState";
import { curveLevel } from "../lib/visualizer/musicMap";
import { sortTracks } from "../lib/sort";
import { useHistory } from "../store/history";
import { comparePaths } from "../lib/vibes";
import { canvasSize, clampTime, timeToX, xToTime } from "../lib/waveform";
import { openTracksInQuickDouble, queueTracks } from "../store/actions";
import { openContextMenu } from "../store/contextMenu";
import { useLibrary } from "../store/library";
import { useMusicMap } from "../store/musicMaps";
import { playTrack } from "../store/player";
import {
  cycleTransitionPreset,
  doublePlaybackClock,
  flipBassOwner,
  jumpDoublePreRoll,
  loadDoublePair,
  nudgeDeckB,
  patchTransition,
  replaceQuickDoubleDeck,
  resetDeckBBars,
  resetDeckBNudge,
  resetTransitionToPreset,
  seekDouble,
  selectDeckAnchor,
  setCandidateFilters,
  setDoublePostDropBars,
  setDoubleSheetOpen,
  setDoubleStretchMode,
  setTransitionPreset,
  shiftDeckBBars,
  stepCandidateB,
  swapDoubleDecks,
  toggleDeckSolo,
  toggleDoublePlay,
  toggleVocalDucking,
  useQuickDouble,
} from "../store/quickDouble";
import { notify } from "../store/toasts";
import { endTrackDrag, startTrackDrag, useTrackDrag } from "../store/trackDrag";
import { openTrackInspect, useUi } from "../store/ui";
import { TRACK_DRAG_TYPE } from "./TrackTable";
import { LANE_COLORS } from "./Waveform";
import { InfoButton } from "./InfoButton";
import { QuickDoubleIcon } from "./icons";
import { cssVar } from "../lib/cssVar";
import { useTheme } from "../store/theme";
import { StrobeLoader } from "./StrobeLoader";
import { AnalysisLevel, deckAnalysisLevel } from "./AnalysisLevel";

const COL_W = 2;
const COL_GAP = 1;
const SECTION_STRIP_H = 3;
const LANE_H = 2;
const LANE_GAP = 1;
const LANES_TOTAL_H =
  INSTRUMENTS.length * LANE_H + (INSTRUMENTS.length - 1) * LANE_GAP;

/** Samples peak `[min, max]` from `WaveformPeaks` at `trackSec`. */
function samplePeakAt(
  peaks: WaveformPeaks | null | undefined,
  trackDurationSec: number,
  trackSec: number,
): [number, number] | null {
  if (!peaks || peaks.buckets.length === 0 || trackDurationSec <= 0) {
    return null;
  }
  if (trackSec < 0 || trackSec > trackDurationSec) {
    return [0, 0];
  }
  const count = peaks.buckets.length;
  const pos = (trackSec / trackDurationSec) * count;
  const idx = Math.max(0, Math.min(count - 1, Math.floor(pos)));
  const pair = peaks.buckets[idx];
  return pair ? [pair[0], pair[1]] : [0, 0];
}

function drawDeckLayer(
  layer: HTMLCanvasElement,
  cssWidth: number,
  cssHeight: number,
  ratio: number,
  plan: DoublePlan,
  deck: DoubleDeckSummary,
  side: DeckSide,
  map: MusicMap | null,
  clashSpans: readonly TimeRange[],
): void {
  const ctx = layer.getContext("2d");
  if (!ctx) return;
  ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
  ctx.clearRect(0, 0, cssWidth, cssHeight);

  const totalSec = plan.timeline_duration_sec;
  if (totalSec <= 0 || cssWidth <= 0) return;

  const barOffset = side === "b" ? plan.bar_offset_b : 0;
  const nudge = side === "b" ? plan.nudge_ms : 0;
  const tempoScale =
    plan.bar_duration_sec > 0 && deck.bar_sec > 0
      ? deck.bar_sec / plan.bar_duration_sec
      : 1;
  const shiftSec = barOffset * plan.bar_duration_sec + nudge / 1000;

  // Map original track time -> shared timeline X coordinate.
  const trackSecToX = (origSec: number): number => {
    const timelineSec =
      plan.drop_timeline_sec +
      shiftSec +
      (origSec - deck.anchor_sec) / Math.max(1e-4, tempoScale);
    return timeToX(timelineSec, totalSec, cssWidth);
  };

  const sections =
    map && map.sections.length > 0 ? map.sections : deck.sections;
  const waveBottom = map ? cssHeight - LANES_TOTAL_H - 3 : cssHeight;

  for (const section of sections) {
    const x0 = Math.max(0, trackSecToX(section.start_sec));
    const x1 = Math.min(cssWidth, trackSecToX(section.end_sec));
    if (x1 <= x0 + 0.5) continue;
    ctx.fillStyle = SECTION_COLORS_CSS[section.kind];
    ctx.globalAlpha = 0.08;
    ctx.fillRect(x0, 0, x1 - x0, waveBottom);
    ctx.globalAlpha = 0.85;
    ctx.fillRect(x0, 0, Math.max(1, x1 - x0 - 1), SECTION_STRIP_H);
  }

  // Shade simultaneous vocal clash intervals across both decks.
  if (clashSpans.length > 0) {
    ctx.fillStyle = cssVar("--danger", "#f87171");
    for (const span of clashSpans) {
      const lx = timeToX(span.start_sec, totalSec, cssWidth);
      const rx = timeToX(span.end_sec, totalSec, cssWidth);
      if (rx > lx) {
        ctx.globalAlpha = 0.16;
        ctx.fillRect(
          lx,
          SECTION_STRIP_H,
          rx - lx,
          waveBottom - SECTION_STRIP_H,
        );
        ctx.globalAlpha = 0.85;
        ctx.fillRect(lx, SECTION_STRIP_H, rx - lx, 2);
      }
    }
  }

  // 4-bar phrase grid lines relative to the locked DROP line.
  const barSec = plan.bar_duration_sec;
  if (barSec > 0) {
    const totalBarsAfter = Math.ceil(
      (totalSec - plan.drop_timeline_sec) / barSec,
    );
    const totalBarsBefore = Math.ceil(plan.drop_timeline_sec / barSec);
    ctx.fillStyle = cssVar("--line-strong", "#334155");
    for (let b = -totalBarsBefore; b <= totalBarsAfter; b += 1) {
      if (b === 0 || b % 4 !== 0) continue;
      const t = plan.drop_timeline_sec + b * barSec;
      if (t <= 0 || t >= totalSec) continue;
      const gx = Math.round(timeToX(t, totalSec, cssWidth));
      ctx.globalAlpha = b % 16 === 0 ? 0.55 : 0.25;
      ctx.fillRect(gx, SECTION_STRIP_H, 1, waveBottom - SECTION_STRIP_H);
    }
  }

  // 4-lane MusicMap instrument activity strip.
  if (map) {
    const cols = Math.max(1, Math.floor(cssWidth / (COL_W + COL_GAP)));
    INSTRUMENTS.forEach((instrument, row) => {
      const lane = map.instruments.find((l) => l.instrument === instrument);
      if (!lane) return;
      const top = cssHeight - LANES_TOTAL_H + row * (LANE_H + LANE_GAP);
      ctx.fillStyle = LANE_COLORS[instrument];
      for (let col = 0; col < cols; col += 1) {
        const tTimeline = ((col + 0.5) / cols) * totalSec;
        const origSec = timelineToTrackSec(
          tTimeline,
          plan.drop_timeline_sec,
          deck.anchor_sec,
          plan.bar_duration_sec,
          deck.bar_sec,
          barOffset,
          nudge,
        );
        if (origSec < 0 || origSec > map.duration_sec) continue;
        const level = curveLevel(map, lane.activity, origSec);
        if (level < 0.08) continue;
        ctx.globalAlpha = 0.25 + 0.75 * level;
        ctx.fillRect(col * (COL_W + COL_GAP), top, COL_W + COL_GAP, LANE_H);
      }
    });
  }

  // Locked vertical DROP anchor line across the deck.
  const dropX = Math.round(timeToX(plan.drop_timeline_sec, totalSec, cssWidth));
  ctx.globalAlpha = 0.9;
  ctx.fillStyle = cssVar("--accent", "#f472b6");
  ctx.fillRect(dropX, 0, 2, cssHeight);
  ctx.globalAlpha = 1;
}

function drawTransitionOverlay(
  overlay: HTMLCanvasElement,
  cssWidth: number,
  cssHeight: number,
  ratio: number,
  plan: DoublePlan,
  side: DeckSide,
  map: MusicMap | null,
  transition: DoubleTransitionConfig,
  bassOwner: DeckSide,
  solo: DeckSide | null,
): void {
  const ctx = overlay.getContext("2d");
  if (!ctx) return;
  ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
  ctx.clearRect(0, 0, cssWidth, cssHeight);

  const totalSec = plan.timeline_duration_sec;
  const barSec = plan.bar_duration_sec;
  if (totalSec <= 0 || barSec <= 0 || cssWidth <= 0) return;

  const top = SECTION_STRIP_H + 1;
  const waveBottom = map ? cssHeight - LANES_TOTAL_H - 3 : cssHeight - 1;
  const waveH = Math.max(4, waveBottom - top);
  const deckColor = side === "a" ? "#f472b6" : "#38bdf8";

  // 1. Transition zone bracket span across [startX, endX].
  const [startBar, endBar] = transitionWindowBars(transition);
  const startSec = plan.drop_timeline_sec + startBar * barSec;
  const endSec = plan.drop_timeline_sec + endBar * barSec;
  const startX = Math.max(
    0,
    Math.min(cssWidth, timeToX(startSec, totalSec, cssWidth)),
  );
  const endX = Math.max(
    0,
    Math.min(cssWidth, timeToX(endSec, totalSec, cssWidth)),
  );

  if (endX > startX + 0.5) {
    ctx.fillStyle =
      side === "a" ? "rgba(244, 114, 182, 0.06)" : "rgba(56, 189, 248, 0.06)";
    ctx.fillRect(startX, top, endX - startX, waveH);
  }
  ctx.fillStyle = "rgba(148, 163, 184, 0.42)";
  if (startX > 0 && startX < cssWidth) {
    ctx.fillRect(Math.round(startX), top, 1, waveH);
  }
  if (endX > 0 && endX < cssWidth && Math.abs(endX - startX) > 1) {
    ctx.fillRect(Math.round(endX), top, 1, waveH);
  }

  // Sample transition state across the canvas width.
  const stepPx = 2;
  const sampleCount = Math.max(2, Math.ceil(cssWidth / stepPx) + 1);
  const xs: number[] = [];
  const faders: number[] = [];
  const lows: number[] = [];
  const filters: number[] = [];
  let peakEcho = 0;
  let lastEchoBar = endBar;
  let peakReverb = 0;
  let lastReverbBar = endBar;

  for (let i = 0; i < sampleCount; i += 1) {
    const x = i === sampleCount - 1 ? cssWidth : Math.min(cssWidth, i * stepPx);
    const tTimeline = (x / cssWidth) * totalSec;
    const barRel = (tTimeline - plan.drop_timeline_sec) / barSec;
    const evalState = evaluateTransition(
      transition,
      barRel,
      barSec,
      bassOwner,
      solo,
    )[side];
    xs.push(x);
    faders.push(evalState.fader);
    lows.push(evalState.low);
    filters.push(evalState.filter);

    if (evalState.echoSend > 0.02) {
      if (evalState.echoSend >= peakEcho) peakEcho = evalState.echoSend;
      lastEchoBar = barRel;
    }
    if (evalState.reverbSend > 0.02) {
      if (evalState.reverbSend >= peakReverb) peakReverb = evalState.reverbSend;
      lastReverbBar = barRel;
    }
  }

  // 2. Volume attenuation mask above the fader curve (dims attenuated waveform sections).
  ctx.beginPath();
  ctx.moveTo(xs[0], top);
  for (let i = 0; i < xs.length; i += 1) {
    const y = waveBottom - faders[i] * waveH;
    ctx.lineTo(xs[i], y);
  }
  ctx.lineTo(xs[xs.length - 1], top);
  ctx.closePath();
  ctx.fillStyle = "rgba(9, 13, 22, 0.52)";
  ctx.fill();

  // 3. Filter sweep shading: HPF (> +0.05) warm wedge rising from bottom; LPF (< -0.05) cool cyan descending from top.
  let hasHpf = false;
  let hasLpf = false;
  for (let i = 0; i < filters.length; i += 1) {
    if (filters[i] > 0.05) hasHpf = true;
    if (filters[i] < -0.05) hasLpf = true;
  }

  if (hasHpf) {
    ctx.beginPath();
    ctx.moveTo(xs[0], waveBottom);
    for (let i = 0; i < xs.length; i += 1) {
      const depth = filters[i] > 0.05 ? filters[i] : 0;
      const y = waveBottom - depth * waveH * 0.72;
      ctx.lineTo(xs[i], y);
    }
    ctx.lineTo(xs[xs.length - 1], waveBottom);
    ctx.closePath();
    ctx.fillStyle = "rgba(251, 146, 60, 0.22)";
    ctx.fill();
  }

  if (hasLpf) {
    ctx.beginPath();
    ctx.moveTo(xs[0], top);
    for (let i = 0; i < xs.length; i += 1) {
      const depth = filters[i] < -0.05 ? -filters[i] : 0;
      const y = top + depth * waveH * 0.72;
      ctx.lineTo(xs[i], y);
    }
    ctx.lineTo(xs[xs.length - 1], top);
    ctx.closePath();
    ctx.fillStyle = "rgba(56, 189, 248, 0.22)";
    ctx.fill();
  }

  // 4. FX tail visualization: decaying reverb wash + rhythmic echo taps extending past send/cut.
  if (peakReverb > 0.02) {
    const tailOriginSec = plan.drop_timeline_sec + lastReverbBar * barSec;
    const tailBars = 1 + transition.reverb_decay * 4;
    const tailEndSec = Math.min(totalSec, tailOriginSec + tailBars * barSec);
    const rx0 = Math.max(0, timeToX(tailOriginSec, totalSec, cssWidth));
    const rx1 = Math.min(cssWidth, timeToX(tailEndSec, totalSec, cssWidth));
    if (rx1 > rx0 + 1) {
      const grad = ctx.createLinearGradient(rx0, 0, rx1, 0);
      grad.addColorStop(
        0,
        `rgba(167, 139, 250, ${Math.min(0.42, peakReverb * 0.55).toFixed(3)})`,
      );
      grad.addColorStop(1, "rgba(167, 139, 250, 0)");
      ctx.fillStyle = grad;
      ctx.fillRect(rx0, top, rx1 - rx0, waveH);
    }
  }

  if (peakEcho > 0.02) {
    const divBars = echoDivisionBarFraction(transition.echo_division);
    const feedback = Math.max(0.15, Math.min(0.85, transition.echo_feedback));
    let amp = peakEcho;
    for (let tap = 1; tap <= 10 && amp >= 0.05; tap += 1) {
      const tapSec =
        plan.drop_timeline_sec + (lastEchoBar + tap * divBars) * barSec;
      if (tapSec > totalSec) break;
      const tx = Math.round(timeToX(tapSec, totalSec, cssWidth));
      if (tx >= 0 && tx <= cssWidth) {
        const tickH = Math.max(4, amp * waveH * 0.78);
        const tickTop = waveBottom - tickH;
        ctx.fillStyle =
          side === "a"
            ? `rgba(251, 191, 36, ${Math.min(0.85, 0.2 + amp * 0.8).toFixed(3)})`
            : `rgba(56, 189, 248, ${Math.min(0.85, 0.2 + amp * 0.8).toFixed(3)})`;
        ctx.fillRect(tx, tickTop, 2, tickH);
      }
      amp *= feedback;
    }
  }

  // 5. Crisp 1.5 px volume envelope curve.
  ctx.beginPath();
  for (let i = 0; i < xs.length; i += 1) {
    const y = waveBottom - faders[i] * waveH;
    if (i === 0) ctx.moveTo(xs[i], y);
    else ctx.lineTo(xs[i], y);
  }
  ctx.strokeStyle = deckColor;
  ctx.lineWidth = 1.5;
  ctx.stroke();

  // 6. Dynamic 3 px bass-ownership strip along the bottom edge wherever low(t) > 0.5.
  ctx.fillStyle = deckColor;
  ctx.globalAlpha = 0.9;
  let runStart: number | null = null;
  for (let i = 0; i < xs.length; i += 1) {
    const owns = lows[i] > 0.5;
    if (owns && runStart === null) {
      runStart = xs[i];
    } else if (!owns && runStart !== null) {
      ctx.fillRect(runStart, waveBottom - 3, Math.max(1, xs[i] - runStart), 3);
      runStart = null;
    }
  }
  if (runStart !== null) {
    ctx.fillRect(
      runStart,
      waveBottom - 3,
      Math.max(1, xs[xs.length - 1] - runStart),
      3,
    );
  }
  ctx.globalAlpha = 1;

  // 7. Small transition pill at the top edge on Deck A.
  if (side === "a") {
    const pillText = `${formatTransitionDuration(transition.duration_bars)} ${TRANSITION_PRESET_LABELS[transition.preset]}`;
    ctx.font = `600 10px ${cssVar("--label-font", "system-ui, sans-serif")}`;
    const textW = ctx.measureText(pillText).width;
    const pillW = textW + 10;
    const pillH = 14;
    const dropX = timeToX(plan.drop_timeline_sec, totalSec, cssWidth);
    const anchorX =
      endX > startX + pillW + 8 ? startX + 4 : Math.max(4, startX - pillW - 4);
    // Avoid overlapping the DROP badge (placed immediately right of dropX).
    let pillX = Math.max(4, Math.min(cssWidth - pillW - 4, anchorX));
    if (pillX < dropX + 44 && pillX + pillW > dropX - 2) {
      pillX = Math.max(4, dropX - pillW - 6);
    }
    const pillY = top + 2;
    ctx.fillStyle = "rgba(11, 17, 32, 0.82)";
    ctx.fillRect(pillX, pillY, pillW, pillH);
    ctx.strokeStyle = "rgba(244, 114, 182, 0.45)";
    ctx.lineWidth = 1;
    ctx.strokeRect(pillX + 0.5, pillY + 0.5, pillW - 1, pillH - 1);
    ctx.fillStyle = "#e2e8f0";
    ctx.textBaseline = "middle";
    ctx.fillText(pillText, pillX + 5, pillY + pillH / 2 + 0.5);
  }
}

function DropLockedWaveform({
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
      : "#38bdf8";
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
    </div>
  );
}

function DeckCard({
  side,
  track,
  deck,
  plan,
  transition,
  bassOwner,
  solo,
}: {
  side: DeckSide;
  track: Track | undefined;
  deck: DoubleDeckSummary;
  plan: DoublePlan;
  transition: DoubleTransitionConfig;
  bassOwner: DeckSide;
  solo: DeckSide | null;
}) {
  const ownsBass = bassOwner === side;
  const isSolo = solo === side;
  const muted = solo !== null && solo !== side;
  const level = deckAnalysisLevel(deck);
  const camelot =
    side === "a" ? plan.compatibility.camelot_a : plan.compatibility.camelot_b;
  const bpmLabel =
    side === "a"
      ? `${formatBpm(deck.bpm)} BPM`
      : plan.compatibility.octave_factor !== 1
        ? `${formatBpm(deck.bpm)} ×${plan.compatibility.octave_factor} → ${formatBpm(plan.deck_a.bpm)} (${formatStretchPct(plan.compatibility.stretch_pct)})`
        : `${formatBpm(deck.bpm)} → ${formatBpm(plan.deck_a.bpm)} (${formatStretchPct(plan.compatibility.stretch_pct)})`;

  const [htmlDropOver, setHtmlDropOver] = useState(false);
  const nativeDropOver = useTrackDrag((s) => s.overDoubleDeck === side);
  const draggedIds = useTrackDrag((s) => s.ids);
  const isDropOver = htmlDropOver || nativeDropOver;
  const draggedCount = draggedIds?.length ?? 1;

  const parseDraggedIds = (event: DragEvent): number[] | null => {
    const data = event.dataTransfer.getData(TRACK_DRAG_TYPE);
    if (data) {
      try {
        const parsed = JSON.parse(data) as number[];
        if (Array.isArray(parsed)) return parsed;
      } catch {
        // Ignore malformed drag payloads.
      }
    }
    return useTrackDrag.getState().ids;
  };

  const onDeckContextMenu = (event: MouseEvent) => {
    event.preventDefault();
    event.stopPropagation();
    const label = side.toUpperCase();
    openContextMenu(event.clientX, event.clientY, [
      {
        label: "Swap Deck A ↔ B",
        onSelect: () => swapDoubleDecks(),
      },
      {
        label: isSolo ? `Unsolo Deck ${label}` : `Solo Deck ${label}`,
        shortcut: label,
        onSelect: () => toggleDeckSolo(side),
      },
      {
        label: ownsBass
          ? `Give Bass to Deck ${side === "a" ? "B" : "A"}`
          : `Give Bass to Deck ${label}`,
        shortcut: "X",
        onSelect: () => flipBassOwner(),
      },
      { type: "separator" },
      {
        label: "Inspect Track",
        onSelect: () => openTrackInspect(deck.track_id),
      },
    ]);
  };

  return (
    <section
      className={`qd-deck${ownsBass ? " owns-bass" : ""}${muted ? " is-muted" : ""}${isDropOver ? " drop-target" : ""}`}
      data-double-deck={side}
      aria-label={`Deck ${side.toUpperCase()}`}
      onContextMenu={onDeckContextMenu}
      onDragOver={(event) => {
        if (!event.dataTransfer.types.includes(TRACK_DRAG_TYPE)) return;
        const count = useTrackDrag.getState().ids?.length ?? 1;
        if (count > 2) return;
        event.preventDefault();
        event.dataTransfer.dropEffect = "copy";
        setHtmlDropOver(true);
      }}
      onDragLeave={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
          setHtmlDropOver(false);
        }
      }}
      onDrop={(event) => {
        setHtmlDropOver(false);
        if (!event.dataTransfer.types.includes(TRACK_DRAG_TYPE)) return;
        event.preventDefault();
        const ids = parseDraggedIds(event);
        if (!ids || ids.length === 0) return;
        if (ids.length === 1) {
          replaceQuickDoubleDeck(side, ids[0]);
        } else if (ids.length === 2) {
          openTracksInQuickDouble(ids);
        } else {
          notify("Quick Double accepts at most two tracks.");
        }
      }}
    >
      {isDropOver && (
        <div className="qd-deck-drop-overlay" aria-live="polite">
          <span>
            {draggedCount === 2
              ? "Drop to load Deck A + B"
              : `Drop to replace Deck ${side.toUpperCase()}`}
          </span>
        </div>
      )}
      <div className="qd-deck-head">
        <span className={`qd-deck-badge deck-${side}`}>
          {side.toUpperCase()}
        </span>
        <div className="qd-deck-meta truncate">
          <span
            className="qd-deck-title truncate"
            title={track ? trackTitle(track) : ""}
          >
            {track ? trackTitle(track) : `Track #${deck.track_id}`}
          </span>
          {track?.tags.artist && (
            <span className="dim truncate"> · {track.tags.artist}</span>
          )}
        </div>
        <div className="qd-deck-facts num">
          <span className="qd-fact">{bpmLabel}</span>
          {camelot && <span className="qd-key-pill">{camelot}</span>}
          <span
            className="qd-fact dim"
            title="Measured drop loudness and pre-isolator level trim toward -12.0 LUFS"
          >
            {deck.drop_lufs.toFixed(1)} LUFS ({deck.trim_db >= 0 ? "+" : ""}
            {deck.trim_db.toFixed(1)} dB)
          </span>
          {level && <AnalysisLevel level={level} />}
        </div>
        <div className="qd-deck-controls">
          <select
            aria-label={`Deck ${side.toUpperCase()} anchor`}
            className="qd-select"
            value={deck.selected_anchor_id}
            onChange={(e) => selectDeckAnchor(side, e.target.value)}
          >
            {deck.anchors.map((a) => (
              <option key={a.id} value={a.id}>
                {a.label}
                {a.kind === "downbeat" ? ", guessed" : ""} (
                {formatClock(a.snapped_sec)})
              </option>
            ))}
          </select>
          <button
            type="button"
            className={`chip qd-bass-btn${ownsBass ? " active" : ""}`}
            aria-pressed={ownsBass}
            title="Give this deck 100% Low band at the drop (X swaps bass owner)"
            onClick={() => {
              if (!ownsBass) flipBassOwner();
            }}
          >
            Bass
          </button>
          <button
            type="button"
            className={`chip qd-solo-btn${isSolo ? " active" : ""}`}
            aria-pressed={isSolo}
            title={`Solo Deck ${side.toUpperCase()} (${side.toUpperCase()})`}
            onClick={() => toggleDeckSolo(side)}
          >
            Solo
          </button>
        </div>
      </div>
      <DropLockedWaveform
        side={side}
        plan={plan}
        deck={deck}
        transition={transition}
        bassOwner={bassOwner}
        solo={solo}
        muted={muted}
        ownsBass={ownsBass}
      />
    </section>
  );
}

function QuickDoubleClock({
  dropTimelineSec,
  barDurationSec,
  duration,
}: {
  dropTimelineSec: number;
  barDurationSec: number;
  duration: number;
}) {
  const position = useQuickDouble((s) => s.position);
  const relativeBarLabel = useMemo(() => {
    if (barDurationSec <= 0) return "";
    const rel = (position - dropTimelineSec) / barDurationSec;
    if (rel < -0.05) {
      return `${Math.floor(rel)} bars`;
    }
    return `Bar ${Math.floor(rel) + 1}`;
  }, [dropTimelineSec, barDurationSec, position]);

  return (
    <span className="qd-clock num">
      <strong>{relativeBarLabel}</strong> · {formatClock(position)} /{" "}
      {formatClock(duration)}
    </span>
  );
}

export function QuickDoubleView() {
  const view = useUi((s) => s.view);
  const active = view === "double";

  const tracks = useLibrary((s) => s.tracks);
  const order = useLibrary((s) => s.order);
  const music = useLibrary((s) => s.music);
  const vibes = useLibrary((s) => s.vibes);

  const trackAId = useQuickDouble((s) => s.trackAId);
  const trackBId = useQuickDouble((s) => s.trackBId);
  const plan = useQuickDouble((s) => s.plan);
  const loading = useQuickDouble((s) => s.loading);
  const playing = useQuickDouble((s) => s.playing);
  const duration = useQuickDouble((s) => s.duration);
  const transition = useQuickDouble((s) => s.transition);
  const bassOwner = useQuickDouble((s) => s.bassOwner);
  const solo = useQuickDouble((s) => s.solo);
  const stretchMode = useQuickDouble((s) => s.stretchMode);
  const postDropBars = useQuickDouble((s) => s.postDropBars);
  const barOffsetB = useQuickDouble((s) => s.barOffsetB);
  const nudgeMs = useQuickDouble((s) => s.nudgeMs);
  const error = useQuickDouble((s) => s.error);
  const filters = useQuickDouble((s) => s.filters);
  const sheetOpen = useQuickDouble((s) => s.sheetOpen);
  // On a phone the controls fold into a sheet under the candidate list.
  const phone = useMediaQuery(PHONE_LAYOUT);

  const [tuneOpen, setTuneOpen] = useState(false);
  const searchRef = useRef<HTMLInputElement | null>(null);
  const customized = useMemo(
    () => isTransitionCustomized(transition),
    [transition],
  );

  const scoped = {
    scopes: "global",
    enabled: active,
    preventDefault: true,
  } as const;

  useHotkeys("a", () => toggleDeckSolo("a"), scoped);
  useHotkeys("b", () => toggleDeckSolo("b"), scoped);
  useHotkeys("x", () => flipBassOwner(), scoped);
  useHotkeys("e", () => cycleTransitionPreset(), scoped);
  useHotkeys("t", () => setTuneOpen((open) => !open), scoped);
  useHotkeys(
    "m",
    () =>
      setDoubleStretchMode(
        stretchMode === "master_tempo" ? "repitch" : "master_tempo",
      ),
    scoped,
    [stretchMode],
  );
  useHotkeys(
    ["r", "shift+r"],
    (event) => jumpDoublePreRoll(event.shiftKey ? 16 : 8),
    scoped,
  );
  useHotkeys("0", () => jumpDoublePreRoll(0), scoped);
  useHotkeys(
    [",", "<", "shift+,"],
    (event) => nudgeDeckB(event.shiftKey || event.key === "<" ? -1 : -5),
    { ...scoped, useKey: true, delimiter: "|" },
  );
  useHotkeys(
    [".", ">", "shift+."],
    (event) => nudgeDeckB(event.shiftKey || event.key === ">" ? 1 : 5),
    { ...scoped, useKey: true, delimiter: "|" },
  );
  useHotkeys(
    ["[", "{", "shift+["],
    (event) => shiftDeckBBars(event.shiftKey || event.key === "{" ? -4 : -1),
    { ...scoped, useKey: true, delimiter: "|" },
  );
  useHotkeys(
    ["]", "}", "shift+]"],
    (event) => shiftDeckBBars(event.shiftKey || event.key === "}" ? 4 : 1),
    { ...scoped, useKey: true, delimiter: "|" },
  );
  useHotkeys(
    ["slash", "mod+f"],
    () => {
      searchRef.current?.focus();
      searchRef.current?.select();
    },
    scoped,
  );

  const trackA = trackAId !== null ? tracks.get(trackAId) : undefined;
  const trackB = trackBId !== null ? tracks.get(trackBId) : undefined;
  const [candidateLimit, setCandidateLimit] = useState(150);
  const [pickerQuery, setPickerQuery] = useState("");

  const resolvedBpmA =
    trackA && plan && plan.deck_a.track_id === trackA.id
      ? plan.deck_a.bpm
      : null;
  const effectiveBpmA =
    trackA && trackA.key_bpm.bpm !== null && trackA.key_bpm.bpm > 0
      ? trackA.key_bpm.bpm
      : resolvedBpmA;

  const candidates = useMemo(() => {
    if (!trackA) return [];
    return rankDeckBCandidates(
      trackA,
      tracks,
      order,
      music,
      filters,
      resolvedBpmA,
      vibes,
    );
  }, [trackA, tracks, order, music, filters, resolvedBpmA, vibes]);
  const vibeOptions = useMemo(
    () => [...vibes].sort((a, b) => comparePaths(a.path, b.path)),
    [vibes],
  );
  const vibeScope = filters.vibeScope;
  const selectedVibe =
    vibeScope?.kind === "branch"
      ? vibes.find((vibe) => vibe.id === vibeScope.vibeId)
      : undefined;

  // In the order All Tracks is sorted, so a track is where you expect it.
  const librarySort = useUi((s) => s.tables.library.sort);
  const played = useHistory((s) => s.played);
  const pickerTracks = useMemo(() => {
    if (trackA) return [];
    const q = pickerQuery.trim().toLowerCase();
    const result: Track[] = [];
    for (const id of sortTracks(order, tracks, librarySort, played)) {
      const t = tracks.get(id);
      if (!t || t.missing_since !== null) continue;
      if (q) {
        const title = trackTitle(t).toLowerCase();
        const artist = (t.tags.artist ?? "").toLowerCase();
        const cam = (t.key_bpm.key?.camelot ?? "").toLowerCase();
        if (!title.includes(q) && !artist.includes(q) && !cam.includes(q)) {
          continue;
        }
      }
      result.push(t);
    }
    return result;
  }, [trackA, order, tracks, librarySort, played, pickerQuery]);

  const comp = plan?.compatibility;

  const pairSummary = (
    <>
      {comp && (
        <div className="qd-compat-strip" aria-label="Pair compatibility">
          <span
            className={`qd-badge ${
              comp.score >= 75 ? "ok" : comp.score >= 50 ? "warn" : "danger"
            } num`}
            title="Technical transition compatibility score (tempo, key, vocal overlap, and grid stability)"
          >
            Match {comp.score}
          </span>
          <span
            className={`qd-badge ${
              comp.harmonic === true
                ? "ok"
                : comp.harmonic === false
                  ? "danger"
                  : "neutral"
            }`}
          >
            {comp.same_key
              ? `Same key (${comp.camelot_a})`
              : comp.harmonic === true
                ? `Harmonic (${comp.camelot_a} → ${comp.camelot_b})`
                : comp.harmonic === false
                  ? `Key clash (${comp.camelot_a} vs ${comp.camelot_b})`
                  : "Key unknown"}
          </span>
          <span
            className={`qd-badge num ${comp.stretch_warning ? "warn" : "neutral"}`}
            title={
              comp.stretch_warning
                ? "Tempo stretch exceeds 6%: check transients and vocals by ear"
                : "Tempo change applied to Deck B"
            }
          >
            Stretch {formatStretchPct(comp.stretch_pct)}
          </span>
          {comp.vocal_clash_bars > 0 && (
            <span
              className="qd-badge danger"
              title="Both decks have active vocals simultaneously during the shaded bars"
            >
              <AlertTriangle size={12} aria-hidden="true" /> Vocal clash (
              {comp.vocal_clash_bars}{" "}
              {comp.vocal_clash_bars === 1 ? "bar" : "bars"})
            </span>
          )}
          {(comp.grid_review_a ||
            comp.grid_review_b ||
            comp.variable_tempo_a ||
            comp.variable_tempo_b) && (
            <span
              className="qd-badge warn"
              title="One or both tracks have a flagged or drifting beat grid; nudge with , and . if kicks drift"
            >
              <AlertTriangle size={12} aria-hidden="true" />{" "}
              {comp.variable_tempo_a || comp.variable_tempo_b
                ? "Tempo moves"
                : "Check grid"}
            </span>
          )}
        </div>
      )}
      {plan && (
        <div className="qd-header-actions">
          <button
            type="button"
            className="btn btn-small"
            title="Swap Deck A and Deck B"
            onClick={() => swapDoubleDecks()}
            disabled={loading}
          >
            <ArrowUpDown size={13} aria-hidden="true" /> Swap A ↔ B
          </button>
        </div>
      )}
    </>
  );

  const controls = plan && (
    <>
      <div className={`qd-decks${loading ? " is-loading" : ""}`}>
        <DeckCard
          side="a"
          track={trackA}
          deck={plan.deck_a}
          plan={plan}
          transition={transition}
          bassOwner={bassOwner}
          solo={solo}
        />
        <DeckCard
          side="b"
          track={trackB}
          deck={plan.deck_b}
          plan={plan}
          transition={transition}
          bassOwner={bassOwner}
          solo={solo}
        />
      </div>

      <div
        className="qd-transport"
        role="toolbar"
        aria-label="Quick Double controls"
      >
        <div className="qd-transport-group">
          <button
            type="button"
            className="btn btn-primary qd-play-btn"
            aria-label={playing ? "Pause Quick Double" : "Play Quick Double"}
            title="Play or pause (Space)"
            onClick={() => toggleDoublePlay()}
          >
            {playing ? (
              <Pause size={14} aria-hidden="true" />
            ) : (
              <Play size={14} aria-hidden="true" />
            )}
            {playing ? "Pause" : "Play"}
          </button>
          <button
            type="button"
            className="chip"
            title="Jump 16 bars before the drop (Shift+R)"
            onClick={() => jumpDoublePreRoll(16)}
          >
            -16b
          </button>
          <button
            type="button"
            className="chip"
            title="Jump 8 bars before the drop (R)"
            onClick={() => jumpDoublePreRoll(8)}
          >
            -8b
          </button>
          <button
            type="button"
            className="chip"
            title="Jump straight to the aligned drop downbeat (0)"
            onClick={() => jumpDoublePreRoll(0)}
          >
            Drop
          </button>
          <QuickDoubleClock
            dropTimelineSec={plan.drop_timeline_sec}
            barDurationSec={plan.bar_duration_sec}
            duration={duration}
          />
        </div>

        <div
          className="qd-transport-group qd-preset-group"
          role="group"
          aria-label="Transition preset"
        >
          {TRANSITION_PRESET_ORDER.map((preset) => (
            <button
              key={preset}
              type="button"
              className="chip"
              aria-pressed={transition.preset === preset}
              title={`${TRANSITION_PRESET_DESCRIPTIONS[preset]} (E cycles)`}
              onClick={() => setTransitionPreset(preset)}
            >
              {TRANSITION_PRESET_LABELS[preset]}
            </button>
          ))}
          <button
            type="button"
            className="chip qd-vocal-duck-btn"
            aria-pressed={transition.vocal_ducking}
            title="Automatically duck the non-bass-owner's Mids by -3.5 dB when both decks have active vocals"
            onClick={() => toggleVocalDucking()}
          >
            Vocal Duck
          </button>
          <button
            type="button"
            className="chip qd-tune-btn"
            aria-expanded={tuneOpen}
            aria-controls="qd-fine-tune"
            title="Toggle Fine-Tune transition parameters (T)"
            onClick={() => setTuneOpen((open) => !open)}
          >
            <SlidersHorizontal size={12} aria-hidden="true" />
            Tune
            {customized && (
              <span
                className="qd-tune-dot"
                aria-label="Customized from preset defaults"
              />
            )}
          </button>
        </div>

        <div className="qd-transport-group">
          <button
            type="button"
            className="chip"
            aria-pressed={stretchMode === "master_tempo"}
            title="Toggle pitch-preserving Master Tempo vs. turntable Repitch (M)"
            onClick={() =>
              setDoubleStretchMode(
                stretchMode === "master_tempo" ? "repitch" : "master_tempo",
              )
            }
          >
            {stretchMode === "master_tempo" ? "Master Tempo" : "Repitch"}
          </button>
          <button
            type="button"
            className="chip"
            aria-pressed={postDropBars === 48}
            title="Switch post-drop audition window between 32 and 48 bars"
            onClick={() => setDoublePostDropBars(postDropBars === 32 ? 48 : 32)}
          >
            {postDropBars}b window
          </button>
        </div>

        <div
          className="qd-transport-group num"
          role="group"
          aria-label="Phrase and kick alignment"
        >
          <span className="qd-nudge-cluster">
            <button
              type="button"
              className="chip"
              title="Shift Deck B earlier by 4 bars (Shift+[)"
              onClick={() => shiftDeckBBars(-4)}
            >
              -4b
            </button>
            <button
              type="button"
              className="chip"
              title="Shift Deck B earlier by 1 bar ([)"
              onClick={() => shiftDeckBBars(-1)}
            >
              -1b
            </button>
            <button
              type="button"
              className="chip qd-readout"
              title="Reset Deck B bar phrase offset to 0"
              onClick={() => resetDeckBBars()}
            >
              {barOffsetB > 0 ? `+${barOffsetB}` : barOffsetB}b
            </button>
            <button
              type="button"
              className="chip"
              title="Shift Deck B later by 1 bar (])"
              onClick={() => shiftDeckBBars(1)}
            >
              +1b
            </button>
            <button
              type="button"
              className="chip"
              title="Shift Deck B later by 4 bars (Shift+])"
              onClick={() => shiftDeckBBars(4)}
            >
              +4b
            </button>
          </span>

          <span className="qd-nudge-cluster">
            <button
              type="button"
              className="chip"
              title="Nudge Deck B 5 ms earlier (, · Shift+, for 1 ms)"
              onClick={() => nudgeDeckB(-5)}
            >
              -5ms
            </button>
            <button
              type="button"
              className="chip qd-readout"
              title={`Auto kick-transient offset: ${plan.auto_micro_offset_ms >= 0 ? "+" : ""}${plan.auto_micro_offset_ms.toFixed(1)} ms. Click to reset.`}
              onClick={() => resetDeckBNudge()}
            >
              {nudgeMs >= 0 ? "+" : ""}
              {nudgeMs.toFixed(1)}ms
              {Math.abs(nudgeMs - plan.auto_micro_offset_ms) > 0.15 && (
                <RotateCcw size={10} aria-hidden="true" />
              )}
            </button>
            <button
              type="button"
              className="chip"
              title="Nudge Deck B 5 ms later (. · Shift+. for 1 ms)"
              onClick={() => nudgeDeckB(5)}
            >
              +5ms
            </button>
          </span>
        </div>
      </div>

      {tuneOpen && (
        <div
          id="qd-fine-tune"
          className="qd-fine-tune"
          role="region"
          aria-label="Transition fine-tune"
        >
          <div className="qd-tune-group" role="group" aria-label="Anchor">
            <span className="qd-tune-label">Anchor</span>
            {ANCHOR_OPTIONS.map((opt) => (
              <button
                key={opt.value}
                type="button"
                className="chip qd-tune-chip"
                aria-pressed={transition.anchor === opt.value}
                onClick={() => patchTransition({ anchor: opt.value })}
              >
                {opt.label}
              </button>
            ))}
          </div>

          <div className="qd-tune-group" role="group" aria-label="Duration">
            <span className="qd-tune-label">Duration</span>
            {DURATION_OPTIONS.map((opt) => (
              <button
                key={opt.label}
                type="button"
                className="chip qd-tune-chip num"
                aria-pressed={
                  Math.abs(transition.duration_bars - opt.value) < 0.01
                }
                onClick={() => patchTransition({ duration_bars: opt.value })}
              >
                {opt.label}
              </button>
            ))}
          </div>

          <div className="qd-tune-group" role="group" aria-label="Curve">
            <span className="qd-tune-label">Curve</span>
            {CURVE_OPTIONS.map((opt) => (
              <button
                key={opt.value}
                type="button"
                className="chip qd-tune-chip"
                aria-pressed={transition.curve === opt.value}
                onClick={() => patchTransition({ curve: opt.value })}
              >
                {opt.label}
              </button>
            ))}
          </div>

          <div className="qd-tune-group" role="group" aria-label="Filter">
            <span className="qd-tune-label">Filter</span>
            <label className="qd-slider-field">
              <span>Sweep</span>
              <input
                type="range"
                aria-label="Filter sweep"
                min={0}
                max={1}
                step={0.01}
                value={transition.filter_sweep}
                onChange={(e) =>
                  patchTransition({ filter_sweep: Number(e.target.value) })
                }
              />
              <span className="qd-slider-val num">
                {Math.round(transition.filter_sweep * 100)}%
              </span>
            </label>
            <label className="qd-slider-field">
              <span>Res</span>
              <input
                type="range"
                aria-label="Filter resonance"
                min={0}
                max={1}
                step={0.01}
                value={transition.filter_resonance}
                onChange={(e) =>
                  patchTransition({
                    filter_resonance: Number(e.target.value),
                  })
                }
              />
              <span className="qd-slider-val num">
                {Math.round(transition.filter_resonance * 100)}%
              </span>
            </label>
          </div>

          <div className="qd-tune-group" role="group" aria-label="Echo">
            <span className="qd-tune-label">Echo</span>
            <select
              aria-label="Echo division"
              className="qd-select qd-tune-select num"
              value={transition.echo_division}
              onChange={(e) =>
                patchTransition({
                  echo_division: e.target.value as EchoDivision,
                })
              }
            >
              {ECHO_DIVISION_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </select>
            <label className="qd-slider-field">
              <span>Wet</span>
              <input
                type="range"
                aria-label="Echo wet"
                min={0}
                max={1}
                step={0.01}
                value={transition.echo_wet}
                onChange={(e) =>
                  patchTransition({ echo_wet: Number(e.target.value) })
                }
              />
              <span className="qd-slider-val num">
                {Math.round(transition.echo_wet * 100)}%
              </span>
            </label>
            <label className="qd-slider-field">
              <span>Fb</span>
              <input
                type="range"
                aria-label="Echo feedback"
                min={0}
                max={0.85}
                step={0.01}
                value={transition.echo_feedback}
                onChange={(e) =>
                  patchTransition({ echo_feedback: Number(e.target.value) })
                }
              />
              <span className="qd-slider-val num">
                {Math.round(transition.echo_feedback * 100)}%
              </span>
            </label>
          </div>

          <div className="qd-tune-group" role="group" aria-label="Reverb">
            <span className="qd-tune-label">Reverb</span>
            <label className="qd-slider-field">
              <span>Wet</span>
              <input
                type="range"
                aria-label="Reverb wet"
                min={0}
                max={1}
                step={0.01}
                value={transition.reverb_wet}
                onChange={(e) =>
                  patchTransition({ reverb_wet: Number(e.target.value) })
                }
              />
              <span className="qd-slider-val num">
                {Math.round(transition.reverb_wet * 100)}%
              </span>
            </label>
            <label className="qd-slider-field">
              <span>Decay</span>
              <input
                type="range"
                aria-label="Reverb decay"
                min={0.2}
                max={0.92}
                step={0.01}
                value={transition.reverb_decay}
                onChange={(e) =>
                  patchTransition({ reverb_decay: Number(e.target.value) })
                }
              />
              <span className="qd-slider-val num">
                {Math.round(transition.reverb_decay * 100)}%
              </span>
            </label>
          </div>

          <button
            type="button"
            className="btn btn-small qd-tune-reset"
            title="Restore active preset defaults"
            disabled={!customized}
            onClick={() => resetTransitionToPreset()}
          >
            <RotateCcw size={12} aria-hidden="true" /> Reset
          </button>
        </div>
      )}
    </>
  );

  return (
    <div className="view qd-view">
      <header className="view-header qd-header">
        <h1 className="view-title">
          <QuickDoubleIcon size={16} aria-hidden="true" /> Quick Double
        </h1>
        <InfoButton topic="quickDouble" />
        {!phone && pairSummary}
      </header>

      {error && (
        <p className="error qd-banner" role="alert">
          {error}
        </p>
      )}

      {!plan && !loading && (
        <section className="qd-candidates" aria-label="Choose Deck A">
          <div className="filter-bar qd-candidate-bar">
            <span className="qd-cand-heading">
              Pick a track for <strong>Deck A</strong>
              <span className="dim small">
                {phone
                  ? " · Tap one to pair it with its best match"
                  : " · Click one to pair it with its best match, or drag one or two tracks here from a list"}
              </span>
            </span>
            <label className="search qd-cand-search">
              <Search size={13} aria-hidden="true" />
              <input
                ref={searchRef}
                type="search"
                aria-label="Search library for Deck A"
                placeholder="Search tracks"
                value={pickerQuery}
                onChange={(e) => setPickerQuery(e.target.value)}
              />
            </label>
            <span className="dim small num">
              {pickerTracks.length.toLocaleString()}{" "}
              {pickerTracks.length === 1 ? "track" : "tracks"}
            </span>
          </div>
          <div className="qd-cand-row pick qd-cand-head" aria-hidden="true">
            <span>Title</span>
            <span>Artist</span>
            <span className="qd-cand-bpm">BPM</span>
            <span>Key</span>
          </div>
          <div
            className="qd-candidate-list"
            role="listbox"
            aria-label="Library tracks for Deck A"
          >
            {pickerTracks.slice(0, candidateLimit).map((t) => (
              <div
                key={t.id}
                role="option"
                tabIndex={0}
                aria-selected={false}
                className="qd-cand-row pick"
                onClick={() => openTracksInQuickDouble([t.id], true)}
                onKeyDown={(event) => {
                  if (event.key === "Enter" || event.key === " ") {
                    event.preventDefault();
                    event.stopPropagation();
                    openTracksInQuickDouble([t.id], true);
                  }
                }}
              >
                <span className="qd-cand-title truncate">{trackTitle(t)}</span>
                <span className="qd-cand-artist dim truncate">
                  {t.tags.artist ?? ""}
                </span>
                <span className="qd-cand-bpm num">
                  {formatBpm(t.key_bpm.bpm)}
                </span>
                <span className="qd-cand-key dim">
                  {t.key_bpm.key?.camelot ?? "—"}
                </span>
              </div>
            ))}
            {pickerTracks.length > candidateLimit && (
              <button
                type="button"
                className="btn btn-small qd-show-more"
                onClick={() => setCandidateLimit((n) => n + 150)}
              >
                Show more (
                {(pickerTracks.length - candidateLimit).toLocaleString()}{" "}
                remaining)
              </button>
            )}
            {pickerTracks.length === 0 && (
              <p className="empty small">
                No playable tracks match your search.
              </p>
            )}
          </div>
        </section>
      )}

      {loading && !plan && (
        <div className="qd-empty" role="status">
          <StrobeLoader size={28} className="qd-loading-strobe" />
          <p className="dim">
            Aligning drops, time-stretching Deck B, and locking kick transients…
          </p>
        </div>
      )}

      {plan && !phone && controls}

      {trackA && (
        <section
          className="qd-candidates"
          aria-label="Compatible Deck B candidates"
        >
          <div className="filter-bar qd-candidate-bar">
            <span className="qd-cand-heading">
              Matches for <strong>{trackTitle(trackA)}</strong>
              <span className="dim small"> · Drag onto A or B</span>
            </span>
            <label className="search qd-cand-search">
              <Search size={13} aria-hidden="true" />
              <input
                ref={searchRef}
                type="search"
                aria-label="Filter Deck B candidates"
                placeholder="Filter candidates"
                value={filters.query}
                onChange={(e) => setCandidateFilters({ query: e.target.value })}
              />
            </label>
            <button
              type="button"
              className="chip"
              aria-pressed={filters.harmonicOnly}
              onClick={() =>
                setCandidateFilters({ harmonicOnly: !filters.harmonicOnly })
              }
            >
              Harmonic only
            </button>
            <button
              type="button"
              className="chip"
              aria-pressed={filters.withinSixPct}
              disabled={effectiveBpmA === null}
              title={
                effectiveBpmA === null
                  ? "Deck A BPM is unknown"
                  : "Hide tracks more than ±6% away from Deck A's BPM (list is already sorted by best BPM & key match first)"
              }
              onClick={() =>
                setCandidateFilters({ withinSixPct: !filters.withinSixPct })
              }
            >
              Within ±6% BPM
            </button>
            <select
              className="qd-select qd-vibe-scope"
              aria-label="Deck B vibe scope"
              value={
                vibeScope?.kind === "branch"
                  ? vibeScope.vibeId
                  : (vibeScope?.kind ?? "all")
              }
              onChange={(event) => {
                const value = event.currentTarget.value;
                setCandidateFilters({
                  vibeScope:
                    value === "all"
                      ? null
                      : value === "shared"
                        ? { kind: "shared" }
                        : {
                            kind: "branch",
                            vibeId: Number(value),
                            includeDescendants: true,
                          },
                });
              }}
            >
              <option value="all">All tracks</option>
              <option value="shared">Shares a vibe with Deck A</option>
              {vibeScope?.kind === "branch" && !selectedVibe && (
                <option value={vibeScope.vibeId} disabled>
                  Choose another vibe
                </option>
              )}
              <optgroup label="Within a vibe">
                {vibeOptions.map(({ id, path }) => (
                  <option value={id} key={id}>
                    {path}
                  </option>
                ))}
              </optgroup>
            </select>
            {vibeScope?.kind === "branch" && selectedVibe && (
              <button
                type="button"
                className="chip"
                aria-pressed={vibeScope.includeDescendants}
                onClick={() =>
                  setCandidateFilters({
                    vibeScope: {
                      ...vibeScope,
                      includeDescendants: !vibeScope.includeDescendants,
                    },
                  })
                }
              >
                Include sub-vibes
              </button>
            )}
            <span
              className="dim small num"
              title="Sorted by best BPM and key match first"
            >
              {candidates.length > candidateLimit
                ? `Showing ${candidateLimit.toLocaleString()} of ${candidates.length.toLocaleString()}`
                : `${candidates.length.toLocaleString()} ${candidates.length === 1 ? "candidate" : "candidates"}`}
            </span>
            <div className="qd-step-buttons">
              <button
                type="button"
                className="btn btn-small"
                title="Previous candidate (K)"
                onClick={() => stepCandidateB(-1)}
                disabled={candidates.length === 0 || loading}
              >
                <ChevronUp size={13} aria-hidden="true" /> Prev
              </button>
              <button
                type="button"
                className="btn btn-small"
                title="Next candidate (J)"
                onClick={() => stepCandidateB(1)}
                disabled={candidates.length === 0 || loading}
              >
                <ChevronDown size={13} aria-hidden="true" /> Next
              </button>
            </div>
          </div>

          <div className="qd-cand-row qd-cand-head" aria-hidden="true">
            <span>Match</span>
            <span>Title</span>
            <span>Artist</span>
            <span className="qd-cand-bpm">BPM</span>
            <span className="qd-cand-stretch">Stretch</span>
            <span className="qd-cand-key">Key</span>
            <span className="qd-cand-intro">Intro</span>
            <span>Load</span>
          </div>
          <div
            className="qd-candidate-list"
            role="listbox"
            aria-label="Candidates"
          >
            {candidates.slice(0, candidateLimit).map((cand) => {
              const selected = cand.track.id === trackBId;
              const loadIntoDeckB = () => {
                if (trackAId !== null) {
                  void loadDoublePair(trackAId, cand.track.id, {
                    anchorBId: null,
                    barOffsetB: 0,
                    nudgeMs: null,
                    autoplay: true,
                  });
                }
              };
              return (
                <div
                  key={cand.track.id}
                  role="option"
                  tabIndex={0}
                  draggable
                  aria-selected={selected}
                  className={`qd-cand-row${selected ? " selected" : ""}`}
                  onClick={loadIntoDeckB}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" || event.key === " ") {
                      event.preventDefault();
                      event.stopPropagation();
                      loadIntoDeckB();
                    }
                  }}
                  onDragStart={(event) => {
                    const dragged = [cand.track.id];
                    event.dataTransfer.setData(
                      TRACK_DRAG_TYPE,
                      JSON.stringify(dragged),
                    );
                    event.dataTransfer.setData(
                      "text/plain",
                      trackTitle(cand.track),
                    );
                    event.dataTransfer.effectAllowed = "copy";
                    startTrackDrag(dragged, event.clientX, event.clientY);
                  }}
                  onDragEnd={endTrackDrag}
                  onContextMenu={(event) => {
                    event.preventDefault();
                    event.stopPropagation();
                    openContextMenu(event.clientX, event.clientY, [
                      {
                        label: "Load as Deck A",
                        onSelect: () =>
                          replaceQuickDoubleDeck("a", cand.track.id),
                      },
                      {
                        label: "Load as Deck B",
                        onSelect: () =>
                          replaceQuickDoubleDeck("b", cand.track.id),
                      },
                      { type: "separator" },
                      {
                        label: "Play in Player",
                        onSelect: () => playTrack(cand.track.id),
                      },
                      {
                        label: "Play Next",
                        onSelect: () => queueTracks([cand.track.id], "next"),
                      },
                      {
                        label: "Add to Queue",
                        onSelect: () => queueTracks([cand.track.id], "last"),
                      },
                      {
                        label: "Inspect Track",
                        onSelect: () => openTrackInspect(cand.track.id),
                      },
                    ]);
                  }}
                >
                  <span
                    className={`qd-cand-score num ${
                      cand.score >= 75
                        ? "ok"
                        : cand.score >= 50
                          ? "warn"
                          : "dim"
                    }`}
                  >
                    {cand.score}
                  </span>
                  <span className="qd-cand-title truncate">
                    {trackTitle(cand.track)}
                  </span>
                  <span className="qd-cand-artist dim truncate">
                    {cand.track.tags.artist ?? ""}
                  </span>
                  <span className="qd-cand-bpm num">
                    {formatBpm(cand.bpm)}
                    {cand.octaveFactor !== 1 && (
                      <span className="dim"> ×{cand.octaveFactor}</span>
                    )}
                  </span>
                  <span
                    className={`qd-cand-stretch num${
                      cand.stretchWarning ? " warn-text" : " dim"
                    }`}
                  >
                    {formatStretchPct(cand.stretchPct)}
                  </span>
                  <span
                    className={`qd-cand-key ${
                      cand.harmonic === true
                        ? "ok-text"
                        : cand.harmonic === false
                          ? "danger-text"
                          : "dim"
                    }`}
                  >
                    {cand.camelot ?? "—"} · {cand.harmonicLabel}
                  </span>
                  <span className="qd-cand-intro dim num">
                    {cand.instrumental
                      ? "Inst"
                      : cand.introBars !== null
                        ? `${cand.introBars}b intro`
                        : ""}
                  </span>
                  <span
                    className="qd-cand-deck-btns"
                    onClick={(event) => event.stopPropagation()}
                  >
                    <button
                      type="button"
                      className="qd-cand-deck-btn deck-a"
                      title={`Load ${trackTitle(cand.track)} as Deck A`}
                      aria-label={`Load ${trackTitle(cand.track)} as Deck A`}
                      onClick={() => replaceQuickDoubleDeck("a", cand.track.id)}
                    >
                      A
                    </button>
                    <button
                      type="button"
                      className="qd-cand-deck-btn deck-b"
                      title={`Load ${trackTitle(cand.track)} as Deck B`}
                      aria-label={`Load ${trackTitle(cand.track)} as Deck B`}
                      onClick={() => replaceQuickDoubleDeck("b", cand.track.id)}
                    >
                      B
                    </button>
                  </span>
                </div>
              );
            })}
            {candidates.length > candidateLimit && (
              <button
                type="button"
                className="btn btn-small qd-show-more"
                onClick={() => setCandidateLimit((n) => n + 150)}
              >
                Show more (
                {(candidates.length - candidateLimit).toLocaleString()}{" "}
                remaining)
              </button>
            )}
            {candidates.length === 0 && (
              <p className="empty small">
                {vibeScope?.kind === "shared" && trackA.vibes.length === 0
                  ? "Deck A has no vibes. Choose All tracks to widen the search."
                  : vibeScope?.kind === "branch" && !selectedVibe
                    ? "This vibe was deleted. Choose another vibe or All tracks."
                    : "No compatible tracks match these filters."}
              </p>
            )}
          </div>
        </section>
      )}

      {plan && phone && (
        <section
          className={`qd-sheet${sheetOpen ? " open" : ""}`}
          aria-label="Quick Double controls sheet"
        >
          <div className="qd-sheet-bar">
            <button
              type="button"
              className="btn btn-primary qd-sheet-play"
              aria-label={playing ? "Pause Quick Double" : "Play Quick Double"}
              onClick={() => toggleDoublePlay()}
            >
              {playing ? (
                <Pause size={16} aria-hidden="true" />
              ) : (
                <Play size={16} aria-hidden="true" />
              )}
            </button>
            <button
              type="button"
              className="qd-sheet-toggle"
              aria-expanded={sheetOpen}
              aria-controls="qd-sheet-body"
              title={sheetOpen ? "Hide the controls" : "Show the controls"}
              onClick={() => setDoubleSheetOpen(!sheetOpen)}
            >
              <span className="qd-sheet-titles truncate">
                {trackA ? trackTitle(trackA) : "Deck A"}
                <span className="dim"> × </span>
                {trackB ? trackTitle(trackB) : "Deck B"}
              </span>
              <span className="qd-sheet-facts dim small num truncate">
                {comp && `Match ${comp.score} · `}
                {comp && `${formatStretchPct(comp.stretch_pct)} · `}
                {stretchMode === "master_tempo" ? "Master Tempo" : "Repitch"}
                {" · "}
                {TRANSITION_PRESET_LABELS[transition.preset]}
              </span>
              {sheetOpen ? (
                <ChevronDown size={18} aria-hidden="true" className="dim" />
              ) : (
                <ChevronUp size={18} aria-hidden="true" className="dim" />
              )}
            </button>
          </div>
          <div id="qd-sheet-body" className="qd-sheet-body" hidden={!sheetOpen}>
            <div className="qd-sheet-summary">{pairSummary}</div>
            {controls}
          </div>
        </section>
      )}
    </div>
  );
}
