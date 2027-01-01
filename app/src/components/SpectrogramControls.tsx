import { RotateCcw, ZoomIn, ZoomOut } from "lucide-react";
import type { SpectrogramInspection } from "../hooks/useSpectrogramInspection";
import { highEndViewport, isFreqZoomed } from "../lib/inspectViewport";

/** Scale, band, overlay, and zoom controls for Track Inspector and Check inspection. */
export function SpectrogramControls({
  inspection: {
    log,
    setLogScale,
    showCutoff,
    toggleCutoff,
    showGuides,
    toggleGuides,
    showEvidence,
    toggleEvidence,
    showProfile,
    toggleProfile,
    viewport,
    setViewport,
    resetViewport,
    zoomBy,
    zoomed,
    tZoom,
    fZoom,
    highEndActive,
    highEndLabel,
  },
  sampleRate,
  hasCutoff,
}: {
  inspection: SpectrogramInspection;
  sampleRate: number;
  hasCutoff: boolean;
}) {
  return (
    <div
      className="inspect-toolbar-group"
      role="group"
      aria-label="Spectrogram controls"
    >
      <button
        type="button"
        className="chip"
        aria-pressed={!log}
        onClick={() => setLogScale(false)}
      >
        Linear
      </button>
      <button
        type="button"
        className="chip"
        aria-pressed={log}
        onClick={() => setLogScale(true)}
      >
        Log
      </button>
      <span className="toolbar-sep" aria-hidden="true" />
      <button
        type="button"
        className="chip"
        aria-pressed={!isFreqZoomed(viewport)}
        onClick={() =>
          setViewport((prev) => ({ ...prev, freqStart: 0, freqEnd: 1 }))
        }
      >
        Full band
      </button>
      <button
        type="button"
        className="chip"
        aria-pressed={highEndActive}
        title="Focus frequency axis on 14 kHz to Nyquist to inspect transcode shelves"
        onClick={() =>
          setViewport((prev) => highEndViewport(prev, sampleRate, log, 14_000))
        }
      >
        {highEndLabel}
      </button>
      {hasCutoff && (
        <button
          type="button"
          className="chip"
          aria-pressed={showCutoff}
          onClick={toggleCutoff}
        >
          Cutoff
        </button>
      )}
      <button
        type="button"
        className="chip"
        aria-pressed={showEvidence}
        title="Highlight forensic cues on the spectrogram (missing band, shelves, Opus wash, model windows, frame grid)"
        onClick={toggleEvidence}
      >
        Evidence
      </button>
      <button
        type="button"
        className="chip"
        aria-pressed={showProfile}
        title="Show aligned Mean and 99th-percentile Peak-Hold spectrum profile beside the spectrogram"
        onClick={toggleProfile}
      >
        Profile
      </button>
      <button
        type="button"
        className="chip"
        aria-pressed={showGuides}
        title="Show 16, 18, and 20 kHz reference lines"
        onClick={toggleGuides}
      >
        Guides
      </button>
      <span className="toolbar-sep" aria-hidden="true" />
      <button
        type="button"
        className="icon-button small"
        aria-label="Zoom out (-)"
        title="Zoom out (-)"
        disabled={!zoomed}
        onClick={() => zoomBy(1 / 1.5)}
      >
        <ZoomOut size={14} aria-hidden="true" />
      </button>
      <button
        type="button"
        className="icon-button small"
        aria-label="Zoom in (+)"
        title="Zoom in (+)"
        onClick={() => zoomBy(1.5)}
      >
        <ZoomIn size={14} aria-hidden="true" />
      </button>
      <button
        type="button"
        className="btn btn-small"
        disabled={!zoomed}
        title="Reset zoom (0)"
        onClick={resetViewport}
      >
        <RotateCcw size={12} aria-hidden="true" />
        Reset
      </button>
      {zoomed && (
        <span className="zoom-readout num dim small">
          {tZoom.toFixed(1)}× T · {fZoom.toFixed(1)}× F
        </span>
      )}
    </div>
  );
}
