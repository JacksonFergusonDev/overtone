import { create } from "zustand";
import { matchesMedia, PHONE_LAYOUT } from "../hooks/useMediaQuery";
import type { MissingFilter, MusicFilter } from "../lib/filter";
import {
  EMPTY_SELECTION,
  selectionReducer,
  type SelectionAction,
  type SelectionState,
} from "../lib/selection";
import type { SortSpec } from "../lib/sort";
import type { QualityVerdict, TrackId, VibeId } from "../lib/types";

export type View =
  | "vibes"
  | "sets"
  | "planned"
  | "blocks"
  | "history"
  | "tools"
  | "library"
  | "collection"
  | "review"
  | "check"
  | "inspect"
  | "double"
  | "health"
  | "duplicates"
  | "visualizer"
  | "sync"
  | "settings";
export function isTool(view: View): boolean {
  return (
    view === "review" ||
    view === "check" ||
    view === "health" ||
    view === "duplicates" ||
    view === "visualizer" ||
    view === "sync"
  );
}

/** What each view is called, for screen readers and buttons that return to it. */
export const VIEW_NAMES: Record<View, string> = {
  vibes: "Vibes",
  sets: "Sets",
  planned: "Planned sets",
  blocks: "Blocks",
  history: "History",
  tools: "Tools",
  library: "All Tracks",
  collection: "Import Collection",
  review: "Needs review",
  check: "Check",
  inspect: "Track inspector",
  double: "Quick Double",
  health: "Library health",
  duplicates: "Duplicates",
  visualizer: "Visualizer",
  sync: "Sync",
  settings: "Settings",
};

export type TableKey = "library" | "review";
export type Modal = "palette" | "shortcuts" | "confirm" | "scanner" | null;

export interface TableState {
  sort: SortSpec;
  query: string;
  verdicts: readonly QualityVerdict[];
  missing: MissingFilter;
  /** Only tracks whose integrity check found errors in the music. */
  damaged: boolean;
  /** Only tracks whose import check found something DJ apps may refuse. */
  importProblems: boolean;
  /** Only tracks whose beat grid is flagged to check by ear. */
  gridReview: boolean;
  /** Only >16-bit files whose audio is zero-padded (whole file or passages). */
  padded: boolean;
  /** A filter on Music Understanding's track maps. */
  music: MusicFilter;
  selection: SelectionState;
}

export interface UiState {
  view: View;
  /** The page to restore when returning to the Vibes section. */
  vibesPage: "vibes" | "library";
  playerExpanded: boolean;
  /** Views shown at least once; they stay mounted and are hidden when inactive. */
  visited: ReadonlySet<View>;
  /** Vibe chosen in the sidebar; filters the library to it and its children. */
  vibeFilter: VibeId | null;
  vibeDirectOnly: boolean;
  tables: Record<TableKey, TableState>;
  /** Table where a tap selects rather than plays, on touch screens. */
  selecting: TableKey | null;
  /** Shares its place with the inspector, and covers it while both are open. */
  queueOpen: boolean;
  inspectorOpen: boolean;
  /** Track pinned in the dedicated full-page track inspector view. */
  inspectedTrackId: TrackId | null;
  /** View to return to when closing the dedicated track inspector. */
  inspectReturnView: View;
  /** View to return to when closing the Visualizer from the player bar. */
  visualizerReturnView: View;
  /** Table whose visible order drives Prev/Next and review advance in inspect view. */
  inspectSourceTable: TableKey;
  modal: Modal;
  /** The Import Collection tree fills the window, over everything else. */
  treeFullscreen: boolean;
  /** Most recently toggled vibes, newest first. */
  recentVibes: readonly VibeId[];
}

const table = (sort: SortSpec): TableState => ({
  sort,
  query: "",
  verdicts: [],
  missing: "any",
  damaged: false,
  importProblems: false,
  gridReview: false,
  padded: false,
  music: "any",
  selection: EMPTY_SELECTION,
});

const initialState: UiState = {
  view: "vibes",
  vibesPage: "vibes",
  playerExpanded: false,
  visited: new Set<View>(["vibes"]),
  vibeFilter: null,
  vibeDirectOnly: false,
  tables: {
    library: table({ key: "artist", dir: "asc" }),
    review: table({ key: "quality", dir: "asc" }),
  },
  selecting: null,
  queueOpen: false,
  inspectorOpen: false,
  inspectedTrackId: null,
  inspectReturnView: "library",
  visualizerReturnView: "library",
  inspectSourceTable: "library",
  modal: null,
  treeFullscreen: false,
  recentVibes: [],
};

export const useUi = create<UiState>(() => initialState);

export function resetUi(): void {
  useUi.setState(initialState, true);
}

export function setView(view: View): void {
  const phone = matchesMedia(PHONE_LAYOUT);
  useUi.setState((state) => ({
    view,
    visualizerReturnView:
      view === "visualizer" && state.view !== "visualizer"
        ? state.view
        : state.visualizerReturnView,
    vibesPage: view === "vibes" || view === "library" ? view : state.vibesPage,
    playerExpanded: false,
    visited: state.visited.has(view)
      ? state.visited
      : new Set([...state.visited, view]),
    // The review queue is driven from the inspector. On a phone the inspector
    // would cover the queue, so it opens from there instead.
    inspectorOpen: view === "review" ? !phone : state.inspectorOpen,
    // On a phone the queue covers the page.
    queueOpen: !phone && view !== "review" && state.queueOpen,
  }));
}

/**
 * The sidebar entry a view belongs to: the track inspector is a page of the
 * list it was opened from, and planned sets are a tab of Sets.
 */
export function navView(state: UiState): View {
  const view = state.view === "inspect" ? state.inspectReturnView : state.view;
  if (view === "planned") return "sets";
  return view === "inspect" ? "library" : view;
}

/** Opens the Visualizer, or goes back to the view it was opened from. */
export function toggleVisualizer(): void {
  const { view, visualizerReturnView } = useUi.getState();
  setView(view === "visualizer" ? visualizerReturnView : "visualizer");
}

/** Shows the library filtered to a vibe (or every track for null). */
export function showVibe(vibeId: VibeId | null): void {
  setView("library");
  useUi.setState((state) => ({
    vibeFilter: vibeId,
    vibeDirectOnly: state.vibeFilter === vibeId && state.vibeDirectOnly,
  }));
}

/** The table the keyboard acts on, if a table view is showing. */
export function activeTable(
  state: UiState = useUi.getState(),
): TableKey | null {
  return state.view === "library" || state.view === "review"
    ? state.view
    : null;
}

export function updateTable(key: TableKey, patch: Partial<TableState>): void {
  useUi.setState((state) => ({
    tables: { ...state.tables, [key]: { ...state.tables[key], ...patch } },
  }));
}

/** Turns one of a table's filters on or off. */
export function toggleFilter(
  key: TableKey,
  filter: "missing" | "damaged" | "importProblems" | "gridReview" | "padded",
): void {
  const table = useUi.getState().tables[key];
  updateTable(
    key,
    filter === "missing"
      ? { missing: table.missing === "missing" ? "any" : "missing" }
      : { [filter]: !table[filter] },
  );
}

export function toggleVerdictFilter(
  key: TableKey,
  verdict: QualityVerdict,
): void {
  const { verdicts } = useUi.getState().tables[key];
  updateTable(key, {
    verdicts: verdicts.includes(verdict)
      ? verdicts.filter((v) => v !== verdict)
      : [...verdicts, verdict],
  });
}

export function toggleMusicFilter(key: TableKey, music: MusicFilter): void {
  const current = useUi.getState().tables[key].music;
  updateTable(key, { music: current === music ? "any" : music });
}

/** Leaves out, or shows again, the tracks of the vibes inside the chosen one. */
export function toggleDirectOnly(): void {
  useUi.setState((state) => ({ vibeDirectOnly: !state.vibeDirectOnly }));
}

/** Shows every track again: clears a table's search and filters. */
export function clearFilters(key: TableKey): void {
  updateTable(key, {
    query: "",
    verdicts: [],
    missing: "any",
    damaged: false,
    importProblems: false,
    gridReview: false,
    padded: false,
    music: "any",
  });
  if (key === "library") useUi.setState({ vibeDirectOnly: false });
}

/** Whether a search or filter other than the chosen vibe narrows a table. */
export function hasFilters(state: UiState, key: TableKey): boolean {
  const table = state.tables[key];
  return (
    table.query.trim() !== "" ||
    table.verdicts.length > 0 ||
    table.missing !== "any" ||
    table.damaged ||
    table.importProblems ||
    table.gridReview ||
    table.padded ||
    table.music !== "any" ||
    (key === "library" && state.vibeFilter !== null && state.vibeDirectOnly)
  );
}

export function dispatchSelection(
  key: TableKey,
  action: SelectionAction,
): void {
  useUi.setState((state) => {
    const current = state.tables[key];
    const selection = selectionReducer(current.selection, action);
    if (selection === current.selection) return state;
    return { tables: { ...state.tables, [key]: { ...current, selection } } };
  });
}

/** Starts or stops selecting several tracks by tapping. */
export function setSelecting(table: TableKey | null): void {
  useUi.setState({ selecting: table });
}

export function toggleInspector(): void {
  const { inspectorOpen, queueOpen } = useUi.getState();
  setInspectorOpen(queueOpen || !inspectorOpen);
}

export function setInspectorOpen(open: boolean): void {
  useUi.setState((state) => ({
    inspectorOpen: open,
    queueOpen: !open && state.queueOpen,
  }));
}

export function setQueueOpen(open: boolean): void {
  useUi.setState({ queueOpen: open });
}

export function setPlayerExpanded(expanded: boolean): void {
  useUi.setState({ playerExpanded: expanded });
}

export function setTreeFullscreen(fullscreen: boolean): void {
  useUi.setState({ treeFullscreen: fullscreen });
}

/** Opens the dedicated full-page track inspector pinned to `trackId`. */
export function openTrackInspect(
  trackId: TrackId,
  sourceTable?: TableKey,
): void {
  useUi.setState((state) => {
    const returnView =
      state.view === "inspect" ? state.inspectReturnView : state.view;
    const nextSource: TableKey =
      sourceTable ??
      (state.view === "library" || state.view === "review"
        ? state.view
        : state.inspectSourceTable);
    return {
      view: "inspect",
      visited: state.visited.has("inspect")
        ? state.visited
        : new Set([...state.visited, "inspect"]),
      inspectedTrackId: trackId,
      inspectReturnView: returnView,
      inspectSourceTable: nextSource,
    };
  });
}

export function setInspectedTrackId(trackId: TrackId | null): void {
  useUi.setState({ inspectedTrackId: trackId });
}

/** Leaves the dedicated track inspector and returns to the prior view. */
export function closeTrackInspect(): void {
  useUi.setState((state) => {
    const target =
      state.inspectReturnView === "inspect"
        ? "library"
        : state.inspectReturnView;
    return {
      view: target,
      visited: state.visited.has(target)
        ? state.visited
        : new Set([...state.visited, target]),
    };
  });
}

export function openModal(modal: Exclude<Modal, null>): void {
  useUi.setState({ modal });
}

export function closeModal(): void {
  useUi.setState({ modal: null });
}

export function rememberVibe(vibeId: VibeId): void {
  useUi.setState((state) => ({
    recentVibes: [
      vibeId,
      ...state.recentVibes.filter((id) => id !== vibeId),
    ].slice(0, 9),
  }));
}

/** The focused row in a table, which the inspector shows. */
export function focusedTrackId(state: UiState, key: TableKey): TrackId | null {
  return state.tables[key].selection.cursor;
}
