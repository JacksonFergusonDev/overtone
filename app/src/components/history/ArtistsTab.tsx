import { useMemo, useState } from "react";
import type { PlayedArtist } from "../../bindings/PlayedArtist";
import type { PlayHistoryReport } from "../../bindings/PlayHistoryReport";
import { dayName } from "../../lib/playHistory";
import { HistoryTable, type HistoryColumn } from "../HistoryTable";
import { Search } from "../HistoryView";
import { matchesQuery } from "./shared";

const ARTIST_COLUMNS: HistoryColumn<PlayedArtist>[] = [
  {
    id: "artist",
    label: "Artist",
    width: "minmax(140px, 2fr)",
    value: (a) => a.artist,
  },
  {
    id: "plays",
    label: "Plays",
    width: "70px",
    num: true,
    value: (a) => a.plays,
  },
  {
    id: "tracks",
    label: "Tracks",
    width: "70px",
    num: true,
    value: (a) => a.tracks,
  },
  { id: "sets", label: "Sets", width: "70px", num: true, value: (a) => a.sets },
  {
    id: "first",
    label: "First",
    width: "110px",
    value: (a) => a.first_date,
    show: (a) => dayName(a.first_date),
  },
  {
    id: "last",
    label: "Last",
    width: "110px",
    value: (a) => a.last_date,
    show: (a) => dayName(a.last_date),
  },
];

export function ArtistsTab({ report }: { report: PlayHistoryReport }) {
  const [query, setQuery] = useState("");
  const rows = useMemo(
    () => report.artists.filter((a) => matchesQuery(query, a.artist)),
    [report, query],
  );
  return (
    <div className="history-main">
      <div className="history-toolbar">
        <Search value={query} onChange={setQuery} label="Find an artist" />
      </div>
      <HistoryTable
        label="Played artists"
        rows={rows}
        columns={ARTIST_COLUMNS}
        rowKey={(artist) => artist.artist}
        empty="No artist matches."
      />
    </div>
  );
}
