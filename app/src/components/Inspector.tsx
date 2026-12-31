import { Maximize2, X } from "lucide-react";
import { useEffect, useState } from "react";
import { useHotkeys } from "react-hotkeys-hook";
import { useViewCommands } from "../menu/registry";
import { errorMessage, imageSrc } from "../lib/backend";
import { isFlaggedVerdict } from "../lib/filter";
import {
  formatAudio,
  formatDateTime,
  formatHz,
  formatModelOpinion,
  formatPercent,
  MODEL_TRANSCODE_THRESHOLD,
  REVIEW_LABEL,
  trackTitle,
  VERDICT_LABEL,
} from "../lib/format";
import {
  DEFAULT_FRAME_HEIGHT,
  frequencyFraction,
  frequencyTicks,
  nyquist,
} from "../lib/frequency";
import { levelTicks, paletteGradient, timeTicks } from "../lib/spectrogramAxes";
import type { QualityReport, ReviewStatus, Track } from "../lib/types";
import { reviewTrack } from "../store/actions";
import { runAudit, useJobs } from "../store/jobs";
import {
  loadSpectrogram,
  prefetchSpectrogram,
  spectrogramKey,
  useLibrary,
} from "../store/library";
import { useVisibleIds } from "../store/selectors";
import {
  activeTable,
  openTrackInspect,
  setInspectorOpen,
  useUi,
  type TableKey,
} from "../store/ui";
import { VerdictBadge } from "./Badges";
import { TrackDetailsPanel } from "./TrackDetailsPanel";
import { InfoButton } from "./InfoButton";

const DEFAULT_FRAME_WIDTH = 250;
/** Height the cutoff label needs above its line, in CSS pixels. */
const CUTOFF_LABEL_ROOM_PX = 20;

/**
 * The spectral rules' own verdict beside the trained model's opinion, for
 * lossless files the model scored. The row of whichever check disagrees
 * with the final verdict is marked, and the reason explains why.
 */
export function SecondOpinionFacts({ quality }: { quality: QualityReport }) {
  const model = quality.model;
  if (!model) return null;
  const spectral = quality.spectral_verdict;
  const spectralFlags = isFlaggedVerdict(spectral);
  const modelFlags = model.transcode_probability >= MODEL_TRANSCODE_THRESHOLD;
  const disagree = spectral != null && spectralFlags !== modelFlags;
  return (
    <>
      {spectral != null && (
        <div className={disagree ? "fact-disagree" : undefined}>
          <dt>Spectral check</dt>
          <dd>
            {VERDICT_LABEL[spectral]}
            {quality.spectral_confidence != null && (
              <span className="num dim">
                {" "}
                · {formatPercent(quality.spectral_confidence)}
              </span>
            )}
          </dd>
        </div>
      )}
      <div className={disagree ? "fact-wide fact-disagree" : "fact-wide"}>
        <dt title={model.model}>Trained model</dt>
        <dd className="num">{formatModelOpinion(model)}</dd>
      </div>
    </>
  );
}

export function useElementSize() {
  const [element, setElement] = useState<HTMLElement | null>(null);
  const [size, setSize] = useState({
    width: DEFAULT_FRAME_WIDTH,
    height: DEFAULT_FRAME_HEIGHT,
  });
  useEffect(() => {
    if (!element || typeof ResizeObserver === "undefined") return;
    const measure = () => {
      const { width, height } = element.getBoundingClientRect();
      if (width > 0 && height > 0) {
        setSize((prev) =>
          Math.round(prev.width) === Math.round(width) &&
          Math.round(prev.height) === Math.round(height)
            ? prev
            : { width, height },
        );
      }
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [element]);
  return [setElement, size] as const;
}

function FrequencyAxis({
  sampleRate,
  log,
  height,
}: {
  sampleRate: number;
  log: boolean;
  height: number;
}) {
  return (
    <div className="freq-axis" aria-hidden="true">
      {frequencyTicks(sampleRate, log, height).map((tick) => (
        <span
          key={tick.hz}
          className="freq-tick"
          style={{ bottom: `${tick.fraction * 100}%` }}
        >
          {tick.label} kHz
        </span>
      ))}
    </div>
  );
}

function TimeAxis({
  durationMs,
  width,
}: {
  durationMs: number | null;
  width: number;
}) {
  const ticks = durationMs ? timeTicks(durationMs / 1000, width) : [];
  return (
    <div className="time-axis" aria-hidden="true">
      {ticks.map((tick) => (
        <span
          key={tick.label}
          className="time-tick"
          style={{ left: `${tick.fraction * 100}%` }}
        >
          {tick.label}
        </span>
      ))}
    </div>
  );
}

/** Spek's colour bar: the palette with dB labels, 0 dB at the top. */
export function LevelScale({ height }: { height: number }) {
  return (
    <div className="level-scale" aria-hidden="true">
      <div
        className="level-bar"
        style={{ backgroundImage: paletteGradient() }}
      />
      <div className="level-ticks">
        {levelTicks(height).map((tick) => (
          <span
            key={tick.label}
            className="level-tick"
            style={{ top: `${tick.fraction * 100}%` }}
          >
            {tick.label}
          </span>
        ))}
      </div>
    </div>
  );
}

function Spectrogram({ track, log }: { track: Track; log: boolean }) {
  const key = spectrogramKey(track.id, log);
  const image = useLibrary((s) => s.spectrograms.get(key));
  const [failed, setFailed] = useState<{ key: string; message: string } | null>(
    null,
  );
  const [frameRef, frame] = useElementSize();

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
  const cutoff = track.quality?.cutoff_hz ?? null;
  const cutoffFraction =
    cutoff === null ? null : frequencyFraction(cutoff, sampleRate, log);
  // Near the top edge the label won't fit above the line, so it goes below.
  const labelBelow =
    cutoffFraction !== null &&
    (1 - cutoffFraction) * frame.height < CUTOFF_LABEL_ROOM_PX;
  const error = failed?.key === key ? failed.message : null;

  return (
    <figure className="spectrogram">
      <FrequencyAxis sampleRate={sampleRate} log={log} height={frame.height} />
      <div className="spectrogram-frame" ref={frameRef}>
        {image ? (
          <img
            src={imageSrc(image.path)}
            alt={`${log ? "Logarithmic" : "Linear"} spectrogram of ${trackTitle(track)}, up to ${formatHz(nyquist(sampleRate))}`}
          />
        ) : (
          <div className="spectrogram-placeholder">
            {error ? (
              <span className="error-text">{error}</span>
            ) : (
              "Rendering spectrogram…"
            )}
          </div>
        )}
        {cutoff !== null && cutoffFraction !== null && (
          <div
            className="cutoff-line"
            style={{ bottom: `${cutoffFraction * 100}%` }}
          >
            <span
              className={labelBelow ? "cutoff-label below" : "cutoff-label"}
            >
              Cutoff {formatHz(cutoff)}
            </span>
          </div>
        )}
      </div>
      <LevelScale height={frame.height} />
      <TimeAxis durationMs={track.properties.duration_ms} width={frame.width} />
    </figure>
  );
}

export const REVIEW_ACTIONS: {
  review: ReviewStatus;
  label: string;
  key: string;
}[] = [
  { review: "verified_ok", label: "Verify OK", key: "O" },
  { review: "replace_wanted", label: "Replace wanted", key: "R" },
  { review: "unreviewed", label: "Clear", key: "U" },
];

/** Quality details and review actions for the focused row of the active table. */
export function Inspector() {
  const tableKey = useUi((s) => activeTable(s));
  const cursor = useUi((s) =>
    tableKey ? s.tables[tableKey].selection.cursor : null,
  );
  const track = useLibrary((s) =>
    cursor === null ? undefined : s.tracks.get(cursor),
  );
  const auditing = useJobs((s) => s.audit.running);
  const [log, setLog] = useState(false);
  const reviewIds = useVisibleIds("review");
  const currentSpecLoaded = useLibrary((s) =>
    track ? s.spectrograms.has(spectrogramKey(track.id, log)) : false,
  );

  // Prefetch the next Needs review track's spectrogram once the current one is ready.
  useEffect(() => {
    if (tableKey !== "review" || !track || !currentSpecLoaded) return;
    const index = reviewIds.indexOf(track.id);
    const nextId = index >= 0 ? reviewIds[index + 1] : undefined;
    if (nextId !== undefined) prefetchSpectrogram(nextId, log);
  }, [tableKey, track, currentSpecLoaded, reviewIds, log]);

  const act = (review: ReviewStatus) => {
    if (track && tableKey)
      void reviewTrack(tableKey as TableKey, track.id, review);
  };
  const analyzed = track?.quality && track.quality.verdict !== "unchecked";

  useHotkeys("o", () => act("verified_ok"), {
    scopes: "inspector",
    enabled: Boolean(analyzed),
  });
  useHotkeys("r", () => act("replace_wanted"), {
    scopes: "inspector",
    enabled: Boolean(analyzed),
  });
  useHotkeys("u", () => act("unreviewed"), {
    scopes: "inspector",
    enabled: Boolean(analyzed),
  });
  const toggleLog = () => setLog((value) => !value);
  useHotkeys("l", toggleLog, { scopes: "inspector" });
  useViewCommands(track !== undefined, {
    "spectrogram.log": { run: toggleLog, checked: log },
  });

  return (
    <aside className="inspector" aria-label="Inspector">
      <header className="inspector-header">
        <h2>Inspector</h2>
        <div className="inspector-header-actions">
          {track && (
            <button
              type="button"
              className="icon-button"
              aria-label="Open full track inspector (Shift+I)"
              title="Open full track inspector (Shift+I)"
              onClick={() => openTrackInspect(track.id, tableKey ?? undefined)}
            >
              <Maximize2 size={15} aria-hidden="true" />
            </button>
          )}
          <button
            type="button"
            className="icon-button"
            aria-label="Close inspector (I)"
            onClick={() => setInspectorOpen(false)}
          >
            <X size={16} aria-hidden="true" />
          </button>
        </div>
      </header>
      {!track ? (
        <p className="empty">Select a track to inspect its quality.</p>
      ) : (
        <div className="inspector-body">
          <h3 className="inspector-title truncate" title={trackTitle(track)}>
            {trackTitle(track)}
          </h3>
          <p className="dim truncate" title={track.path}>
            {track.tags.artist ?? "Unknown artist"} ·{" "}
            {formatAudio(track.properties).label}{" "}
            {formatAudio(track.properties).detail}
          </p>
          {track.missing_since !== null && (
            <p className="banner banner-warn">
              The file is missing, so it can't be played or analyzed.
            </p>
          )}
          {!analyzed ? (
            <div className="inspector-unchecked">
              <p>Not analyzed yet.</p>
              <button
                type="button"
                className="btn"
                disabled={auditing || track.missing_since !== null}
                onClick={() => void runAudit([track.id])}
              >
                Analyze this track
              </button>
            </div>
          ) : (
            <>
              <dl className="facts">
                <div>
                  <dt>
                    Verdict <InfoButton topic="quality" />
                  </dt>
                  <dd>
                    <VerdictBadge quality={track.quality} />
                  </dd>
                </div>
                <div>
                  <dt>Review</dt>
                  <dd>{REVIEW_LABEL[track.quality?.review ?? "unreviewed"]}</dd>
                </div>
                <div>
                  <dt>Cutoff</dt>
                  <dd className="num">
                    {formatHz(track.quality?.cutoff_hz) || "None found"}
                  </dd>
                </div>
                <div>
                  <dt>Confidence</dt>
                  <dd className="num">
                    {formatPercent(track.quality?.confidence) || "Unknown"}
                  </dd>
                </div>
                {track.quality?.model && (
                  <SecondOpinionFacts quality={track.quality} />
                )}
              </dl>
              {track.quality?.reason && (
                <p className="reason">{track.quality.reason}</p>
              )}
              <div className="review-actions" role="group" aria-label="Review">
                {REVIEW_ACTIONS.map((action) => (
                  <button
                    key={action.review}
                    type="button"
                    className={`btn review-${action.review}`}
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
              <div
                className="spectrogram-toolbar"
                role="group"
                aria-label="Frequency scale"
              >
                <button
                  type="button"
                  className="chip"
                  aria-pressed={!log}
                  onClick={() => setLog(false)}
                >
                  Linear
                </button>
                <button
                  type="button"
                  className="chip"
                  aria-pressed={log}
                  onClick={() => setLog(true)}
                >
                  Log
                </button>
                <span className="dim">
                  Analyzed {formatDateTime(track.quality?.analyzed_at)}
                </span>
              </div>
              <Spectrogram track={track} log={log} />
              <p className="dim small">
                Verdicts only flag tracks. Listen and compare the spectrogram
                before you replace a file; Overtone never deletes or moves it.
              </p>
            </>
          )}
          <TrackDetailsPanel key={track.id} track={track} />
        </div>
      )}
    </aside>
  );
}
