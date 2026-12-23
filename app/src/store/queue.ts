import { create } from "zustand";
import { sortTracks } from "../lib/sort";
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
 * searching, or sorting the table afterwards doesn't change it.
 */
export interface PlaySource {
  label: string;
  ids: readonly TrackId[];
  /**
   * The track of this list that played last. A queued track or a checked
   * file is a detour: it plays without moving this.
   */
  at: TrackId | null;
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

function setEntries(entries: readonly QueueEntry[]): void {
  useQueue.setState({ entries });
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

/** Moves an entry to `index`, or as close as the queue's ends allow. */
export function moveQueued(key: number, index: number): void {
  const { entries } = useQueue.getState();
  const from = entries.findIndex((entry) => entry.key === key);
  const to = Math.min(entries.length - 1, Math.max(0, index));
  if (from < 0 || from === to) return;
  const next = [...entries];
  next.splice(to, 0, ...next.splice(from, 1));
  setEntries(next);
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

/** A table as it is right now, with playback at `at`. */
export function tableSource(key: TableKey, at: TrackId | null): PlaySource {
  return { label: tableLabel(key), ids: currentVisibleIds(key), at };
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
    if (source.ids.includes(trackId)) return source;
  }
  const { order, tracks } = useLibrary.getState();
  return {
    label: "All Tracks",
    ids: sortTracks(order, tracks, ui.tables.library.sort),
    at: trackId,
  };
}

/** The next (1) or previous (-1) playable track in a list, if there is one. */
export function stepInSource(
  source: PlaySource,
  direction: 1 | -1,
): TrackId | null {
  const { ids, at } = source;
  let index = at === null ? -1 : ids.indexOf(at);
  if (index < 0 && direction < 0) index = ids.length;
  for (let i = index + direction; i >= 0 && i < ids.length; i += direction) {
    if (isPlayable(ids[i])) return ids[i];
  }
  return null;
}
