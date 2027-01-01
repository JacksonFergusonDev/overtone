import { create } from "zustand";
import type { HistoryImportReport } from "../bindings/HistoryImportReport";
import type { HistoryQuery } from "../bindings/HistoryQuery";
import type { HistoryTable } from "../bindings/HistoryTable";
import type { PlayedTrack } from "../bindings/PlayedTrack";
import type { PlayHistoryReport } from "../bindings/PlayHistoryReport";
import type { PlayRules } from "../bindings/PlayRules";
import type { SetFilter } from "../bindings/SetFilter";
import type { SetLabel } from "../bindings/SetLabel";
import { backend, errorMessage } from "../lib/backend";
import { save } from "../lib/fileDialog";
import type { TrackId } from "../lib/types";
import { DEFAULT_RULES, historyQuery, type Period } from "../lib/playHistory";
import { notify, notifyError } from "./toasts";
import { setView, useUi } from "./ui";

export type HistoryLevel = "overview" | "explore" | "data";
export type ExploreTab =
  "tracks" | "artists" | "sets" | "transitions" | "vibes";
export type DataTab =
  "habits" | "library" | "mixing" | "compare" | "log" | "matches" | "rules";

export interface HistoryFilter {
  period: Period;
  /** Used when the period is `custom`. Empty for no limit. */
  from: string;
  to: string;
  sets: SetFilter;
  rules: PlayRules;
}

interface HistoryState {
  filter: HistoryFilter;
  /** The last report, kept on screen while the next one loads. */
  report: PlayHistoryReport | null;
  loading: boolean;
  importing: boolean;
  error: string | null;
  /** What the last import from the button found. */
  imported: HistoryImportReport | null;
  /** What the last look at each place found, by the button or by itself. */
  checked: HistoryImportReport | null;
  /** Why the last look by itself didn't happen at all. */
  refreshError: string | null;
  level: HistoryLevel;
  exploreTab: ExploreTab;
  dataTab: DataTab;
  /** The table that Export as CSV writes. */
  exportTable: HistoryTable;
  /** The track or set open beside its list. */
  track: string | null;
  set: number | null;
  /**
   * What each library track has been played under the usual rules, whatever
   * the page is filtered to. Null until something needs it.
   */
  played: ReadonlyMap<TrackId, PlayedTrack> | null;
  /** Shows a Plays column in the track tables. */
  playsColumn: boolean;
}

const PLAYS_COLUMN = "overtone.playsColumn";

const initial = (): HistoryState => ({
  filter: {
    period: "all",
    from: "",
    to: "",
    sets: "all",
    rules: DEFAULT_RULES,
  },
  report: null,
  loading: false,
  importing: false,
  error: null,
  imported: null,
  checked: null,
  refreshError: null,
  level: "overview",
  exploreTab: "tracks",
  dataTab: "habits",
  exportTable: "plays",
  track: null,
  set: null,
  played: null,
  playsColumn: localStorage.getItem(PLAYS_COLUMN) === "true",
});

export const useHistory = create<HistoryState>(initial);

/** Only the newest request may answer. */
let latest = 0;
let playedGen = 0;
let loadingPlayed: Promise<void> | null = null;
let loadingDefaultReport: Promise<PlayHistoryReport> | null = null;
let preloadTimer: ReturnType<typeof setTimeout> | null = null;

function invalidateInFlight(): void {
  playedGen++;
  loadingPlayed = null;
  loadingDefaultReport = null;
}

export function resetHistory(): void {
  latest++;
  invalidateInFlight();
  if (preloadTimer !== null) {
    clearTimeout(preloadTimer);
    preloadTimer = null;
  }
  useHistory.setState(initial(), true);
}

const everything = () => historyQuery(initial().filter);

function isDefaultQuery(query: HistoryQuery): boolean {
  return JSON.stringify(query) === JSON.stringify(everything());
}

function playedFrom(report: PlayHistoryReport): Map<TrackId, PlayedTrack> {
  return new Map(
    report.tracks.flatMap((track) =>
      track.song.track_id === null ? [] : [[track.song.track_id, track]],
    ),
  );
}

function fetchDefaultReport(): Promise<PlayHistoryReport> {
  if (!loadingDefaultReport) {
    const promise = backend.playHistoryReport(everything()).finally(() => {
      if (loadingDefaultReport === promise) loadingDefaultReport = null;
    });
    loadingDefaultReport = promise;
  }
  return loadingDefaultReport;
}

/** Loads `played` once, for the Plays column and the track inspector. */
export function ensurePlayed(): Promise<void> {
  return useHistory.getState().played ? Promise.resolve() : loadPlayed();
}

/**
 * Warms the default play-history report in the background after startup so
 * opening the History tab draws cached data on its first render. Only reads
 * what is already stored in the library database and never touches Serato.
 */
export function preloadHistory(): () => void {
  const state = useHistory.getState();
  if (state.report !== null || state.loading || state.importing) {
    return () => {};
  }
  if (preloadTimer !== null) {
    clearTimeout(preloadTimer);
    preloadTimer = null;
  }
  const timer = setTimeout(() => {
    if (preloadTimer === timer) preloadTimer = null;
    const current = useHistory.getState();
    if (current.report !== null || current.loading || current.importing) {
      return;
    }
    void loadPlayed();
  }, 250);
  preloadTimer = timer;
  return () => {
    clearTimeout(timer);
    if (preloadTimer === timer) preloadTimer = null;
  };
}

/**
 * Loads `played` the first time a track is selected or inspected, so "Show Play
 * History" knows which tracks have history without blocking startup on a long
 * history database.
 */
export function subscribePlayedOnSelection(): () => void {
  let asked = false;
  const check = () => {
    if (asked) return;
    const ui = useUi.getState();
    const hasSelection =
      (ui.view === "inspect" && ui.inspectedTrackId !== null) ||
      ((ui.view === "library" || ui.view === "review") &&
        ui.tables[ui.view].selection.selected.size > 0);
    if (!hasSelection) return;
    asked = true;
    void ensurePlayed();
  };
  check();
  return useUi.subscribe(check);
}

function loadPlayed(): Promise<void> {
  if (!loadingPlayed) {
    const gen = playedGen;
    const promise = fetchDefaultReport()
      .then((report) => {
        if (gen !== playedGen) return;
        useHistory.setState((state) => ({
          played: playedFrom(report),
          ...(state.report === null &&
          isDefaultQuery(historyQuery(state.filter))
            ? { report, error: null }
            : {}),
        }));
      })
      .catch((error: unknown) => {
        if (gen !== playedGen) return;
        console.warn(`Couldn't load play counts: ${errorMessage(error)}`);
      })
      .finally(() => {
        if (loadingPlayed === promise) loadingPlayed = null;
      });
    loadingPlayed = promise;
  }
  return loadingPlayed;
}

/** After the history itself changed: every count may be different. */
export async function historyChanged(): Promise<void> {
  invalidateInFlight();
  const before = useHistory.getState().played;
  await loadHistory();
  // The page's own report brought them if it isn't filtered.
  if (before && useHistory.getState().played === before) await loadPlayed();
}

/** Refresh cached history when the set of library tracks changes. */
export async function refreshHistoryAfterScan(): Promise<void> {
  invalidateInFlight();
  const { report, played } = useHistory.getState();
  if (report) await historyChanged();
  else if (played) await loadPlayed();
}

export async function loadHistory(options?: {
  background?: boolean;
}): Promise<void> {
  const request = ++latest;
  const background = options?.background ?? false;
  if (!background) useHistory.setState({ loading: true });
  try {
    const query = historyQuery(useHistory.getState().filter);
    const report = isDefaultQuery(query)
      ? await fetchDefaultReport()
      : await backend.playHistoryReport(query);
    if (request === latest) {
      useHistory.setState({ report, loading: false, error: null });
      if (isDefaultQuery(query)) {
        playedGen++;
        useHistory.setState({ played: playedFrom(report) });
      }
    }
  } catch (error) {
    if (request === latest) {
      useHistory.setState({ loading: false, error: errorMessage(error) });
    }
  }
}

export function setHistoryFilter(patch: Partial<HistoryFilter>): void {
  useHistory.setState((s) => ({ filter: { ...s.filter, ...patch } }));
  void loadHistory();
}

/** The DJ asked for it: reads every usual place. */
export async function importHistory(): Promise<void> {
  if (useHistory.getState().importing) return;
  useHistory.setState({ importing: true, imported: null });
  try {
    const imported = await backend.importPlayHistory(false);
    useHistory.setState({ imported, checked: imported, refreshError: null });
    await historyChanged();
  } catch (error) {
    notifyError(`Couldn't import play history: ${errorMessage(error)}`);
  } finally {
    useHistory.setState({ importing: false });
  }
}

/**
 * Draws what is stored, then picks up anything new in places already imported
 * from. A failure leaves the history as it was, and the page says so.
 */
export async function openHistory(): Promise<void> {
  if (useHistory.getState().importing) return;
  await loadHistory({ background: useHistory.getState().report !== null });
  if (!useHistory.getState().report?.record.sources.length) return;
  try {
    const found = await backend.importPlayHistory(true);
    useHistory.setState({ checked: found, refreshError: null });
    if (
      found.sessions_added + found.entries_added + found.entries_updated >
      0
    ) {
      await historyChanged();
    }
  } catch (error) {
    useHistory.setState({
      refreshError: `Couldn't look for new sets: ${errorMessage(error)}`,
    });
  }
}

/**
 * Writes the history to a file you choose, as the page is filtered: one table
 * as CSV, or everything as JSON for null.
 */
export async function exportHistory(table: HistoryTable | null): Promise<void> {
  // The menu bar can ask before the page has loaded anything.
  if (!useHistory.getState().report) await loadHistory();
  const { report, error } = useHistory.getState();
  if (!report) {
    notifyError(`Couldn't export: ${error ?? "the history didn't load"}`);
    return;
  }
  if (report.record.entries === 0) {
    notify("There's no play history to export yet.");
    return;
  }
  try {
    const extension = table ? "csv" : "json";
    const path = await save({
      title: "Export play history",
      defaultPath: `overtone-history-${table ?? "report"}.${extension}`,
      filters: [{ name: extension.toUpperCase(), extensions: [extension] }],
    });
    if (!path) return;
    await backend.exportPlayHistory(report.query, table, path);
    notify("Play history exported.");
  } catch (error) {
    notifyError(`Couldn't export: ${errorMessage(error)}`);
  }
}

export async function labelSet(
  id: number,
  label: SetLabel | null,
): Promise<void> {
  try {
    await backend.labelPlayHistorySet(
      historyQuery(useHistory.getState().filter),
      id,
      label,
    );
    await historyChanged();
    if (label === "ignored") {
      notify("Set ignored. It no longer counts anywhere.");
    }
  } catch (error) {
    notifyError(`Couldn't label the set: ${errorMessage(error)}`);
  }
}

export function showHistoryTrack(key: string | null): void {
  useHistory.setState(
    key === null
      ? { track: null }
      : { level: "explore", exploreTab: "tracks", track: key },
  );
}

export function showHistorySet(id: number | null): void {
  useHistory.setState(
    id === null
      ? { set: null }
      : { level: "explore", exploreTab: "sets", set: id },
  );
}

/** Opens a library track's history from elsewhere in the app. */
export function openTrackHistory(trackId: number): void {
  showHistoryTrack(`track:${trackId}`);
  // The line that led here counts everything under the usual rules.
  useHistory.setState({ filter: initial().filter });
  setView("history");
}

/** Opens the page's Export card, which shows what an export holds. */
export function openHistoryExport(): void {
  useHistory.setState({ level: "data", dataTab: "rules" });
  setView("history");
}

export function setHistoryLevel(level: HistoryLevel): void {
  useHistory.setState({ level });
}

export function setHistoryExploreTab(exploreTab: ExploreTab): void {
  useHistory.setState({ exploreTab });
}

export function setHistoryDataTab(dataTab: DataTab): void {
  useHistory.setState({ dataTab });
}

export function openHistoryDataTab(dataTab: DataTab): void {
  useHistory.setState({ level: "data", dataTab });
}

export function setHistoryExportTable(exportTable: HistoryTable): void {
  useHistory.setState({ exportTable });
}

export function setPlaysColumn(on: boolean): void {
  localStorage.setItem(PLAYS_COLUMN, String(on));
  useHistory.setState({ playsColumn: on });
}
