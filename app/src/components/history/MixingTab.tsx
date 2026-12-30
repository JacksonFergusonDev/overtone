import { useMemo } from "react";
import type { PlayHistoryReport } from "../../bindings/PlayHistoryReport";
import type { TogetherPair } from "../../bindings/TogetherPair";
import { plural } from "../../lib/format";
import {
  binRows,
  byLuck,
  formatPace,
  MINIMUM,
  percent,
  songName,
} from "../../lib/playHistory";
import { showHistoryTrack } from "../../store/history";
import {
  Boxed,
  CellGrid,
  DataTable,
  Figure,
  ShadeKey,
  type Cell,
} from "../HistoryCharts";
import { HistoryTable, type HistoryColumn } from "../HistoryTable";
import { Bins, binStart } from "./shared";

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

export function MixingTab({ report }: { report: PlayHistoryReport }) {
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
