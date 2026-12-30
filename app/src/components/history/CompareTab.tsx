import { useEffect, useMemo, useState } from "react";
import type { HistoryComparison } from "../../bindings/HistoryComparison";
import type { HistoryQuery } from "../../bindings/HistoryQuery";
import type { PlayHistoryReport } from "../../bindings/PlayHistoryReport";
import { backend, errorMessage } from "../../lib/backend";
import { formatBpm, plural } from "../../lib/format";
import {
  countOf,
  dayName,
  formatPace,
  MINIMUM,
  percent,
  roughHours,
  songName,
} from "../../lib/playHistory";
import { DataTable, Figure } from "../HistoryCharts";
import { useShown } from "../HistoryPanels";

/** One side of a comparison: a year of the record, or a set. */
function sideQuery(choice: string, report: PlayHistoryReport): HistoryQuery {
  const base = { ...report.query, from: null, to: null, set: null };
  return choice.startsWith("set:")
    ? { ...base, sets: "all", set: Number(choice.slice(4)) }
    : { ...base, from: `${choice}-01-01`, to: `${choice}-12-31` };
}

export function CompareTab({ report }: { report: PlayHistoryReport }) {
  const { record, sets } = report;
  const years = useMemo(() => {
    if (!record.first_date || !record.last_date) return [];
    const first = Number(record.first_date.slice(0, 4));
    const last = Number(record.last_date.slice(0, 4));
    // At most what a DJ could have, whatever the dates say.
    const count = Math.min(last - first + 1, 50);
    return Array.from({ length: count }, (_, at) => `${last - at}`);
  }, [record]);
  const choices = useMemo(
    () => [
      ...years.map((year): [string, string] => [year, year]),
      ...sets.map((set): [string, string] => [
        `set:${set.id}`,
        `Set on ${dayName(set.date)}, ${set.start}`,
      ]),
    ],
    [years, sets],
  );
  const [picked, setPicked] = useState<[string, string] | null>(null);
  const [a, b] = picked ?? [
    choices[1]?.[0] ?? choices[0]?.[0] ?? "",
    choices[0]?.[0] ?? "",
  ];
  const shown = useShown();
  const [found, setFound] = useState<HistoryComparison | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loaded, setLoaded] = useState<unknown[]>([]);
  const current = loaded[0] === a && loaded[1] === b && loaded[2] === report;
  useEffect(() => {
    if (!a || !b || !shown || current) return;
    let live = true;
    backend.comparePlayHistory(sideQuery(a, report), sideQuery(b, report)).then(
      (result) => {
        if (!live) return;
        setFound(result);
        setError(null);
        setLoaded([a, b, report]);
      },
      (err: unknown) => {
        if (!live) return;
        setError(errorMessage(err));
        setLoaded([a, b, report]);
      },
    );
    return () => {
      live = false;
    };
  }, [a, b, report, shown, current]);
  const names = new Map(choices);
  const rows: [string, (side: HistoryComparison["a"]) => string][] = [
    ["Plays", (s) => s.totals.plays.toLocaleString()],
    ["Tracks", (s) => s.totals.tracks.toLocaleString()],
    ["Sets", (s) => s.totals.sets.toLocaleString()],
    ["Time playing", (s) => roughHours(s.totals.playing_ms)],
    ["Pace", (s) => formatPace(s.totals.pace_seconds)],
    ["Middle BPM", (s) => formatBpm(s.bpm_median)],
    [
      "Near-key changes",
      (s) =>
        s.key_changes < MINIMUM.changes
          ? countOf(s.key_changes_near, s.key_changes)
          : percent(s.key_changes_near, s.key_changes),
    ],
    ["Most played", (s) => s.top_tracks[0]?.song.title ?? ""],
  ];
  const picker = (side: 0 | 1, label: string, value: string) => (
    <select
      className="qd-select"
      aria-label={label}
      value={value}
      onChange={(event) =>
        setPicked(
          side === 0 ? [event.target.value, b] : [a, event.target.value],
        )
      }
    >
      {choices.map(([id, name]) => (
        <option key={id} value={id}>
          {name}
        </option>
      ))}
    </select>
  );
  return (
    <div className="scroll-view">
      <div className="history-toolbar">
        {picker(0, "Compare", a)}
        <span className="dim">with</span>
        {picker(1, "With", b)}
      </div>
      <p className="dim history-note">
        A year replaces the period above. A set counts whatever the filters.
      </p>
      {error && (
        <p className="error-text" role="alert">
          {error}
        </p>
      )}
      {found && (
        <>
          <section className="card">
            <DataTable
              head={[
                "",
                names.get(a) ?? a,
                `${names.get(b) ?? b}${a === b ? " " : ""}`,
              ]}
              rows={rows.map(([name, value]) => [
                name,
                value(found.a),
                value(found.b),
              ])}
            />
          </section>
          <Figure
            title="Tracks in both"
            note={`${plural(found.shared_tracks, "track")} in both${found.shared_tracks > found.shared.length ? `. These are the ${found.shared.length} you played most` : ""}.`}
          >
            {found.shared.length > 0 && (
              <DataTable
                head={["Track", "Plays in the first", "In the second"]}
                rows={found.shared.map((row) => [
                  songName(row.song),
                  row.plays_a,
                  row.plays_b,
                ])}
              />
            )}
          </Figure>
        </>
      )}
    </div>
  );
}
