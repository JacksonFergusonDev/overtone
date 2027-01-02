import type { HeldControl } from "../../bindings/HeldControl";
import { INSTRUMENTS } from "../../lib/arrangement";
import { cssVar } from "../../lib/cssVar";
import {
  bassStripAlpha,
  echoDivisionBarFraction,
  evaluateTransition,
  formatTransitionDuration,
  holdControls,
  timelineToTrackSec,
  TRANSITION_PRESET_LABELS,
  transitionWindowBars,
} from "../../lib/quickDouble";
import type {
  DeckSide,
  DoubleDeckSummary,
  DoublePlan,
  DoubleTransitionConfig,
  MusicMap,
  TimeRange,
  WaveformPeaks,
} from "../../lib/types";
import { SECTION_COLORS_CSS } from "../../lib/visualizer/beatState";
import { curveLevel } from "../../lib/visualizer/musicMap";
import { timeToX } from "../../lib/waveform";
import { LANE_COLORS } from "../Waveform";

export const COL_W = 2;
export const COL_GAP = 1;
export const SECTION_STRIP_H = 3;
export const LANE_H = 2;
export const LANE_GAP = 1;
export const LANES_TOTAL_H =
  INSTRUMENTS.length * LANE_H + (INSTRUMENTS.length - 1) * LANE_GAP;

/** Samples peak `[min, max]` from `WaveformPeaks` at `trackSec`. */
export function samplePeakAt(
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

export function drawDeckLayer(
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

/**
 * Marks where a platter or loop move pulls the deck off the timeline: an amber
 * band, with the platter speed drawn across it (full height is normal speed,
 * the bottom is 4x in reverse) or a tick at each jump back in a loop.
 */
function drawDeckMoves(
  ctx: CanvasRenderingContext2D,
  xs: readonly number[],
  speeds: readonly number[],
  loops: readonly number[],
  offsets: readonly number[],
  top: number,
  waveH: number,
): void {
  const moving = (i: number) => speeds[i] !== 1 || loops[i] > 0;
  const speedY = (speed: number) => top + ((1 - speed) / 5) * waveH;
  for (let i = 0; i + 1 < xs.length; i += 1) {
    if (!moving(i)) continue;
    ctx.fillStyle = "rgba(251, 191, 36, 0.2)";
    ctx.fillRect(xs[i], top, xs[i + 1] - xs[i], waveH);
    ctx.fillStyle = "rgba(251, 191, 36, 0.9)";
    if (loops[i] > 0) {
      if (i === 0 || offsets[i] !== offsets[i - 1]) {
        ctx.fillRect(xs[i], top, 1, waveH * 0.4);
      }
    } else {
      const y0 = speedY(speeds[i]);
      const y1 = speedY(moving(i + 1) ? speeds[i + 1] : speeds[i]);
      ctx.fillRect(
        xs[i],
        Math.min(y0, y1),
        xs[i + 1] - xs[i],
        Math.max(1.5, Math.abs(y1 - y0)),
      );
    }
  }
}

export function drawTransitionOverlay(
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
  held: readonly HeldControl[] = [],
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
  const deckColor =
    side === "a"
      ? cssVar("--accent", "#f472b6")
      : cssVar("--deck-b", "#38bdf8");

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
  const speeds: number[] = [];
  const loops: number[] = [];
  const offsets: number[] = [];
  let peakEcho = 0;
  let lastEchoBar = endBar;
  let peakReverb = 0;
  let lastReverbBar = endBar;

  for (let i = 0; i < sampleCount; i += 1) {
    const x = i === sampleCount - 1 ? cssWidth : Math.min(cssWidth, i * stepPx);
    const tTimeline = (x / cssWidth) * totalSec;
    const barRel = (tTimeline - plan.drop_timeline_sec) / barSec;
    const evalState = holdControls(
      evaluateTransition(transition, barRel, barSec, bassOwner, solo)[side],
      side,
      barRel,
      held,
    );
    xs.push(x);
    faders.push(evalState.fader);
    lows.push(evalState.low);
    filters.push(evalState.filter);
    const playing = evalState.fader > 0.01;
    speeds.push(playing ? evalState.platterSpeed : 1);
    loops.push(playing ? evalState.loopBars : 0);
    offsets.push(evalState.sourceOffsetBars);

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

  drawDeckMoves(ctx, xs, speeds, loops, offsets, top, waveH);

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

  // 6. Dynamic 3 px bass-ownership strip along the bottom edge.
  ctx.fillStyle = deckColor;
  let runStart = xs[0];
  let runAlpha = 0;
  for (let i = 0; i < xs.length; i += 1) {
    const alpha = bassStripAlpha(transition.preset, lows[i]);
    if (alpha === runAlpha) continue;
    if (runAlpha > 0) {
      ctx.globalAlpha = runAlpha;
      ctx.fillRect(runStart, waveBottom - 3, Math.max(1, xs[i] - runStart), 3);
    }
    runStart = xs[i];
    runAlpha = alpha;
  }
  if (runAlpha > 0) {
    ctx.globalAlpha = runAlpha;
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
    const pillText = `${formatTransitionDuration(endBar - startBar)} ${TRANSITION_PRESET_LABELS[transition.preset]}`;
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
