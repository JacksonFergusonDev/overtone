import { create } from "zustand";
import type { TrackId, VibeId } from "../lib/types";
import { addVibeToTracks } from "./actions";

/**
 * Tracks being dragged out of a table. On macOS, Tauri's native drag handler
 * takes every drag that enters the window, so the page never sees `drop`
 * for its own drags. `FileDropZone` reads this store instead and finds the
 * vibe under the pointer from Tauri's drag positions.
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

let clearTimer: ReturnType<typeof setTimeout> | undefined;

export function startTrackDrag(ids: TrackId[]): void {
  clearTimeout(clearTimer);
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

/** Follows the pointer during a track drag; positions are in CSS pixels. */
export function trackDragOver(x: number, y: number): void {
  if (useTrackDrag.getState().ids === null) return;
  const overVibe = vibeAt(x, y);
  if (overVibe !== useTrackDrag.getState().overVibe) {
    useTrackDrag.setState({ overVibe });
  }
}

/** Ends a track drag at a point: tags the tracks with the vibe there. */
export function dropTrackDrag(x: number, y: number): void {
  const { ids } = useTrackDrag.getState();
  clearTimeout(clearTimer);
  useTrackDrag.setState({ ids: null, overVibe: null });
  if (ids === null || ids.length === 0) return;
  const vibe = vibeAt(x, y);
  if (vibe !== null) void addVibeToTracks(ids, vibe);
}
