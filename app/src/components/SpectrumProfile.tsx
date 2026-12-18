import { useEffect, useRef } from "react";
import { frequencyFraction } from "../lib/frequency";
import { fractionToHz } from "../lib/inspectViewport";
import { LEVEL_BOTTOM_DB, LEVEL_TOP_DB } from "../lib/spectrogramAxes";
import type { TrackForensics } from "../lib/types";
import { canvasSize, clamp } from "../lib/waveform";
import { useElementSize } from "./Inspector";
import { StrobeLoader } from "./StrobeLoader";
import { cssVar } from "../lib/cssVar";
import { useTheme } from "../store/theme";

const DEFAULT_PROFILE_WIDTH = 96;

/** Samples an evenly spaced 0..Nyquist dB curve at `hz` with linear interpolation. */
function sampleDb(
  curve: readonly number[],
  hz: number,
  nyquist: number,
): number {
  if (curve.length === 0 || nyquist <= 0) return LEVEL_BOTTOM_DB;
  const pos = clamp(hz / nyquist, 0, 1) * (curve.length - 1);
  const lo = Math.floor(pos);
  const hi = Math.min(curve.length - 1, lo + 1);
  const frac = pos - lo;
  return curve[lo] + (curve[hi] - curve[lo]) * frac;
}

function dbToX(db: number, width: number): number {
  const norm = clamp(
    (db - LEVEL_BOTTOM_DB) / (LEVEL_TOP_DB - LEVEL_BOTTOM_DB),
    0,
    1,
  );
  return norm * width;
}

/**
 * Slim vertical Mean + 99th-percentile Peak-Hold spectrum profile docked beside
 * the spectrogram and locked 1:1 to its vertical frequency zoom window.
 */
export function SpectrumProfile({
  forensics,
  loading,
  sampleRate,
  log,
  freqStart,
  freqEnd,
  height,
  hoverY,
  showEvidence,
  showExpectedLine,
}: {
  forensics: TrackForensics | undefined;
  loading: boolean;
  sampleRate: number;
  log: boolean;
  freqStart: number;
  freqEnd: number;
  height: number;
  hoverY: number | null;
  showEvidence: boolean;
  showExpectedLine: boolean;
}) {
  const [boxRef, boxSize] = useElementSize();
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const freqSpan = Math.max(1e-6, freqEnd - freqStart);
  const profileWidth =
    boxSize.width > 0 ? Math.round(boxSize.width) : DEFAULT_PROFILE_WIDTH;

  const theme = useTheme((s) => s.theme);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || height <= 0 || profileWidth <= 0) return;
    const ink = cssVar("--ink-rgb", "248, 250, 252");
    const ratio = window.devicePixelRatio || 1;
    const backing = canvasSize(profileWidth, height, ratio);
    if (canvas.width !== backing.width) canvas.width = backing.width;
    if (canvas.height !== backing.height) canvas.height = backing.height;

    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.clearRect(0, 0, profileWidth, height);

    const w = profileWidth;
    const h = height;

    // Subtle dB vertical grid at -90, -60, -30 dB.
    ctx.fillStyle = "rgba(148, 163, 184, 0.14)";
    for (const db of [-90, -60, -30]) {
      ctx.fillRect(Math.round(dbToX(db, w)), 0, 1, h);
    }

    if (!forensics || forensics.mean_db.length === 0) return;
    const nyquist = forensics.nyquist_hz;
    const hzToY = (hz: number): number | null => {
      const f = frequencyFraction(hz, sampleRate, log);
      const local = (f - freqStart) / freqSpan;
      if (local < 0 || local > 1) return null;
      return (1 - local) * h;
    };

    // Draw horizontal evidence markers aligned with the spectrogram overlays.
    if (showEvidence) {
      if (showExpectedLine && forensics.expected_cutoff_hz !== null) {
        const ey = hzToY(forensics.expected_cutoff_hz);
        if (ey !== null) {
          ctx.fillStyle = "rgba(148, 163, 184, 0.45)";
          ctx.fillRect(0, Math.round(ey), w, 1);
        }
      }
      if (forensics.wall) {
        const cy = hzToY(forensics.wall.cutoff_hz);
        if (cy !== null) {
          ctx.fillStyle = "rgba(248, 113, 113, 0.85)";
          ctx.fillRect(0, Math.round(cy), w, 1);
        }
      }
      if (forensics.opus_edge) {
        const oy = hzToY(forensics.opus_edge.edge_hz);
        if (oy !== null) {
          ctx.fillStyle = "rgba(167, 139, 250, 0.85)";
          ctx.fillRect(0, Math.round(oy), w, 1);
        }
      }
    }

    const steps = Math.max(32, Math.floor(h / 2));

    // Smoothed Mean dB filled area + contour.
    ctx.beginPath();
    ctx.moveTo(0, h);
    for (let i = 0; i <= steps; i += 1) {
      const localY = i / steps; // 0 = bottom, 1 = top
      const hz = fractionToHz(freqStart + localY * freqSpan, sampleRate, log);
      const x = dbToX(sampleDb(forensics.mean_db, hz, nyquist), w);
      const y = (1 - localY) * h;
      ctx.lineTo(x, y);
    }
    ctx.lineTo(0, 0);
    ctx.closePath();
    ctx.fillStyle = "rgba(56, 189, 248, 0.18)";
    ctx.fill();

    ctx.beginPath();
    for (let i = 0; i <= steps; i += 1) {
      const localY = i / steps;
      const hz = fractionToHz(freqStart + localY * freqSpan, sampleRate, log);
      const x = dbToX(sampleDb(forensics.mean_db, hz, nyquist), w);
      const y = (1 - localY) * h;
      if (i === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    }
    ctx.strokeStyle = "#38bdf8";
    ctx.lineWidth = 1.5;
    ctx.stroke();

    // 99th-percentile Peak-Hold dB contour.
    if (forensics.hold_db.length > 0) {
      ctx.beginPath();
      for (let i = 0; i <= steps; i += 1) {
        const localY = i / steps;
        const hz = fractionToHz(freqStart + localY * freqSpan, sampleRate, log);
        const x = dbToX(sampleDb(forensics.hold_db, hz, nyquist), w);
        const y = (1 - localY) * h;
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      }
      ctx.strokeStyle = "#f472b6";
      ctx.lineWidth = 1.4;
      ctx.stroke();
    }

    // Synced hover hairline + dots.
    if (hoverY !== null) {
      const y = (1 - hoverY) * h;
      ctx.fillStyle = `rgba(${ink}, 0.42)`;
      ctx.fillRect(0, Math.round(y), w, 1);
      const hz = fractionToHz(freqStart + hoverY * freqSpan, sampleRate, log);
      const mx = dbToX(sampleDb(forensics.mean_db, hz, nyquist), w);
      const hx = dbToX(sampleDb(forensics.hold_db, hz, nyquist), w);
      ctx.fillStyle = "#38bdf8";
      ctx.beginPath();
      ctx.arc(mx, y, 2.5, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = "#f472b6";
      ctx.beginPath();
      ctx.arc(hx, y, 2.5, 0, Math.PI * 2);
      ctx.fill();
    }
  }, [
    forensics,
    sampleRate,
    log,
    freqStart,
    freqEnd,
    freqSpan,
    height,
    profileWidth,
    hoverY,
    showEvidence,
    showExpectedLine,
    theme,
  ]);

  const hoverReadout =
    hoverY !== null && forensics && forensics.mean_db.length > 0
      ? (() => {
          const hz = fractionToHz(
            freqStart + hoverY * freqSpan,
            sampleRate,
            log,
          );
          const mean = sampleDb(forensics.mean_db, hz, forensics.nyquist_hz);
          const hold = sampleDb(forensics.hold_db, hz, forensics.nyquist_hz);
          return `${Math.round(mean)} / ${Math.round(hold)} dB`;
        })()
      : null;

  return (
    <div
      ref={boxRef}
      className="spectrum-profile"
      role="img"
      aria-label="Mean and peak-hold spectrum profile"
      style={{ height }}
    >
      <canvas ref={canvasRef} aria-hidden="true" />
      <div className="spectrum-profile-legend" aria-hidden="true">
        <span>
          <i className="profile-dot mean" />
          Mean
        </span>
        <span>
          <i className="profile-dot peak" />
          Peak
        </span>
      </div>
      {loading && !forensics && (
        <span className="spectrum-profile-loading dim small">
          <StrobeLoader size={12} />
          Measuring…
        </span>
      )}
      {hoverReadout && (
        <span className="spectrum-profile-readout num" aria-hidden="true">
          {hoverReadout}
        </span>
      )}
      <div className="spectrum-profile-axis num" aria-hidden="true">
        <span>-120</span>
        <span>-60</span>
        <span>0 dB</span>
      </div>
    </div>
  );
}
