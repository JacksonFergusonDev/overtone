import { Play } from "lucide-react";
import { useMemo, useState } from "react";
import type { PlayedTrack } from "../../bindings/PlayedTrack";
import type { PlayHistoryReport } from "../../bindings/PlayHistoryReport";
import type { TrackHistory } from "../../bindings/TrackHistory";
import { backend } from "../../lib/backend";
import {
  formatBpm,
  formatKey,
  plural,
  trackTitle,
  VERDICT_LABEL,
} from "../../lib/format";
import { countOf, dayName, monthName, songName } from "../../lib/playHistory";
import type { Track } from "../../lib/types";
import {
  showHistorySet,
  showHistoryTrack,
  useHistory,
} from "../../store/history";
import { useLibrary } from "../../store/library";
import { playTrack } from "../../store/player";
import { openTrackInspect } from "../../store/ui";
import { Columns } from "../HistoryCharts";
import { HistoryTable, type HistoryColumn } from "../HistoryTable";
import { Search } from "../HistoryView";
import { matchesQuery, Panel, SongLink, useOpen } from "./shared";

type TrackFilter = "played" | "not_played" | "lately" | "flagged";

const TRACK_COLUMNS: HistoryColumn<PlayedTrack>[] = [
  {
    id: "title",
    label: "Title",
    width: "minmax(120px, 2fr)",
    value: (t) => t.song.title,
    title: (t) => songName(t.song),
  },
  {
    id: "artist",
    label: "Artist",
    width: "minmax(80px, 1.3fr)",
    value: (t) => t.song.artist,
  },
  {
    id: "plays",
    label: "Plays",
    width: "56px",
    num: true,
    value: (t) => t.plays,
  },
  { id: "sets", label: "Sets", width: "50px", num: true, value: (t) => t.sets },
  {
    id: "first",
    label: "First",
    width: "92px",
    value: (t) => t.first_date,
    show: (t) => dayName(t.first_date),
  },
  {
    id: "last",
    label: "Last",
    width: "92px",
    value: (t) => t.last_date,
    show: (t) => dayName(t.last_date),
  },
];

const FLAG_COLUMN: HistoryColumn<PlayedTrack> = {
  id: "flag",
  label: "Quality",
  width: "72px",
  value: (t) => t.flagged && VERDICT_LABEL[t.flagged],
};

const LIBRARY_COLUMNS: HistoryColumn<Track>[] = [
  {
    id: "title",
    label: "Title",
    width: "minmax(120px, 2fr)",
    value: trackTitle,
  },
  {
    id: "artist",
    label: "Artist",
    width: "minmax(80px, 1.3fr)",
    value: (t) => t.tags.artist,
  },
  {
    id: "bpm",
    label: "BPM",
    width: "56px",
    num: true,
    value: (t) => t.key_bpm.bpm,
    show: (t) => formatBpm(t.key_bpm.bpm),
  },
  {
    id: "key",
    label: "Key",
    width: "50px",
    value: (t) => t.key_bpm.key?.rank ?? null,
    show: (t) => formatKey(t.key_bpm),
  },
];

function Neighbors({
  title,
  rows,
}: {
  title: string;
  rows: TrackHistory["before"];
}) {
  if (rows.length === 0) return null;
  return (
    <section>
      <h3>{title}</h3>
      <ul className="history-lines">
        {rows.slice(0, 5).map(({ song, sets }) => (
          <li key={song.key}>
            <SongLink song={song} />
            <span className="dim">{plural(sets, "set")}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}

function TrackPanel({ id, report }: { id: string; report: PlayHistoryReport }) {
  const { found, missing, error } = useOpen(
    () => backend.playHistoryTrack(report.query, id),
    id,
    report,
  );
  const vibes = useLibrary((s) => s.vibes);
  const libraryTrack = useLibrary((s) =>
    s.tracks.get(found?.track.song.track_id ?? -1),
  );
  const close = () => showHistoryTrack(null);
  if (!found) {
    return (
      <Panel label="Track history" onClose={close}>
        <p className={error ? "error-text" : "dim"} role="status">
          {error ?? (missing ? "No plays of this track count here." : "")}
        </p>
      </Panel>
    );
  }
  const { track, months, plays } = found;
  const trackId = track.song.track_id;
  return (
    <Panel label="Track history" onClose={close}>
      <h2>{track.song.title}</h2>
      <p className="dim">{track.song.artist ?? ""}</p>
      {trackId !== null && libraryTrack ? (
        <div className="history-actions">
          <button
            type="button"
            className="btn btn-small"
            onClick={() => playTrack(trackId)}
          >
            <Play size={13} aria-hidden="true" /> Play
          </button>
          <button
            type="button"
            className="btn btn-small"
            onClick={() => openTrackInspect(trackId, "library")}
          >
            Inspect
          </button>
        </div>
      ) : (
        <p className="dim small">Not in your library.</p>
      )}
      <dl className="facts">
        <div>
          <dt>Plays</dt>
          <dd>
            {track.plays.toLocaleString()} in {plural(track.sets, "set")}
          </dd>
        </div>
        <div>
          <dt>First</dt>
          <dd>{dayName(track.first_date)}</dd>
        </div>
        {track.busiest_month && (
          <>
            <div>
              <dt>Busiest</dt>
              <dd>{monthName(track.busiest_month)}</dd>
            </div>
          </>
        )}
        <div>
          <dt>Last</dt>
          <dd>{dayName(track.last_date)}</dd>
        </div>
        {libraryTrack && libraryTrack.vibes.length > 0 && (
          <>
            <div>
              <dt>Vibes</dt>
              <dd>
                {libraryTrack.vibes
                  .map((vibe) => vibes.find((v) => v.id === vibe)?.path)
                  .filter(Boolean)
                  .join(", ")}
              </dd>
            </div>
          </>
        )}
      </dl>
      {months.length > 1 && (
        <Columns
          label={`Plays of ${track.song.title} by month`}
          height={96}
          columns={months.map((m) => ({
            label: monthName(m.month),
            value: m.plays,
            text: `${monthName(m.month)}: ${plural(m.plays, "play")}`,
          }))}
        />
      )}
      <Neighbors title="Often before it" rows={found.before} />
      <Neighbors title="Often after it" rows={found.after} />
      <h3>Every play</h3>
      <ul className="history-lines">
        {plays.map((play) => (
          <li key={`${play.date} ${play.time}`}>
            {play.set === null ? (
              <span>{dayName(play.date)}</span>
            ) : (
              <button
                type="button"
                className="link-button"
                onClick={() => showHistorySet(play.set)}
              >
                {dayName(play.date)}
              </button>
            )}
            <span className="dim">
              {play.time}
              {play.set !== null && `, track ${countOf(play.place, play.of)}`}
            </span>
          </li>
        ))}
      </ul>
    </Panel>
  );
}

export function TracksTab({ report }: { report: PlayHistoryReport }) {
  const open = useHistory((s) => s.track);
  const library = useLibrary((s) => s.tracks);
  const [filter, setFilter] = useState<TrackFilter>("played");
  const [query, setQuery] = useState("");
  const missed = useMemo(
    () => new Set(report.not_lately.map((t) => t.song.key)),
    [report],
  );
  const played = useMemo(
    () =>
      report.tracks.filter(
        (t) =>
          (filter !== "lately" || missed.has(t.song.key)) &&
          (filter !== "flagged" || t.flagged !== null) &&
          matchesQuery(query, t.song.title, t.song.artist),
      ),
    [report, filter, query, missed],
  );
  const unplayed = useMemo(
    () =>
      report.never_played.flatMap((id) => {
        const track = library.get(id);
        return track &&
          matchesQuery(query, trackTitle(track), track.tags.artist)
          ? [track]
          : [];
      }),
    [report, library, query],
  );
  const filters: [TrackFilter, string, number][] = [
    ["played", "Played", report.tracks.length],
    ["not_played", "Not played", report.never_played.length],
    ["lately", "Not played lately", report.not_lately.length],
    ["flagged", "Quality flags", report.quality.flagged_tracks],
  ];
  return (
    <div className="history-split">
      <div className="history-main">
        <div className="history-toolbar">
          <Search value={query} onChange={setQuery} label="Find a track" />
          <div className="chips" role="group" aria-label="Which tracks">
            {filters.map(([id, name, count]) => (
              <button
                key={id}
                type="button"
                className="chip"
                aria-pressed={filter === id}
                onClick={() => setFilter(id)}
              >
                {name} <span className="num">{count.toLocaleString()}</span>
              </button>
            ))}
          </div>
        </div>
        {filter === "not_played" ? (
          <HistoryTable
            label="Library tracks you haven't played"
            rows={unplayed}
            columns={LIBRARY_COLUMNS}
            rowKey={(track) => track.id}
            onOpen={(track) => openTrackInspect(track.id, "library")}
            empty={
              query
                ? "No track matches."
                : "You've played every track in your library."
            }
          />
        ) : (
          <HistoryTable
            label="Played tracks"
            rows={played}
            columns={
              filter === "flagged"
                ? [...TRACK_COLUMNS, FLAG_COLUMN]
                : TRACK_COLUMNS
            }
            rowKey={(track) => track.song.key}
            current={open}
            onOpen={(track) => showHistoryTrack(track.song.key)}
            empty="No track matches."
          />
        )}
      </div>
      {open !== null && <TrackPanel id={open} report={report} />}
    </div>
  );
}
