import { useEffect, useMemo, useRef, useState } from "react";
import {
  barAt,
  describeMoment,
  drumBreaks,
  INSTRUMENTS,
  kindName,
} from "../lib/arrangement";
import { cssVar } from "../lib/cssVar";
import { formatClock } from "../lib/format";
import {
  formatPreciseTime,
  isTimeZoomed,
  setTimeWindow,
  slicePeaksForViewport,
  zoomViewport,
  type InspectViewport,
} from "../lib/inspectViewport";
import type { Instrument, Track } from "../lib/types";
import { SECTION_COLORS_CSS } from "../lib/visualizer/beatState";
import { canvasSize, clamp } from "../lib/waveform";
import { useLibrary } from "../store/library";
import { useMusicMap } from "../store/musicMaps";
import {
  playbackClock,
  playingTrackId,
  playTrackAt,
  seek,
  usePlayer,
} from "../store/player";
import { useTheme } from "../store/theme";
import { OverviewMinimap } from "./scrubber/OverviewMinimap";
import {
  BAR,
  barsInRange,
  drawExpandedWaveCanvas,
  drawInstrumentLanesCanvas,
  GAP,
  LANES_TOTAL_H,
  loudnessLufsAt,
} from "./scrubber/scrubberDraw";
import { LANE_COLORS } from "./Waveform";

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

    const colors = {
      played: cssVar("--wave-played", "#f472b6"),
      rest: cssVar("--wave", "#475569"),
      playhead: cssVar("--text", "#e5e7eb"),
      ink: cssVar("--ink-rgb", "248, 250, 252"),
      monoFont: cssVar("--mono", "ui-monospace, monospace"),
    };

    const render = () => {
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      drawExpandedWaveCanvas(ctx, {
        width: waveSize.width,
        height: waveSize.height,
        ratio,
        duration,
        startSec,
        endSec,
        spanSec,
        visibleColumns,
        map,
        layers,
        leadingSilenceMs,
        hoverSec,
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

    const colors = {
      playhead: cssVar("--text", "#e5e7eb"),
      ink: cssVar("--ink-rgb", "248, 250, 252"),
    };

    const render = () => {
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      drawInstrumentLanesCanvas(ctx, {
        width: waveSize.width,
        ratio,
        duration,
        startSec,
        endSec,
        spanSec,
        map,
        breaks,
        showBeats: layers.beats,
        hoverSec,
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
