import { create } from "zustand";
import type { TrackId, VibeId } from "../lib/types";
import { addVibeToTracks } from "./actions";

/**
 * Tracks being dragged out of a table. On macOS, Tauri's native drag handler
 * takes every drag that enters the window, so the page never sees `drop`
 * for its own drags. `FileDropZone` reads this store instead and finds the
 * vibe under the pointer from Tauri's drag positions.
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
}

export const useTrackDrag = create<TrackDragState>(() => ({
  ids: null,
  overVibe: null,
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
  useTrackDrag.setState({ ids, overVibe: null });
}

/**
 * Called on `dragend`. Tauri's drop event can arrive after `dragend`, so
 * the drag is forgotten a moment later rather than at once.
 */
export function endTrackDrag(): void {
  clearTimeout(clearTimer);
  clearTimer = setTimeout(() => {
    useTrackDrag.setState({ ids: null, overVibe: null });
  }, 1000);
}

/** The vibe whose row is at a point in CSS pixels, if any. */
export function vibeAt(x: number, y: number): VibeId | null {
  const element = document.elementFromPoint(x, y);
  const row = element?.closest<HTMLElement>("[data-vibe-id]");
  const id = Number(row?.dataset.vibeId);
  return row && Number.isFinite(id) ? id : null;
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
  if (useTrackDrag.getState().ids === null) return;
  const at = toPage(x, y);
  const overVibe = vibeAt(at.x, at.y);
  if (overVibe !== useTrackDrag.getState().overVibe) {
    useTrackDrag.setState({ overVibe });
  }
}

/** Ends a track drag at Tauri's position: tags the tracks with the vibe there. */
export function dropTrackDrag(x: number, y: number): void {
  const { ids } = useTrackDrag.getState();
  const at = toPage(x, y);
  clearTimeout(clearTimer);
  origin = null;
  offset = null;
  useTrackDrag.setState({ ids: null, overVibe: null });
  if (ids === null || ids.length === 0) return;
  const vibe = vibeAt(at.x, at.y);
  if (vibe !== null) void addVibeToTracks(ids, vibe);
}
