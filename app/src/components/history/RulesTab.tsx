import { useEffect, useState } from "react";
import type { Definition } from "../../bindings/Definition";
import type { PlayHistoryReport } from "../../bindings/PlayHistoryReport";
import type { PlayRules } from "../../bindings/PlayRules";
import { backend, errorMessage } from "../../lib/backend";
import { formatDateTime, plural } from "../../lib/format";
import {
  binRows,
  DEFAULT_RULES,
  MATCH_NAMES,
  NOT_COUNTED,
  roughHours,
} from "../../lib/playHistory";
import {
  importHistory,
  setHistoryDataTab,
  setHistoryFilter,
  useHistory,
} from "../../store/history";
import { notifyError } from "../../store/toasts";
import { DataTable, Figure } from "../HistoryCharts";
import { importSummary, sourceProblem } from "../HistoryView";
import { ExportTab } from "./ExportTab";
import { Bins, binStart } from "./shared";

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

export function RulesTab({ report }: { report: PlayHistoryReport }) {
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
            How each load was matched to a track.{" "}
            <button
              type="button"
              className="link-button"
              onClick={() => setHistoryDataTab("matches")}
            >
              Review matches
            </button>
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
      <ExportTab />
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
