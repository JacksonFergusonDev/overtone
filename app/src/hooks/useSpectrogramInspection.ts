import { useState } from "react";
import { frequencyFraction, nyquist } from "../lib/frequency";
import {
  convertFreqScale,
  freqZoomFactor,
  FULL_VIEWPORT,
  isFreqZoomed,
  isViewportZoomed,
  timeZoomFactor,
  zoomViewport,
  type InspectViewport,
} from "../lib/inspectViewport";
import {
  useViewCommands,
  type ViewCommand,
  type ViewCommandId,
} from "../menu/registry";

export interface UseSpectrogramInspectionOptions {
  /** Whether the enclosing inspection view is currently active. */
  isActive: boolean;
  /** Track or file sample rate in Hz (defaults to 44,100 when omitted). */
  sampleRate: number;
  /** Whether a detected cutoff frequency exists for this item. */
  hasCutoff: boolean;
  /** Whether the item's verdict is flagged (defaults Evidence/Profile overlays on). */
  flagged: boolean;
  /** Controlled log-frequency flag (optional; uncontrolled when omitted). */
  log?: boolean;
  onLogChange?: (nextLog: boolean) => void;
  /** Controlled cutoff overlay toggle (optional; uncontrolled when omitted). */
  showCutoff?: boolean;
  onToggleCutoff?: () => void;
  /** Controlled reference-guides toggle (optional; uncontrolled when omitted). */
  showGuides?: boolean;
  onToggleGuides?: () => void;
  /** Initial guides visibility when uncontrolled (defaults to true). */
  defaultShowGuides?: boolean;
  /** Additional view-scoped menu commands (e.g. timeline layers). */
  extraCommands?: Partial<Record<ViewCommandId, ViewCommand>>;
}

export interface SpectrogramInspection {
  log: boolean;
  setLogScale: (nextLog: boolean) => void;
  showCutoff: boolean;
  toggleCutoff: () => void;
  showGuides: boolean;
  toggleGuides: () => void;
  showEvidence: boolean;
  toggleEvidence: () => void;
  showProfile: boolean;
  toggleProfile: () => void;
  viewport: InspectViewport;
  setViewport: React.Dispatch<React.SetStateAction<InspectViewport>>;
  resetViewport: () => void;
  zoomBy: (factor: number) => void;
  zoomed: boolean;
  tZoom: number;
  fZoom: number;
  highEndStart: number;
  highEndActive: boolean;
  highEndLabel: string;
  hoverSec: number | null;
  setHoverSec: React.Dispatch<React.SetStateAction<number | null>>;
}

/**
 * Shared spectrogram inspection state, zoom/scale helpers, high-end band math,
 * and `spectrogram.*` view command registrations used by both Track Inspector
 * and standalone Check inspection.
 */
export function useSpectrogramInspection({
  isActive,
  sampleRate,
  hasCutoff,
  flagged,
  log: controlledLog,
  onLogChange,
  showCutoff: controlledCutoff,
  onToggleCutoff,
  showGuides: controlledGuides,
  onToggleGuides,
  defaultShowGuides = true,
  extraCommands,
}: UseSpectrogramInspectionOptions): SpectrogramInspection {
  const [localLog, setLocalLog] = useState(false);
  const [localCutoff, setLocalCutoff] = useState(true);
  const [localGuides, setLocalGuides] = useState(defaultShowGuides);
  const [viewport, setViewport] = useState<InspectViewport>(FULL_VIEWPORT);
  const [hoverSec, setHoverSec] = useState<number | null>(null);
  const [evidenceOverride, setEvidenceOverride] = useState<boolean | null>(
    null,
  );
  const [profileOverride, setProfileOverride] = useState<boolean | null>(null);

  const log = controlledLog ?? localLog;
  const showCutoff = controlledCutoff ?? localCutoff;
  const showGuides = controlledGuides ?? localGuides;
  const showEvidence = evidenceOverride ?? flagged;
  const showProfile = profileOverride ?? flagged;

  const zoomed = isViewportZoomed(viewport);
  const tZoom = timeZoomFactor(viewport);
  const fZoom = freqZoomFactor(viewport);
  const highEndStart = frequencyFraction(14_000, sampleRate, log);
  const highEndActive =
    isFreqZoomed(viewport) &&
    viewport.freqEnd >= 0.999 &&
    Math.abs(viewport.freqStart - highEndStart) < 0.02;
  const highEndLabel = `14–${Math.round(nyquist(sampleRate) / 1000)} kHz`;

  const setLogScale = (nextLog: boolean) => {
    setViewport((prev) => convertFreqScale(prev, sampleRate, log, nextLog));
    if (onLogChange) onLogChange(nextLog);
    else setLocalLog(nextLog);
  };

  const toggleCutoff = () => {
    if (onToggleCutoff) onToggleCutoff();
    else setLocalCutoff((v) => !v);
  };

  const toggleGuides = () => {
    if (onToggleGuides) onToggleGuides();
    else setLocalGuides((v) => !v);
  };

  const toggleEvidence = () => setEvidenceOverride(!showEvidence);
  const toggleProfile = () => setProfileOverride(!showProfile);

  const zoomBy = (factor: number) => {
    setViewport((prev) =>
      zoomViewport(prev, { timeFactor: factor, freqFactor: factor }),
    );
  };

  const resetViewport = () => setViewport(FULL_VIEWPORT);

  useViewCommands(isActive, {
    "spectrogram.zoomIn": { run: () => zoomBy(1.5) },
    "spectrogram.zoomOut": { run: () => zoomBy(1 / 1.5), enabled: zoomed },
    "spectrogram.reset": { run: resetViewport, enabled: zoomed },
    "spectrogram.log": { run: () => setLogScale(!log), checked: log },
    "spectrogram.cutoff": {
      run: toggleCutoff,
      enabled: hasCutoff,
      checked: showCutoff,
    },
    "spectrogram.evidence": { run: toggleEvidence, checked: showEvidence },
    "spectrogram.profile": { run: toggleProfile, checked: showProfile },
    "spectrogram.guides": { run: toggleGuides, checked: showGuides },
    ...extraCommands,
  });

  return {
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
    highEndStart,
    highEndActive,
    highEndLabel,
    hoverSec,
    setHoverSec,
  };
}
