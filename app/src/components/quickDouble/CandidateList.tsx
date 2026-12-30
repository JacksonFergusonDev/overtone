import { ChevronDown, ChevronUp, Search } from "lucide-react";
import { useMemo } from "react";
import { formatBpm, trackTitle } from "../../lib/format";
import {
  formatStretchPct,
  rankDeckBCandidates,
  type CandidateFilters,
} from "../../lib/quickDouble";
import type { MusicSummary, Track, TrackId, Vibe } from "../../lib/types";
import { comparePaths } from "../../lib/vibes";
import { queueTracks } from "../../store/actions";
import { openContextMenu } from "../../store/contextMenu";
import { playTrack } from "../../store/player";
import {
  loadDoublePair,
  replaceQuickDoubleDeck,
  setCandidateFilters,
  stepCandidateB,
} from "../../store/quickDouble";
import { endTrackDrag, startTrackDrag } from "../../store/trackDrag";
import { openTrackInspect } from "../../store/ui";
import { TRACK_DRAG_TYPE } from "../TrackTable";

export function CandidateList({
  trackA,
  trackAId,
  trackBId,
  tracks,
  order,
  music,
  vibes,
  filters,
  resolvedBpmA,
  loading,
  candidateLimit,
  onShowMore,
}: {
  trackA: Track;
  trackAId: TrackId | null;
  trackBId: TrackId | null;
  tracks: ReadonlyMap<TrackId, Track>;
  order: readonly TrackId[];
  music: ReadonlyMap<TrackId, MusicSummary>;
  vibes: readonly Vibe[];
  filters: CandidateFilters;
  resolvedBpmA: number | null;
  loading: boolean;
  candidateLimit: number;
  onShowMore: () => void;
}) {
  const effectiveBpmA =
    trackA.key_bpm.bpm !== null && trackA.key_bpm.bpm > 0
      ? trackA.key_bpm.bpm
      : resolvedBpmA;

  const candidates = useMemo(
    () =>
      rankDeckBCandidates(
        trackA,
        tracks,
        order,
        music,
        filters,
        resolvedBpmA,
        vibes,
      ),
    [trackA, tracks, order, music, filters, resolvedBpmA, vibes],
  );

  const vibeOptions = useMemo(
    () => [...vibes].sort((a, b) => comparePaths(a.path, b.path)),
    [vibes],
  );
  const vibeScope = filters.vibeScope;
  const selectedVibe =
    vibeScope?.kind === "branch"
      ? vibes.find((vibe) => vibe.id === vibeScope.vibeId)
      : undefined;

  return (
    <section
      className="qd-candidates"
      aria-label="Compatible Deck B candidates"
    >
      <div className="filter-bar qd-candidate-bar">
        <span className="qd-cand-heading">
          Matches for <strong>{trackTitle(trackA)}</strong>
          <span className="dim small"> · Drag onto A or B</span>
        </span>
        <label className="search qd-cand-search">
          <Search size={13} aria-hidden="true" />
          <input
            data-find
            type="search"
            aria-label="Filter Deck B candidates"
            placeholder="Filter candidates"
            value={filters.query}
            onChange={(e) => setCandidateFilters({ query: e.target.value })}
          />
        </label>
        <button
          type="button"
          className="chip"
          aria-pressed={filters.harmonicOnly}
          onClick={() =>
            setCandidateFilters({ harmonicOnly: !filters.harmonicOnly })
          }
        >
          Harmonic only
        </button>
        <button
          type="button"
          className="chip"
          aria-pressed={filters.withinSixPct}
          disabled={effectiveBpmA === null}
          title={
            effectiveBpmA === null
              ? "Deck A BPM is unknown"
              : "Hide tracks more than ±6% away from Deck A's BPM (list is already sorted by best BPM & key match first)"
          }
          onClick={() =>
            setCandidateFilters({ withinSixPct: !filters.withinSixPct })
          }
        >
          Within ±6% BPM
        </button>
        <select
          className="qd-select qd-vibe-scope"
          aria-label="Deck B vibe scope"
          value={
            vibeScope?.kind === "branch"
              ? vibeScope.vibeId
              : (vibeScope?.kind ?? "all")
          }
          onChange={(event) => {
            const value = event.currentTarget.value;
            setCandidateFilters({
              vibeScope:
                value === "all"
                  ? null
                  : value === "shared"
                    ? { kind: "shared" }
                    : {
                        kind: "branch",
                        vibeId: Number(value),
                        includeDescendants: true,
                      },
            });
          }}
        >
          <option value="all">All tracks</option>
          <option value="shared">Shares a vibe with Deck A</option>
          {vibeScope?.kind === "branch" && !selectedVibe && (
            <option value={vibeScope.vibeId} disabled>
              Choose another vibe
            </option>
          )}
          <optgroup label="Within a vibe">
            {vibeOptions.map(({ id, path }) => (
              <option value={id} key={id}>
                {path}
              </option>
            ))}
          </optgroup>
        </select>
        {vibeScope?.kind === "branch" && selectedVibe && (
          <button
            type="button"
            className="chip"
            aria-pressed={vibeScope.includeDescendants}
            onClick={() =>
              setCandidateFilters({
                vibeScope: {
                  ...vibeScope,
                  includeDescendants: !vibeScope.includeDescendants,
                },
              })
            }
          >
            Include sub-vibes
          </button>
        )}
        <span
          className="dim small num"
          title="Sorted by best BPM and key match first"
        >
          {candidates.length > candidateLimit
            ? `Showing ${candidateLimit.toLocaleString()} of ${candidates.length.toLocaleString()}`
            : `${candidates.length.toLocaleString()} ${candidates.length === 1 ? "candidate" : "candidates"}`}
        </span>
        <div className="qd-step-buttons">
          <button
            type="button"
            className="btn btn-small"
            title="Previous candidate (K)"
            onClick={() => stepCandidateB(-1)}
            disabled={candidates.length === 0 || loading}
          >
            <ChevronUp size={13} aria-hidden="true" /> Prev
          </button>
          <button
            type="button"
            className="btn btn-small"
            title="Next candidate (J)"
            onClick={() => stepCandidateB(1)}
            disabled={candidates.length === 0 || loading}
          >
            <ChevronDown size={13} aria-hidden="true" /> Next
          </button>
        </div>
      </div>

      <div className="qd-cand-row qd-cand-head" aria-hidden="true">
        <span>Match</span>
        <span>Title</span>
        <span>Artist</span>
        <span className="qd-cand-bpm">BPM</span>
        <span className="qd-cand-stretch">Stretch</span>
        <span className="qd-cand-key">Key</span>
        <span className="qd-cand-intro">Intro</span>
        <span>Load</span>
      </div>
      <div className="qd-candidate-list" role="listbox" aria-label="Candidates">
        {candidates.slice(0, candidateLimit).map((cand) => {
          const selected = cand.track.id === trackBId;
          const loadIntoDeckB = () => {
            if (trackAId !== null) {
              void loadDoublePair(trackAId, cand.track.id, {
                anchorBId: null,
                barOffsetB: 0,
                nudgeMs: null,
                autoplay: true,
              });
            }
          };
          return (
            <div
              key={cand.track.id}
              role="option"
              tabIndex={0}
              draggable
              aria-selected={selected}
              className={`qd-cand-row${selected ? " selected" : ""}`}
              onClick={loadIntoDeckB}
              onKeyDown={(event) => {
                if (event.key === "Enter" || event.key === " ") {
                  event.preventDefault();
                  event.stopPropagation();
                  loadIntoDeckB();
                }
              }}
              onDragStart={(event) => {
                const dragged = [cand.track.id];
                event.dataTransfer.setData(
                  TRACK_DRAG_TYPE,
                  JSON.stringify(dragged),
                );
                event.dataTransfer.setData(
                  "text/plain",
                  trackTitle(cand.track),
                );
                event.dataTransfer.effectAllowed = "copy";
                startTrackDrag(dragged, event.clientX, event.clientY);
              }}
              onDragEnd={endTrackDrag}
              onContextMenu={(event) => {
                event.preventDefault();
                event.stopPropagation();
                openContextMenu(event.clientX, event.clientY, [
                  {
                    label: "Load as Deck A",
                    onSelect: () => replaceQuickDoubleDeck("a", cand.track.id),
                  },
                  {
                    label: "Load as Deck B",
                    onSelect: () => replaceQuickDoubleDeck("b", cand.track.id),
                  },
                  { type: "separator" },
                  {
                    label: "Play in Player",
                    onSelect: () => playTrack(cand.track.id),
                  },
                  {
                    label: "Play Next",
                    onSelect: () => queueTracks([cand.track.id], "next"),
                  },
                  {
                    label: "Add to Queue",
                    onSelect: () => queueTracks([cand.track.id], "last"),
                  },
                  {
                    label: "Inspect Track",
                    onSelect: () => openTrackInspect(cand.track.id),
                  },
                ]);
              }}
            >
              <span
                className={`qd-cand-score num ${
                  cand.score >= 75 ? "ok" : cand.score >= 50 ? "warn" : "dim"
                }`}
              >
                {cand.score}
              </span>
              <span className="qd-cand-title truncate">
                {trackTitle(cand.track)}
              </span>
              <span className="qd-cand-artist dim truncate">
                {cand.track.tags.artist ?? ""}
              </span>
              <span className="qd-cand-bpm num">
                {formatBpm(cand.bpm)}
                {cand.octaveFactor !== 1 && (
                  <span className="dim"> ×{cand.octaveFactor}</span>
                )}
              </span>
              <span
                className={`qd-cand-stretch num${
                  cand.stretchWarning ? " warn-text" : " dim"
                }`}
              >
                {formatStretchPct(cand.stretchPct)}
              </span>
              <span
                className={`qd-cand-key ${
                  cand.harmonic === true
                    ? "ok-text"
                    : cand.harmonic === false
                      ? "danger-text"
                      : "dim"
                }`}
              >
                {cand.camelot ?? "—"} · {cand.harmonicLabel}
              </span>
              <span className="qd-cand-intro dim num">
                {cand.instrumental
                  ? "Inst"
                  : cand.introBars !== null
                    ? `${cand.introBars}b intro`
                    : ""}
              </span>
              <span
                className="qd-cand-deck-btns"
                onClick={(event) => event.stopPropagation()}
              >
                <button
                  type="button"
                  className="qd-cand-deck-btn deck-a"
                  title={`Load ${trackTitle(cand.track)} as Deck A`}
                  aria-label={`Load ${trackTitle(cand.track)} as Deck A`}
                  onClick={() => replaceQuickDoubleDeck("a", cand.track.id)}
                >
                  A
                </button>
                <button
                  type="button"
                  className="qd-cand-deck-btn deck-b"
                  title={`Load ${trackTitle(cand.track)} as Deck B`}
                  aria-label={`Load ${trackTitle(cand.track)} as Deck B`}
                  onClick={() => replaceQuickDoubleDeck("b", cand.track.id)}
                >
                  B
                </button>
              </span>
            </div>
          );
        })}
        {candidates.length > candidateLimit && (
          <button
            type="button"
            className="btn btn-small qd-show-more"
            onClick={onShowMore}
          >
            Show more ({(candidates.length - candidateLimit).toLocaleString()}{" "}
            remaining)
          </button>
        )}
        {candidates.length === 0 && (
          <p className="empty small">
            {vibeScope?.kind === "shared" && trackA.vibes.length === 0
              ? "Deck A has no vibes. Choose All tracks to widen the search."
              : vibeScope?.kind === "branch" && !selectedVibe
                ? "This vibe was deleted. Choose another vibe or All tracks."
                : "No compatible tracks match these filters."}
          </p>
        )}
      </div>
    </section>
  );
}
