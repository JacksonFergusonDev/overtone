/**
 * Music Understanding maps of the tracks played this session, shared by the
 * scrubber, track details, and the Visualizer. Loaded only on Macs where
 * the feature is ready; elsewhere every lookup is simply absent.
 */
import { create } from "zustand";
import { backend } from "../lib/backend";
import type { MapSource, MusicMap, TrackId, TrackMusicMap } from "../lib/types";
import { useApple } from "./apple";
import { loadMusicSummaries, useLibrary } from "./library";

interface MusicMapsState {
  /** `null` when the track was analyzed and has no map. */
  maps: ReadonlyMap<TrackId, MusicMap | null>;
  /** What made each loaded map. */
  sources: ReadonlyMap<TrackId, MapSource>;
  /** Tracks whose music map is currently being fetched or analyzed. */
  loading: ReadonlySet<TrackId>;
}

export const useMusicMaps = create<MusicMapsState>(() => ({
  maps: new Map(),
  sources: new Map(),
  loading: new Set(),
}));

const inFlight = new Map<TrackId, Promise<void>>();

export function resetMusicMaps(): void {
  inFlight.clear();
  useMusicMaps.setState(
    { maps: new Map(), sources: new Map(), loading: new Set() },
    true,
  );
}

function ready(): boolean {
  return useApple.getState().features !== null;
}

/** Whether track music maps are ready to load (Apple Music Understanding on
 * macOS 27+, or Overtone's cross-platform on-device models elsewhere). */
export function useMusicMapsReady(): boolean {
  return useApple((s) => s.features !== null);
}

/**
 * Loads `trackId`'s map once: the stored one, or a new analysis (a few
 * seconds) when there is none. Does nothing until Music Understanding is
 * known to be ready.
 */
export function ensureMusicMap(trackId: TrackId): Promise<void> {
  if (useMusicMaps.getState().maps.has(trackId) || !ready()) {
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
    .trackMusicMap(trackId)
    .then((found) => {
      const map = storeMap(trackId, found);
      // A first analysis also stored the track's summary for the library.
      if (map && !useLibrary.getState().music.has(trackId)) {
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
        return { loading };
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

/** Whether `trackId`'s music map has already been fetched (even if null). */
export function useMusicMapChecked(trackId: TrackId | null): boolean {
  return useMusicMaps((s) => trackId !== null && s.maps.has(trackId));
}

export function musicMapOf(trackId: TrackId | null): MusicMap | undefined {
  if (trackId === null) return undefined;
  return useMusicMaps.getState().maps.get(trackId) ?? undefined;
}
