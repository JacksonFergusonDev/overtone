import { useEffect, useMemo, useRef, useState, type PointerEvent } from "react";
import { errorMessage, imageSrc } from "../lib/backend";
import { formatHz, trackTitle } from "../lib/format";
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
import type { Track } from "../lib/types";
import { clamp } from "../lib/waveform";
import { loadSpectrogram, spectrogramKey, useLibrary } from "../store/library";
import { playbackClock, playTrackAt, usePlayer } from "../store/player";
import { LevelScale, useElementSize } from "./Inspector";

const CUTOFF_LABEL_ROOM_PX = 22;
const REFERENCE_GUIDES_HZ = [16_000, 18_000, 20_000];
const DRAG_THRESHOLD_PX = 4;

/**
 * Large pan-and-zoom spectrogram with live-updating frequency and time axes,
 * optional cutoff and reference guides, synced playhead, click-to-seek, and
 * crosshair frequency/time readout.
 */
export function InteractiveSpectrogram({
  track,
  log,
  viewport,
  onViewportChange,
  showCutoff,
  showGuides,
  hoverSec,
  onHoverSec,
}: {
  track: Track;
  log: boolean;
  viewport: InspectViewport;
  onViewportChange: (next: InspectViewport) => void;
  showCutoff: boolean;
  showGuides: boolean;
  hoverSec: number | null;
  onHoverSec: (sec: number | null) => void;
}) {
  const key = spectrogramKey(track.id, log);
  const image = useLibrary((s) => s.spectrograms.get(key));
  const [failed, setFailed] = useState<{ key: string; message: string } | null>(
    null,
  );
  const [frameRef, frame] = useElementSize();
  const frameElRef = useRef<HTMLDivElement | null>(null);
  const playheadRef = useRef<HTMLDivElement | null>(null);
  const [hoverY, setHoverY] = useState<number | null>(null);
  const [dragging, setDragging] = useState(false);

  const currentId = usePlayer((s) => s.currentId);
  const playing = usePlayer((s) => s.playing);
  const playerPos = usePlayer((s) => s.position);
  const playerDur = usePlayer((s) => s.duration);
  const isPlayingThis = currentId === track.id;

  const duration =
    (isPlayingThis && playerDur > 0 ? playerDur : 0) ||
    (track.properties.duration_ms ? track.properties.duration_ms / 1000 : 0);

  const dragRef = useRef<null | {
    startClientX: number;
    startClientY: number;
    origViewport: InspectViewport;
    moved: boolean;
  }>(null);

  useEffect(() => {
    if (image) return;
    let active = true;
    loadSpectrogram(track.id, log).catch((error: unknown) => {
      if (active) setFailed({ key, message: errorMessage(error) });
    });
    return () => {
      active = false;
    };
  }, [image, track.id, log, key]);

  const sampleRate = track.properties.sample_rate_hz ?? 44_100;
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

  const cutoff = track.quality?.cutoff_hz ?? null;
  const cutoffLocal = useMemo(() => {
    if (!showCutoff || cutoff === null) return null;
    const f = frequencyFraction(cutoff, sampleRate, log);
    const local = (f - viewport.freqStart) / freqSpan;
    if (local < 0 || local > 1) return null;
    return local;
  }, [showCutoff, cutoff, sampleRate, log, viewport.freqStart, freqSpan]);

  const cutoffLabelBelow =
    cutoffLocal !== null &&
    (1 - cutoffLocal) * frame.height < CUTOFF_LABEL_ROOM_PX;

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
      playTrackAt(track.id, startSec + anchorX * spanSec);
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
            alt={`${log ? "Logarithmic" : "Linear"} spectrogram of ${trackTitle(track)}, up to ${formatHz(topHz)}`}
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
              Cutoff {formatHz(cutoff)}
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
