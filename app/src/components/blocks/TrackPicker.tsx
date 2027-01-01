import { Plus, Search } from "lucide-react";
import { useMemo, useState, type UIEvent } from "react";
import { formatBpm, formatKey, plural, trackTitle } from "../../lib/format";
import { rankDeckBCandidates } from "../../lib/quickDouble";
import type { Block, Track } from "../../lib/types";
import { addToBlock } from "../../store/blocks";
import { useLibrary } from "../../store/library";

/** How many rows are drawn at first, and added as you near the end. */
const PAGE = 50;

interface Found {
  track: Track;
  /** How well it follows the last track, as in Quick Double. */
  score: number | null;
}

/** Finds the next track: the best matches for the last one, or a search. */
export function TrackPicker({ block }: { block: Block }) {
  const { tracks, order, music, vibes } = useLibrary();
  const [query, setQuery] = useState("");
  const lastId = block.tracks.at(-1)?.track_id;
  const last = lastId === undefined ? undefined : tracks.get(lastId);

  const found = useMemo((): Found[] => {
    const search = query.trim().toLowerCase();
    if (last) {
      const inBlock = new Set(block.tracks.map(({ track_id }) => track_id));
      const filters = { harmonicOnly: false, withinSixPct: false, query };
      return rankDeckBCandidates(
        last,
        tracks,
        order,
        music,
        filters,
        null,
        vibes,
      ).filter(({ track }) => search !== "" || !inBlock.has(track.id));
    }
    const matches: Found[] = [];
    for (const id of order) {
      const track = tracks.get(id);
      if (!track || track.missing_since !== null) continue;
      const text = `${trackTitle(track)} ${track.tags.artist ?? ""}`;
      if (search && !text.toLowerCase().includes(search)) continue;
      matches.push({ track, score: null });
    }
    return matches;
  }, [block.tracks, last, tracks, order, music, vibes, query]);

  return (
    <section className="block-picker" aria-labelledby="block-picker-heading">
      <h2 id="block-picker-heading">
        {last && !query.trim()
          ? `Good matches after ${trackTitle(last)}`
          : "Add a track"}
      </h2>
      <div className="block-picker-bar">
        <label className="search">
          <Search size={13} aria-hidden="true" />
          <input
            data-find
            type="search"
            aria-label="Find a track to add"
            placeholder="Find a track to add"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
        </label>
        <span className="dim small num">{plural(found.length, "track")}</span>
      </div>
      {found.length === 0 ? (
        <p className="dim">No tracks match.</p>
      ) : (
        // A new list starts at its top.
        <FoundList
          key={`${lastId ?? ""}:${query}`}
          found={found}
          onAdd={(track) => {
            setQuery("");
            void addToBlock(block.id, [track.id]);
          }}
        />
      )}
    </section>
  );
}

function FoundList({
  found,
  onAdd,
}: {
  found: readonly Found[];
  onAdd: (track: Track) => void;
}) {
  const [limit, setLimit] = useState(PAGE);
  const onScroll = ({ currentTarget: list }: UIEvent<HTMLElement>) => {
    const left = list.scrollHeight - list.scrollTop - list.clientHeight;
    if (left < 300 && limit < found.length) setLimit(limit + PAGE);
  };
  return (
    <ul className="block-candidates" onScroll={onScroll}>
      {found.slice(0, limit).map(({ track, score }) => (
        <li key={track.id}>
          <button
            type="button"
            className="block-candidate"
            aria-label={`Add ${trackTitle(track)}`}
            onClick={() => onAdd(track)}
          >
            <Plus size={14} aria-hidden="true" />
            <span
              className={`qd-cand-score num ${
                score === null || score < 50
                  ? "dim"
                  : score >= 75
                    ? "ok"
                    : "warn"
              }`}
              title="How well the tempo, key, and vocals match"
            >
              {score}
            </span>
            <span className="truncate">{trackTitle(track)}</span>
            <span className="truncate dim">{track.tags.artist ?? ""}</span>
            <span className="num">{formatBpm(track.key_bpm.bpm)}</span>
            <span className="num">{formatKey(track.key_bpm)}</span>
          </button>
        </li>
      ))}
    </ul>
  );
}
