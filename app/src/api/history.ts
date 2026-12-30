import { invoke } from "@tauri-apps/api/core";
import type { Definition } from "../bindings/Definition";
import type { HistoryComparison } from "../bindings/HistoryComparison";
import type { HistoryDecision } from "../bindings/HistoryDecision";
import type { HistoryImportReport } from "../bindings/HistoryImportReport";
import type { HistoryLogRow } from "../bindings/HistoryLogRow";
import type { HistoryQuery } from "../bindings/HistoryQuery";
import type { HistoryTable } from "../bindings/HistoryTable";
import type { PlayHistoryReport } from "../bindings/PlayHistoryReport";
import type { ReconciliationPage } from "../bindings/ReconciliationPage";
import type { ReconciliationQuery } from "../bindings/ReconciliationQuery";
import type { SetHistory } from "../bindings/SetHistory";
import type { SetLabel } from "../bindings/SetLabel";
import type { TrackHistory } from "../bindings/TrackHistory";
import type { TrackId } from "../bindings/TrackId";

export const historyCommands = {
  /**
   * Imports play history from Serato, which is only read. With `refresh`,
   * only from places imported before whose files changed.
   */
  importPlayHistory: (refresh: boolean) =>
    invoke<HistoryImportReport>("import_play_history", { refresh }),
  playHistoryReport: (query: HistoryQuery) =>
    invoke<PlayHistoryReport>("play_history_report", { query }),
  playHistoryReconciliation: (query: ReconciliationQuery) =>
    invoke<ReconciliationPage>("play_history_reconciliation", { query }),
  decidePlayHistoryMatch: (
    entryId: number,
    trackId: TrackId,
    decision: HistoryDecision,
  ) =>
    invoke<void>("decide_play_history_match", { entryId, trackId, decision }),
  /** One track's plays, or null when none count in the query. */
  playHistoryTrack: (query: HistoryQuery, key: string) =>
    invoke<TrackHistory | null>("play_history_track", { query, key }),
  playHistorySet: (query: HistoryQuery, id: number) =>
    invoke<SetHistory | null>("play_history_set", { query, id }),
  /** Every load, newest first, and why those left out don't count. */
  playHistoryLog: (query: HistoryQuery) =>
    invoke<HistoryLogRow[]>("play_history_log", { query }),
  comparePlayHistory: (a: HistoryQuery, b: HistoryQuery) =>
    invoke<HistoryComparison>("compare_play_history", { a, b }),
  labelPlayHistorySet: (
    query: HistoryQuery,
    id: number,
    label: SetLabel | null,
  ) => invoke<void>("label_play_history_set", { query, id, label }),
  /** One table as CSV, or the whole report as JSON when `table` is null. */
  exportPlayHistory: (
    query: HistoryQuery,
    table: HistoryTable | null,
    path: string,
  ) => invoke<void>("export_play_history", { query, table, path }),
  playHistoryDefinitions: () =>
    invoke<Definition[]>("play_history_definitions"),
  /** Paths of the tracks' covers, for `imageSrc`. Null without one. */
  playHistoryCovers: (trackIds: TrackId[]) =>
    invoke<(string | null)[]>("play_history_covers", { trackIds }),
};
