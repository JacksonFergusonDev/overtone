import type { HistoryTable as TableName } from "../../bindings/HistoryTable";
import {
  exportHistory,
  setHistoryExportTable,
  useHistory,
} from "../../store/history";
import { Figure } from "../HistoryCharts";

const TABLES: Record<TableName, string> = {
  plays: "Plays",
  entries: "Every load",
  sets: "Sets",
  tracks: "Tracks",
  artists: "Artists",
  pairs: "Pairs you return to",
};

export function ExportTab() {
  const table = useHistory((s) => s.exportTable);
  return (
    <Figure title="Export">
      <p className="dim">Uses the filters above and the rules on this page.</p>
      <div className="history-toolbar">
        <select
          className="qd-select"
          aria-label="Table to export"
          value={table}
          onChange={(event) =>
            setHistoryExportTable(event.target.value as TableName)
          }
        >
          {(Object.keys(TABLES) as TableName[]).map((id) => (
            <option key={id} value={id}>
              {TABLES[id]}
            </option>
          ))}
        </select>
        <button
          type="button"
          className="btn"
          onClick={() => void exportHistory(table)}
        >
          Export as CSV…
        </button>
        <button
          type="button"
          className="btn"
          onClick={() => void exportHistory(null)}
        >
          Export everything as JSON…
        </button>
      </div>
    </Figure>
  );
}
