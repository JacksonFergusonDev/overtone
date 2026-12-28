import { useDeferredValue, useEffect, useState } from "react";
import type { HistoryCandidate } from "../bindings/HistoryCandidate";
import type { HistoryDecision } from "../bindings/HistoryDecision";
import type { MatchEvidence } from "../bindings/MatchEvidence";
import type { ReconciliationPage } from "../bindings/ReconciliationPage";
import type { ReconciliationRow } from "../bindings/ReconciliationRow";
import type { PlayHistoryReport } from "../bindings/PlayHistoryReport";
import { backend, errorMessage } from "../lib/backend";
import { fileName, plural, trackTitle } from "../lib/format";
import { MATCH_NAMES } from "../lib/playHistory";
import type { TrackId } from "../lib/types";
import { historyChanged } from "../store/history";
import { useLibrary } from "../store/library";
import { notify } from "../store/toasts";
import { useShown } from "./HistoryPanels";
import { Search } from "./HistoryView";

const PAGE_SIZE = 20;

const EVIDENCE_NAMES: Record<MatchEvidence, string> = {
  title: "Same title",
  artist: "Same artist",
  duration: "Similar duration",
  file_size: "Same file size",
  bpm: "Similar BPM",
  key: "Same key",
  artist_conflict: "Different artist",
  title_conflict: "Different title",
  duration_conflict: "Different duration",
  version_conflict: "Different version in the file name",
};

type Decide = (trackId: TrackId, decision: HistoryDecision) => void;

function TrackSearch({
  decide,
  busy,
  row,
}: {
  decide: Decide;
  busy: boolean;
  row: ReconciliationRow;
}) {
  const tracks = useLibrary((state) => state.tracks);
  const [search, setSearch] = useState("");
  const query = useDeferredValue(search.trim().toLowerCase());
  const words = query.split(/\s+/);
  const found = query
    ? Array.from(tracks.values())
        .filter((track) => {
          if (
            track.missing_since !== null ||
            row.candidates.some((candidate) => candidate.track_id === track.id)
          )
            return false;
          const text = [track.tags.artist, track.tags.title, track.path]
            .join(" ")
            .toLowerCase();
          return words.every((word) => text.includes(word));
        })
        .slice(0, 10)
    : [];
  return (
    <details className="history-match-search">
      <summary>Find another library track</summary>
      <Search
        value={search}
        onChange={setSearch}
        label="Search library tracks"
      />
      {query &&
        (found.length > 0 ? (
          <ul className="history-match-candidates">
            {found.map((track) => (
              <li key={track.id}>
                <div>
                  <strong>
                    {[track.tags.artist, trackTitle(track)]
                      .filter(Boolean)
                      .join(" · ")}
                  </strong>
                  <div className="dim history-match-path">{track.path}</div>
                </div>
                <button
                  type="button"
                  className="btn"
                  disabled={busy}
                  onClick={() => decide(track.id, "associate")}
                >
                  Link {trackTitle(track)}
                </button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="dim">No other library tracks match this search.</p>
        ))}
    </details>
  );
}

function Candidate({
  candidate,
  active,
  busy,
  decide,
}: {
  candidate: HistoryCandidate;
  active: boolean;
  busy: boolean;
  decide: Decide;
}) {
  const title = candidate.title ?? fileName(candidate.path);
  const description = [
    active
      ? "Linked track"
      : candidate.confidence === "strong"
        ? "Strong candidate"
        : "Possible candidate",
    candidate.missing && "File missing",
    candidate.decision === "reject" && "Rejected",
    candidate.method && MATCH_NAMES[candidate.method],
    ...candidate.evidence.map((evidence) => EVIDENCE_NAMES[evidence]),
  ].filter(Boolean);
  const change = (decision: HistoryDecision) =>
    decide(candidate.track_id, decision);
  return (
    <li>
      <div>
        <strong>{[candidate.artist, title].filter(Boolean).join(" · ")}</strong>
        <div className="dim history-match-path">{candidate.path}</div>
        <div className="dim">{description.join(" · ")}</div>
      </div>
      <div className="history-match-actions">
        {candidate.decision ? (
          <button
            type="button"
            className="btn"
            disabled={busy}
            onClick={() => change("clear")}
          >
            {candidate.decision === "reject" ? "Undo rejection" : "Clear link"}
          </button>
        ) : (
          <>
            <button
              type="button"
              className="btn"
              disabled={busy}
              onClick={() => change("associate")}
            >
              {active ? "Keep link" : "Link track"}
            </button>
            <button
              type="button"
              className="btn"
              disabled={busy}
              onClick={() => change("reject")}
            >
              Reject
            </button>
          </>
        )}
      </div>
    </li>
  );
}

export function HistoryMatches({ report }: { report: PlayHistoryReport }) {
  const shown = useShown();
  const [page, setPage] = useState<ReconciliationPage | null>(null);
  const [search, setSearch] = useState("");
  const query = useDeferredValue(search);
  const [offset, setOffset] = useState(0);
  const [includeMatched, setIncludeMatched] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [open, setOpen] = useState<number | null>(null);

  useEffect(() => {
    if (!shown) return;
    let current = true;
    void Promise.resolve()
      .then(async () => {
        if (!current) return;
        setLoading(true);
        setError(null);
        const result = await backend.playHistoryReconciliation({
          search: query,
          include_matched: includeMatched,
          offset,
          limit: PAGE_SIZE,
        });
        if (!current) return;
        if (offset >= result.total && offset > 0) {
          setOffset(Math.max(0, offset - PAGE_SIZE));
          return;
        }
        setPage(result);
      })
      .catch((error: unknown) => {
        if (current) setError(errorMessage(error));
      })
      .finally(() => {
        if (current) setLoading(false);
      });
    return () => {
      current = false;
    };
  }, [shown, query, offset, includeMatched, report]);

  async function decide(
    entryId: number,
    trackId: TrackId,
    decision: HistoryDecision,
  ) {
    setSaving(true);
    setError(null);
    try {
      await backend.decidePlayHistoryMatch(entryId, trackId, decision);
      await historyChanged();
      notify(
        decision === "associate"
          ? "History linked."
          : decision === "reject"
            ? "Match rejected."
            : "Decision cleared.",
      );
    } catch (error) {
      setError(errorMessage(error));
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="scroll-view history-matches">
      <div className="history-match-tools">
        <Search
          value={search}
          onChange={(text) => {
            setSearch(text);
            setOffset(0);
          }}
          label="Search recorded tracks"
        />
        <label>
          <input
            type="checkbox"
            checked={includeMatched}
            onChange={(event) => {
              setIncludeMatched(event.target.checked);
              setOffset(0);
            }}
          />{" "}
          Include automatic matches
        </label>
      </div>
      {error && (
        <p className="error-text" role="alert">
          {error}
        </p>
      )}
      {!page && loading && (
        <p className="dim" role="status">
          Finding history matches…
        </p>
      )}
      {page && !page.total && (
        <p className="dim">No history files to review here.</p>
      )}
      {page && page.total > 0 && (
        <>
          <div className="history-match-tools">
            <span className="dim" aria-live="polite">
              {offset + 1}–{offset + page.rows.length} of{" "}
              {plural(page.total, "file")}
            </span>
            <div className="history-match-actions">
              <button
                type="button"
                className="btn"
                disabled={offset === 0 || loading || saving}
                onClick={() => setOffset(offset - PAGE_SIZE)}
              >
                Previous
              </button>
              <button
                type="button"
                className="btn"
                disabled={offset + PAGE_SIZE >= page.total || loading || saving}
                onClick={() => setOffset(offset + PAGE_SIZE)}
              >
                Next
              </button>
            </div>
          </div>
          <ul className="history-match-files" aria-busy={loading || saving}>
            {page.rows.map((row) => {
              const title =
                row.title ??
                row.file_name ??
                (row.path ? fileName(row.path) : "Unknown track");
              const expanded = open === row.entry_id;
              const target = `history-match-${row.entry_id}`;
              const change: Decide = (id, decision) =>
                void decide(row.entry_id, id, decision);
              return (
                <li key={row.entry_id}>
                  <button
                    className="history-match-file"
                    type="button"
                    aria-expanded={expanded}
                    aria-controls={target}
                    onClick={() => setOpen(expanded ? null : row.entry_id)}
                  >
                    <span>
                      <strong>
                        {[row.artist, title].filter(Boolean).join(" · ")}
                      </strong>
                      {row.path && (
                        <span className="dim history-match-path">
                          {row.path}
                        </span>
                      )}
                      {(row.file_size !== null || row.duration_ms !== null) && (
                        <span className="dim">
                          {[
                            row.file_size === null
                              ? null
                              : `${row.file_size.toLocaleString()} bytes`,
                            row.duration_ms === null
                              ? null
                              : `${(row.duration_ms / 1000).toFixed(1)} s`,
                          ]
                            .filter(Boolean)
                            .join(" · ")}
                        </span>
                      )}
                    </span>
                    <span className="dim">
                      {MATCH_NAMES[row.method]} · {plural(row.loads, "load")}
                    </span>
                  </button>
                  <div
                    id={target}
                    hidden={!expanded}
                    className="history-match-detail"
                  >
                    {expanded && (
                      <>
                        <p className="dim">
                          Your decision applies to{" "}
                          {row.loads === 1
                            ? "this load"
                            : `these ${row.loads} loads`}
                          .
                        </p>
                        {row.candidates.length ? (
                          <ul className="history-match-candidates">
                            {row.candidates.map((candidate) => (
                              <Candidate
                                key={candidate.track_id}
                                candidate={candidate}
                                active={row.track_id === candidate.track_id}
                                busy={saving || loading}
                                decide={change}
                              />
                            ))}
                          </ul>
                        ) : (
                          <p className="dim">No suggested library tracks.</p>
                        )}
                        <TrackSearch
                          busy={saving || loading}
                          decide={change}
                          row={row}
                        />
                      </>
                    )}
                  </div>
                </li>
              );
            })}
          </ul>
        </>
      )}
    </div>
  );
}
