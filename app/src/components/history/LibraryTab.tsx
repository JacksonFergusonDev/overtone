import type { PlayedAndOwned } from "../../bindings/PlayedAndOwned";
import type { PlayHistoryReport } from "../../bindings/PlayHistoryReport";
import { countOf, FIELD_NAMES, percent } from "../../lib/playHistory";
import { Columns, DataTable, Figure, Legend } from "../HistoryCharts";
import { share } from "./shared";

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

export function LibraryTab({ report }: { report: PlayHistoryReport }) {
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
