import { useEffect, useMemo, useRef, useState, type PointerEvent } from "react";
import { errorMessage, imageSrc } from "../lib/backend";
import { isFlaggedVerdict } from "../lib/filter";
import { formatClock, formatHz, trackTitle } from "../lib/format";
import { frequencyFraction, nyquist } from "../lib/frequency";
import {
  formatPreciseTime,
  fractionToHz,
  FULL_VIEWPORT,
  isViewportZoomed,
  panViewport,
  visibleFrequencyTicks,
  visibleTimeTicks,
  zoomViewport,
  type InspectViewport,
} from "../lib/inspectViewport";
import type { SpectrogramImage, Track, TrackForensics } from "../lib/types";
import { clamp } from "../lib/waveform";
import { loadSpectrogram, spectrogramKey, useLibrary } from "../store/library";
import {
  playbackClock,
  playingTrackId,
  playTrackAt,
  usePlayer,
} from "../store/player";
import { LevelScale, useElementSize } from "./Inspector";
import { SpectrumProfile } from "./SpectrumProfile";

const CUTOFF_LABEL_ROOM_PX = 22;
const REFERENCE_GUIDES_HZ = [16_000, 18_000, 20_000];
const DRAG_THRESHOLD_PX = 4;

/** Projects a frequency band `[loHz, hiHz]` into clamped `[bottomPct, heightPct]`, or null if off-screen. */
function projectFreqBand(
  loHz: number,
  hiHz: number,
  sampleRate: number,
  log: boolean,
  freqStart: number,
  freqSpan: number,
): { bottomPct: number; heightPct: number } | null {
  if (!(hiHz > loHz)) return null;
  const fLo = frequencyFraction(loHz, sampleRate, log);
  const fHi = frequencyFraction(hiHz, sampleRate, log);
  const localLo = (fLo - freqStart) / freqSpan;
  const localHi = (fHi - freqStart) / freqSpan;
  if (localHi <= 0 || localLo >= 1) return null;
  const clampedLo = Math.max(0, localLo);
  const clampedHi = Math.min(1, localHi);
  return {
    bottomPct: clampedLo * 100,
    heightPct: Math.max(0.5, (clampedHi - clampedLo) * 100),
  };
}

/** Projects a time span `[a, b]` seconds into clamped `[leftPct, widthPct]`, or null if off-screen. */
function projectTimeSpan(
  a: number,
  b: number,
  startSec: number,
  endSec: number,
  spanSec: number,
): { leftPct: number; widthPct: number } | null {
  if (b <= startSec || a >= endSec || !(spanSec > 0)) return null;
  const lo = Math.max(a, startSec);
  const hi = Math.min(b, endSec);
  return {
    leftPct: ((lo - startSec) / spanSec) * 100,
    widthPct: Math.max(0.4, ((hi - lo) / spanSec) * 100),
  };
}

/**
 * Large pan-and-zoom spectrogram with live-updating frequency and time axes,
 * optional forensic evidence overlays, aligned Mean + Peak-Hold spectrum
 * profile, synced playhead, click-to-seek, and crosshair frequency/time readout.
 */
export interface ExternalSpectrogramSource {
  key: string;
  title: string;
  image: SpectrogramImage | undefined;
  load: () => Promise<unknown>;
  isCurrent: boolean;
  onSeek: (sec: number) => void;
}

export function InteractiveSpectrogram({
  track,
  log,
  viewport,
  onViewportChange,
  showCutoff,
  showGuides,
  showEvidence,
  showProfile,
  forensics,
  forensicsLoading,
  hoverSec,
  onHoverSec,
  external,
}: {
  track: Track;
  log: boolean;
  viewport: InspectViewport;
  onViewportChange: (next: InspectViewport) => void;
  showCutoff: boolean;
  showGuides: boolean;
  showEvidence: boolean;
  showProfile: boolean;
  forensics: TrackForensics | undefined;
  forensicsLoading: boolean;
  hoverSec: number | null;
  onHoverSec: (sec: number | null) => void;
  external?: ExternalSpectrogramSource;
}) {
  const key = external?.key ?? spectrogramKey(track.id, log);
  const libraryImage = useLibrary((s) => s.spectrograms.get(key));
  const image = external ? external.image : libraryImage;
  const [failed, setFailed] = useState<{ key: string; message: string } | null>(
    null,
  );
  const [frameRef, frame] = useElementSize();
  const frameElRef = useRef<HTMLDivElement | null>(null);
  const playheadRef = useRef<HTMLDivElement | null>(null);
  const [hoverY, setHoverY] = useState<number | null>(null);
  const [dragging, setDragging] = useState(false);

  const currentId = usePlayer(playingTrackId);
  const playing = usePlayer((s) => s.playing);
  const playerPos = usePlayer((s) => s.position);
  const playerDur = usePlayer((s) => s.duration);
  const isPlayingThis = external ? external.isCurrent : currentId === track.id;

  const duration =
    (isPlayingThis && playerDur > 0 ? playerDur : 0) ||
    (track.properties.duration_ms ? track.properties.duration_ms / 1000 : 0) ||
    (forensics?.duration_sec ?? 0);

  const dragRef = useRef<null | {
    startClientX: number;
    startClientY: number;
    origViewport: InspectViewport;
    moved: boolean;
  }>(null);

  useEffect(() => {
    if (image) return;
    let active = true;
    const loader = external ? external.load() : loadSpectrogram(track.id, log);
    loader.catch((error: unknown) => {
      if (active) setFailed({ key, message: errorMessage(error) });
    });
    return () => {
      active = false;
    };
  }, [image, track.id, log, key, external]);

  const sampleRate =
    forensics?.sample_rate_hz ?? track.properties.sample_rate_hz ?? 44_100;
  const topHz = nyquist(sampleRate);
  const timeSpan = Math.max(1e-6, viewport.timeEnd - viewport.timeStart);
  const freqSpan = Math.max(1e-6, viewport.freqEnd - viewport.freqStart);
  const startSec = viewport.timeStart * duration;
  const endSec = viewport.timeEnd * duration;
  const spanSec = Math.max(1e-6, endSec - startSec);
  const zoomed = isViewportZoomed(viewport);

  // Sync playhead smoothly via rAF without triggering React re-renders.
  useEffect(() => {
    const el = playheadRef.current;
    if (!el) return;
    const update = () => {
      if (!isPlayingThis || duration <= 0) {
        el.style.display = "none";
        return;
      }
      const now = playbackClock().position;
      if (now < startSec || now > endSec) {
        el.style.display = "none";
        return;
      }
      const pct = ((now - startSec) / spanSec) * 100;
      el.style.display = "block";
      el.style.left = `${pct}%`;
    };
    update();
    if (!playing || !isPlayingThis) return;
    let frameId = requestAnimationFrame(function tick() {
      update();
      frameId = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(frameId);
  }, [isPlayingThis, playing, playerPos, duration, startSec, endSec, spanSec]);

  const freqTicks = useMemo(
    () =>
      visibleFrequencyTicks(
        sampleRate,
        log,
        viewport.freqStart,
        viewport.freqEnd,
        frame.height,
      ),
    [sampleRate, log, viewport.freqStart, viewport.freqEnd, frame.height],
  );

  const timeTicks = useMemo(
    () =>
      duration > 0
        ? visibleTimeTicks(
            duration,
            viewport.timeStart,
            viewport.timeEnd,
            frame.width,
          )
        : [],
    [duration, viewport.timeStart, viewport.timeEnd, frame.width],
  );

  const wall = forensics?.wall ?? null;
  const cutoff = wall?.cutoff_hz ?? track.quality?.cutoff_hz ?? null;
  const cutoffLocal = useMemo(() => {
    if ((!showCutoff && !(showEvidence && wall)) || cutoff === null) {
      return null;
    }
    const f = frequencyFraction(cutoff, sampleRate, log);
    const local = (f - viewport.freqStart) / freqSpan;
    if (local < 0 || local > 1) return null;
    return local;
  }, [
    showCutoff,
    showEvidence,
    wall,
    cutoff,
    sampleRate,
    log,
    viewport.freqStart,
    freqSpan,
  ]);

  const cutoffLabelBelow =
    cutoffLocal !== null &&
    (1 - cutoffLocal) * frame.height < CUTOFF_LABEL_ROOM_PX;

  const cutoffLabelText = useMemo(() => {
    if (cutoff === null) return "";
    if (showEvidence && wall) {
      const kind = wall.kind === "hard" ? "Hard wall" : "Soft shelf";
      return `${kind} · ${formatHz(wall.cutoff_hz)} · -${Math.round(wall.drop_db)} dB · ${Math.round(wall.steepness_db_per_oct)} dB/oct`;
    }
    return `Cutoff ${formatHz(cutoff)}`;
  }, [cutoff, showEvidence, wall]);

  const guides = useMemo(() => {
    if (!showGuides) return [];
    return REFERENCE_GUIDES_HZ.filter((hz) => hz < topHz)
      .map((hz) => {
        const f = frequencyFraction(hz, sampleRate, log);
        const local = (f - viewport.freqStart) / freqSpan;
        return { hz, local };
      })
      .filter((g) => g.local >= 0 && g.local <= 1);
  }, [showGuides, topHz, sampleRate, log, viewport.freqStart, freqSpan]);

  // Forensic frequency-band overlays.
  const isFlagged = isFlaggedVerdict(track.quality?.verdict);
  const allowMissingBand = showEvidence && (wall !== null || isFlagged);
  const expectedCutoff = allowMissingBand
    ? (forensics?.expected_cutoff_hz ?? null)
    : null;
  const missingBand = useMemo(() => {
    if (
      !allowMissingBand ||
      cutoff === null ||
      expectedCutoff === null ||
      cutoff >= expectedCutoff - 400
    ) {
      return null;
    }
    return projectFreqBand(
      cutoff,
      Math.min(expectedCutoff, topHz),
      sampleRate,
      log,
      viewport.freqStart,
      freqSpan,
    );
  }, [
    allowMissingBand,
    cutoff,
    expectedCutoff,
    topHz,
    sampleRate,
    log,
    viewport.freqStart,
    freqSpan,
  ]);

  const expectedLineLocal = useMemo(() => {
    if (
      !allowMissingBand ||
      expectedCutoff === null ||
      cutoff === null ||
      cutoff >= expectedCutoff - 400 ||
      expectedCutoff > topHz
    ) {
      return null;
    }
    const f = frequencyFraction(expectedCutoff, sampleRate, log);
    const local = (f - viewport.freqStart) / freqSpan;
    return local >= 0 && local <= 1 ? local : null;
  }, [
    allowMissingBand,
    expectedCutoff,
    cutoff,
    topHz,
    sampleRate,
    log,
    viewport.freqStart,
    freqSpan,
  ]);

  const shelfBand = useMemo(() => {
    if (!showEvidence || !wall || wall.shelf_end_hz <= wall.cutoff_hz + 150) {
      return null;
    }
    return projectFreqBand(
      wall.cutoff_hz,
      wall.shelf_end_hz,
      sampleRate,
      log,
      viewport.freqStart,
      freqSpan,
    );
  }, [showEvidence, wall, sampleRate, log, viewport.freqStart, freqSpan]);

  const opusBand = useMemo(() => {
    if (!showEvidence || !forensics?.opus_edge) return null;
    return projectFreqBand(
      forensics.opus_edge.edge_hz,
      topHz,
      sampleRate,
      log,
      viewport.freqStart,
      freqSpan,
    );
  }, [
    showEvidence,
    forensics,
    topHz,
    sampleRate,
    log,
    viewport.freqStart,
    freqSpan,
  ]);

  const sporadicLocal = useMemo(() => {
    const hz = wall?.sporadic_content_to_hz ?? null;
    if (!showEvidence || hz === null) return null;
    const f = frequencyFraction(hz, sampleRate, log);
    const local = (f - viewport.freqStart) / freqSpan;
    return local >= 0 && local <= 1 ? local : null;
  }, [showEvidence, wall, sampleRate, log, viewport.freqStart, freqSpan]);

  const pointerCoords = (clientX: number, clientY: number, el: HTMLElement) => {
    const rect = el.getBoundingClientRect();
    const anchorX =
      rect.width > 0 ? clamp((clientX - rect.left) / rect.width, 0, 1) : 0;
    const anchorY =
      rect.height > 0 ? clamp(1 - (clientY - rect.top) / rect.height, 0, 1) : 0;
    return { rect, anchorX, anchorY };
  };

  const handleWheelRef = useRef<(event: WheelEvent) => void>(() => {});
  handleWheelRef.current = (event: WheelEvent) => {
    const el = frameElRef.current;
    if (!el) return;
    const { anchorX, anchorY, rect } = pointerCoords(
      event.clientX,
      event.clientY,
      el,
    );
    const absX = Math.abs(event.deltaX);
    const absY = Math.abs(event.deltaY);

    // Horizontal trackpad swipe pans time when zoomed.
    if (!event.ctrlKey && absX > absY && absX > 0 && zoomed && rect.width > 0) {
      event.preventDefault();
      onViewportChange(panViewport(viewport, event.deltaX / rect.width, 0));
      return;
    }

    if (absY === 0) return;
    event.preventDefault();
    const sensitivity = event.ctrlKey ? 0.01 : 0.0025;
    const factor = Math.exp(-event.deltaY * sensitivity);
    if (event.shiftKey) {
      onViewportChange(zoomViewport(viewport, { freqFactor: factor, anchorY }));
    } else if (event.altKey) {
      onViewportChange(zoomViewport(viewport, { timeFactor: factor, anchorX }));
    } else {
      onViewportChange(
        zoomViewport(viewport, {
          timeFactor: factor,
          freqFactor: factor,
          anchorX,
          anchorY,
        }),
      );
    }
  };

  useEffect(() => {
    const el = frameElRef.current;
    if (!el) return;
    const onWheel = (event: WheelEvent) => handleWheelRef.current(event);
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, []);

  const handlePointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    dragRef.current = {
      startClientX: event.clientX,
      startClientY: event.clientY,
      origViewport: viewport,
      moved: false,
    };
    event.currentTarget.setPointerCapture?.(event.pointerId);
  };

  const handlePointerMove = (event: PointerEvent<HTMLDivElement>) => {
    const { rect, anchorX, anchorY } = pointerCoords(
      event.clientX,
      event.clientY,
      event.currentTarget,
    );
    if (duration > 0) {
      onHoverSec(startSec + anchorX * spanSec);
    }
    setHoverY(anchorY);

    const drag = dragRef.current;
    if (!drag || !zoomed || rect.width <= 0 || rect.height <= 0) return;
    const dx = event.clientX - drag.startClientX;
    const dy = event.clientY - drag.startClientY;
    if (!drag.moved && Math.hypot(dx, dy) >= DRAG_THRESHOLD_PX) {
      drag.moved = true;
      setDragging(true);
    }
    if (drag.moved) {
      onViewportChange(
        panViewport(drag.origViewport, -dx / rect.width, dy / rect.height),
      );
    }
  };

  const handlePointerUp = (event: PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    dragRef.current = null;
    setDragging(false);
    event.currentTarget.releasePointerCapture?.(event.pointerId);
    if (drag && !drag.moved && duration > 0) {
      const { anchorX } = pointerCoords(
        event.clientX,
        event.clientY,
        event.currentTarget,
      );
      if (external) {
        external.onSeek(startSec + anchorX * spanSec);
      } else {
        playTrackAt(track.id, startSec + anchorX * spanSec);
      }
    }
  };

  const handlePointerCancel = (event: PointerEvent<HTMLDivElement>) => {
    dragRef.current = null;
    setDragging(false);
    event.currentTarget.releasePointerCapture?.(event.pointerId);
  };

  const hoverLocalX =
    hoverSec !== null &&
    duration > 0 &&
    hoverSec >= startSec &&
    hoverSec <= endSec
      ? (hoverSec - startSec) / spanSec
      : null;

  const hoverHz =
    hoverY !== null
      ? fractionToHz(viewport.freqStart + hoverY * freqSpan, sampleRate, log)
      : null;

  const error = failed?.key === key ? failed.message : null;
  const frameGrid = showEvidence ? (forensics?.frame_grid ?? null) : null;
  const modelWindows = showEvidence ? (forensics?.model_windows ?? []) : [];
  const paddedSpans = showEvidence ? (forensics?.padded_spans ?? []) : [];

  return (
    <figure className="inspect-spectrogram">
      <div className="freq-axis" aria-hidden="true">
        {freqTicks.map((tick) => (
          <span
            key={tick.hz}
            className="freq-tick"
            style={{ bottom: `${tick.fraction * 100}%` }}
          >
            {tick.label} kHz
          </span>
        ))}
      </div>

      <div
        className={`inspect-spectrogram-frame${zoomed ? " zoomed" : ""}${dragging ? " dragging" : ""}`}
        ref={(node) => {
          frameElRef.current = node;
          frameRef(node);
        }}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerUp}
        onPointerCancel={handlePointerCancel}
        onPointerLeave={() => {
          onHoverSec(null);
          setHoverY(null);
        }}
        onDoubleClick={() => onViewportChange(FULL_VIEWPORT)}
      >
        {image ? (
          <img
            src={imageSrc(image.path)}
            alt={`${log ? "Logarithmic" : "Linear"} spectrogram of ${external?.title ?? trackTitle(track)}, up to ${formatHz(topHz)}`}
            draggable={false}
            style={{
              width: `${(1 / timeSpan) * 100}%`,
              height: `${(1 / freqSpan) * 100}%`,
              left: `${-(viewport.timeStart / timeSpan) * 100}%`,
              bottom: `${-(viewport.freqStart / freqSpan) * 100}%`,
            }}
          />
        ) : (
          <div className="spectrogram-placeholder">
            {error ? (
              <span className="error-text">{error}</span>
            ) : (
              "Rendering high-resolution spectrogram…"
            )}
          </div>
        )}

        {/* Forensic frequency-band overlays */}
        {missingBand && cutoff !== null && expectedCutoff !== null && (
          <div
            className="forensic-missing-band"
            style={{
              bottom: `${missingBand.bottomPct}%`,
              height: `${missingBand.heightPct}%`,
            }}
            aria-label={`Missing upper band above ${formatHz(cutoff)}`}
          >
            {(frame.height === 0 ||
              (missingBand.heightPct / 100) * frame.height >= 24) && (
              <span className="forensic-band-label">
                Empty above {formatHz(cutoff)}
                {forensics?.expected_cutoff_label
                  ? ` · ${forensics.expected_cutoff_label} expects ${formatHz(expectedCutoff)}`
                  : ""}
              </span>
            )}
          </div>
        )}

        {expectedLineLocal !== null && expectedCutoff !== null && (
          <div
            className="forensic-expected-line"
            style={{ bottom: `${expectedLineLocal * 100}%` }}
            aria-hidden="true"
          >
            <span
              className={
                (1 - expectedLineLocal) * frame.height <
                CUTOFF_LABEL_ROOM_PX + (modelWindows.length > 0 ? 8 : 0)
                  ? "forensic-expected-label below"
                  : "forensic-expected-label"
              }
            >
              Expected {formatHz(expectedCutoff)}
            </span>
          </div>
        )}

        {shelfBand && wall && (
          <div
            className="forensic-shelf-band"
            style={{
              bottom: `${shelfBand.bottomPct}%`,
              height: `${shelfBand.heightPct}%`,
            }}
            aria-label={`MP3 shelf ${formatHz(wall.cutoff_hz)} to ${formatHz(wall.shelf_end_hz)}`}
          >
            <span className="forensic-shelf-label">
              MP3 shelf {formatHz(wall.cutoff_hz)}–{formatHz(wall.shelf_end_hz)}
            </span>
          </div>
        )}

        {opusBand && forensics?.opus_edge && (
          <div
            className="forensic-opus-band"
            style={{
              bottom: `${opusBand.bottomPct}%`,
              height: `${opusBand.heightPct}%`,
            }}
            aria-label="Opus 20 kHz leakage wash"
          >
            <span className="forensic-opus-label">
              Opus leakage wash · -{Math.round(forensics.opus_edge.step_db)} dB
              step, ±{forensics.opus_edge.floor_spread_db.toFixed(1)} dB flat
            </span>
          </div>
        )}

        {sporadicLocal !== null && wall?.sporadic_content_to_hz && (
          <div
            className="forensic-sporadic-line"
            style={{ bottom: `${sporadicLocal * 100}%` }}
            aria-hidden="true"
          >
            <span className="forensic-sporadic-label">
              Sporadic treble to {formatHz(wall.sporadic_content_to_hz)}
            </span>
          </div>
        )}

        {/* Forensic time-localized overlays */}
        {paddedSpans.length > 0 &&
          duration > 0 &&
          paddedSpans.map((span, idx) => {
            const clampedEnd = Math.min(span.end_sec, duration);
            const proj = projectTimeSpan(
              span.start_sec,
              clampedEnd,
              startSec,
              endSec,
              spanSec,
            );
            if (!proj) return null;
            const tooltip = `16-bit audio padded to 24 bits (${formatClock(span.start_sec)}–${formatClock(clampedEnd)})`;
            return (
              <div
                key={`pad-${idx}`}
                className="forensic-padded-span"
                style={{
                  left: `${proj.leftPct}%`,
                  width: `${proj.widthPct}%`,
                }}
              >
                <span className="forensic-padded-badge" title={tooltip}>
                  16-in-24
                </span>
              </div>
            );
          })}

        {modelWindows.length > 0 && duration > 0 && (
          <div
            className="forensic-model-strip"
            role="group"
            aria-label="Per-window trained model scores"
          >
            {modelWindows.map((win, idx) => {
              const proj = projectTimeSpan(
                win.start_sec,
                win.end_sec,
                startSec,
                endSec,
                spanSec,
              );
              if (!proj) return null;
              const pct = Math.round(win.transcode_probability * 100);
              const tone =
                win.transcode_probability >= 0.85
                  ? "high"
                  : win.transcode_probability >= 0.5
                    ? "mid"
                    : "low";
              return (
                <span
                  key={`mw-${idx}`}
                  className={`forensic-model-window tone-${tone}`}
                  style={{
                    left: `${proj.leftPct}%`,
                    width: `${proj.widthPct}%`,
                  }}
                  title={`${formatClock(win.start_sec)}–${formatClock(win.end_sec)} · Trained model: ${pct}% lossy (~${Math.round(win.bitrate_kbps)} kbps)`}
                />
              );
            })}
          </div>
        )}

        {frameGrid && duration > 0 && (
          <div
            className="forensic-grid-strip"
            aria-label={`${frameGrid.codec} frame grid hits`}
          >
            {frameGrid.hit_times_sec.map((t, idx) => {
              if (t < startSec || t > endSec) return null;
              const leftPct = ((t - startSec) / spanSec) * 100;
              return (
                <span
                  key={`fg-${idx}`}
                  className="forensic-grid-tick"
                  style={{ left: `${leftPct}%` }}
                  title={`${frameGrid.codec} frame grid confirmed at ${formatClock(t)} (inverse MDCT; not visible in STFT)`}
                />
              );
            })}
            <span className="forensic-grid-badge">
              {frameGrid.codec} frame grid
              {frameGrid.resampled_to_hz
                ? ` at ${formatHz(frameGrid.resampled_to_hz)}`
                : ""}{" "}
              · {frameGrid.hits}/{frameGrid.segments} segments (inverse MDCT,
              not visible in STFT)
            </span>
          </div>
        )}

        {guides.map((g) => (
          <div
            key={g.hz}
            className="freq-guide-line"
            style={{ bottom: `${g.local * 100}%` }}
            aria-hidden="true"
          >
            <span className="freq-guide-label">{g.hz / 1000} kHz</span>
          </div>
        ))}

        {cutoff !== null && cutoffLocal !== null && (
          <div
            className="cutoff-line"
            style={{ bottom: `${cutoffLocal * 100}%` }}
          >
            <span
              className={
                cutoffLabelBelow ? "cutoff-label below" : "cutoff-label"
              }
            >
              {cutoffLabelText}
            </span>
          </div>
        )}

        <div
          ref={playheadRef}
          className="inspect-playhead"
          aria-hidden="true"
        />

        {hoverLocalX !== null && (
          <div
            className="crosshair-v"
            style={{ left: `${hoverLocalX * 100}%` }}
            aria-hidden="true"
          />
        )}
        {hoverY !== null && (
          <div
            className="crosshair-h"
            style={{ bottom: `${hoverY * 100}%` }}
            aria-hidden="true"
          />
        )}
        {hoverLocalX !== null && hoverHz !== null && hoverSec !== null && (
          <span
            className="crosshair-readout num"
            aria-hidden="true"
            style={{
              left: `${clamp(hoverLocalX * 100, 8, 92)}%`,
            }}
          >
            {formatPreciseTime(hoverSec)} · {formatHz(hoverHz)}
          </span>
        )}
      </div>

      {showProfile && (
        <SpectrumProfile
          forensics={forensics}
          loading={forensicsLoading}
          sampleRate={sampleRate}
          log={log}
          freqStart={viewport.freqStart}
          freqEnd={viewport.freqEnd}
          height={frame.height}
          hoverY={hoverY}
          showEvidence={showEvidence}
          showExpectedLine={expectedLineLocal !== null}
        />
      )}

      <LevelScale height={frame.height} />

      <div className="time-axis" aria-hidden="true">
        {timeTicks.map((tick) => (
          <span
            key={`${tick.seconds}-${tick.label}`}
            className="time-tick"
            style={{ left: `${tick.fraction * 100}%` }}
          >
            {tick.label}
          </span>
        ))}
      </div>
    </figure>
  );
}
