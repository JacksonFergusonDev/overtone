import { create } from "zustand";
import type { DeckSide, TrackId, VibeId } from "../lib/types";
import { addVibeToTracks, openTracksInQuickDouble } from "./actions";
import { replaceQuickDoubleDeck } from "./quickDouble";
import { notify } from "./toasts";

export const TRACK_DRAG_TYPE = "application/x-overtone-tracks";

/**
 * Tracks being dragged out of a table. On macOS, Tauri's native drag handler
 * takes every drag that enters the window, so the page never sees `drop`
 * for its own drags. `FileDropZone` reads this store instead and finds the
 * drop target under the pointer from Tauri's drag positions.
 *
 * Those positions sit a fixed distance from the real pointer on macOS (about
 * the title bar's height, below it), so the page can't use them as they
 * are. The distance is
 * measured on each drag: the page knows where the pointer was at
 * `dragstart`, and Tauri's first position arrives from about the same spot.
 */
interface TrackDragState {
  ids: TrackId[] | null;
  /** The vibe row under the pointer, highlighted as the drop target. */
  overVibe: VibeId | null;
  /** Hover state on the Quick Double sidebar item ("accept" for 1-2 tracks, "reject" for >2). */
  overDoubleNav: "accept" | "reject" | null;
  /** Quick Double deck ("a" or "b") under the pointer during a drag. */
  overDoubleDeck: DeckSide | null;
}

export const useTrackDrag = create<TrackDragState>(() => ({
  ids: null,
  overVibe: null,
  overDoubleNav: null,
  overDoubleDeck: null,
}));

type Point = { x: number; y: number };

let clearTimer: ReturnType<typeof setTimeout> | undefined;
/** Where the pointer was at `dragstart`, in CSS pixels. */
let origin: Point | null = null;
/** Tauri's position minus the real pointer, once measured. */
let offset: Point | null = null;

/** Starts a drag of `ids` from a pointer at `x`, `y` in CSS pixels. */
export function startTrackDrag(ids: TrackId[], x: number, y: number): void {
  clearTimeout(clearTimer);
  origin = { x, y };
  offset = null;
  useTrackDrag.setState({
    ids,
    overVibe: null,
    overDoubleNav: null,
    overDoubleDeck: null,
  });
}

/**
 * Called on `dragend`. Tauri's drop event can arrive after `dragend`, so
 * the drag is forgotten a moment later rather than at once.
 */
export function endTrackDrag(): void {
  clearTimeout(clearTimer);
  clearTimer = setTimeout(() => {
    useTrackDrag.setState({
      ids: null,
      overVibe: null,
      overDoubleNav: null,
      overDoubleDeck: null,
    });
  }, 1000);
}

/** The vibe whose row is at a point in CSS pixels, if any. */
export function vibeAt(x: number, y: number): VibeId | null {
  const element = document.elementFromPoint(x, y);
  const row = element?.closest<HTMLElement>("[data-vibe-id]");
  const id = Number(row?.dataset.vibeId);
  return row && Number.isFinite(id) ? id : null;
}

/** Whether the Quick Double sidebar nav item is at a point in CSS pixels. */
export function doubleNavAt(x: number, y: number): boolean {
  const element = document.elementFromPoint(x, y);
  return element?.closest('[data-drop-target="quick-double"]') !== null;
}

/** The tracks dropped by an in-page drag, or the ones being dragged now. */
export function draggedTrackIds(data: DataTransfer): TrackId[] | null {
  const dropped = data.getData(TRACK_DRAG_TYPE);
  if (dropped) {
    try {
      const parsed = JSON.parse(dropped) as TrackId[];
      if (Array.isArray(parsed)) return parsed;
    } catch {
      // Ignore malformed payloads.
    }
  }
  return useTrackDrag.getState().ids;
}

/** The Quick Double deck card ("a" or "b") at a point in CSS pixels, if any. */
export function doubleDeckAt(x: number, y: number): DeckSide | null {
  const element = document.elementFromPoint(x, y);
  const deck =
    element?.closest<HTMLElement>("[data-double-deck]")?.dataset.doubleDeck;
  return deck === "a" || deck === "b" ? deck : null;
}

/** Maps a Tauri drag position to the page, measuring the offset first. */
function toPage(x: number, y: number): Point {
  if (offset === null && origin !== null) {
    offset = { x: x - origin.x, y: y - origin.y };
  }
  return offset ? { x: x - offset.x, y: y - offset.y } : { x, y };
}

/** Follows the pointer during a track drag, from Tauri's position. */
export function trackDragOver(x: number, y: number): void {
  const state = useTrackDrag.getState();
  if (state.ids === null) return;
  const at = toPage(x, y);
  const overVibe = vibeAt(at.x, at.y);
  const overDoubleNav: "accept" | "reject" | null = doubleNavAt(at.x, at.y)
    ? state.ids.length <= 2
      ? "accept"
      : "reject"
    : null;
  const overDoubleDeck =
    state.ids.length <= 2 ? doubleDeckAt(at.x, at.y) : null;
  if (
    overVibe !== state.overVibe ||
    overDoubleNav !== state.overDoubleNav ||
    overDoubleDeck !== state.overDoubleDeck
  ) {
    useTrackDrag.setState({ overVibe, overDoubleNav, overDoubleDeck });
  }
}

/** Clears the highlighted vibe target when a drag leaves the window. */
export function clearDragOverVibe(): void {
  useTrackDrag.setState({ overVibe: null });
}

/** Ends a track drag at Tauri's position: routes to vibe, Quick Double nav, or Quick Double deck. */
export function dropTrackDrag(x: number, y: number): void {
  const { ids } = useTrackDrag.getState();
  const at = toPage(x, y);
  clearTimeout(clearTimer);
  origin = null;
  offset = null;
  useTrackDrag.setState({
    ids: null,
    overVibe: null,
    overDoubleNav: null,
    overDoubleDeck: null,
  });
  if (ids === null || ids.length === 0) return;

  const vibe = vibeAt(at.x, at.y);
  if (vibe !== null) {
    void addVibeToTracks(ids, vibe);
    return;
  }

  if (doubleNavAt(at.x, at.y)) {
    if (ids.length > 2) {
      notify("Quick Double accepts at most two tracks.");
    } else {
      openTracksInQuickDouble(ids);
    }
    return;
  }

  const deck = doubleDeckAt(at.x, at.y);
  if (deck !== null) {
    if (ids.length === 1) {
      replaceQuickDoubleDeck(deck, ids[0]);
    } else if (ids.length === 2) {
      openTracksInQuickDouble(ids);
    } else {
      notify("Quick Double accepts at most two tracks.");
    }
  }
}
