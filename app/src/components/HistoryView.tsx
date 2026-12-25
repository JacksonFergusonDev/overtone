import { Search as SearchIcon } from "lucide-react";
import { useEffect } from "react";
import type { HistoryImportReport } from "../bindings/HistoryImportReport";
import type { SetFilter } from "../bindings/SetFilter";
import { plural } from "../lib/format";
import {
  PERIOD_NAMES,
  SET_FILTER_NAMES,
  type Period,
} from "../lib/playHistory";
import {
  importHistory,
  openHistory,
  setHistoryFilter,
  useHistory,
  type HistoryLevel,
} from "../store/history";
import { useUi } from "../store/ui";
import { HistoryData } from "./HistoryData";
import { HistoryExplore } from "./HistoryExplore";
import { HistoryOverview } from "./HistoryOverview";
import "../history.css";

const LEVELS: Record<HistoryLevel, string> = {
  overview: "Overview",
  explore: "Explore",
  data: "Data",
};

/** Tabs that switch what is below them. The arrow keys move between them. */
export function Tabs<T extends string>({
  label,
  names,
  current,
  onSelect,
  small,
}: {
  label: string;
  names: Record<T, string>;
  current: T;
  onSelect: (tab: T) => void;
  small?: boolean;
}) {
  const ids = Object.keys(names) as T[];
  return (
    <div
      role="tablist"
      aria-label={label}
      className={`history-tabs${small ? " small-tabs" : ""}`}
      onKeyDown={(event) => {
        const step = { ArrowRight: 1, ArrowLeft: -1 }[event.key];
        if (!step) return;
        event.preventDefault();
        const next =
          ids[(ids.indexOf(current) + step + ids.length) % ids.length];
        onSelect(next);
        event.currentTarget
          .querySelector<HTMLElement>(`[data-tab="${next}"]`)
          ?.focus();
      }}
    >
      {ids.map((id) => (
        <button
          key={id}
          type="button"
          role="tab"
          data-tab={id}
          aria-selected={id === current}
          tabIndex={id === current ? 0 : -1}
          onClick={() => onSelect(id)}
        >
          {names[id]}
        </button>
      ))}
    </div>
  );
}

export function Search({
  value,
  onChange,
  label,
}: {
  value: string;
  onChange: (value: string) => void;
  label: string;
}) {
  return (
    <label className="search">
      <SearchIcon size={14} aria-hidden="true" />
      <input
        type="search"
        aria-label={label}
        placeholder={label}
        value={value}
        onChange={(event) => onChange(event.target.value)}
      />
    </label>
  );
}

/** Applies to every number on the page, so it sits above all of them. */
function Filters() {
  const filter = useHistory((s) => s.filter);
  return (
    <div className="history-filters">
      <select
        className="qd-select"
        aria-label="Period"
        value={filter.period}
        onChange={(event) =>
          setHistoryFilter({ period: event.target.value as Period })
        }
      >
        {(Object.keys(PERIOD_NAMES) as Period[]).map((period) => (
          <option key={period} value={period}>
            {PERIOD_NAMES[period]}
          </option>
        ))}
      </select>
      {filter.period === "custom" && (
        <>
          <input
            type="date"
            aria-label="From"
            value={filter.from}
            onChange={(event) => setHistoryFilter({ from: event.target.value })}
          />
          <input
            type="date"
            aria-label="To"
            value={filter.to}
            onChange={(event) => setHistoryFilter({ to: event.target.value })}
          />
        </>
      )}
      <select
        className="qd-select"
        aria-label="Sets to count"
        value={filter.sets}
        onChange={(event) =>
          setHistoryFilter({ sets: event.target.value as SetFilter })
        }
      >
        {(Object.keys(SET_FILTER_NAMES) as SetFilter[]).map((sets) => (
          <option key={sets} value={sets}>
            {SET_FILTER_NAMES[sets]}
          </option>
        ))}
      </select>
    </div>
  );
}

/** What an import found, in a sentence or two. */
export function importSummary(report: HistoryImportReport): string {
  const failed = report.sources.filter((s) => s.status === "failed");
  const found = report.sources.some((s) => s.status === "imported");
  if (failed.length > 0) {
    return `Couldn't read ${failed[0].path}: ${failed[0].message}`;
  }
  if (!found) {
    return "Overtone didn't find any Serato play history on this computer.";
  }
  if (report.entries_added + report.entries_updated === 0) {
    return "Already up to date.";
  }
  return `Added ${plural(report.entries_added, "track load")} from ${plural(report.sessions_added, "new session")}.`;
}

function FirstRun() {
  const importing = useHistory((s) => s.importing);
  const imported = useHistory((s) => s.imported);
  return (
    <div className="empty history-first">
      <h2>See what you&apos;ve been playing</h2>
      <p>
        Serato keeps a log of every track you load. Overtone can read it and
        show your most played tracks, your sets, and how you mix.
      </p>
      <p className="dim">
        Overtone only reads Serato&apos;s files and never changes them, so
        Serato can stay open. The history stays on this computer.
      </p>
      <button
        type="button"
        className="btn btn-primary"
        disabled={importing}
        onClick={() => void importHistory()}
      >
        {importing ? "Importing…" : "Import from Serato"}
      </button>
      {imported && <p role="status">{importSummary(imported)}</p>}
    </div>
  );
}

export function HistoryView() {
  const shown = useUi((s) => s.view === "history");
  const { report, loading, error, level } = useHistory();
  useEffect(() => {
    if (shown) void openHistory();
  }, [shown]);

  const started = report !== null && report.record.entries > 0;
  return (
    <div className="view history-view">
      <header className="view-header history-header">
        <h1 className="view-title">History</h1>
        {started && (
          <>
            <Tabs
              label="Level of detail"
              names={LEVELS}
              current={level}
              onSelect={(next) => useHistory.setState({ level: next })}
            />
            <Filters />
          </>
        )}
      </header>
      {error && (
        <p className="error-text" role="alert">
          {error}
        </p>
      )}
      {!report && !error && (
        <p className="dim" role="status">
          Reading your history…
        </p>
      )}
      {report && !started && <FirstRun />}
      {started && (
        <div className="history-level" data-stale={loading || undefined}>
          {level === "overview" && <HistoryOverview report={report} />}
          {level === "explore" && <HistoryExplore report={report} />}
          {level === "data" && <HistoryData report={report} />}
        </div>
      )}
    </div>
  );
}
