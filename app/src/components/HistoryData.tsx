import { save } from "@tauri-apps/plugin-dialog";
import { useEffect, useMemo, useState } from "react";
import type { Definition } from "../bindings/Definition";
import type { HistoryBin } from "../bindings/HistoryBin";
import type { HistoryComparison } from "../bindings/HistoryComparison";
import type { HistoryLogRow } from "../bindings/HistoryLogRow";
import type { HistoryQuery } from "../bindings/HistoryQuery";
import type { HistoryTable as TableName } from "../bindings/HistoryTable";
import type { NotCounted } from "../bindings/NotCounted";
import type { PlayedAndOwned } from "../bindings/PlayedAndOwned";
import type { PlayedSet } from "../bindings/PlayedSet";
import type { PlayHistoryReport } from "../bindings/PlayHistoryReport";
import type { PlayRules } from "../bindings/PlayRules";
import type { TogetherPair } from "../bindings/TogetherPair";
import { backend, errorMessage } from "../lib/backend";
import { formatBpm, formatDateTime, plural } from "../lib/format";
import {
  binRows,
  byLuck,
  calendarWeeks,
  countOf,
  dayName,
  DEFAULT_RULES,
  FIELD_NAMES,
  formatPace,
  logText,
  MATCH_NAMES,
  MINIMUM,
  monthName,
  NOT_COUNTED,
  percent,
  roughHours,
  songName,
  WEEKDAYS,
} from "../lib/playHistory";
import {
  importHistory,
  setHistoryFilter,
  showHistorySet,
  showHistoryTrack,
  useHistory,
  type DataTab,
} from "../store/history";
import { notify, notifyError } from "../store/toasts";
import {
  Boxed,
  CellGrid,
  Columns,
  DataTable,
  Figure,
  Legend,
  ShadeKey,
  ShareCurve,
  type Cell,
} from "./HistoryCharts";
import { KeptPanels, useShown } from "./HistoryPanels";
import { HistoryTable, type HistoryColumn } from "./HistoryTable";
import { importSummary, Search, sourceProblem, Tabs } from "./HistoryView";

const TABS: Record<DataTab, string> = {
  habits: "Habits",
  library: "Played and owned",
  mixing: "Mixing",
  compare: "Compare",
  log: "Log",
  rules: "Rules and export",
};

export function HistoryData({ report }: { report: PlayHistoryReport }) {
  const tab = useHistory((s) => s.dataTab);
  return (
    <>
      <Tabs
        small
        label="Data"
        names={TABS}
        current={tab}
        onSelect={(next) => useHistory.setState({ dataTab: next })}
      />
      <KeptPanels
        names={TABS}
        current={tab}
        panels={{
          habits: () => <Habits report={report} />,
          library: () => <Library report={report} />,
          mixing: () => <Mixing report={report} />,
          compare: () => <Compare report={report} />,
          log: () => <Log report={report} />,
          rules: () => <Rules report={report} />,
        }}
      />
    </>
  );
}

const share = (value: number) => `${Math.round(value * 100)}%`;

/** Where a bin starts: `1:30`, `<30 s`, `10+`. */
function binStart(bin: string): string {
  return bin
    .split(" to ")[0]
    .replace("under ", "<")
    .replace(/ or more$/, "+")
    .replace(/ min(\+?)$/, "$1");
}

/** A histogram whose bins are named for the reader and labeled sparsely. */
function Bins({
  label,
  bins,
  unit,
  tick,
}: {
  label: string;
  bins: readonly HistoryBin[];
  unit: string;
  tick?: (bin: string) => string;
}) {
  return (
    <Columns
      label={label}
      columns={bins.map((bin) => ({
        label: bin.label,
        value: bin.count,
        text: `${bin.label}: ${plural(bin.count, unit)}`,
      }))}
      tick={tick && ((column) => tick(column.label))}
    />
  );
}

function Calendar({ report }: { report: PlayHistoryReport }) {
  const { days } = report;
  const cells = useMemo(() => {
    const weeks = calendarWeeks(days);
    const most = Math.max(...days.map((day) => day.plays), 1);
    return {
      weeks,
      most,
      cells: weeks.flatMap((week, column) =>
        week.map(({ date, plays }, row): Cell => ({
          row,
          column,
          shade: plays / most,
          text: `${dayName(date)}: ${plural(plays, "play")}`,
        })),
      ),
    };
  }, [days]);
  if (days.length === 0) return null;
  return (
    <Figure
      title="Calendar"
      note="Plays on each day. A set that passes midnight belongs to the day it started."
      table={{
        head: ["Day", "Plays"],
        rows: [...days].reverse().map((day) => [dayName(day.date), day.plays]),
      }}
    >
      <CellGrid
        label={`Plays by day, ${days.length} days with plays`}
        cells={cells.cells}
        rows={7}
        columns={cells.weeks.length}
        size={13}
        fromEnd
        rowLabels={(at) => (at % 2 === 0 ? WEEKDAYS[at] : "")}
        columnLabels={(at) => {
          const [first] = cells.weeks[at];
          const month = first.date.slice(5, 7);
          const quarter = ["01", "04", "07", "10"].includes(month);
          return quarter && Number(first.date.slice(8)) <= 7
            ? monthName(first.date.slice(0, 7))
            : "";
        }}
      />
      <ShadeKey none="No plays" most={plural(cells.most, "play")} />
    </Figure>
  );
}

function NewTracks({ sets }: { sets: readonly PlayedSet[] }) {
  const later = sets.filter((set) => !set.early).reverse();
  return (
    <Columns
      label="Share of new tracks in each set"
      format={share}
      columns={later.map((set) => ({
        label: monthName(set.date.slice(0, 7)),
        value: set.tracks ? set.new_tracks / set.tracks : 0,
        text: `${dayName(set.date)}: ${countOf(set.new_tracks, set.tracks)} tracks new`,
      }))}
    />
  );
}

function Overlap({ report }: { report: PlayHistoryReport }) {
  const { similarity } = report;
  const count = similarity.sets.length;
  const cells = useMemo(
    () =>
      similarity.shared.flatMap((row, a) =>
        row.map((shared, b): Cell => {
          const all =
            similarity.shared[a][a] + similarity.shared[b][b] - shared;
          return {
            row: a,
            column: b,
            shade: a === b ? 0 : shared / all,
            text:
              a === b
                ? `${dayName(similarity.dates[a])}: ${plural(shared, "track")}`
                : `${dayName(similarity.dates[a])} and ${dayName(similarity.dates[b])}: ${plural(shared, "shared track")}`,
          };
        }),
      ),
    [similarity],
  );
  if (count < 2) return null;
  // The darkest cell is the closest pair, or few would show at all.
  const most = Math.max(...cells.map((cell) => cell.shade), 0.01);
  const repeats = report.sets
    .filter((set) => set.shared_with_previous !== null)
    .map((set) => ({ set, shared: set.shared_with_previous ?? 0 }));
  const none = repeats.filter(({ shared }) => shared === 0).length;
  return (
    <Figure
      title="How alike your sets are"
      topic="history.overlap"
      note={`${countOf(none, repeats.length)} sets shared no track with the set before. The grid has your latest ${count} sets, oldest first; a stronger color means more tracks in common.`}
      table={{
        head: ["Set", "Tracks", "From the set before"],
        rows: repeats.map(({ set, shared }) => [
          dayName(set.date),
          set.tracks,
          shared,
        ]),
      }}
    >
      <CellGrid
        label={`Tracks shared between your latest ${count} sets`}
        cells={cells.map((cell) => ({ ...cell, shade: cell.shade / most }))}
        rows={count}
        columns={count}
        size={14}
        rowLabels={(at) =>
          at % 5 === 0
            ? monthName(similarity.dates[at].slice(0, 7)).replace(/ 20/, " ’")
            : ""
        }
      />
      <ShadeKey
        none="Nothing in common"
        most={`${Math.round(most * 100)}% in common`}
      />
    </Figure>
  );
}

function Habits({ report }: { report: PlayHistoryReport }) {
  const { concentration: lean, freshness, clock, totals } = report;
  const early = report.sets.filter((set) => set.early).length;
  return (
    <div className="scroll-view">
      <Calendar report={report} />
      {lean && (
        <Figure
          title="How much you lean on favorites"
          topic="history.concentration"
          note={`Your most played tenth of tracks gets ${share(lean.top_tenth)} of plays. If you'd picked every play at random, it would get ${share(lean.top_tenth_by_chance)}.`}
          table={{
            head: ["Most played tracks", "Share of plays", "At random"],
            rows: lean.curve.map((p) => [
              share(p.tracks),
              share(p.plays),
              share(p.by_chance),
            ]),
          }}
        >
          <Legend
            items={[
              ["Your plays", "main"],
              ["Picked at random", "chance"],
            ]}
          />
          <ShareCurve
            label="Share of plays by share of tracks, most played first"
            xLabel="Tracks, most played first"
            points={lean.curve.map((p) => ({
              x: p.tracks,
              y: p.plays,
              chance: p.by_chance,
              text: `Top ${share(p.tracks)} of tracks: ${share(p.plays)} of plays, ${share(p.by_chance)} at random`,
            }))}
          />
          <dl className="facts">
            <div>
              <dt>Gini</dt>
              <dd>
                {lean.gini.toFixed(2)}, {lean.gini_by_chance.toFixed(2)} at
                random
              </dd>
            </div>
            <div>
              <dt>Effective tracks</dt>
              <dd>
                {Math.round(lean.effective_tracks).toLocaleString()} of{" "}
                {totals.tracks.toLocaleString()},{" "}
                {Math.round(lean.effective_tracks_by_chance).toLocaleString()}{" "}
                at random
              </dd>
            </div>
          </dl>
        </Figure>
      )}
      <Figure
        title="New tracks in each set"
        topic="history.fresh"
        note={
          freshness.sets < MINIMUM.freshSets
            ? `Not enough sets yet: ${freshness.sets} of ${MINIMUM.freshSets}, after the first 10 in your history, when everything looks new.`
            : `${percent(freshness.new_tracks, freshness.tracks)} of tracks weren't in your history before the set, over ${plural(freshness.sets, "set")}.${early > 0 ? ` That leaves out ${plural(early, "set")} from the start of your history, when everything looks new.` : ""}`
        }
        table={{
          head: ["Set", "New", "Tracks"],
          rows: report.sets.map((set) => [
            `${dayName(set.date)}${set.early ? " (start)" : ""}`,
            set.new_tracks,
            set.tracks,
          ]),
        }}
      >
        {freshness.sets >= MINIMUM.freshSets && (
          <NewTracks sets={report.sets} />
        )}
        <p className="dim">
          {freshness.followed < MINIMUM.followedTracks
            ? `Too few new tracks have 90 days of history after them to say how many stick (${freshness.followed} so far).`
            : `${countOf(freshness.played_again, freshness.followed)} new tracks (${percent(freshness.played_again, freshness.followed)}) came back in another set within 90 days.`}
        </p>
      </Figure>
      <Overlap report={report} />
      <Figure
        title="When your sets start"
        topic="history.clock"
        note={
          totals.sets < MINIMUM.clockSets
            ? `Not enough sets yet: ${totals.sets} of ${MINIMUM.clockSets}.`
            : "Set starts in local time. Small differences between days are usually chance."
        }
        table={{
          head: ["Start", "Sets"],
          rows: [
            ...clock.weekdays.map((n, at): [string, number] => [
              WEEKDAYS[at],
              n,
            ]),
            ...clock.hours.map((n, at): [string, number] => [`${at}:00`, n]),
          ],
        }}
      >
        {totals.sets >= MINIMUM.clockSets && (
          <div className="history-columns">
            <Columns
              label="Set starts by weekday"
              columns={clock.weekdays.map((n, at) => ({
                label: WEEKDAYS[at],
                value: n,
                text: `${WEEKDAYS[at]}: ${plural(n, "set")}`,
              }))}
            />
            <Columns
              label="Set starts by hour"
              columns={clock.hours.map((n, at) => ({
                label: `${at}`,
                value: n,
                text: `${at}:00 to ${at + 1}:00: ${plural(n, "set")}`,
              }))}
              tick={(_, at) => (at % 3 === 0 ? `${at}` : null)}
            />
          </div>
        )}
      </Figure>
    </div>
  );
}

function OwnedFigure({ owned }: { owned: PlayedAndOwned }) {
  const name = FIELD_NAMES[owned.field];
  const played = (n: number) => (owned.plays_with ? n / owned.plays_with : 0);
  const have = (n: number) => (owned.owned_with ? n / owned.owned_with : 0);
  const rows = owned.bins.map((bin): [string, string, string] => [
    bin.label,
    percent(bin.plays, owned.plays_with) || "0%",
    percent(bin.owned, owned.owned_with) || "0%",
  ]);
  const table = { head: [name, "Of plays", "Of library"], rows };
  const coverage = `${percent(owned.plays_with, owned.plays) || "0%"} of plays and ${percent(owned.owned_with, owned.owned) || "0%"} of library tracks have one.`;
  if (owned.sparse) {
    return (
      <Figure title={name}>
        <p className="dim">Too few tracks are tagged to compare. {coverage}</p>
      </Figure>
    );
  }
  const long = ["artist", "label", "genre"].includes(owned.field);
  return (
    <Figure
      title={name}
      topic="history.owned"
      note={long ? `The ${rows.length} you play most. ${coverage}` : coverage}
      table={long ? undefined : table}
    >
      {long ? (
        <DataTable {...table} />
      ) : (
        <>
          <Legend
            items={[
              ["Of plays", "main"],
              ["Of your library", "against"],
            ]}
          />
          <Columns
            label={`${name}: plays beside your library`}
            format={share}
            columns={owned.bins.map((bin) => ({
              label: bin.label.replace(/ to .*/, ""),
              value: played(bin.plays),
              against: have(bin.owned),
              text: `${bin.label}${owned.field === "bpm" ? " BPM" : ""}: ${share(played(bin.plays))} of plays, ${share(have(bin.owned))} of library`,
            }))}
          />
        </>
      )}
    </Figure>
  );
}

function Library({ report }: { report: PlayHistoryReport }) {
  return (
    <div className="scroll-view">
      <p className="dim history-note">
        How your plays spread over a tag, beside how your library does. Only
        plays Overtone found in your library count here:{" "}
        {countOf(report.totals.matched_plays, report.totals.plays)}.
      </p>
      {report.owned.map((owned) => (
        <OwnedFigure key={owned.field} owned={owned} />
      ))}
    </div>
  );
}

/** Camelot names by wheel rank: 1A, 1B, 2A, and so on. */
const KEY_NAMES = Array.from(
  { length: 24 },
  (_, rank) => `${Math.floor(rank / 2) + 1}${rank % 2 ? "B" : "A"}`,
);

const TOGETHER_COLUMNS: HistoryColumn<TogetherPair>[] = [
  {
    id: "a",
    label: "Track",
    width: "minmax(120px, 2fr)",
    value: (pair) => songName(pair.a),
  },
  {
    id: "b",
    label: "With",
    width: "minmax(120px, 2fr)",
    value: (pair) => songName(pair.b),
  },
  {
    id: "sets",
    label: "Sets",
    width: "56px",
    num: true,
    value: (pair) => pair.sets,
  },
  {
    id: "expected",
    label: "By chance",
    width: "84px",
    num: true,
    value: (pair) => pair.expected,
    show: (pair) => pair.expected.toFixed(1),
  },
];

function Mixing({ report }: { report: PlayHistoryReport }) {
  const { transitions, together, pace, decks, totals } = report;
  const { keys, bpm } = transitions;
  const cells = useMemo(() => {
    const most = Math.max(...keys.matrix.map((move) => move.changes), 1);
    const counts = new Map(
      keys.matrix.map((m) => [m.from * 24 + m.to, m.changes]),
    );
    return Array.from({ length: 24 * 24 }, (_, at): Cell => {
      const [from, to] = [Math.floor(at / 24), at % 24];
      const changes = counts.get(at) ?? 0;
      return {
        row: from,
        column: to,
        shade: changes / most,
        text: `${KEY_NAMES[from]} into ${KEY_NAMES[to]}: ${plural(changes, "change")}`,
      };
    });
  }, [keys]);
  if (transitions.changes === 0) {
    return (
      <p className="dim history-none">
        These appear once you&apos;ve played a set.
      </p>
    );
  }
  return (
    <div className="scroll-view">
      <Figure
        title="Pace"
        note={`Time between one load and the next in a set. Half are under ${formatPace(totals.pace_seconds)}.`}
        table={{ head: ["Time", "Changes"], rows: binRows(pace) }}
      >
        <Bins
          label="Time between loads"
          bins={pace}
          unit="change"
          tick={binStart}
        />
      </Figure>
      <Figure
        title="BPM moves"
        topic="history.bpm"
        note={
          bpm.changes < MINIMUM.changes
            ? `Not enough changes with both BPMs yet: ${bpm.changes} of ${MINIMUM.changes}.`
            : `${bpm.faster.toLocaleString()} changes went faster, ${bpm.slower.toLocaleString()} slower, and ${bpm.same.toLocaleString()} stayed the same.`
        }
        table={{ head: ["Change in BPM", "Changes"], rows: binRows(bpm.bins) }}
      >
        {bpm.changes >= MINIMUM.changes && (
          <Bins
            label="Change in BPM from track to track"
            bins={bpm.bins}
            unit="change"
            tick={(bin) =>
              // The bar beside Same leaves out no change.
              bin.startsWith("0% to")
                ? ">0%"
                : bin.startsWith("under")
                  ? bin.replace("under ", "<")
                  : bin.split(" ")[0]
            }
          />
        )}
      </Figure>
      <Figure
        title="Key moves"
        topic="history.keys"
        note={
          keys.changes < MINIMUM.matrixChanges
            ? `Not enough changes with both keys yet: ${keys.changes} of ${MINIMUM.matrixChanges}.`
            : `From the key on the left into the key at the top, over ${keys.changes.toLocaleString()} changes.`
        }
        table={{
          head: ["Move", "Changes"],
          rows: [...keys.matrix]
            .sort((a, b) => b.changes - a.changes)
            .map((move) => [
              `${KEY_NAMES[move.from]} into ${KEY_NAMES[move.to]}`,
              move.changes,
            ]),
        }}
      >
        {keys.changes >= MINIMUM.matrixChanges && (
          <>
            <CellGrid
              label="Changes from each key into each key"
              cells={cells}
              rows={24}
              columns={24}
              size={20}
              rowLabels={(at) => KEY_NAMES[at]}
              columnLabels={(at) => (at % 2 === 0 ? KEY_NAMES[at] : "")}
            />
            <ShadeKey
              none="None"
              most={plural(
                Math.max(...keys.matrix.map((move) => move.changes)),
                "change",
              )}
            />
          </>
        )}
      </Figure>
      <Figure
        title="Played together"
        topic="history.together"
        note={
          together.tested === 0
            ? "This needs tracks that are each in at least 3 sets."
            : `Tracks that share more sets than how often you play them explains. Overtone tested ${plural(together.tested, "pair")} and ${together.pairs.length === 1 ? "1 passed" : `${together.pairs.length} passed`}. Luck alone would pass ${byLuck(together.by_luck)}.`
        }
      >
        {together.pairs.length > 0 && (
          <Boxed rows={together.pairs.length}>
            <HistoryTable
              label="Tracks played together"
              rows={together.pairs}
              columns={TOGETHER_COLUMNS}
              rowKey={(pair) => `${pair.a.key}+${pair.b.key}`}
              onOpen={(pair) => showHistoryTrack(pair.a.key)}
            />
          </Boxed>
        )}
      </Figure>
      <Figure title="Decks">
        <DataTable
          head={["Deck", "Plays", "Share"]}
          rows={decks.map((deck) => [
            deck.label,
            deck.count,
            percent(deck.count, totals.plays),
          ])}
        />
      </Figure>
    </div>
  );
}

/** One side of a comparison: a year of the record, or a set. */
function sideQuery(choice: string, report: PlayHistoryReport): HistoryQuery {
  const base = { ...report.query, from: null, to: null, set: null };
  return choice.startsWith("set:")
    ? { ...base, sets: "all", set: Number(choice.slice(4)) }
    : { ...base, from: `${choice}-01-01`, to: `${choice}-12-31` };
}

function Compare({ report }: { report: PlayHistoryReport }) {
  const { record, sets } = report;
  const years = useMemo(() => {
    if (!record.first_date || !record.last_date) return [];
    const first = Number(record.first_date.slice(0, 4));
    const last = Number(record.last_date.slice(0, 4));
    // At most what a DJ could have, whatever the dates say.
    const years = Math.min(last - first + 1, 50);
    return Array.from({ length: years }, (_, at) => `${last - at}`);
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

function Log({ report }: { report: PlayHistoryReport }) {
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

function Threshold({
  label,
  unit,
  value,
  min,
  max,
  onChange,
}: {
  label: string;
  unit: string;
  value: number;
  min: number;
  max: number;
  onChange: (value: number) => void;
}) {
  const [text, setText] = useState(String(value));
  const [shown, setShown] = useState(value);
  // Follows a change made elsewhere, such as Reset.
  if (shown !== value) {
    setShown(value);
    setText(String(value));
  }
  const commit = () => {
    const next = Math.min(max, Math.max(min, Math.round(Number(text))));
    if (!text.trim() || !Number.isFinite(next)) setText(String(value));
    else {
      setText(String(next));
      if (next !== value) onChange(next);
    }
  };
  return (
    <label className="history-threshold">
      <span>{label}</span>
      <input
        type="number"
        min={min}
        max={max}
        value={text}
        onChange={(event) => setText(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => event.key === "Enter" && commit()}
      />
      <span className="dim">{unit}</span>
    </label>
  );
}

const TABLES: Record<TableName, string> = {
  plays: "Plays",
  entries: "Every load",
  sets: "Sets",
  tracks: "Tracks",
  artists: "Artists",
  pairs: "Pairs you return to",
};

function Export({ query }: { query: HistoryQuery }) {
  const [table, setTable] = useState<TableName>("plays");
  const write = async (chosen: TableName | null) => {
    try {
      const extension = chosen ? "csv" : "json";
      const path = await save({
        title: "Export play history",
        defaultPath: `overtone-history-${chosen ?? "report"}.${extension}`,
        filters: [{ name: extension.toUpperCase(), extensions: [extension] }],
      });
      if (!path) return;
      await backend.exportPlayHistory(query, chosen, path);
      notify("Play history exported.");
    } catch (error) {
      notifyError(`Couldn't export: ${errorMessage(error)}`);
    }
  };
  return (
    <Figure title="Export">
      <p className="dim">Uses the filters above and the rules on this page.</p>
      <div className="history-toolbar">
        <select
          className="qd-select"
          aria-label="Table to export"
          value={table}
          onChange={(event) => setTable(event.target.value as TableName)}
        >
          {(Object.keys(TABLES) as TableName[]).map((id) => (
            <option key={id} value={id}>
              {TABLES[id]}
            </option>
          ))}
        </select>
        <button type="button" className="btn" onClick={() => void write(table)}>
          Export as CSV…
        </button>
        <button type="button" className="btn" onClick={() => void write(null)}>
          Export everything as JSON…
        </button>
      </div>
    </Figure>
  );
}

function Rules({ report }: { report: PlayHistoryReport }) {
  const rules = useHistory((s) => s.filter.rules);
  const importing = useHistory((s) => s.importing);
  const imported = useHistory((s) => s.imported);
  const checked = useHistory((s) => s.checked);
  const [definitions, setDefinitions] = useState<Definition[]>([]);
  useEffect(() => {
    backend
      .playHistoryDefinitions()
      .then(setDefinitions)
      .catch((error: unknown) => notifyError(errorMessage(error)));
  }, []);
  const { record, totals } = report;
  // What the last look found, over what is known from an earlier one.
  const looked = checked?.sources ?? [];
  const failed = looked.filter((s) => s.status === "failed");
  const sources = [
    ...record.sources.map((source) => {
      const now = looked.find((s) => s.path === source.path);
      return { ...source, problem: now ? sourceProblem(now) : source.problem };
    }),
    ...failed
      .filter((s) => !record.sources.some((known) => known.path === s.path))
      .map((s) => ({
        path: s.path,
        imported_at: null,
        problem: sourceProblem(s),
      })),
  ];
  const change = (patch: Partial<PlayRules>) =>
    setHistoryFilter({ rules: { ...rules, ...patch } });
  const changed = (Object.keys(DEFAULT_RULES) as (keyof PlayRules)[]).some(
    (key) => rules[key] !== DEFAULT_RULES[key],
  );
  return (
    <div className="scroll-view">
      <Figure title="What counts">
        <p className="dim">
          Change these to see how much the numbers depend on them. They apply to
          the whole page until you close Overtone.
        </p>
        <Threshold
          label="A play is at least"
          unit="seconds on deck"
          min={0}
          max={3600}
          value={rules.min_seconds}
          onChange={(min_seconds) => change({ min_seconds })}
        />
        <Threshold
          label="A set ends after"
          unit="minutes without a load"
          min={1}
          max={720}
          value={rules.max_gap_minutes}
          onChange={(max_gap_minutes) => change({ max_gap_minutes })}
        />
        <Threshold
          label="A set has at least"
          unit="plays"
          min={2}
          max={100}
          value={rules.min_set_plays}
          onChange={(min_set_plays) => change({ min_set_plays })}
        />
        <p role="status">
          {plural(totals.plays, "play")} of {plural(totals.tracks, "track")} in{" "}
          {plural(totals.sets, "set")}, {roughHours(totals.playing_ms)}.{" "}
          {changed && (
            <button
              type="button"
              className="link-button"
              onClick={() => change(DEFAULT_RULES)}
            >
              Reset
            </button>
          )}
        </p>
      </Figure>
      <Figure
        title="Time on deck"
        note="Every load Serato marked played, whatever the filters. It runs until the deck is next loaded, so it's not how long you heard the track."
        table={{
          head: ["Time on deck", "Loads"],
          rows: binRows(record.on_deck),
        }}
      >
        <Bins
          label="Time on deck"
          bins={record.on_deck}
          unit="load"
          tick={binStart}
        />
      </Figure>
      <div className="history-columns">
        <Figure title="What was left out">
          <p className="dim">
            Of {plural(record.entries, "load")} in{" "}
            {plural(record.sessions, "session")}, whatever the filters.
          </p>
          <DataTable
            head={["Loads", "Count"]}
            rows={[
              ["Counted as plays", record.counted],
              ...record.not_counted.map((row): [string, number] => [
                NOT_COUNTED[row.reason],
                row.entries,
              ]),
            ]}
          />
        </Figure>
        <Figure title="Found in your library">
          <p className="dim">
            How each load was matched to a track. Overtone never guesses between
            two that fit.
          </p>
          <DataTable
            head={["Match", "Loads", "Plays here"]}
            rows={record.matching.map((row) => [
              MATCH_NAMES[row.method],
              row.entries,
              row.plays,
            ])}
          />
        </Figure>
      </div>
      <Export query={report.query} />
      <Figure title="Where it comes from">
        <ul className="history-lines">
          {sources.map((source) => (
            <li key={source.path} className="history-source">
              <span className="history-path" title={source.path}>
                {source.path}
              </span>
              <span className="dim">
                {source.imported_at === null
                  ? "Never read"
                  : formatDateTime(source.imported_at)}
              </span>
              {source.problem && (
                <span className="error-text">{source.problem}</span>
              )}
            </li>
          ))}
        </ul>
        <p className="dim">
          Overtone checks these again when you open History. Use the button to
          look in the usual places once more, such as after connecting a drive.
          History you clear in Serato stays here.
        </p>
        <button
          type="button"
          className="btn"
          disabled={importing}
          onClick={() => void importHistory()}
        >
          {importing ? "Importing…" : "Import from Serato"}
        </button>
        {imported && <p role="status">{importSummary(imported)}</p>}
      </Figure>
      <Figure title="Definitions">
        <dl className="history-definitions">
          {definitions.map((definition) => (
            <div key={definition.name}>
              <dt>{definition.name}</dt>
              <dd>
                {definition.meaning}{" "}
                {definition.minimum !== "None" && (
                  <span className="dim">Needs: {definition.minimum}.</span>
                )}
              </dd>
            </div>
          ))}
        </dl>
      </Figure>
    </div>
  );
}
