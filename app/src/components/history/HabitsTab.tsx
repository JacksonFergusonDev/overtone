import { useMemo } from "react";
import type { PlayedSet } from "../../bindings/PlayedSet";
import type { PlayHistoryReport } from "../../bindings/PlayHistoryReport";
import { plural } from "../../lib/format";
import {
  calendarWeeks,
  countOf,
  dayName,
  MINIMUM,
  monthName,
  percent,
  WEEKDAYS,
} from "../../lib/playHistory";
import {
  CellGrid,
  Columns,
  Figure,
  Legend,
  ShadeKey,
  ShareCurve,
  type Cell,
} from "../HistoryCharts";
import { share } from "./shared";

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

export function HabitsTab({ report }: { report: PlayHistoryReport }) {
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
