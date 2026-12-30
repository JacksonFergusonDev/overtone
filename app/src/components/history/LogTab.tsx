import { useEffect, useMemo, useState } from "react";
import type { HistoryLogRow } from "../../bindings/HistoryLogRow";
import type { NotCounted } from "../../bindings/NotCounted";
import type { PlayHistoryReport } from "../../bindings/PlayHistoryReport";
import { backend, errorMessage } from "../../lib/backend";
import { formatBpm, plural } from "../../lib/format";
import {
  formatPace,
  logText,
  MATCH_NAMES,
  NOT_COUNTED,
} from "../../lib/playHistory";
import { showHistorySet } from "../../store/history";
import { useShown } from "../HistoryPanels";
import { HistoryTable, type HistoryColumn } from "../HistoryTable";
import { Search } from "../HistoryView";

const LOG_COLUMNS: HistoryColumn<HistoryLogRow>[] = [
  {
    id: "when",
    label: "Loaded",
    width: "150px",
    value: (r) => r.loaded_at,
    show: (r) => `${r.date} ${r.time}`,
  },
  {
    id: "title",
    label: "Title",
    width: "minmax(130px, 2fr)",
    value: (r) => r.title ?? r.path,
  },
  {
    id: "artist",
    label: "Artist",
    width: "minmax(90px, 1.2fr)",
    value: (r) => r.artist,
  },
  {
    id: "deck",
    label: "Deck",
    width: "48px",
    num: true,
    value: (r) => r.deck || null,
  },
  {
    id: "on_deck",
    label: "On deck",
    width: "70px",
    num: true,
    value: (r) => r.on_deck_seconds,
    show: (r) => formatPace(r.on_deck_seconds),
    title: () => "Until the deck was next loaded, not how long it was heard",
  },
  {
    id: "bpm",
    label: "BPM",
    width: "52px",
    num: true,
    value: (r) => r.bpm,
    show: (r) => formatBpm(r.bpm),
  },
  { id: "key", label: "Key", width: "46px", value: (r) => r.musical_key },
  { id: "genre", label: "Genre", width: "90px", value: (r) => r.genre },
  { id: "album", label: "Album", width: "110px", value: (r) => r.album },
  {
    id: "counted",
    label: "Counted",
    width: "150px",
    value: (r) => (r.not_counted ? NOT_COUNTED[r.not_counted] : "Yes"),
  },
  {
    id: "match",
    label: "In your library",
    width: "150px",
    value: (r) => MATCH_NAMES[r.method],
  },
  {
    id: "device",
    label: "Controller",
    width: "120px",
    value: (r) => r.device,
  },
  {
    id: "path",
    label: "File",
    width: "240px",
    value: (r) => r.path,
    title: (r) => r.path ?? undefined,
  },
];

export function LogTab({ report }: { report: PlayHistoryReport }) {
  const [rows, setRows] = useState<HistoryLogRow[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [reason, setReason] = useState<
    NotCounted | "" | "counted" | "unmatched"
  >("");
  const shown = useShown();
  const [loaded, setLoaded] = useState<PlayHistoryReport | null>(null);
  useEffect(() => {
    if (!shown || loaded === report) return;
    let live = true;
    backend.playHistoryLog(report.query).then(
      (found) => {
        if (!live) return;
        setRows(found);
        setError(null);
        setLoaded(report);
      },
      (err: unknown) => {
        if (!live) return;
        setError(errorMessage(err));
        setLoaded(report);
      },
    );
    return () => {
      live = false;
    };
  }, [report, shown, loaded]);
  const matching = useMemo(() => {
    const search = query.trim().toLowerCase();
    return (rows ?? []).filter(
      (row) =>
        (reason === "" ||
          (reason === "counted"
            ? row.not_counted === null
            : reason === "unmatched"
              ? row.track_id === null
              : row.not_counted === reason)) &&
        (!search || logText(row).includes(search)),
    );
  }, [rows, query, reason]);
  if (error) {
    return (
      <p className="error-text" role="alert">
        {error}
      </p>
    );
  }
  if (!rows) {
    return (
      <p className="dim history-none" role="status">
        Reading the log…
      </p>
    );
  }
  return (
    <div className="history-main">
      <div className="history-toolbar">
        <Search value={query} onChange={setQuery} label="Search the log" />
        <select
          className="qd-select"
          aria-label="Which loads"
          value={reason}
          onChange={(event) => setReason(event.target.value as typeof reason)}
        >
          <option value="">Every load</option>
          <option value="counted">Counted as plays</option>
          {(Object.keys(NOT_COUNTED) as NotCounted[]).map((id) => (
            <option key={id} value={id}>
              Not counted: {NOT_COUNTED[id]}
            </option>
          ))}
          <option value="unmatched">Not found in your library</option>
        </select>
        <span className="dim num">{plural(matching.length, "load")}</span>
      </div>
      <HistoryTable
        label="Every load"
        rows={matching}
        columns={LOG_COLUMNS}
        rowKey={(row) => row.id}
        onOpen={(row) => {
          if (row.set !== null) showHistorySet(row.set);
        }}
        empty="Nothing matches."
      />
    </div>
  );
}
