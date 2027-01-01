import { create } from "zustand";
import { sortTracks } from "../lib/sort";
import { useHistory } from "./history";
import type { TrackId } from "../lib/types";
import { useLibrary } from "./library";
import { currentVisibleIds } from "./selectors";
import { activeTable, useUi, type TableKey, type TableState } from "./ui";

/** A place in the queue. The same track can be queued more than once. */
export interface QueueEntry {
  key: number;
  trackId: TrackId;
}

/**
 * The list you started playing from, as it was at that moment. Browsing,
 * searching, or sorting the table afterwards doesn't change it. Moving and
 * removing tracks in the queue panel does, for this playback only.
 */
export interface PlaySource {
  label: string;
  ids: readonly TrackId[];
  /**
   * Where in `ids` the track that played last is, or -1 before the first. A
   * queued track, a checked file or a DJ set is a detour: it plays without
   * moving this. It is a position because a track can be moved in from the
   * queue twice.
   */
  index: number;
}

/** A place among the tracks to come: in the queue, or in the source's `ids`. */
export interface Place {
  list: "queue" | "source";
  index: number;
}

export interface QueueState {
  /** Tracks that play before the list goes on, in order. */
  entries: readonly QueueEntry[];
  source: PlaySource | null;
}

const QUEUE_KEY = "overtone.queue";

let nextKey = 1;

const toEntries = (ids: readonly TrackId[]): QueueEntry[] =>
  ids.map((trackId) => ({ key: nextKey++, trackId }));

/** The queue an earlier session left behind. */
function savedEntries(): QueueEntry[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(QUEUE_KEY) ?? "[]");
    return Array.isArray(value)
      ? toEntries(value.filter((id): id is TrackId => Number.isInteger(id)))
      : [];
  } catch {
    return [];
  }
}

export const useQueue = create<QueueState>(() => ({
  entries: savedEntries(),
  source: null,
}));

function setEntries(
  entries: readonly QueueEntry[],
  source = useQueue.getState().source,
): void {
  useQueue.setState({ entries, source });
  try {
    localStorage.setItem(
      QUEUE_KEY,
      JSON.stringify(entries.map((entry) => entry.trackId)),
    );
  } catch {
    // Without storage the queue just isn't remembered.
  }
}

/** Test helper: an empty queue with nothing to return to. */
export function resetQueue(): void {
  setEntries([]);
  useQueue.setState({ source: null });
}

/** Test helper: reads the queue again, as at launch. */
export function restoreQueue(): void {
  useQueue.setState({ entries: savedEntries(), source: null });
}

// Tracks can leave the library in a scan or a sync, and so leave the queue.
useLibrary.subscribe((state, previous) => {
  if (state.order === previous.order || state.load !== "ready") return;
  const { entries } = useQueue.getState();
  const kept = entries.filter((entry) => state.tracks.has(entry.trackId));
  if (kept.length !== entries.length) setEntries(kept);
});

/** Whether a track is in the library and its file is there. */
export function isPlayable(id: TrackId): boolean {
  return useLibrary.getState().tracks.get(id)?.missing_since === null;
}

/** Puts tracks at the front of the queue ("next") or the end ("last"). */
export function enqueue(ids: readonly TrackId[], where: "next" | "last"): void {
  const { entries } = useQueue.getState();
  const added = toEntries(ids);
  setEntries(
    where === "next" ? [...added, ...entries] : [...entries, ...added],
  );
}

export function removeQueued(key: number): void {
  setEntries(useQueue.getState().entries.filter((entry) => entry.key !== key));
}

/**
 * Takes the track at `from` out of what plays next and, given `to`, puts it
 * back there. `to` counts places after the track was taken out. Tracks of
 * the source that already played stay as they are.
 */
function relocate(from: Place, to: Place | null): void {
  const { entries, source } = useQueue.getState();
  const queue = [...entries];
  const ids = source ? [...source.ids] : [];
  const played = source ? source.index + 1 : 0;
  const clamp = (index: number, min: number, max: number) =>
    Math.min(max, Math.max(min, index));

  let moved: QueueEntry;
  if (from.list === "queue") {
    if (queue[from.index] === undefined) return;
    [moved] = queue.splice(from.index, 1);
  } else {
    if (from.index < played || ids[from.index] === undefined) return;
    [moved] = toEntries(ids.splice(from.index, 1));
  }
  if (to?.list === "queue") {
    queue.splice(clamp(to.index, 0, queue.length), 0, moved);
  } else if (to) {
    if (!source) return;
    ids.splice(clamp(to.index, played, ids.length), 0, moved.trackId);
  }
  setEntries(queue, source && { ...source, ids });
}

/** Moves a track that is still to come, within a list or to the other one. */
export function moveUpcoming(from: Place, to: Place): void {
  relocate(from, to);
}

/** Takes out a track that is still to come. Vibes and files don't change. */
export function removeUpcoming(from: Place): void {
  relocate(from, null);
}

export function clearQueue(): void {
  setEntries([]);
}

/**
 * The entry that plays next. One whose file is missing keeps its place, so
 * it plays once its drive is back.
 */
export function nextQueued(): QueueEntry | undefined {
  return useQueue.getState().entries.find((entry) => isPlayable(entry.trackId));
}

function isFiltered(table: TableState): boolean {
  return (
    table.query.trim() !== "" ||
    table.verdicts.length > 0 ||
    table.missing !== "any" ||
    table.damaged ||
    table.importProblems ||
    table.gridReview ||
    table.padded ||
    table.music !== "any"
  );
}

function tableLabel(key: TableKey): string {
  const { vibeFilter, tables } = useUi.getState();
  const vibe =
    key === "library" && vibeFilter !== null
      ? useLibrary.getState().vibes.find((v) => v.id === vibeFilter)
      : undefined;
  const name = key === "review" ? "Needs review" : (vibe?.path ?? "All Tracks");
  return isFiltered(tables[key]) ? `${name} (filtered)` : name;
}

/** A table as it is right now, with playback at `at` if that is in it. */
export function tableSource(key: TableKey, at: TrackId | null): PlaySource {
  const ids = currentVisibleIds(key);
  return {
    label: tableLabel(key),
    ids,
    index: at === null ? -1 : ids.indexOf(at),
  };
}

/**
 * The list to go on with after playing `trackId`: `table`, else the table
 * on screen or behind the track inspector. A track that isn't in it (one
 * played from Duplicates, say) goes on through All Tracks.
 */
export function sourceFor(trackId: TrackId, table?: TableKey): PlaySource {
  const ui = useUi.getState();
  const key =
    table ??
    activeTable(ui) ??
    (ui.view === "inspect" ? ui.inspectSourceTable : null);
  if (key !== null) {
    const source = tableSource(key, trackId);
    if (source.index >= 0) return source;
  }
  const { order, tracks } = useLibrary.getState();
  const ids = sortTracks(
    order,
    tracks,
    ui.tables.library.sort,
    useHistory.getState().played,
  );
  return { label: "All Tracks", ids, index: ids.indexOf(trackId) };
}

/** Sets the active playback source list. */
export function setPlaySource(source: PlaySource | null): void {
  useQueue.setState({ source });
}

/** Updates the active playback source's current track index. */
export function setPlaySourceIndex(source: PlaySource, index: number): void {
  useQueue.setState({ source: { ...source, index } });
}

/** Where the next (1) or previous (-1) playable track is, if there is one. */
export function stepInSource(
  source: PlaySource,
  direction: 1 | -1,
): number | null {
  const { ids, index } = source;
  const from = index < 0 && direction < 0 ? ids.length : index;
  for (let i = from + direction; i >= 0 && i < ids.length; i += direction) {
    if (isPlayable(ids[i])) return i;
  }
  return null;
}
