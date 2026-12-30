import { errorMessage } from "../lib/backend";
import { plural, REVIEW_LABEL, trackTitle } from "../lib/format";
import { selectedInOrder } from "../lib/selection";
import type { ReviewStatus, TrackId, VibeId } from "../lib/types";
import { setReview, toggleVibe, useLibrary } from "./library";
import {
  playingSet,
  playingTrackId,
  playTrack,
  seekBy,
  skip,
  togglePlay,
  unplayableReason,
  usePlayer,
} from "./player";
import { enqueue, isPlayable } from "./queue";
import {
  currentCandidatesForDeckA,
  loadDoublePair,
  seekDoubleBy,
  stepCandidateB,
  toggleDoublePlay,
  useQuickDouble,
} from "./quickDouble";
import { currentVisibleIds } from "./selectors";
import { selectSet } from "./sets";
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
  if (view === "vibes") {
    const ui = useUi.getState();
    setView(ui.view === "library" ? "vibes" : ui.vibesPage);
    return;
  }
  if (view === "library") {
    showVibe(null);
    return;
  }
  if (view === "double") {
    const sourceTable = activeTable(useUi.getState());
    setView(view);
    const qd = useQuickDouble.getState();
    if (!qd.plan && !qd.loading) {
      seedQuickDoubleFromContext(false, sourceTable, false);
    }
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

/**
 * Opens Quick Double (`D` shortcut or Library header button):
 * - With 2+ tracks selected in the active table: loads the first two into Deck A and Deck B.
 * - With 1 focused/playing/inspected track: loads it into Deck A and pairs it with the top
 *   compatible candidate in the library.
 */
export function auditionQuickDouble(): void {
  const sourceTable = activeTable(useUi.getState());
  setView("double");
  seedQuickDoubleFromContext(true, sourceTable);
}

/**
 * Opens Quick Double with 1 or 2 explicit tracks (e.g., from drag-and-drop or a context menu).
 * Rejects more than 2 tracks with a notification.
 */
export function openTracksInQuickDouble(
  rawIds: readonly TrackId[],
  autoplay = true,
): void {
  const uniqueIds = Array.from(new Set(rawIds));
  if (uniqueIds.length === 0) return;
  if (uniqueIds.length > 2) {
    notify("Quick Double accepts at most two tracks.");
    return;
  }

  const lib = useLibrary.getState();
  const playable = (id: TrackId) => lib.tracks.get(id)?.missing_since === null;
  const playableIds = uniqueIds.filter(playable);
  if (playableIds.length === 0) {
    notify("Choose a playable track to open in Quick Double.");
    return;
  }

  setView("double");

  if (playableIds.length === 2) {
    void loadDoublePair(playableIds[0], playableIds[1], {
      anchorAId: null,
      anchorBId: null,
      barOffsetB: 0,
      nudgeMs: null,
      autoplay,
    });
    return;
  }

  const deckA = playableIds[0];
  const candidates = currentCandidatesForDeckA(deckA, {
    harmonicOnly: false,
    withinSixPct: false,
    query: "",
  });
  const deckB =
    candidates[0]?.track.id ??
    lib.order.find((id) => id !== deckA && playable(id)) ??
    null;

  if (deckB === null) {
    notify("Quick Double needs at least two playable tracks in your library.");
    return;
  }

  void loadDoublePair(deckA, deckB, {
    anchorAId: null,
    anchorBId: null,
    barOffsetB: 0,
    nudgeMs: null,
    autoplay,
  });
}

function seedQuickDoubleFromContext(
  autoplay: boolean,
  sourceTable: TableKey | null = activeTable(useUi.getState()),
  allowArbitraryFallback = true,
): void {
  const ui = useUi.getState();
  const key = sourceTable ?? activeTable(ui);
  const selected = key
    ? selectedInOrder(ui.tables[key].selection, currentVisibleIds(key))
    : [];
  const lib = useLibrary.getState();
  const playable = (id: TrackId) => lib.tracks.get(id)?.missing_since === null;

  const selectedPlayable = selected.filter(playable);
  if (selectedPlayable.length >= 2) {
    void loadDoublePair(selectedPlayable[0], selectedPlayable[1], {
      anchorAId: null,
      anchorBId: null,
      barOffsetB: 0,
      nudgeMs: null,
      autoplay,
    });
    return;
  }

  const currentTrackId = playingTrackId(usePlayer.getState());
  const focused = key ? ui.tables[key].selection.cursor : null;
  const deckA =
    selectedPlayable[0] ??
    (focused !== null && playable(focused) ? focused : null) ??
    (ui.inspectedTrackId !== null && playable(ui.inspectedTrackId)
      ? ui.inspectedTrackId
      : null) ??
    (currentTrackId !== null && playable(currentTrackId)
      ? currentTrackId
      : null) ??
    (allowArbitraryFallback ? (lib.order.find(playable) ?? null) : null);

  if (deckA === null) {
    if (allowArbitraryFallback) {
      notify("Add at least two playable tracks to use Quick Double.");
    }
    return;
  }

  const candidates = currentCandidatesForDeckA(deckA, {
    harmonicOnly: false,
    withinSixPct: false,
    query: "",
  });
  const deckB =
    candidates[0]?.track.id ??
    lib.order.find((id) => id !== deckA && playable(id)) ??
    null;

  if (deckB === null) {
    notify("Quick Double needs at least two playable tracks in your library.");
    return;
  }

  void loadDoublePair(deckA, deckB, {
    anchorAId: null,
    anchorBId: null,
    barOffsetB: 0,
    nudgeMs: null,
    autoplay,
  });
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
    focused ?? playingTrackId(usePlayer.getState()) ?? ui.inspectedTrackId;
  if (target === null) {
    notify("Select or play a track to inspect.");
    return;
  }
  openTrackInspect(target, key ?? undefined);
}

/** Opens the playing track in the inspector, or closes it; or opens the playing set. */
export function toggleInspectPlaying(): void {
  const playerState = usePlayer.getState();
  const currentSet = playingSet(playerState);
  if (currentSet) {
    selectSet(currentSet.path);
    goTo("sets");
    return;
  }
  const currentId = playingTrackId(playerState);
  if (currentId === null) return;
  const { view, inspectedTrackId } = useUi.getState();
  // On a phone the expanded player covers the page.
  useUi.setState({ playerExpanded: false });
  if (view === "inspect" && inspectedTrackId === currentId) closeTrackInspect();
  else openTrackInspect(currentId);
}

/** Quick Double has its own transport, which the playback keys follow there. */
const doubleShowing = () => useUi.getState().view === "double";

export function playPause(): void {
  if (doubleShowing()) toggleDoublePlay();
  else togglePlay();
}

/** The next or previous track, or Deck B candidate in Quick Double. */
export function stepPlayback(direction: 1 | -1): void {
  if (doubleShowing()) stepCandidateB(direction);
  else skip(direction);
}

export function seekPlaybackBy(seconds: number): void {
  if (doubleShowing()) seekDoubleBy(seconds);
  else seekBy(seconds);
}

/** Opens a table with the keyboard already in it, ready for the arrow keys. */
export function openTable(key: TableKey): void {
  goTo(key);
  // The first visit mounts the table, so wait until it is there.
  requestAnimationFrame(() =>
    document
      .querySelector<HTMLElement>(`[role=grid][data-table="${key}"]`)
      ?.focus({ preventScroll: true }),
  );
}

/** Puts the keyboard in the showing view's search field. */
export function focusSearch(): void {
  const input = document.querySelector<HTMLInputElement>(
    ".view-slot:not([hidden]) input[data-find]",
  );
  input?.focus();
  input?.select();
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

/** Queues tracks to play next, or after everything else in the queue. */
export function queueTracks(
  trackIds: readonly TrackId[],
  where: "next" | "last",
): void {
  if (trackIds.length === 0) return;
  const ids = trackIds.filter(isPlayable);
  if (ids.length === 0) {
    notifyError(
      (trackIds.length === 1 ? unplayableReason(trackIds[0]) : null) ??
        "The files for these tracks are missing. Reconnect their drive or rescan.",
    );
    return;
  }
  enqueue(ids, where);
  const only =
    ids.length === 1 ? useLibrary.getState().tracks.get(ids[0]) : undefined;
  const what = only
    ? `“${trackTitle(only)}”`
    : `${ids.length.toLocaleString()} tracks`;
  const missing = trackIds.length - ids.length;
  notify(
    (where === "next" ? `Playing ${what} next` : `Added ${what} to the queue`) +
      (missing > 0
        ? `. Left out ${missing.toLocaleString()} with ${missing === 1 ? "a missing file" : "missing files"}.`
        : ""),
  );
}

/** Queues the selected tracks, or the one in the track inspector. */
export function queueSelection(where: "next" | "last"): void {
  const ids = selectedTrackIds();
  if (ids.length === 0) {
    notify("Select one or more tracks to queue them.");
    return;
  }
  queueTracks(ids, where);
}

/** Takes a vibe off the tracks that still have it, to undo a drop. */
async function removeVibeFromTracks(
  trackIds: readonly TrackId[],
  vibeId: VibeId,
): Promise<void> {
  const { tracks } = useLibrary.getState();
  const tagged = trackIds.filter((id) =>
    tracks.get(id)?.vibes.includes(vibeId),
  );
  if (tagged.length === 0) return;
  try {
    await toggleVibe(tagged, vibeId);
  } catch {
    // toggleVibe already rolled back and showed the error.
  }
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
    notify(`Added “${name}” to ${plural(missing.length, "track")}`, {
      label: "Undo",
      onSelect: () => void removeVibeFromTracks(missing, vibeId),
    });
  } catch {
    // toggleVibe already rolled back and showed the error.
  }
}

/** Puts a track's earlier review back and returns to it in Needs review. */
async function undoReview(
  trackId: TrackId,
  previous: ReviewStatus,
): Promise<void> {
  try {
    await setReview(trackId, previous);
  } catch (error) {
    notifyError(`Couldn't undo the review: ${errorMessage(error)}`);
    return;
  }
  if (!currentVisibleIds("review").includes(trackId)) return;
  dispatchSelection("review", { type: "select", id: trackId });
  const ui = useUi.getState();
  if (ui.view === "inspect" && ui.inspectSourceTable === "review")
    setInspectedTrackId(trackId);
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
  const reviewed = useLibrary.getState().tracks.get(trackId);
  const previous = reviewed?.quality?.review ?? "unreviewed";
  try {
    await setReview(trackId, review);
  } catch (error) {
    notifyError(`Couldn't save the review: ${errorMessage(error)}`);
    return;
  }
  if (key !== "review") return;
  const after = new Set(currentVisibleIds(key));
  if (after.has(trackId)) return;
  // The track has left the list, so a slip of the finger needs a way back.
  if (reviewed) {
    notify(`“${trackTitle(reviewed)}” marked ${REVIEW_LABEL[review]}`, {
      label: "Undo",
      onSelect: () => void undoReview(trackId, previous),
    });
  }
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
  if (playingTrackId(player) === trackId && player.playing)
    playTrack(next, key);
}
