/**
 * Track maps shared by the scrubber, track details, and the Visualizer.
 */
import { create } from "zustand";
import { backend } from "../lib/backend";
import { formatClock, plural } from "../lib/format";
import type {
  MapSource,
  MusicMap,
  TrackId,
  TrackMapProgress,
  TrackMusicMap,
} from "../lib/types";
import { useApple } from "./apple";
import { loadMusicSummaries, useLibrary } from "./library";

interface MusicMapsState {
  /** `null` when the track was analyzed and has no map. */
  maps: ReadonlyMap<TrackId, MusicMap | null>;
  /** What made each loaded map. */
  sources: ReadonlyMap<TrackId, MapSource>;
  /** Tracks whose music map is currently being fetched or analyzed. */
  loading: ReadonlySet<TrackId>;
  progress: ReadonlyMap<TrackId, TrackMapProgress>;
}

export const useMusicMaps = create<MusicMapsState>(() => ({
  maps: new Map(),
  sources: new Map(),
  loading: new Set(),
  progress: new Map(),
}));

const inFlight = new Map<TrackId, Promise<void>>();

export function resetMusicMaps(): void {
  inFlight.clear();
  useMusicMaps.setState(
    {
      maps: new Map(),
      sources: new Map(),
      loading: new Set(),
      progress: new Map(),
    },
    true,
  );
}

function ready(): boolean {
  return useApple.getState().features !== null;
}

function appleMusicUnderstandingReady(): boolean {
  return useApple.getState().features?.music_understanding.state === "ready";
}

useApple.subscribe((state, prev) => {
  const wasReady = prev.features?.music_understanding.state === "ready";
  const isReady = state.features?.music_understanding.state === "ready";
  if (!wasReady && isReady) {
    // Drop cached "no map" entries from before Music Understanding became
    // ready so playing those tracks tries Music Understanding. Existing
    // Overtone maps stay on screen until ensureMusicMap replaces them.
    useMusicMaps.setState((cur) => {
      let changed = false;
      const maps = new Map(cur.maps);
      for (const [id, map] of maps) {
        if (map === null) {
          maps.delete(id);
          changed = true;
        }
      }
      return changed ? { maps } : cur;
    });
  }
});

/** Whether track music maps are ready to load (Apple Music Understanding on
 * macOS 27+, or Overtone's cross-platform on-device models elsewhere). */
export function useMusicMapsReady(): boolean {
  return useApple((s) => s.features !== null);
}

/**
 * Loads `trackId`'s map once, analyzing the track when there is no stored
 * map or upgrading an Overtone map when Apple Music Understanding is ready.
 * Waits for the capability check to finish.
 */
export function ensureMusicMap(trackId: TrackId): Promise<void> {
  if (!ready()) {
    return Promise.resolve();
  }
  const state = useMusicMaps.getState();
  const needsUpgrade =
    appleMusicUnderstandingReady() && state.sources.get(trackId) === "overtone";
  if (state.maps.has(trackId) && !needsUpgrade) {
    return Promise.resolve();
  }
  const pending = inFlight.get(trackId);
  if (pending) return pending;
  useMusicMaps.setState((state) => {
    const loading = new Set(state.loading);
    loading.add(trackId);
    return { loading };
  });
  const request = backend
    .trackMusicMap(trackId, (update) => {
      useMusicMaps.setState((state) => {
        if (!state.loading.has(trackId)) return state;
        const progress = new Map(state.progress);
        progress.set(trackId, update);
        return { progress };
      });
    })
    .then((found) => {
      const prevSource = useMusicMaps.getState().sources.get(trackId);
      const map = storeMap(trackId, found);
      // Reload library summaries when a track gains, loses, or upgrades its
      // map, without reloading on normal cache hits for already-mapped tracks.
      const prevSummary = useLibrary.getState().music.get(trackId);
      const summaryChanged =
        map === null
          ? prevSummary !== undefined
          : prevSummary === undefined ||
            prevSummary.sections !== map.sections.length ||
            prevSummary.bpm !== map.bpm ||
            (prevSource !== undefined && prevSource !== found?.source);
      if (summaryChanged) {
        void loadMusicSummaries();
      }
    })
    .catch(() => {
      // Leave it unloaded; the next play tries again.
    })
    .finally(() => {
      inFlight.delete(trackId);
      useMusicMaps.setState((state) => {
        if (!state.loading.has(trackId)) return state;
        const loading = new Set(state.loading);
        loading.delete(trackId);
        const progress = new Map(state.progress);
        progress.delete(trackId);
        return { loading, progress };
      });
    });
  inFlight.set(trackId, request);
  return request;
}

/** Keeps `found` as `trackId`'s map and source, and returns the map. */
function storeMap(
  trackId: TrackId,
  found: TrackMusicMap | null,
): MusicMap | null {
  const map = found?.map ?? null;
  useMusicMaps.setState((state) => {
    const maps = new Map(state.maps);
    maps.set(trackId, map);
    const sources = new Map(state.sources);
    if (found) sources.set(trackId, found.source);
    else sources.delete(trackId);
    return { maps, sources };
  });
  return map;
}

/**
 * Reloads loaded maps whose stored map a paired desktop's map replaced since
 * they were loaded: by a sync, **Download pinned**, or Quick Double. The old
 * map stays on screen until the new one arrives.
 */
export async function refreshChangedMusicMaps(): Promise<void> {
  if (!ready()) return;
  const loaded = [...useMusicMaps.getState().maps.keys()];
  let changed: TrackId[];
  try {
    changed = await backend.companionChangedMusicMaps(loaded);
  } catch {
    return;
  }
  if (changed.length > 0) void loadMusicSummaries();
  await Promise.all(
    changed
      .filter((id) => useMusicMaps.getState().maps.has(id) && !inFlight.has(id))
      .map((id) =>
        backend
          .trackMusicMap(id)
          .then((found) => {
            storeMap(id, found);
          })
          .catch(() => {
            // Keep the map already shown.
          }),
      ),
  );
}

/** The track's map, or undefined when there isn't one (yet). */
export function useMusicMap(trackId: TrackId | null): MusicMap | undefined {
  return useMusicMaps((s) =>
    trackId === null ? undefined : (s.maps.get(trackId) ?? undefined),
  );
}

/** What made `trackId`'s loaded map, or undefined without one. */
export function useMusicMapSource(
  trackId: TrackId | null,
): MapSource | undefined {
  return useMusicMaps((s) =>
    trackId === null ? undefined : s.sources.get(trackId),
  );
}

/** Whether `trackId`'s music map is currently being fetched or analyzed. */
export function useMusicMapLoading(trackId: TrackId | null): boolean {
  return useMusicMaps((s) => trackId !== null && s.loading.has(trackId));
}

/** The current stage of local track mapping, once started. */
export function useTrackMapProgress(trackId: TrackId | null) {
  return useMusicMaps((s) =>
    trackId === null ? undefined : s.progress.get(trackId),
  );
}

export function describeTrackMapProgress(progress: TrackMapProgress) {
  switch (progress.stage) {
    case "preparing":
      return { label: "Preparing track analysis…" };
    case "finishing":
      return { label: "Finishing track map…" };
    case "downloading":
    case "analyzing": {
      const seconds = progress.seconds_left;
      const remaining =
        seconds === null
          ? undefined
          : seconds < 60
            ? plural(seconds, "second")
            : formatClock(seconds);
      return {
        label:
          progress.stage === "downloading"
            ? "Downloading track map models…"
            : "Analyzing track map…",
        percent: progress.percent,
        estimate: remaining
          ? `About ${remaining} left`
          : progress.percent < 100
            ? "Estimating time…"
            : undefined,
      };
    }
  }
}

/** Whether `trackId`'s music map has already been fetched (even if null). */
export function useMusicMapChecked(trackId: TrackId | null): boolean {
  return useMusicMaps((s) => trackId !== null && s.maps.has(trackId));
}

export function musicMapOf(trackId: TrackId | null): MusicMap | undefined {
  if (trackId === null) return undefined;
  return useMusicMaps.getState().maps.get(trackId) ?? undefined;
}
