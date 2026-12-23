import { create } from "zustand";
import type { DjSet } from "../bindings/DjSet";
import type { SetAnalysis } from "../bindings/SetAnalysis";
import type { SetCatalog } from "../bindings/SetCatalog";
import type { SetChapter } from "../bindings/SetChapter";
import { backend, errorMessage } from "../lib/backend";

export type RecordingSource = "" | "Soundboard" | "Room mic" | "Mixed feed";
export interface SetBookmark {
  id: string;
  seconds: number;
  title: string;
}
interface SetNotes {
  position: number;
  playedAt: number;
  bookmarks: SetBookmark[];
  source: RecordingSource;
  tracklist: SetChapter[];
}

const emptyNotes: SetNotes = {
  position: 0,
  playedAt: 0,
  bookmarks: [],
  source: "",
  tracklist: [],
};

function readNotes(path: string): SetNotes {
  try {
    const stored = localStorage.getItem("overtone.set.notes:" + path);
    return stored ? { ...emptyNotes, ...JSON.parse(stored) } : emptyNotes;
  } catch {
    return emptyNotes;
  }
}

interface SetsState {
  catalog: SetCatalog | null;
  selected: string | null;
  notes: ReadonlyMap<string, SetNotes>;
  analyses: ReadonlyMap<string, SetAnalysis | "loading" | string>;
  error: string | null;
}

export const useSets = create<SetsState>(() => ({
  catalog: null,
  selected: null,
  notes: new Map(),
  analyses: new Map(),
  error: null,
}));

export function notesFor(path: string): SetNotes {
  return useSets.getState().notes.get(path) ?? readNotes(path);
}

export function updateSetNotes(path: string, patch: Partial<SetNotes>): void {
  const next = { ...notesFor(path), ...patch };
  try {
    localStorage.setItem("overtone.set.notes:" + path, JSON.stringify(next));
  } catch {
    // Notes remain available in this session if storage is unavailable.
  }
  useSets.setState((state) => ({
    notes: new Map(state.notes).set(path, next),
  }));
}

export function selectSet(path: string | null): void {
  useSets.setState({ selected: path });
}

let refreshJob: Promise<void> | null = null;

export function refreshSets(): Promise<void> {
  if (refreshJob) return refreshJob;
  refreshJob = backend
    .setCatalog()
    .then(
      (catalog) => {
        useSets.setState((state) => {
          const before = new Map(
            state.catalog?.recordings.map((set) => [set.path, set]),
          );
          const recordings = catalog.recordings.map((set) => {
            const old = before.get(set.path);
            return old?.modified_at === set.modified_at &&
              old.folder === set.folder &&
              old.chapters_from_cue === set.chapters_from_cue &&
              JSON.stringify(old.chapters) === JSON.stringify(set.chapters)
              ? old
              : set;
          });
          const files = new Map(recordings.map((set) => [set.path, set]));
          const notes = new Map(state.notes);
          for (const path of files.keys())
            if (!notes.has(path)) notes.set(path, readNotes(path));
          const analyses = new Map(
            [...state.analyses].filter(([path]) => {
              const old = before.get(path);
              const current = files.get(path);
              return old && current && old.modified_at === current.modified_at;
            }),
          );
          return {
            catalog: { ...catalog, recordings },
            notes,
            analyses,
            error: null,
            selected:
              state.selected && files.has(state.selected)
                ? state.selected
                : null,
          };
        });
      },
      (error: unknown) => useSets.setState({ error: errorMessage(error) }),
    )
    .finally(() => {
      refreshJob = null;
    });
  return refreshJob;
}

export function chaptersOf(
  set: DjSet,
  notes = notesFor(set.path),
): SetChapter[] {
  return notes.tracklist.length > 0 ? notes.tracklist : set.chapters;
}

let analysisJob = Promise.resolve();
const requests = new Map<string, symbol>();

export function requestSetAnalysis(set: DjSet): void {
  const saved = useSets.getState().analyses.get(set.path);
  if (saved === "loading" || typeof saved === "object") return;
  const request = Symbol();
  requests.set(set.path, request);
  const put = (entry: SetAnalysis | "loading" | string) =>
    useSets.setState((state) => ({
      analyses: new Map(state.analyses).set(set.path, entry),
    }));
  put("loading");
  analysisJob = analysisJob.then(async () => {
    if (requests.get(set.path) !== request) return;
    const state = useSets.getState();
    if (state.selected !== set.path) {
      const analyses = new Map(state.analyses);
      analyses.delete(set.path);
      useSets.setState({ analyses });
      requests.delete(set.path);
      return;
    }
    try {
      const result = await backend.setAnalysis(set.path);
      if (
        requests.get(set.path) === request &&
        useSets.getState().analyses.get(set.path) === "loading"
      ) {
        put(result);
      }
    } catch (error) {
      if (
        requests.get(set.path) === request &&
        useSets.getState().analyses.get(set.path) === "loading"
      ) {
        put(errorMessage(error));
      }
    } finally {
      if (requests.get(set.path) === request) requests.delete(set.path);
    }
  });
}

/** Plain timestamped lines in H:MM:SS or M:SS notation. */
export function parseSetTracklist(
  input: string,
  duration: number,
): SetChapter[] {
  const chapters = new Map<number, SetChapter>();
  for (const line of input.split(/\r?\n/)) {
    const match = line
      .trim()
      .match(/^\[?((?:\d+:)?\d+:[0-5]\d)\]?\s*(?:[-–—]\s*)?(.+)$/);
    if (!match) continue;
    const start = match[1]
      .split(":")
      .reduce((sum, item) => sum * 60 + Number(item), 0);
    const title = match[2].trim();
    if (title && (duration <= 0 || start < duration))
      chapters.set(start, { title, start_sec: start });
  }
  return [...chapters.values()].sort((a, b) => a.start_sec - b.start_sec);
}
