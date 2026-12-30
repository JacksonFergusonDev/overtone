import { create } from "zustand";
import { backend, errorMessage } from "../lib/backend";
import { isAndroid } from "../lib/platform";
import type {
  AppStatus,
  MusicSummary,
  ReviewStatus,
  SpectrogramImage,
  Track,
  TrackId,
  Vibe,
  VibeId,
  WaveformPeaks,
} from "../lib/types";
import { vibeWithDescendants } from "../lib/vibes";
import { notifyError } from "./toasts";

export type LoadState = "idle" | "loading" | "ready" | "error";

export interface LibraryState {
  load: LoadState;
  /** Why the library couldn't open; shown as a full-window error. */
  error: string | null;
  status: AppStatus | null;
  /** Tracks by id. Replaced (never mutated) so row components can memoize. */
  tracks: ReadonlyMap<TrackId, Track>;
  /** Ids in the order the backend listed them. */
  order: readonly TrackId[];
  vibes: readonly Vibe[];
  /** Waveform peaks by track; null when the backend has none yet. */
  waveforms: ReadonlyMap<TrackId, WaveformPeaks | null>;
  /** Rendered spectrograms keyed by `${trackId}:${log}`. */
  spectrograms: ReadonlyMap<string, SpectrogramImage>;
  /** Spectrogram keys currently being rendered in the backend. */
  loadingSpectrograms: ReadonlySet<string>;
  /** Tracks whose latest integrity check found errors in the music. */
  damaged: ReadonlySet<TrackId>;
  /** Tracks whose import check found something DJ apps are likely to refuse. */
  importProblems: ReadonlySet<TrackId>;
  /** What Music Understanding found, for tracks with a current map. */
  music: ReadonlyMap<TrackId, MusicSummary>;
}

const initialState: LibraryState = {
  load: "idle",
  error: null,
  status: null,
  tracks: new Map(),
  order: [],
  vibes: [],
  waveforms: new Map(),
  spectrograms: new Map(),
  loadingSpectrograms: new Set(),
  damaged: new Set(),
  importProblems: new Set(),
  music: new Map(),
};

export const useLibrary = create<LibraryState>(() => initialState);

/** Test helper: back to an empty, unloaded library. */
export function resetLibrary(): void {
  pendingChanges.clear();
  waveformRequests.clear();
  spectrogramRequests.clear();
  useLibrary.setState(initialState, true);
}

function indexTracks(
  list: readonly Track[],
): Pick<LibraryState, "tracks" | "order"> {
  const tracks = new Map<TrackId, Track>();
  const order: TrackId[] = [];
  for (const track of list) {
    tracks.set(track.id, track);
    order.push(track.id);
  }
  return { tracks, order };
}

/** Loads status, tracks, and vibes once at startup, in parallel. */
export async function loadLibrary(): Promise<void> {
  if (useLibrary.getState().load !== "idle") return;
  useLibrary.setState({ load: "loading" });
  try {
    const [status, tracks, vibes, damaged, importProblems] = await Promise.all([
      backend.appStatus(),
      backend.listTracks(),
      backend.listVibes(),
      backend.damagedTracks(),
      backend.importProblemTracks(),
    ]);
    useLibrary.setState({
      load: "ready",
      status,
      vibes,
      ...indexTracks(tracks),
      damaged: new Set(damaged),
      importProblems: new Set(importProblems),
      error: null,
    });
  } catch (error) {
    useLibrary.setState({ load: "error", error: errorMessage(error) });
    return;
  }
  void loadMusicSummaries();
  void importKeyBpm();
}

/**
 * Reloads the music summaries. Quiet on failure: the columns and filters
 * they feed just stay as they were.
 */
export async function loadMusicSummaries(): Promise<void> {
  try {
    const rows = await backend.musicSummaries();
    useLibrary.setState({
      music: new Map(rows.map((row) => [row.track_id, row.summary])),
    });
  } catch (error) {
    console.warn(`Couldn't load music summaries: ${errorMessage(error)}`);
  }
}

/**
 * Imports key and BPM from the DJ apps' libraries, then reloads tracks if
 * any app was read. Quiet: the values just appear, and a failed app only
 * logs, since the file tags still show.
 */
export async function importKeyBpm(): Promise<void> {
  if (isAndroid()) return;
  try {
    const report = await backend.importKeyBpm();
    for (const item of report.imports) {
      if (item.status === "failed") {
        console.warn(
          `Couldn't read ${item.source} key and BPM: ${item.message}`,
        );
      }
    }
    if (report.imports.some((item) => item.status === "imported")) {
      await reloadTracks();
    }
  } catch (error) {
    console.warn(`Couldn't import key and BPM: ${errorMessage(error)}`);
  }
}

/** Counts edits to tracks and vibes, so a reload knows if it read around one. */
let changes = 0;
const pendingChanges = new Set<Promise<unknown>>();

/** Runs an edit, making a reload that overlaps it read the library again. */
async function changing<T>(edit: () => Promise<T>): Promise<T> {
  changes += 1;
  const running = edit();
  pendingChanges.add(running);
  try {
    return await running;
  } finally {
    changes += 1;
    pendingChanges.delete(running);
  }
}

let reloadsStarted = 0;
let reloadShown = 0;

/** Re-reads every track and the status, for example after a scan or audit. */
export async function reloadTracks(): Promise<void> {
  const reload = ++reloadsStarted;
  try {
    for (;;) {
      const before = changes;
      const [status, tracks, vibes, damaged, importProblems] =
        await Promise.all([
          backend.appStatus(),
          backend.listTracks(),
          backend.listVibes(),
          backend.damagedTracks(),
          backend.importProblemTracks(),
        ]);
      // A reload that started later already showed something newer.
      if (reload < reloadShown) break;
      if (changes !== before || pendingChanges.size > 0) {
        await Promise.allSettled(pendingChanges);
        continue;
      }
      reloadShown = reload;
      // An audit may have produced new reports, so drop cached spectrograms
      // and ask again for waveforms that weren't there yet.
      useLibrary.setState((state) => ({
        status,
        vibes,
        ...indexTracks(tracks),
        damaged: new Set(damaged),
        importProblems: new Set(importProblems),
        spectrograms: new Map(),
        waveforms: new Map(
          [...state.waveforms].filter(([, peaks]) => peaks !== null),
        ),
      }));
      break;
    }
  } catch (error) {
    notifyError(`Couldn't reload the library: ${errorMessage(error)}`);
  }
  await loadMusicSummaries();
}

export function clearWaveforms(): void {
  useLibrary.setState({ waveforms: new Map() });
}

export async function reloadVibes(): Promise<void> {
  const vibes = await backend.listVibes();
  useLibrary.setState({ vibes });
}

export function replaceTrack(track: Track): void {
  changes += 1;
  useLibrary.setState((state) => {
    const tracks = new Map(state.tracks);
    tracks.set(track.id, track);
    return { tracks };
  });
}

function patchTracks(
  ids: readonly TrackId[],
  patch: (track: Track) => Track,
): void {
  useLibrary.setState((state) => {
    const tracks = new Map(state.tracks);
    for (const id of ids) {
      const track = tracks.get(id);
      if (track) tracks.set(id, patch(track));
    }
    return { tracks };
  });
}

/**
 * Toggles a vibe on tracks: assigns it when any of them lacks it, otherwise
 * removes it. Updates the store first and rolls back if the backend refuses.
 * Returns whether the vibe was assigned.
 */
export async function toggleVibe(
  trackIds: readonly TrackId[],
  vibeId: VibeId,
): Promise<boolean> {
  const { tracks } = useLibrary.getState();
  const targets = trackIds.filter((id) => tracks.has(id));
  if (targets.length === 0) return false;
  const assign = targets.some((id) => !tracks.get(id)?.vibes.includes(vibeId));
  const before = new Map(targets.map((id) => [id, tracks.get(id) as Track]));
  patchTracks(targets, (track) => ({
    ...track,
    vibes: assign
      ? track.vibes.includes(vibeId)
        ? track.vibes
        : [...track.vibes, vibeId]
      : track.vibes.filter((id) => id !== vibeId),
  }));
  try {
    await changing(() =>
      assign
        ? backend.assignVibe(targets, vibeId)
        : backend.unassignVibe(targets, vibeId),
    );
  } catch (error) {
    // Put back the exact previous objects, unless something newer replaced them.
    useLibrary.setState((state) => {
      const next = new Map(state.tracks);
      for (const [id, track] of before) {
        const current = next.get(id);
        if (current) next.set(id, { ...current, vibes: track.vibes });
      }
      return { tracks: next };
    });
    notifyError(
      `Couldn't ${assign ? "add" : "remove"} the vibe: ${errorMessage(error)}`,
    );
    throw error;
  }
  return assign;
}

/** Creates a vibe (and any missing parents) and returns it. */
export async function createVibe(path: string): Promise<Vibe> {
  const vibe = await changing(() => backend.createVibe(path));
  // Parents may have been created too, so re-list.
  try {
    await reloadVibes();
  } catch {
    useLibrary.setState((state) => ({
      vibes: state.vibes.some((v) => v.id === vibe.id)
        ? state.vibes
        : [...state.vibes, vibe],
    }));
  }
  return vibe;
}

export async function renameVibe(
  vibeId: VibeId,
  newPath: string,
): Promise<Vibe> {
  const vibe = await changing(() => backend.renameVibe(vibeId, newPath));
  await reloadVibes();
  return vibe;
}

export async function moveVibe(
  vibeId: VibeId,
  parentId: VibeId | null,
): Promise<Vibe> {
  const vibe = await changing(() => backend.moveVibe(vibeId, parentId));
  await reloadVibes();
  return vibe;
}

/** Deletes a vibe and the vibes nested below it. Tracks are not touched. */
export async function deleteVibe(vibeId: VibeId): Promise<void> {
  const removed = vibeWithDescendants(useLibrary.getState().vibes, vibeId);
  await changing(() => backend.deleteVibe(vibeId));
  useLibrary.setState((state) => {
    const tracks = new Map(state.tracks);
    for (const [id, track] of state.tracks) {
      if (track.vibes.some((v) => removed.has(v))) {
        tracks.set(id, {
          ...track,
          vibes: track.vibes.filter((v) => !removed.has(v)),
        });
      }
    }
    return { tracks, vibes: state.vibes.filter((v) => !removed.has(v.id)) };
  });
}

/** Records the DJ's review decision and stores the updated track. */
export async function setReview(
  trackId: TrackId,
  review: ReviewStatus,
): Promise<Track> {
  const track = await changing(() => backend.setReview(trackId, review));
  replaceTrack(track);
  return track;
}

const waveformRequests = new Map<TrackId, Promise<WaveformPeaks | null>>();

/**
 * Fetches a track's waveform once and caches it. A null result is kept until
 * the next reload, and a failure isn't kept.
 */
export function loadWaveform(trackId: TrackId): Promise<WaveformPeaks | null> {
  const cached = useLibrary.getState().waveforms;
  if (cached.has(trackId)) return Promise.resolve(cached.get(trackId) ?? null);
  let request = waveformRequests.get(trackId);
  if (!request) {
    request = backend
      .trackWaveform(trackId)
      .then(
        (peaks) => {
          useLibrary.setState((state) => {
            const waveforms = new Map(state.waveforms);
            waveforms.set(trackId, peaks);
            return { waveforms };
          });
          return peaks;
        },
        () => null,
      )
      .finally(() => waveformRequests.delete(trackId));
    waveformRequests.set(trackId, request);
  }
  return request;
}

export const spectrogramKey = (trackId: TrackId, log: boolean): string =>
  `${trackId}:${log}`;

const spectrogramRequests = new Map<string, Promise<SpectrogramImage>>();

export function loadSpectrogram(
  trackId: TrackId,
  log: boolean,
): Promise<SpectrogramImage> {
  const key = spectrogramKey(trackId, log);
  const cached = useLibrary.getState().spectrograms.get(key);
  if (cached) return Promise.resolve(cached);
  const pending = spectrogramRequests.get(key);
  if (pending) return pending;
  useLibrary.setState((state) => {
    const loadingSpectrograms = new Set(state.loadingSpectrograms);
    loadingSpectrograms.add(key);
    return { loadingSpectrograms };
  });
  const request = backend
    .renderSpectrogram(trackId, log)
    .then((image) => {
      let shouldReloadWaveform = false;
      useLibrary.setState((state) => {
        const spectrograms = new Map(state.spectrograms);
        spectrograms.set(key, image);
        const existing = state.tracks.get(trackId);
        let tracks = state.tracks;
        // Rendering an unchecked track also analyzes it; sync the returned
        // report into the store so quality facts and review controls appear.
        if (
          existing &&
          (!existing.quality || existing.quality.verdict === "unchecked") &&
          image.report.verdict !== "unchecked"
        ) {
          const nextTracks = new Map(state.tracks);
          nextTracks.set(trackId, { ...existing, quality: image.report });
          tracks = nextTracks;
        }
        let waveforms = state.waveforms;
        if (state.waveforms.get(trackId) === null) {
          const nextWaveforms = new Map(state.waveforms);
          nextWaveforms.delete(trackId);
          waveforms = nextWaveforms;
          shouldReloadWaveform = true;
        }
        return { spectrograms, tracks, waveforms };
      });
      if (shouldReloadWaveform) void loadWaveform(trackId);
      return image;
    })
    .finally(() => {
      spectrogramRequests.delete(key);
      useLibrary.setState((state) => {
        if (!state.loadingSpectrograms.has(key)) return state;
        const loadingSpectrograms = new Set(state.loadingSpectrograms);
        loadingSpectrograms.delete(key);
        return { loadingSpectrograms };
      });
    });
  spectrogramRequests.set(key, request);
  return request;
}

/**
 * Quietly warms the spectrogram cache for an already-analyzed track in the
 * background (for example the next track in Needs review). Skips missing or
 * unchecked tracks so prefetching never triggers a full analysis pass.
 */
export function prefetchSpectrogram(trackId: TrackId, log: boolean): void {
  const state = useLibrary.getState();
  const track = state.tracks.get(trackId);
  if (
    !track ||
    track.missing_since !== null ||
    !track.quality ||
    track.quality.verdict === "unchecked"
  ) {
    return;
  }
  const key = spectrogramKey(trackId, log);
  if (state.spectrograms.has(key) || spectrogramRequests.has(key)) return;
  void loadSpectrogram(trackId, log).catch(() => {
    // Best-effort prefetch; errors surface if the user actually opens the track.
  });
}
