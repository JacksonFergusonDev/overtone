import { errorMessage } from "../lib/backend";
import { selectedInOrder } from "../lib/selection";
import type { ReviewStatus, TrackId, VibeId } from "../lib/types";
import { setReview, toggleVibe, useLibrary } from "./library";
import { playTrack, usePlayer } from "./player";
import { currentVisibleIds } from "./selectors";
import { notify, notifyError } from "./toasts";
import {
  activeTable,
  closeTrackInspect,
  dispatchSelection,
  openModal,
  openTrackInspect,
  rememberVibe,
  setInspectedTrackId,
  setView,
  showVibe,
  useUi,
  type TableKey,
  type View,
} from "./ui";

/**
 * Switches views. The library button also clears the vibe filter, and the
 * review queue focuses its first track so the inspector has something to show.
 */
export function goTo(view: View): void {
  if (view === "library") {
    showVibe(null);
    return;
  }
  setView(view);
  if (view !== "review") return;
  const ids = currentVisibleIds("review");
  const cursor = useUi.getState().tables.review.selection.cursor;
  if (ids.length > 0 && (cursor === null || !ids.includes(cursor))) {
    dispatchSelection("review", { type: "select", id: ids[0] });
  }
}

/** Selected tracks in the active table (or the pinned track on the inspect page). */
export function selectedTrackIds(
  key: TableKey | null = activeTable(),
): TrackId[] {
  const ui = useUi.getState();
  if (ui.view === "inspect" && ui.inspectedTrackId !== null) {
    return [ui.inspectedTrackId];
  }
  if (!key) return [];
  return selectedInOrder(ui.tables[key].selection, currentVisibleIds(key));
}

/**
 * Opens the dedicated track inspector for the focused row (or playing track),
 * or closes it if already open.
 */
export function inspectFocusedOrPlaying(): void {
  const ui = useUi.getState();
  if (ui.view === "inspect") {
    closeTrackInspect();
    return;
  }
  const key = activeTable(ui);
  const focused = key ? ui.tables[key].selection.cursor : null;
  const target =
    focused ?? usePlayer.getState().currentId ?? ui.inspectedTrackId;
  if (target === null) {
    notify("Select or play a track to inspect.");
    return;
  }
  openTrackInspect(target, key ?? undefined);
}

/** Moves the dedicated track inspector to the next (+1) or previous (-1) track in its source list. */
export function stepInspectedTrack(direction: 1 | -1): void {
  const ui = useUi.getState();
  if (ui.inspectedTrackId === null) return;
  const tableKey = ui.inspectSourceTable;
  const ids = currentVisibleIds(tableKey);
  const index = ids.indexOf(ui.inspectedTrackId);
  if (index < 0) return;
  const next = ids[index + direction];
  if (next === undefined) return;
  setInspectedTrackId(next);
  dispatchSelection(tableKey, { type: "select", id: next });
}

export function openPalette(): void {
  if (useUi.getState().modal) return;
  if (selectedTrackIds().length === 0) {
    notify("Select one or more tracks to tag them.");
    return;
  }
  openModal("palette");
}

/** Adds a vibe to tracks that lack it, for drag and drop. */
export async function addVibeToTracks(
  trackIds: readonly TrackId[],
  vibeId: VibeId,
): Promise<void> {
  const { tracks, vibes } = useLibrary.getState();
  const missing = trackIds.filter(
    (id) => !tracks.get(id)?.vibes.includes(vibeId),
  );
  if (missing.length === 0) return;
  try {
    await toggleVibe(missing, vibeId);
    rememberVibe(vibeId);
    const name = vibes.find((vibe) => vibe.id === vibeId)?.path ?? "vibe";
    notify(
      `Added “${name}” to ${missing.length} ${missing.length === 1 ? "track" : "tracks"}`,
    );
  } catch {
    // toggleVibe already rolled back and showed the error.
  }
}

/**
 * Records a review decision for a track. In the Needs review view the
 * track then leaves the queue, so the cursor moves to the next one, and
 * playback follows if the reviewed track was playing.
 */
export async function reviewTrack(
  key: TableKey,
  trackId: TrackId,
  review: ReviewStatus,
): Promise<void> {
  const before = currentVisibleIds(key);
  const index = before.indexOf(trackId);
  try {
    await setReview(trackId, review);
  } catch (error) {
    notifyError(`Couldn't save the review: ${errorMessage(error)}`);
    return;
  }
  if (key !== "review") return;
  const after = new Set(currentVisibleIds(key));
  if (after.has(trackId)) return;
  const next =
    before.slice(index + 1).find((id) => after.has(id)) ??
    before
      .slice(0, Math.max(0, index))
      .reverse()
      .find((id) => after.has(id));
  if (next === undefined) {
    dispatchSelection(key, { type: "clear" });
    if (
      useUi.getState().view === "inspect" &&
      useUi.getState().inspectedTrackId === trackId
    ) {
      setInspectedTrackId(null);
      closeTrackInspect();
    }
    notify("Review queue is empty.");
    return;
  }
  dispatchSelection(key, { type: "select", id: next });
  if (
    useUi.getState().view === "inspect" &&
    useUi.getState().inspectedTrackId === trackId
  ) {
    setInspectedTrackId(next);
  }
  const player = usePlayer.getState();
  if (player.currentId === trackId && player.playing) playTrack(next);
}
