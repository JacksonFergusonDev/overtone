import { Play } from "lucide-react";
import { useState } from "react";
import type { DuplicateKind } from "../bindings/DuplicateKind";
import type { DuplicateProgress } from "../bindings/DuplicateProgress";
import type { DuplicateReport } from "../bindings/DuplicateReport";
import { backend, errorMessage, isCommandError } from "../lib/backend";
import { formatAudio, formatDuration, trackTitle } from "../lib/format";
import type { TrackId } from "../lib/types";
import { useJobs } from "../store/jobs";
import { useLibrary } from "../store/library";
import { playTrack } from "../store/player";
import { InfoButton } from "./InfoButton";

const LABELS: Record<DuplicateKind, string> = {
  matching_payload: "Matching encoded audio",
  same_recording: "Likely same recording",
  possible_extended_edit: "Possible extended edit",
};

function MatchTrack({ id }: { id: TrackId }) {
  const track = useLibrary((state) => state.tracks.get(id));
  if (!track) return <p>Track {id} is no longer in the library.</p>;
  const title = trackTitle(track);
  const audio = formatAudio(track.properties);
  const summary = [
    track.tags.artist,
    formatDuration(track.properties.duration_ms),
    [audio.label, audio.detail].filter(Boolean).join(" "),
  ]
    .filter(Boolean)
    .join(" · ");

  return (
    <div className="duplicate-track">
      <button
        type="button"
        className="btn"
        aria-label={`Play ${title}`}
        disabled={track.missing_since !== null}
        onClick={() => playTrack(id)}
      >
        <Play size={14} aria-hidden="true" />
      </button>
      <div className="duplicate-track-info">
        <p>{title}</p>
        <p className="small dim">{summary}</p>
        <p className="small dim">{track.path}</p>
      </div>
    </div>
  );
}

export function DuplicatesView() {
  const [progress, setProgress] = useState<DuplicateProgress | null>(null);
  const [report, setReport] = useState<DuplicateReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [exactOnly, setExactOnly] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const busy = progress !== null;
  // The search shares the backend's job slot with audits and other jobs.
  const blocked = useJobs((s) => s.audit.running || s.background.running);

  async function search() {
    setProgress({ done: 0, total: 0 });
    setReport(null);
    setError(null);
    setCancelling(false);
    try {
      setReport(await backend.findDuplicates(exactOnly, setProgress));
    } catch (err) {
      setError(
        isCommandError(err) && err.code === "busy"
          ? "Another job is running; wait for it or cancel it."
          : errorMessage(err),
      );
    } finally {
      setProgress(null);
    }
  }

  async function cancel() {
    setCancelling(true);
    try {
      await backend.cancelAudit();
    } catch (err) {
      setCancelling(false);
      setError(errorMessage(err));
    }
  }

  return (
    <div className="view scroll-view">
      <header className="view-header">
        <h1 className="view-title">Duplicates</h1>
        <InfoButton topic="duplicates" />
      </header>
      <section className="card" aria-label="Find duplicates">
        <p className="dim">
          Find copies of a track and possible extended edits in your indexed
          library. You can listen to both versions here.
        </p>
        <div className="card-actions">
          <button
            type="button"
            className="btn btn-primary"
            onClick={() => void search()}
            disabled={busy || blocked}
          >
            {busy ? "Finding matches…" : "Find matches"}
          </button>
          {busy && (
            <button
              type="button"
              className="btn"
              onClick={() => void cancel()}
              disabled={cancelling}
            >
              {cancelling ? "Stopping…" : "Stop"}
            </button>
          )}
          <label className="checkbox">
            <input
              type="checkbox"
              checked={exactOnly}
              disabled={busy}
              onChange={(event) => setExactOnly(event.target.checked)}
            />
            Matching encoded audio only
          </label>
        </div>
        {blocked && !busy && (
          <p className="dim small">
            Another job is running. You can search when it finishes.
          </p>
        )}
        {progress && (
          <p className="dim" role="status">
            {progress.total > 0
              ? `Compared ${progress.done.toLocaleString()} of ${progress.total.toLocaleString()} possible matches`
              : "Checking indexed audio hashes…"}
          </p>
        )}
        {error && (
          <p className="error-text" role="alert">
            {error}
          </p>
        )}
      </section>
      {report && (
        <>
          <p className="lead" role="status">
            {report.pairs.length === 0
              ? "No matching pairs found."
              : `${report.pairs.length.toLocaleString()} matching ${report.pairs.length === 1 ? "pair" : "pairs"}`}
            {report.cancelled &&
              " The search was stopped, so some groups weren't compared."}
          </p>
          {report.failed.length > 0 && (
            <details className="card">
              <summary>
                {report.failed.length.toLocaleString()}{" "}
                {report.failed.length === 1 ? "file" : "files"} could not be
                checked
              </summary>
              <ul className="duplicate-failures">
                {report.failed.map(({ path, reason }) => (
                  <li key={path}>
                    {path} · {reason}
                  </li>
                ))}
              </ul>
            </details>
          )}
          {report.pairs.map(({ first, second, kind }) => (
            <article key={`${first}:${second}`} className="card">
              <h2>{LABELS[kind]}</h2>
              <MatchTrack id={first} />
              <MatchTrack id={second} />
            </article>
          ))}
        </>
      )}
    </div>
  );
}
