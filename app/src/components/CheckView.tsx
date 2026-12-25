import {
  Archive,
  ArrowLeft,
  ChevronLeft,
  ChevronRight,
  FileAudio,
  FolderOpen,
  FolderSearch,
  Pause,
  Play,
  RotateCcw,
  ScanSearch,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { useHotkeys } from "react-hotkeys-hook";
import { formatDuration, formatHz, formatPercent } from "../lib/format";
import { frequencyFraction, nyquist } from "../lib/frequency";
import {
  isAndroid,
  listenForAndroidCheckPicks,
  openAndroidCheckPicker,
  fileManagerName,
} from "../lib/platform";
import { errorMessage } from "../lib/backend";
import { notifyError } from "../store/toasts";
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
import type { CheckedFile, Track } from "../lib/types";
import {
  cancelCheck,
  checkSpectrogramKey,
  chooseCheckFiles,
  chooseCheckFolders,
  clearCheck,
  closeCheckInspect,
  ensureCheckForensics,
  filteredCheckItems,
  isFlaggedVerdict,
  loadCheckSpectrogram,
  loadCheckWaveform,
  openCheckInspect,
  revealCheckFile,
  runCheck,
  setCheckFilter,
  stepCheckInspect,
  useCheck,
  type CheckFilter,
} from "../store/check";
import {
  playCheckedItem,
  playCheckedItemAt,
  togglePlay,
  usePlayer,
} from "../store/player";
import { useViewCommands } from "../menu/registry";
import { useUi } from "../store/ui";
import { VerdictBadge } from "./Badges";
import { SecondOpinionFacts } from "./Inspector";
import {
  InteractiveSpectrogram,
  type ExternalSpectrogramSource,
} from "./InteractiveSpectrogram";
import { InfoButton } from "./InfoButton";
import { CheckIcon } from "./icons";

function formatCheckedAudio(item: CheckedFile): string {
  const parts: string[] = [];
  if (item.format) parts.push(item.format.toUpperCase());
  if (item.sample_rate_hz) {
    const khz = item.sample_rate_hz / 1000;
    parts.push(`${Number.isInteger(khz) ? khz : khz.toFixed(1)} kHz`);
  }
  if (item.bits_per_sample) {
    parts.push(`${item.bits_per_sample}-bit`);
  } else if (item.bitrate_kbps) {
    parts.push(`${item.bitrate_kbps} kbps`);
  }
  return parts.join(" · ") || "—";
}

function formatFileSize(bytes: number): string {
  if (bytes >= 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }
  if (bytes >= 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }
  if (bytes >= 1024) {
    return `${Math.round(bytes / 1024)} KB`;
  }
  return `${bytes} B`;
}

/**
 * Builds a minimal read-only `Track` adapter so `InteractiveSpectrogram` can
 * render a checked file without importing it into the library.
 */
function asSyntheticTrack(item: CheckedFile): Track {
  return {
    id: -item.id,
    path: item.source_path,
    file_size: item.file_size,
    modified_at: 0,
    added_at: 0,
    audio_hash: null,
    missing_since: null,
    tags: {
      title: item.display_path,
      artist: null,
      album: null,
      album_artist: null,
      remixer: null,
      label: null,
      genre: null,
      comment: null,
      grouping: null,
      catalog_number: null,
      isrc: null,
      release_date: null,
      year: null,
      track_number: null,
      disc_number: null,
      bpm: null,
      key: null,
    },
    properties: {
      format: item.format,
      duration_ms: item.duration_ms,
      sample_rate_hz: item.sample_rate_hz,
      channels: item.channels,
      bit_depth: item.bits_per_sample,
      bitrate_kbps: item.bitrate_kbps,
    },
    quality: item.report,
    key_bpm: {
      bpm: null,
      bpm_source: null,
      key: null,
      key_source: null,
      bpm_disagrees: false,
      key_disagrees: false,
      bpm_review: null,
      readings: [],
    },
    vibes: [],
  };
}

function CheckInspectBody({
  item,
  isActive,
}: {
  item: CheckedFile;
  isActive: boolean;
}) {
  const [log, setLog] = useState(false);
  const [showCutoff, setShowCutoff] = useState(true);
  const [showGuides, setShowGuides] = useState(true);
  const [viewport, setViewport] = useState<InspectViewport>(FULL_VIEWPORT);
  const [hoverSec, setHoverSec] = useState<number | null>(null);

  const flagged = isFlaggedVerdict(item.report.verdict);
  const [evidenceOverride, setEvidenceOverride] = useState<boolean | null>(
    null,
  );
  const [profileOverride, setProfileOverride] = useState<boolean | null>(null);
  const showEvidence = evidenceOverride ?? flagged;
  const showProfile = profileOverride ?? flagged;

  const items = useCheck((s) => s.items);
  const filter = useCheck((s) => s.filter);
  const visible = useMemo(
    () => filteredCheckItems(items, filter),
    [items, filter],
  );
  const index = visible.findIndex((entry) => entry.id === item.id);
  const hasPrev = index > 0;
  const hasNext = index >= 0 && index < visible.length - 1;

  const currentCheckId = usePlayer((s) => s.currentCheckId);
  const playing = usePlayer((s) => s.playing);
  const isPlayingThis = currentCheckId === item.id && playing;

  const specKey = checkSpectrogramKey(item.id, log);
  const specImage = useCheck((s) => s.spectrograms.get(specKey));
  const specLoading = useCheck((s) => s.loadingSpectrograms.has(specKey));
  const forensics = useCheck((s) => s.forensics.get(item.id));
  const forensicsLoading = useCheck((s) => s.loadingForensics.has(item.id));

  const sampleRate = item.sample_rate_hz ?? 44_100;
  const zoomed = isViewportZoomed(viewport);
  const tZoom = timeZoomFactor(viewport);
  const fZoom = freqZoomFactor(viewport);
  const highEndStart = frequencyFraction(14_000, sampleRate, log);
  const highEndActive =
    isFreqZoomed(viewport) &&
    viewport.freqEnd >= 0.999 &&
    Math.abs(viewport.freqStart - highEndStart) < 0.02;
  const highEndLabel = `14–${Math.round(nyquist(sampleRate) / 1000)} kHz`;

  useEffect(() => {
    void loadCheckWaveform(item.id);
  }, [item.id]);

  useEffect(() => {
    if (showEvidence || showProfile) {
      void ensureCheckForensics(item.id);
    }
  }, [item.id, showEvidence, showProfile]);

  const setLogScale = (nextLog: boolean) => {
    setViewport((prev) => convertFreqScale(prev, sampleRate, log, nextLog));
    setLog(nextLog);
  };

  const zoomBy = (factor: number) => {
    setViewport((prev) =>
      zoomViewport(prev, { timeFactor: factor, freqFactor: factor }),
    );
  };

  useViewCommands(isActive, {
    "spectrogram.zoomIn": { run: () => zoomBy(1.5) },
    "spectrogram.zoomOut": { run: () => zoomBy(1 / 1.5), enabled: zoomed },
    "spectrogram.reset": {
      run: () => setViewport(FULL_VIEWPORT),
      enabled: zoomed,
    },
    "spectrogram.log": { run: () => setLogScale(!log), checked: log },
    "spectrogram.cutoff": {
      run: () => setShowCutoff((v) => !v),
      enabled: item.report.cutoff_hz != null,
      checked: showCutoff,
    },
    "spectrogram.evidence": {
      run: () => setEvidenceOverride(!showEvidence),
      checked: showEvidence,
    },
    "spectrogram.profile": {
      run: () => setProfileOverride(!showProfile),
      checked: showProfile,
    },
    "spectrogram.guides": {
      run: () => setShowGuides((v) => !v),
      checked: showGuides,
    },
  });

  useHotkeys("l", () => setLogScale(!log), {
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
  useHotkeys("[", () => stepCheckInspect(-1), {
    scopes: "inspector",
    enabled: isActive && hasPrev,
    useKey: true,
  });
  useHotkeys("]", () => stepCheckInspect(1), {
    scopes: "inspector",
    enabled: isActive && hasNext,
    useKey: true,
  });
  useHotkeys(
    "escape",
    () => {
      if (isViewportZoomed(viewport)) setViewport(FULL_VIEWPORT);
      else closeCheckInspect();
    },
    { scopes: "inspector", enabled: isActive },
  );

  const syntheticTrack = useMemo(() => asSyntheticTrack(item), [item]);
  const externalSource = useMemo<ExternalSpectrogramSource>(
    () => ({
      key: specKey,
      title: item.display_path,
      image: specImage,
      load: () => loadCheckSpectrogram(item.id, log),
      isCurrent: currentCheckId === item.id,
      onSeek: (sec) => playCheckedItemAt(item, sec),
    }),
    [specKey, item, specImage, log, currentCheckId],
  );

  const handlePlayToggle = () => {
    if (currentCheckId === item.id) togglePlay();
    else playCheckedItem(item);
  };

  const android = isAndroid();

  return (
    <div className="view inspect-view">
      <header className="inspect-header">
        <div className="inspect-header-left">
          <button
            type="button"
            className="btn btn-small"
            onClick={() => closeCheckInspect()}
          >
            <ArrowLeft size={14} aria-hidden="true" />
            Check
          </button>
          <button
            type="button"
            className="icon-button play-button"
            aria-label={isPlayingThis ? "Pause this file" : "Play this file"}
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
              <h1 className="inspect-title truncate" title={item.display_path}>
                {item.display_path}
              </h1>
              <VerdictBadge quality={item.report} />
            </div>
            <p
              className="inspect-subtitle dim truncate"
              title={item.source_path}
            >
              {item.archive_entry
                ? `Archive: ${item.source_path}`
                : item.source_path}
            </p>
          </div>
        </div>
        <div className="inspect-header-right">
          {!android && (
            <button
              type="button"
              className="btn btn-small"
              onClick={() => void revealCheckFile(item.id)}
              title={
                item.archive_entry
                  ? `Reveal archive in ${fileManagerName()}`
                  : `Reveal file in ${fileManagerName()}`
              }
            >
              <FolderOpen size={14} aria-hidden="true" />
              {item.archive_entry ? "Reveal archive" : "Reveal"}
            </button>
          )}
          {visible.length > 1 && (
            <div className="inspect-step-group">
              <button
                type="button"
                className="icon-button"
                aria-label="Previous file ([)"
                title="Previous file ([)"
                disabled={!hasPrev}
                onClick={() => stepCheckInspect(-1)}
              >
                <ChevronLeft size={16} aria-hidden="true" />
              </button>
              <span className="dim small num">
                {index + 1} / {visible.length}
              </span>
              <button
                type="button"
                className="icon-button"
                aria-label="Next file (])"
                title="Next file (])"
                disabled={!hasNext}
                onClick={() => stepCheckInspect(1)}
              >
                <ChevronRight size={16} aria-hidden="true" />
              </button>
            </div>
          )}
        </div>
      </header>

      <div
        className="inspect-toolbar"
        role="toolbar"
        aria-label="Spectrogram controls"
      >
        <div className="inspect-toolbar-group">
          <div className="segmented">
            <button
              type="button"
              aria-pressed={!log}
              onClick={() => setLogScale(false)}
            >
              Linear
            </button>
            <button
              type="button"
              aria-pressed={log}
              onClick={() => setLogScale(true)}
            >
              Log
            </button>
          </div>
          <div className="inspect-zoom-group">
            <button
              type="button"
              className="btn btn-small"
              aria-label="Zoom out (-)"
              title="Zoom out (-)"
              disabled={!zoomed}
              onClick={() => zoomBy(1 / 1.5)}
            >
              <ZoomOut size={14} aria-hidden="true" />
            </button>
            <button
              type="button"
              className="btn btn-small"
              aria-label="Zoom in (+)"
              title="Zoom in (+)"
              onClick={() => zoomBy(1.5)}
            >
              <ZoomIn size={14} aria-hidden="true" />
            </button>
            <button
              type="button"
              className={`btn btn-small${highEndActive ? " active" : ""}`}
              onClick={() =>
                setViewport(
                  highEndActive
                    ? FULL_VIEWPORT
                    : highEndViewport(viewport, sampleRate, log),
                )
              }
            >
              {highEndLabel}
            </button>
            <button
              type="button"
              className="btn btn-small"
              aria-label="Reset zoom (0)"
              title="Reset zoom (0)"
              disabled={!zoomed}
              onClick={() => setViewport(FULL_VIEWPORT)}
            >
              <RotateCcw size={13} aria-hidden="true" />
              Reset
            </button>
            {zoomed && (
              <span className="dim small num">
                {tZoom.toFixed(1)}× T · {fZoom.toFixed(1)}× F
              </span>
            )}
          </div>
        </div>
        <div className="inspect-toolbar-group">
          <button
            type="button"
            className={`btn btn-small${showCutoff ? " active" : ""}`}
            aria-pressed={showCutoff}
            onClick={() => setShowCutoff((v) => !v)}
          >
            Cutoff
          </button>
          <button
            type="button"
            className={`btn btn-small${showGuides ? " active" : ""}`}
            aria-pressed={showGuides}
            onClick={() => setShowGuides((v) => !v)}
          >
            Guides
          </button>
          <button
            type="button"
            className={`btn btn-small${showEvidence ? " active" : ""}`}
            aria-pressed={showEvidence}
            onClick={() => setEvidenceOverride(!showEvidence)}
          >
            Evidence
          </button>
          <button
            type="button"
            className={`btn btn-small${showProfile ? " active" : ""}`}
            aria-pressed={showProfile}
            onClick={() => setProfileOverride(!showProfile)}
          >
            Profile
          </button>
        </div>
      </div>

      {specLoading && (
        <div className="inspect-analysis-bar" role="status">
          <span className="small dim">Rendering spectrogram…</span>
        </div>
      )}

      <div className="inspect-stage">
        <InteractiveSpectrogram
          track={syntheticTrack}
          log={log}
          viewport={viewport}
          onViewportChange={setViewport}
          showCutoff={showCutoff}
          showGuides={showGuides}
          showEvidence={showEvidence}
          showProfile={showProfile}
          forensics={forensics}
          forensicsLoading={forensicsLoading}
          hoverSec={hoverSec}
          onHoverSec={setHoverSec}
          external={externalSource}
        />
      </div>

      <div className="inspect-cards">
        <section className="inspect-card">
          <div className="inspect-card-head">
            <h2 className="inspector-heading">Quality analysis</h2>
            <InfoButton topic="quality" />
            <VerdictBadge quality={item.report} />
          </div>
          <dl className="facts">
            <dt>Cutoff</dt>
            <dd className="num">{formatHz(item.report.cutoff_hz)}</dd>
            <dt>Confidence</dt>
            <dd className="num">{formatPercent(item.report.confidence)}</dd>
            {item.report.model && <SecondOpinionFacts quality={item.report} />}
          </dl>
          {item.report.reason && <p className="reason">{item.report.reason}</p>}
        </section>

        <section className="inspect-card">
          <h2 className="inspector-heading">File</h2>
          <dl className="facts">
            <dt>Audio</dt>
            <dd className="num">{formatCheckedAudio(item)}</dd>
            <dt>Duration</dt>
            <dd className="num">{formatDuration(item.duration_ms)}</dd>
            <dt>Size</dt>
            <dd className="num">{formatFileSize(item.file_size)}</dd>
            {item.decoded_with_ffmpeg && (
              <>
                <dt>Decoder</dt>
                <dd>ffmpeg fallback</dd>
              </>
            )}
            <dt>Source</dt>
            <dd className="mono small" style={{ wordBreak: "break-all" }}>
              {item.source_path}
            </dd>
            {item.archive_entry && (
              <>
                <dt>Entry</dt>
                <dd className="mono small" style={{ wordBreak: "break-all" }}>
                  {item.archive_entry}
                </dd>
              </>
            )}
          </dl>
        </section>
      </div>
    </div>
  );
}

export function CheckView() {
  const android = isAndroid();
  const isActive = useUi((s) => s.view === "check");
  const running = useCheck((s) => s.running);
  const phase = useCheck((s) => s.phase);
  const done = useCheck((s) => s.done);
  const total = useCheck((s) => s.total);
  const current = useCheck((s) => s.current);
  const items = useCheck((s) => s.items);
  const failures = useCheck((s) => s.failures);
  const report = useCheck((s) => s.report);
  const filter = useCheck((s) => s.filter);
  const inspectedId = useCheck((s) => s.inspectedId);

  const currentCheckId = usePlayer((s) => s.currentCheckId);
  const playing = usePlayer((s) => s.playing);

  const inspectedItem = useMemo(
    () =>
      inspectedId === null
        ? undefined
        : items.find((item) => item.id === inspectedId),
    [items, inspectedId],
  );

  const counts = useMemo(() => {
    const c = {
      all: items.length,
      flagged: 0,
      pass: 0,
      warning: 0,
      suspect: 0,
      inconclusive: 0,
      unchecked: 0,
    };
    for (const item of items) {
      c[item.report.verdict] += 1;
      if (isFlaggedVerdict(item.report.verdict)) c.flagged += 1;
    }
    return c;
  }, [items]);

  const visible = useMemo(
    () => filteredCheckItems(items, filter),
    [items, filter],
  );

  // True while an Android picker is open or its files are being copied.
  const [picking, setPicking] = useState(false);
  const busy = running || picking;

  useEffect(() => {
    if (!android) return;
    return listenForAndroidCheckPicks(
      (pick) => {
        setPicking(false);
        if (!pick) return;
        if (pick.paths.length === 0) {
          notifyError("Couldn't read the selected files.");
          return;
        }
        void runCheck(
          pick.paths,
          pick.failed.map((path) => ({
            path,
            reason: "Couldn't read this file.",
          })),
        );
      },
      (err) => {
        setPicking(false);
        notifyError(errorMessage(err));
      },
    );
  }, [android]);

  if (inspectedItem) {
    return (
      <CheckInspectBody
        key={inspectedItem.id}
        item={inspectedItem}
        isActive={isActive}
      />
    );
  }

  const pickFilesOrArchives = async () => {
    if (android) {
      setPicking(openAndroidCheckPicker("files"));
      return;
    }
    await chooseCheckFiles();
  };

  const pickFolders = async () => {
    if (android) {
      setPicking(openAndroidCheckPicker("folder"));
      return;
    }
    await chooseCheckFolders();
  };

  const progressText =
    phase === "extracting"
      ? `Extracting${current ? `: ${current}` : "…"}`
      : phase === "discovering"
        ? `Discovering files${current ? `: ${current}` : "…"}`
        : total > 0
          ? `Checking ${done} of ${total}${current ? `: ${current}` : ""}`
          : "Checking…";

  const filterButtons: { id: CheckFilter; label: string; count: number }[] = [
    { id: "all", label: "All", count: counts.all },
    { id: "flagged", label: "Flagged", count: counts.flagged },
    { id: "pass", label: "Pass", count: counts.pass },
    { id: "warning", label: "Warning", count: counts.warning },
    { id: "suspect", label: "Suspect", count: counts.suspect },
    { id: "inconclusive", label: "Inconclusive", count: counts.inconclusive },
    { id: "unchecked", label: "Unchecked", count: counts.unchecked },
  ];

  const hasResults = items.length > 0 || failures.length > 0 || report !== null;

  return (
    <div className="view check-view">
      <header className="view-header">
        <div>
          <h1 className="view-title">Check</h1>
          <p className="dim small">
            Check audio quality of files, folders, or archives (.zip, .7z)
            without importing into your library.
          </p>
        </div>
        <div className="toolbar-actions">
          {/* Before the first check, the drop area has these buttons. */}
          {(running || hasResults) && (
            <>
              <button
                type="button"
                className="btn btn-primary"
                disabled={busy}
                onClick={() => void pickFilesOrArchives()}
              >
                <FileAudio size={15} aria-hidden="true" />
                Check files / archives…
              </button>
              <button
                type="button"
                className="btn"
                disabled={busy}
                onClick={() => void pickFolders()}
              >
                <FolderSearch size={15} aria-hidden="true" />
                Check folder…
              </button>
            </>
          )}
          {running && (
            <button
              type="button"
              className="btn"
              onClick={() => void cancelCheck()}
            >
              Cancel
            </button>
          )}
          {!running && hasResults && (
            <button
              type="button"
              className="btn"
              onClick={() => void clearCheck()}
            >
              <X size={14} aria-hidden="true" />
              Clear
            </button>
          )}
        </div>
      </header>

      {running && (
        <div className="check-progress" role="status" aria-live="polite">
          <div className="check-progress-row">
            <span className="small truncate">{progressText}</span>
            {phase === "analyzing" && total > 0 && (
              <span className="small dim num">
                {Math.round((done / total) * 100)}%
              </span>
            )}
          </div>
          <div className="progress-track">
            <div
              className={`progress-fill${phase !== "analyzing" || total === 0 ? " indeterminate" : ""}`}
              style={
                phase === "analyzing" && total > 0
                  ? { width: `${Math.min(100, (done / total) * 100)}%` }
                  : undefined
              }
            />
          </div>
        </div>
      )}

      {failures.length > 0 && (
        <div className="check-failures" role="alert">
          <p className="small">
            <strong>
              Skipped {failures.length}{" "}
              {failures.length === 1 ? "item" : "items"}:
            </strong>{" "}
            {failures
              .slice(0, 3)
              .map((f) => `${f.path} (${f.reason})`)
              .join("; ")}
            {failures.length > 3 ? ` +${failures.length - 3} more` : ""}
          </p>
        </div>
      )}

      {!running && !hasResults && (
        <div className="check-empty">
          <CheckIcon size={36} className="dim" aria-hidden="true" />
          <h2>
            {android
              ? "Choose files, folders, or archives to check"
              : "Drop files, folders, or archives here"}
          </h2>
          <p className="dim small">
            Supports FLAC, WAV, AIFF, ALAC, MP3, AAC, and .zip / .7z archives.
            Nothing is imported, moved, or modified.
          </p>
          <div className="check-empty-actions">
            <button
              type="button"
              className="btn btn-primary"
              disabled={busy}
              onClick={() => void pickFilesOrArchives()}
            >
              <FileAudio size={15} aria-hidden="true" />
              Choose files / archives…
            </button>
            <button
              type="button"
              className="btn"
              disabled={busy}
              onClick={() => void pickFolders()}
            >
              <FolderSearch size={15} aria-hidden="true" />
              Choose folder…
            </button>
          </div>
        </div>
      )}

      {items.length > 0 && (
        <>
          <div
            className="check-filters"
            role="tablist"
            aria-label="Filter results"
          >
            {filterButtons
              .filter(
                (btn) =>
                  btn.id === "all" ||
                  btn.id === "flagged" ||
                  btn.count > 0 ||
                  filter === btn.id,
              )
              .map((btn) => (
                <button
                  key={btn.id}
                  type="button"
                  role="tab"
                  aria-selected={filter === btn.id}
                  className={`chip${filter === btn.id ? " active" : ""}`}
                  onClick={() => setCheckFilter(btn.id)}
                >
                  {btn.label} <span className="num dim">{btn.count}</span>
                </button>
              ))}
            {report && (
              <span className="dim small num check-elapsed">
                {(report.elapsed_ms / 1000).toFixed(1)} s
              </span>
            )}
          </div>

          <div className="check-table-wrap">
            <table className="check-table">
              <thead>
                <tr>
                  <th>Verdict</th>
                  <th>File</th>
                  <th>Audio</th>
                  <th>Cutoff</th>
                  <th>Reason</th>
                  <th aria-label="Actions" />
                </tr>
              </thead>
              <tbody>
                {visible.map((item) => {
                  const isPlayingThis = currentCheckId === item.id && playing;
                  return (
                    <tr
                      key={item.id}
                      className="check-row"
                      tabIndex={0}
                      onClick={() => openCheckInspect(item.id)}
                      onKeyDown={(event) => {
                        if (event.key === "Enter" || event.key === " ") {
                          event.preventDefault();
                          event.stopPropagation();
                          openCheckInspect(item.id);
                        }
                      }}
                    >
                      <td>
                        <VerdictBadge quality={item.report} />
                      </td>
                      <td className="check-file-cell">
                        <span
                          className="check-file-name"
                          title={item.display_path}
                        >
                          {item.archive_entry && (
                            <Archive
                              size={13}
                              className="dim check-archive-icon"
                              aria-hidden="true"
                            />
                          )}
                          <span className="truncate">{item.display_path}</span>
                        </span>
                      </td>
                      <td className="num small dim">
                        {formatCheckedAudio(item)}
                      </td>
                      <td className="num small">
                        {formatHz(item.report.cutoff_hz)}
                      </td>
                      <td
                        className="small dim check-reason-cell"
                        title={item.report.reason ?? ""}
                      >
                        {item.report.reason ?? "—"}
                      </td>
                      <td
                        className="check-actions-cell"
                        onClick={(event) => event.stopPropagation()}
                      >
                        <button
                          type="button"
                          className="icon-button small"
                          aria-label={
                            isPlayingThis
                              ? `Pause ${item.display_path}`
                              : `Play ${item.display_path}`
                          }
                          title={isPlayingThis ? "Pause" : "Play"}
                          onClick={() => {
                            if (currentCheckId === item.id) togglePlay();
                            else playCheckedItem(item);
                          }}
                        >
                          {isPlayingThis ? (
                            <Pause size={14} aria-hidden="true" />
                          ) : (
                            <Play size={14} aria-hidden="true" />
                          )}
                        </button>
                        <button
                          type="button"
                          className="icon-button small"
                          aria-label={`Inspect ${item.display_path}`}
                          title="Inspect spectrogram & forensics"
                          onClick={() => openCheckInspect(item.id)}
                        >
                          <ScanSearch size={14} aria-hidden="true" />
                        </button>
                        {!android && (
                          <button
                            type="button"
                            className="icon-button small"
                            aria-label={
                              item.archive_entry
                                ? `Reveal archive for ${item.display_path}`
                                : `Reveal ${item.display_path} in ${fileManagerName()}`
                            }
                            title={
                              item.archive_entry
                                ? `Reveal archive in ${fileManagerName()}`
                                : `Reveal in ${fileManagerName()}`
                            }
                            onClick={() => void revealCheckFile(item.id)}
                          >
                            <FolderOpen size={14} aria-hidden="true" />
                          </button>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            {visible.length === 0 && (
              <p className="dim small check-no-matches">
                No files match this filter.
              </p>
            )}
          </div>
        </>
      )}
    </div>
  );
}
