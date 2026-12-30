import { Search } from "lucide-react";
import { useMemo, useState } from "react";
import { formatBpm, trackTitle } from "../../lib/format";
import { sortTracks } from "../../lib/sort";
import type { Track, TrackId } from "../../lib/types";
import { openTracksInQuickDouble } from "../../store/actions";
import { useHistory } from "../../store/history";
import { useUi } from "../../store/ui";

export function DeckAPicker({
  tracks,
  order,
  phone,
  candidateLimit,
  onShowMore,
}: {
  tracks: ReadonlyMap<TrackId, Track>;
  order: readonly TrackId[];
  phone: boolean;
  candidateLimit: number;
  onShowMore: () => void;
}) {
  const [pickerQuery, setPickerQuery] = useState("");
  // In the order All Tracks is sorted, so a track is where you expect it.
  const librarySort = useUi((s) => s.tables.library.sort);
  const played = useHistory((s) => s.played);

  const pickerTracks = useMemo(() => {
    const q = pickerQuery.trim().toLowerCase();
    const result: Track[] = [];
    for (const id of sortTracks(order, tracks, librarySort, played)) {
      const t = tracks.get(id);
      if (!t || t.missing_since !== null) continue;
      if (q) {
        const title = trackTitle(t).toLowerCase();
        const artist = (t.tags.artist ?? "").toLowerCase();
        const cam = (t.key_bpm.key?.camelot ?? "").toLowerCase();
        if (!title.includes(q) && !artist.includes(q) && !cam.includes(q)) {
          continue;
        }
      }
      result.push(t);
    }
    return result;
  }, [order, tracks, librarySort, played, pickerQuery]);

  return (
    <section className="qd-candidates" aria-label="Choose Deck A">
      <div className="filter-bar qd-candidate-bar">
        <span className="qd-cand-heading">
          Pick a track for <strong>Deck A</strong>
          <span className="dim small">
            {phone
              ? " · Tap one to pair it with its best match"
              : " · Click one to pair it with its best match, or drag one or two tracks here from a list"}
          </span>
        </span>
        <label className="search qd-cand-search">
          <Search size={13} aria-hidden="true" />
          <input
            data-find
            type="search"
            aria-label="Search library for Deck A"
            placeholder="Search tracks"
            value={pickerQuery}
            onChange={(e) => setPickerQuery(e.target.value)}
          />
        </label>
        <span className="dim small num">
          {pickerTracks.length.toLocaleString()}{" "}
          {pickerTracks.length === 1 ? "track" : "tracks"}
        </span>
      </div>
      <div className="qd-cand-row pick qd-cand-head" aria-hidden="true">
        <span>Title</span>
        <span>Artist</span>
        <span className="qd-cand-bpm">BPM</span>
        <span>Key</span>
      </div>
      <div
        className="qd-candidate-list"
        role="listbox"
        aria-label="Library tracks for Deck A"
      >
        {pickerTracks.slice(0, candidateLimit).map((t) => (
          <div
            key={t.id}
            role="option"
            tabIndex={0}
            aria-selected={false}
            className="qd-cand-row pick"
            onClick={() => openTracksInQuickDouble([t.id], true)}
            onKeyDown={(event) => {
              if (event.key === "Enter" || event.key === " ") {
                event.preventDefault();
                event.stopPropagation();
                openTracksInQuickDouble([t.id], true);
              }
            }}
          >
            <span className="qd-cand-title truncate">{trackTitle(t)}</span>
            <span className="qd-cand-artist dim truncate">
              {t.tags.artist ?? ""}
            </span>
            <span className="qd-cand-bpm num">{formatBpm(t.key_bpm.bpm)}</span>
            <span className="qd-cand-key dim">
              {t.key_bpm.key?.camelot ?? "—"}
            </span>
          </div>
        ))}
        {pickerTracks.length > candidateLimit && (
          <button
            type="button"
            className="btn btn-small qd-show-more"
            onClick={onShowMore}
          >
            Show more ({(pickerTracks.length - candidateLimit).toLocaleString()}{" "}
            remaining)
          </button>
        )}
        {pickerTracks.length === 0 && (
          <p className="empty small">No playable tracks match your search.</p>
        )}
      </div>
    </section>
  );
}
