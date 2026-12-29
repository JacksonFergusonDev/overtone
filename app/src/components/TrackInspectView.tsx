import {
  ArrowLeft,
  ChevronLeft,
  ChevronRight,
  Pause,
  Play,
  RotateCcw,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { useEffect, useState } from "react";
import { useHotkeys } from "react-hotkeys-hook";
import { useViewCommands } from "../menu/registry";
import {
  formatAudio,
  formatBpm,
  formatDateTime,
  formatDuration,
  formatHz,
  formatKey,
  formatPercent,
  REVIEW_LABEL,
  trackTitle,
} from "../lib/format";
import { frequencyFraction, nyquist } from "../lib/frequency";
import {
  convertFreqScale,
  freqZoomFactor,
  FULL_VIEWPORT,
  highEndViewport,
  isFreqZoomed,
  isViewportZoomed,
  timeZoomFactor,
  zoomViewport,
  type InspectViewport,
} from "../lib/inspectViewport";
import type { ReviewStatus, Track } from "../lib/types";
import { openPalette, reviewTrack, stepInspectedTrack } from "../store/actions";
import { useDetails } from "../store/details";
import {
  ensureTrackForensics,
  useTrackForensics,
  useTrackForensicsLoading,
} from "../store/forensics";
import { runAudit, useJobs } from "../store/jobs";
import {
  loadWaveform,
  prefetchSpectrogram,
  spectrogramKey,
  useLibrary,
} from "../store/library";
import {
  describeTrackMapProgress,
  ensureMusicMap,
  useMusicMap,
  useMusicMapChecked,
  useMusicMapLoading,
  useMusicMapsReady,
  useTrackMapProgress,
} from "../store/musicMaps";
import {
  playingTrackId,
  playTrack,
  togglePlay,
  usePlayer,
} from "../store/player";
import { useVisibleIds } from "../store/selectors";
import { closeTrackInspect, useUi, type View } from "../store/ui";
import { VerdictBadge } from "./Badges";
import {
  DEFAULT_SCRUBBER_LAYERS,
  ExpandedScrubber,
  type ScrubberLayers,
} from "./ExpandedScrubber";
import { REVIEW_ACTIONS, SecondOpinionFacts } from "./Inspector";
import { InteractiveSpectrogram } from "./InteractiveSpectrogram";
import { TrackDetailsPanel } from "./TrackDetailsPanel";
import { InfoButton } from "./InfoButton";
import { VibeIcon } from "./icons";

const RETURN_LABELS: Partial<Record<View, string>> = {
  library: "Library",
  review: "Needs review",
  duplicates: "Duplicates",
  visualizer: "Visualizer",
  sync: "Sync",
  settings: "Settings",
};

interface InspectPrefs {
  log: boolean;
  showCutoff: boolean;
  showGuides: boolean;
  layers: ScrubberLayers;
}

function TrackInspectBody({
  track,
  isActive,
  prefs,
  onToggleLog,
  onToggleCutoff,
  onToggleGuides,
  onToggleLayer,
}: {
  track: Track;
  isActive: boolean;
  prefs: InspectPrefs;
  onToggleLog: (
    nextLog: boolean,
    currentViewport: InspectViewport,
  ) => InspectViewport;
  onToggleCutoff: () => void;
  onToggleGuides: () => void;
  onToggleLayer: (layer: keyof ScrubberLayers) => void;
}) {
  const [viewport, setViewport] = useState<InspectViewport>(FULL_VIEWPORT);
  const [hoverSec, setHoverSec] = useState<number | null>(null);
  const flagged = Boolean(
    track.quality &&
    (track.quality.verdict === "warning" ||
      track.quality.verdict === "suspect"),
  );
  const [evidenceOverride, setEvidenceOverride] = useState<boolean | null>(
    null,
  );
  const [profileOverride, setProfileOverride] = useState<boolean | null>(null);
  const showEvidence = evidenceOverride ?? flagged;
  const showProfile = profileOverride ?? flagged;

  const inspectReturnView = useUi((s) => s.inspectReturnView);
  const inspectSourceTable = useUi((s) => s.inspectSourceTable);
  const sourceIds = useVisibleIds(inspectSourceTable);
  const sourceIndex = sourceIds.indexOf(track.id);
  const hasPrev = sourceIndex > 0;
  const hasNext = sourceIndex >= 0 && sourceIndex < sourceIds.length - 1;
  const nextSourceId = hasNext ? sourceIds[sourceIndex + 1] : null;

  const currentId = usePlayer(playingTrackId);
  const playing = usePlayer((s) => s.playing);
  const isPlayingThis = currentId === track.id && playing;

  const auditing = useJobs((s) => s.audit.running);
  const details = useDetails((s) => s.details.get(track.id));
  const map = useMusicMap(track.id);
  const mapLoading = useMusicMapLoading(track.id);
  const mapProgress = useTrackMapProgress(track.id);
  const trackMapStatus = mapProgress
    ? describeTrackMapProgress(mapProgress)
    : undefined;
  const mapChecked = useMusicMapChecked(track.id);
  const mapsReady = useMusicMapsReady();
  const specKey = spectrogramKey(track.id, prefs.log);
  const specImage = useLibrary((s) => s.spectrograms.get(specKey));
  const specLoading = useLibrary((s) => s.loadingSpectrograms.has(specKey));
  const forensics = useTrackForensics(track.id);
  const forensicsLoading = useTrackForensicsLoading(track.id);

  const analyzed = Boolean(
    track.quality && track.quality.verdict !== "unchecked",
  );
  const qualityAnalyzing =
    track.missing_since === null && !analyzed && (specLoading || auditing);
  const mapAnalyzing =
    track.missing_since === null && mapsReady && !map && mapLoading;
  const anyAnalyzing = specLoading || qualityAnalyzing || mapAnalyzing;
  const sampleRate = track.properties.sample_rate_hz ?? 44_100;
  const zoomed = isViewportZoomed(viewport);
  const audio = formatAudio(track.properties);
  const bpm = formatBpm(track.key_bpm.bpm);
  const key = formatKey(track.key_bpm);

  useEffect(() => {
    void loadWaveform(track.id);
  }, [track]);

  useEffect(() => {
    if (mapsReady && !map && track.missing_since === null) {
      void ensureMusicMap(track.id);
    }
  }, [track.id, track.missing_since, mapsReady, map]);

  useEffect(() => {
    if (track.missing_since === null && (showEvidence || showProfile)) {
      void ensureTrackForensics(track.id);
    }
  }, [track.id, track.missing_since, showEvidence, showProfile]);

  // While triaging Needs review, prefetch the next track's spectrogram once
  // the current one has finished rendering so stepping with ] or O/R is instant.
  useEffect(() => {
    if (
      isActive &&
      inspectSourceTable === "review" &&
      specImage &&
      nextSourceId !== null
    ) {
      prefetchSpectrogram(nextSourceId, prefs.log);
    }
  }, [isActive, inspectSourceTable, specImage, nextSourceId, prefs.log]);

  const act = (review: ReviewStatus) => {
    void reviewTrack(inspectSourceTable, track.id, review);
  };

  const setLogScale = (nextLog: boolean) => {
    setViewport((prev) => onToggleLog(nextLog, prev));
  };

  const zoomBy = (factor: number) => {
    setViewport((prev) =>
      zoomViewport(prev, { timeFactor: factor, freqFactor: factor }),
    );
  };

  const layer = (name: keyof ScrubberLayers) => ({
    run: () => onToggleLayer(name),
    enabled: map !== undefined,
    checked: prefs.layers[name],
  });
  useViewCommands(isActive, {
    "spectrogram.zoomIn": { run: () => zoomBy(1.5) },
    "spectrogram.zoomOut": { run: () => zoomBy(1 / 1.5), enabled: zoomed },
    "spectrogram.reset": {
      run: () => setViewport(FULL_VIEWPORT),
      enabled: zoomed,
    },
    "spectrogram.log": {
      run: () => setLogScale(!prefs.log),
      checked: prefs.log,
    },
    "spectrogram.cutoff": {
      run: onToggleCutoff,
      enabled: track.quality?.cutoff_hz != null,
      checked: prefs.showCutoff,
    },
    "spectrogram.evidence": {
      run: () => setEvidenceOverride(!showEvidence),
      checked: showEvidence,
    },
    "spectrogram.profile": {
      run: () => setProfileOverride(!showProfile),
      checked: showProfile,
    },
    "spectrogram.guides": { run: onToggleGuides, checked: prefs.showGuides },
    "layer.sections": layer("sections"),
    "layer.beats": layer("beats"),
    "layer.instruments": layer("instruments"),
    "layer.loudness": layer("loudness"),
  });

  useHotkeys("o", () => act("verified_ok"), {
    scopes: "inspector",
    enabled: isActive && analyzed,
  });
  useHotkeys("r", () => act("replace_wanted"), {
    scopes: "inspector",
    enabled: isActive && analyzed,
  });
  useHotkeys("u", () => act("unreviewed"), {
    scopes: "inspector",
    enabled: isActive && analyzed,
  });
  useHotkeys("l", () => setLogScale(!prefs.log), {
    scopes: "inspector",
    enabled: isActive,
  });
  useHotkeys("0", () => setViewport(FULL_VIEWPORT), {
    scopes: "inspector",
    enabled: isActive,
  });
  useHotkeys(["+", "="], () => zoomBy(1.5), {
    scopes: "inspector",
    enabled: isActive,
    useKey: true,
    preventDefault: true,
  });
  useHotkeys("-", () => zoomBy(1 / 1.5), {
    scopes: "inspector",
    enabled: isActive,
    useKey: true,
    preventDefault: true,
  });
  useHotkeys("[", () => stepInspectedTrack(-1), {
    scopes: "inspector",
    enabled: isActive && hasPrev,
    useKey: true,
  });
  useHotkeys("]", () => stepInspectedTrack(1), {
    scopes: "inspector",
    enabled: isActive && hasNext,
    useKey: true,
  });
  useHotkeys(
    "escape",
    () => {
      if (isViewportZoomed(viewport)) setViewport(FULL_VIEWPORT);
      else closeTrackInspect();
    },
    { scopes: "inspector", enabled: isActive },
  );

  const handlePlayToggle = () => {
    if (currentId === track.id) togglePlay();
    else playTrack(track.id);
  };

  const returnLabel = RETURN_LABELS[inspectReturnView] ?? "Back";
  const tZoom = timeZoomFactor(viewport);
  const fZoom = freqZoomFactor(viewport);
  const highEndStart = frequencyFraction(14_000, sampleRate, prefs.log);
  const highEndActive =
    isFreqZoomed(viewport) &&
    viewport.freqEnd >= 0.999 &&
    Math.abs(viewport.freqStart - highEndStart) < 0.02;
  const highEndLabel = `14–${Math.round(nyquist(sampleRate) / 1000)} kHz`;

  // Show step progress when both spectrogram/quality and Music Understanding
  // mapping run for this track; otherwise show an indeterminate bar for the
  // single active task.
  const totalSteps =
    mapsReady && (!analyzed || mapAnalyzing || !mapChecked) ? 2 : 1;
  const completedSteps =
    (specImage && analyzed ? 1 : 0) +
    (totalSteps === 2 && (map !== undefined || mapChecked) ? 1 : 0);
  const otherAnalysisLabel =
    qualityAnalyzing && mapAnalyzing
      ? "Analyzing track quality and mapping sections & lanes…"
      : qualityAnalyzing
        ? "Analyzing track quality and rendering spectrogram…"
        : specLoading && mapAnalyzing
          ? "Rendering spectrogram and mapping sections & lanes…"
          : mapAnalyzing
            ? "Mapping sections, beat grid, and instrument lanes…"
            : "Rendering spectrogram…";
  const analysisLabel = trackMapStatus?.label ?? otherAnalysisLabel;
  const analysisPercent = trackMapStatus
    ? trackMapStatus.percent
    : totalSteps > 1 && completedSteps > 0
      ? Math.round((completedSteps / totalSteps) * 100)
      : undefined;

  return (
    <div className="view inspect-view">
      <header className="inspect-header">
        <div className="inspect-header-left">
          <button
            type="button"
            className="btn btn-small"
            onClick={() => closeTrackInspect()}
          >
            <ArrowLeft size={14} aria-hidden="true" />
            {returnLabel}
          </button>
          <button
            type="button"
            className="icon-button play-button"
            aria-label={isPlayingThis ? "Pause this track" : "Play this track"}
            disabled={track.missing_since !== null}
            onClick={handlePlayToggle}
          >
            {isPlayingThis ? (
              <Pause size={16} aria-hidden="true" />
            ) : (
              <Play size={16} aria-hidden="true" />
            )}
          </button>
          <div className="inspect-identity">
            <div className="inspect-title-row">
              <h1 className="inspect-title truncate" title={trackTitle(track)}>
                {trackTitle(track)}
              </h1>
              <VerdictBadge quality={track.quality} />
            </div>
            <p className="inspect-subtitle dim truncate" title={track.path}>
              {[
                track.tags.artist ?? "Unknown artist",
                `${audio.label}${audio.detail ? ` ${audio.detail}` : ""}`,
                formatDuration(track.properties.duration_ms) || null,
                bpm ? `${bpm} BPM` : null,
                key || null,
              ]
                .filter(Boolean)
                .join(" · ")}
            </p>
          </div>
        </div>

        <div className="inspect-header-right">
          {analyzed ? (
            <div className="review-actions" role="group" aria-label="Review">
              {REVIEW_ACTIONS.map((action) => (
                <button
                  key={action.review}
                  type="button"
                  className={`btn btn-small review-${action.review}`}
                  aria-pressed={
                    action.review !== "unreviewed" &&
                    track.quality?.review === action.review
                  }
                  aria-keyshortcuts={action.key}
                  onClick={() => act(action.review)}
                >
                  {action.label} <kbd>{action.key}</kbd>
                </button>
              ))}
            </div>
          ) : (
            <button
              type="button"
              className="btn btn-small"
              disabled={
                auditing || qualityAnalyzing || track.missing_since !== null
              }
              onClick={() => void runAudit([track.id])}
            >
              {qualityAnalyzing ? "Analyzing…" : "Analyze this track"}
            </button>
          )}

          <button
            type="button"
            className="icon-button"
            aria-label="Tag vibes (T)"
            title="Tag vibes (T)"
            onClick={() => openPalette()}
          >
            <VibeIcon size={15} aria-hidden="true" />
          </button>

          {sourceIndex >= 0 && (
            <div
              className="inspect-stepper"
              role="group"
              aria-label="Track list"
            >
              <button
                type="button"
                className="icon-button"
                aria-label="Previous track in list ([)"
                title="Previous track in list ([)"
                disabled={!hasPrev}
                onClick={() => stepInspectedTrack(-1)}
              >
                <ChevronLeft size={16} aria-hidden="true" />
              </button>
              <span className="num dim small">
                {sourceIndex + 1} / {sourceIds.length}
              </span>
              <button
                type="button"
                className="icon-button"
                aria-label="Next track in list (])"
                title="Next track in list (])"
                disabled={!hasNext}
                onClick={() => stepInspectedTrack(1)}
              >
                <ChevronRight size={16} aria-hidden="true" />
              </button>
            </div>
          )}
        </div>
      </header>

      <div className="inspect-scroll">
        {track.missing_since !== null && (
          <p className="banner banner-warn">
            The file is missing, so it can't be played or analyzed.
          </p>
        )}

        <section
          className={`inspect-stage${showProfile ? " with-profile" : ""}`}
          aria-label="Timeline and spectrogram"
        >
          <div className="inspect-stage-toolbar">
            <div
              className="inspect-toolbar-group"
              role="group"
              aria-label="Timeline layers"
            >
              {map ? (
                <>
                  <span className="toolbar-label">Layers</span>
                  <button
                    type="button"
                    className="chip"
                    aria-pressed={prefs.layers.sections}
                    onClick={() => onToggleLayer("sections")}
                  >
                    Sections
                  </button>
                  <button
                    type="button"
                    className="chip"
                    aria-pressed={prefs.layers.beats}
                    onClick={() => onToggleLayer("beats")}
                  >
                    Beat grid
                  </button>
                  <button
                    type="button"
                    className="chip"
                    aria-pressed={prefs.layers.instruments}
                    onClick={() => onToggleLayer("instruments")}
                  >
                    Instruments
                  </button>
                  <button
                    type="button"
                    className="chip"
                    aria-pressed={prefs.layers.loudness}
                    title="Overlay short-term (3 s) LUFS loudness curve"
                    onClick={() => onToggleLayer("loudness")}
                  >
                    Loudness
                  </button>
                </>
              ) : mapAnalyzing ? (
                <span className="dim small">Mapping sections & lanes…</span>
              ) : mapsReady && mapChecked ? (
                <span className="dim small">
                  No sections or lanes found for this track
                </span>
              ) : (
                <span className="dim small">
                  Expanded waveform & spectrogram
                </span>
              )}
            </div>

            <div
              className="inspect-toolbar-group"
              role="group"
              aria-label="Spectrogram controls"
            >
              <button
                type="button"
                className="chip"
                aria-pressed={!prefs.log}
                onClick={() => setLogScale(false)}
              >
                Linear
              </button>
              <button
                type="button"
                className="chip"
                aria-pressed={prefs.log}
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
                  setViewport((prev) =>
                    highEndViewport(prev, sampleRate, prefs.log, 14_000),
                  )
                }
              >
                {highEndLabel}
              </button>
              {track.quality?.cutoff_hz != null && (
                <button
                  type="button"
                  className="chip"
                  aria-pressed={prefs.showCutoff}
                  onClick={onToggleCutoff}
                >
                  Cutoff
                </button>
              )}
              <button
                type="button"
                className="chip"
                aria-pressed={showEvidence}
                title="Highlight forensic cues on the spectrogram (missing band, shelves, Opus wash, model windows, frame grid)"
                onClick={() => setEvidenceOverride(!showEvidence)}
              >
                Evidence
              </button>
              <button
                type="button"
                className="chip"
                aria-pressed={showProfile}
                title="Show aligned Mean and 99th-percentile Peak-Hold spectrum profile beside the spectrogram"
                onClick={() => setProfileOverride(!showProfile)}
              >
                Profile
              </button>
              <button
                type="button"
                className="chip"
                aria-pressed={prefs.showGuides}
                title="Show 16, 18, and 20 kHz reference lines"
                onClick={onToggleGuides}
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
                onClick={() => setViewport(FULL_VIEWPORT)}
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
          </div>

          {anyAnalyzing && (
            <div
              className="inspect-analysis-status"
              role="status"
              aria-live="polite"
            >
              <div className="inspect-analysis-row">
                <span className="inspect-analysis-label">{analysisLabel}</span>
                <span className="dim small num">
                  {trackMapStatus
                    ? trackMapStatus.estimate
                    : totalSteps > 1
                      ? `${Math.min(completedSteps + 1, totalSteps)} of ${totalSteps}`
                      : undefined}
                </span>
              </div>
              <div
                className="progress-track"
                role="progressbar"
                aria-label={analysisLabel}
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={analysisPercent}
              >
                <div
                  className={`progress-fill${
                    analysisPercent === undefined
                      ? " progress-indeterminate"
                      : " progress-partial"
                  }`}
                  style={
                    analysisPercent === undefined
                      ? undefined
                      : { width: `${analysisPercent}%` }
                  }
                />
              </div>
            </div>
          )}

          <ExpandedScrubber
            track={track}
            viewport={viewport}
            onViewportChange={setViewport}
            layers={prefs.layers}
            hoverSec={hoverSec}
            onHoverSec={setHoverSec}
            leadingSilenceMs={details?.loudness?.leading_silence_ms ?? null}
          />

          {track.missing_since === null || specImage !== undefined ? (
            <InteractiveSpectrogram
              track={track}
              log={prefs.log}
              viewport={viewport}
              onViewportChange={setViewport}
              showCutoff={prefs.showCutoff}
              showGuides={prefs.showGuides}
              showEvidence={showEvidence}
              showProfile={showProfile}
              forensics={forensics}
              forensicsLoading={forensicsLoading}
              hoverSec={hoverSec}
              onHoverSec={setHoverSec}
            />
          ) : null}

          <p className="inspect-hint dim small">
            Scroll or pinch to zoom · Shift+scroll for frequency · Option+scroll
            for time · Drag to pan · Click to seek · Double-click to reset
          </p>
        </section>

        <div className="inspect-details-layout">
          {analyzed && track.quality && (
            <section
              className="details-section inspect-quality-card"
              aria-label="Quality analysis"
            >
              <h4>
                <span>Quality</span>
                <InfoButton topic="quality" />
                <span className="dim small inspect-card-meta">
                  Analyzed {formatDateTime(track.quality.analyzed_at)}
                </span>
              </h4>
              <dl className="facts">
                <div>
                  <dt>Verdict</dt>
                  <dd>
                    <VerdictBadge quality={track.quality} />
                  </dd>
                </div>
                <div>
                  <dt>Review</dt>
                  <dd>{REVIEW_LABEL[track.quality.review]}</dd>
                </div>
                <div>
                  <dt>Cutoff</dt>
                  <dd className="num">
                    {formatHz(track.quality.cutoff_hz) || "None found"}
                  </dd>
                </div>
                <div>
                  <dt>Confidence</dt>
                  <dd className="num">
                    {formatPercent(track.quality.confidence) || "Unknown"}
                  </dd>
                </div>
                {track.quality.model && (
                  <SecondOpinionFacts quality={track.quality} />
                )}
              </dl>
              {track.quality.reason && (
                <p className="reason">{track.quality.reason}</p>
              )}
              <p className="dim small inspect-card-note">
                Verdicts only flag tracks. Listen and compare the spectrogram
                before you replace a file; Overtone never deletes or moves it.
              </p>
            </section>
          )}

          <TrackDetailsPanel track={track} />
        </div>
      </div>
    </div>
  );
}

/** Dedicated full-page track inspection view with synced expanded scrubber and pan/zoom spectrogram. */
export function TrackInspectView() {
  const view = useUi((s) => s.view);
  const inspectedTrackId = useUi((s) => s.inspectedTrackId);
  const track = useLibrary((s) =>
    inspectedTrackId === null ? undefined : s.tracks.get(inspectedTrackId),
  );
  const [log, setLog] = useState(false);
  const [showCutoff, setShowCutoff] = useState(true);
  const [showGuides, setShowGuides] = useState(false);
  const [layers, setLayers] = useState<ScrubberLayers>(DEFAULT_SCRUBBER_LAYERS);

  if (!track) {
    return (
      <div className="view inspect-view">
        <header className="inspect-header">
          <button
            type="button"
            className="btn btn-small"
            onClick={() => closeTrackInspect()}
          >
            <ArrowLeft size={14} aria-hidden="true" />
            Back
          </button>
        </header>
        <p className="empty">Select a track to inspect.</p>
      </div>
    );
  }

  const sampleRate = track.properties.sample_rate_hz ?? 44_100;

  return (
    <TrackInspectBody
      key={track.id}
      track={track}
      isActive={view === "inspect"}
      prefs={{ log, showCutoff, showGuides, layers }}
      onToggleLog={(nextLog, currentViewport) => {
        const converted = convertFreqScale(
          currentViewport,
          sampleRate,
          log,
          nextLog,
        );
        setLog(nextLog);
        return converted;
      }}
      onToggleCutoff={() => setShowCutoff((v) => !v)}
      onToggleGuides={() => setShowGuides((v) => !v)}
      onToggleLayer={(layer) =>
        setLayers((prev) => ({ ...prev, [layer]: !prev[layer] }))
      }
    />
  );
}
