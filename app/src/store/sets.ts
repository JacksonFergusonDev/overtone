import { create } from "zustand";
import type { DjSet } from "../bindings/DjSet";
import type { SetAnalysis } from "../bindings/SetAnalysis";
import type { SetCatalog } from "../bindings/SetCatalog";
import type { SetChapter } from "../bindings/SetChapter";
import { backend, errorMessage } from "../lib/backend";
import { open } from "../lib/fileDialog";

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
  genre: string;
  tracklist: SetChapter[];
}

const emptyNotes: SetNotes = {
  position: 0,
  playedAt: 0,
  bookmarks: [],
  source: "",
  genre: "",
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
  /** A folder is being added or removed. */
  changingFolders: boolean;
  folderError: string | null;
}

export const useSets = create<SetsState>(() => ({
  catalog: null,
  selected: null,
  notes: new Map(),
  analyses: new Map(),
  error: null,
  changingFolders: false,
  folderError: null,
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

/** Adds or removes a sets folder, and tells whether that worked. */
export async function changeSetsFolder(
  source: string,
  remove = false,
): Promise<boolean> {
  if (!source.trim()) return false;
  useSets.setState({ changingFolders: true, folderError: null });
  try {
    if (remove) await backend.setRemoveFolder(source);
    else await backend.setAddFolder(source.trim());
    await refreshSets(true);
    return true;
  } catch (error) {
    useSets.setState({
      folderError: `Couldn't ${remove ? "remove" : "add"} the folder: ${errorMessage(error)}`,
    });
    return false;
  } finally {
    useSets.setState({ changingFolders: false });
  }
}

/** Adds the sets folder chosen in the system's dialog. */
export async function chooseSetsFolder(): Promise<void> {
  try {
    const folder = await open({
      directory: true,
      multiple: false,
      title: "Add a DJ sets folder",
    });
    if (typeof folder === "string") await changeSetsFolder(folder);
  } catch (error) {
    useSets.setState({
      folderError: `Couldn't open the folder picker: ${errorMessage(error)}`,
    });
  }
}

let refreshJob: Promise<void> | null = null;

export function refreshSets(afterFolderChange = false): Promise<void> {
  if (refreshJob)
    return afterFolderChange
      ? refreshJob.then(() => refreshSets())
      : refreshJob;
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
            return old?.revision === set.revision &&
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
              return old && current && old.revision === current.revision;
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
        warmNextSet();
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

let warming: string | null = null;
const prepared = new Map<string, string>();
const loading = new Map<string, string>();

// Warm one file at a time. Selection can interrupt the queue between files.
function warmNextSet(): void {
  const { catalog, selected } = useSets.getState();
  if (!catalog || warming || loading.size || document.hidden) return;
  const recordings = catalog.recordings;
  const set =
    recordings.find(
      (item) =>
        item.path === selected && prepared.get(item.path) !== item.revision,
    ) ?? recordings.find((item) => prepared.get(item.path) !== item.revision);
  if (!set) return;
  warming = set.path;
  prepared.set(set.path, set.revision);
  void backend
    .setPrepareAnalysis(set.path)
    .catch(() => {
      // Opening the set surfaces errors and gives the user a retry.
    })
    .finally(() => {
      warming = null;
      const current = useSets
        .getState()
        .catalog?.recordings.find(
          (item) => item.path === useSets.getState().selected,
        );
      if (
        current &&
        useSets.getState().analyses.get(current.path) === "loading"
      ) {
        loadSelectedSet(current);
      }
      warmNextSet();
    });
}

function setReport(path: string, report: SetAnalysis | string): void {
  useSets.setState((state) => ({
    analyses: new Map(state.analyses).set(path, report),
  }));
}

function loadSelectedSet(set: DjSet): void {
  if (warming === set.path || loading.size > 0) return;
  loading.set(set.path, set.revision);
  prepared.set(set.path, set.revision);
  const publish = (result: SetAnalysis | string) => {
    if (
      useSets
        .getState()
        .catalog?.recordings.some(
          (file) => file.path === set.path && file.revision === set.revision,
        )
    ) {
      setReport(set.path, result);
    }
  };
  void backend
    .setAnalysis(set.path)
    .then(publish, (error: unknown) => publish(errorMessage(error)))
    .finally(() => {
      loading.delete(set.path);
      const current = useSets
        .getState()
        .catalog?.recordings.find(
          (item) => item.path === useSets.getState().selected,
        );
      if (
        current &&
        useSets.getState().analyses.get(current.path) === "loading"
      )
        loadSelectedSet(current);
      warmNextSet();
    });
}

export function requestSetAnalysis(set: DjSet): void {
  const saved = useSets.getState().analyses.get(set.path);
  if (typeof saved === "object") return;
  setReport(set.path, "loading");
  loadSelectedSet(set);
}

export function setGenreOptions(
  notes: ReadonlyMap<string, SetNotes>,
): string[] {
  return [
    ...new Set([...notes.values()].map((item) => item.genre).filter(Boolean)),
  ].sort((a, b) => a.localeCompare(b));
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

/**
 * Refreshes the sets catalog immediately, on window focus/visibility changes,
 * and every 15 seconds while at least one folder is configured.
 */
export function subscribeSetsPolling(): () => void {
  const refresh = () => {
    if (!document.hidden) void refreshSets();
  };
  refresh();
  window.addEventListener("focus", refresh);
  document.addEventListener("visibilitychange", refresh);
  const timer = window.setInterval(() => {
    if (useSets.getState().catalog?.folders.length) refresh();
  }, 15_000);
  return () => {
    window.removeEventListener("focus", refresh);
    document.removeEventListener("visibilitychange", refresh);
    window.clearInterval(timer);
  };
}
