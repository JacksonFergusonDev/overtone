import type { PlayedPair } from "../../bindings/PlayedPair";
import type { PlayedSong } from "../../bindings/PlayedSong";
import type { PlayHistoryReport } from "../../bindings/PlayHistoryReport";
import {
  byLuck,
  countOf,
  MINIMUM,
  percent,
  songName,
} from "../../lib/playHistory";
import { Boxed, Figure } from "../HistoryCharts";
import { HistoryTable, type HistoryColumn } from "../HistoryTable";
import { ShareBar, SongLink } from "./shared";

const songColumn = <T,>(
  id: string,
  label: string,
  song: (row: T) => PlayedSong,
): HistoryColumn<T> => ({
  id,
  label,
  width: "minmax(120px, 2fr)",
  value: (row) => songName(song(row)),
  show: (row) => <SongLink song={song(row)} />,
});

const PAIR_COLUMNS: HistoryColumn<PlayedPair>[] = [
  songColumn("from", "From", (pair) => pair.from),
  songColumn("to", "Into", (pair) => pair.to),
  {
    id: "sets",
    label: "Sets",
    width: "56px",
    num: true,
    value: (pair) => pair.sets,
  },
  {
    id: "both",
    label: "Sets with both",
    width: "110px",
    num: true,
    value: (pair) => pair.sets_with_both,
  },
];

function AgainstChance({
  part,
  whole,
  chance,
}: {
  part: number;
  whole: number;
  chance: number | null;
}) {
  if (whole < MINIMUM.changes || chance === null) {
    return (
      <p className="dim">
        {countOf(part, whole)} changes. That&apos;s too few to say more.
      </p>
    );
  }
  return (
    <>
      <p>
        <strong>{percent(part, whole)}</strong> of {whole.toLocaleString()}{" "}
        changes, against {percent(chance, 1)} if you had played the same sets in
        a random order.
      </p>
      <ShareBar part={part} whole={whole} chance={chance} />
    </>
  );
}

export function TransitionsTab({ report }: { report: PlayHistoryReport }) {
  const { transitions } = report;
  const { keys, bpm, pairs } = transitions;
  const near = keys.same + keys.step + keys.relative;
  if (transitions.changes === 0) {
    return (
      <p className="dim history-none">
        Transitions appear once you&apos;ve played a set.
      </p>
    );
  }
  return (
    <div className="scroll-view">
      <div className="history-columns">
        <Figure
          title="Staying in key"
          topic="history.keys"
          table={{
            head: ["Next key", "Changes"],
            rows: [
              ["Same key", keys.same],
              ["One step round the wheel", keys.step],
              ["Relative major or minor", keys.relative],
              ["Anything else", keys.changes - near],
            ],
          }}
        >
          <AgainstChance
            part={near}
            whole={keys.changes}
            chance={keys.near_by_chance}
          />
        </Figure>
        <Figure
          title="Staying near the BPM"
          topic="history.bpm"
          table={{
            head: ["Next BPM", "Changes"],
            rows: [
              ["Within 6%", bpm.within_six],
              ["Same", bpm.same],
              ["Faster", bpm.faster],
              ["Slower", bpm.slower],
            ],
          }}
        >
          <AgainstChance
            part={bpm.within_six}
            whole={bpm.changes}
            chance={bpm.within_six_by_chance}
          />
        </Figure>
      </div>
      <Figure title="Pairs you return to" topic="history.pairs">
        <p className="dim">
          {pairs.length === 0
            ? "You haven't played one track straight into another in three different sets yet."
            : `One track straight into another in at least 3 sets. A random order of your sets would give ${byLuck(transitions.pairs_by_chance)}.`}
        </p>
        {pairs.length > 0 && (
          <Boxed rows={pairs.length}>
            <HistoryTable
              label="Pairs you return to"
              rows={pairs}
              columns={PAIR_COLUMNS}
              rowKey={(pair) => `${pair.from.key}>${pair.to.key}`}
            />
          </Boxed>
        )}
      </Figure>
    </div>
  );
}
