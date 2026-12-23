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
  | "tools"
  | "library"
  | "collection"
  | "review"
  | "check"
  | "inspect"
  | "double"
  | "duplicates"
  | "visualizer"
  | "sync"
  | "settings";
export function isTool(view: View): boolean {
  return (
    view === "review" ||
    view === "check" ||
    view === "duplicates" ||
    view === "visualizer" ||
    view === "sync"
  );
}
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
  /** The queue and the inspector share a place, so at most one is open. */
  queueOpen: boolean;
  inspectorOpen: boolean;
  /** Track pinned in the dedicated full-page track inspector view. */
  inspectedTrackId: TrackId | null;
  /** View to return to when closing the dedicated track inspector. */
  inspectReturnView: View;
  /** Table whose visible order drives Prev/Next and review advance in inspect view. */
  inspectSourceTable: TableKey;
  modal: Modal;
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
  inspectSourceTable: "library",
  modal: null,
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
  setInspectorOpen(!useUi.getState().inspectorOpen);
}

export function setInspectorOpen(open: boolean): void {
  useUi.setState((state) => ({
    inspectorOpen: open,
    queueOpen: !open && state.queueOpen,
  }));
}

export function setQueueOpen(open: boolean): void {
  useUi.setState((state) => ({
    queueOpen: open,
    inspectorOpen: !open && state.inspectorOpen,
  }));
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
