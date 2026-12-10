/**
 * Music Understanding maps of the tracks played this session, shared by the
 * scrubber, track details, and the Visualizer. Loaded only on Macs where
 * the feature is ready; elsewhere every lookup is simply absent.
 */
import { create } from "zustand";
import { backend } from "../lib/backend";
import type { MusicMap, TrackId } from "../lib/types";
import { useApple } from "./apple";
import { loadMusicSummaries, useLibrary } from "./library";

interface MusicMapsState {
  /** `null` when the track was analyzed and has no map. */
  maps: ReadonlyMap<TrackId, MusicMap | null>;
}

export const useMusicMaps = create<MusicMapsState>(() => ({
  maps: new Map(),
}));

const inFlight = new Map<TrackId, Promise<void>>();

export function resetMusicMaps(): void {
  inFlight.clear();
  useMusicMaps.setState({ maps: new Map() }, true);
}

function ready(): boolean {
  return useApple.getState().features?.music_understanding.state === "ready";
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
  const request = backend
    .trackMusicMap(trackId)
    .then((map) => {
      useMusicMaps.setState((state) => {
        const maps = new Map(state.maps);
        maps.set(trackId, map);
        return { maps };
      });
      // A first analysis also stored the track's summary for the library.
      if (map && !useLibrary.getState().music.has(trackId)) {
        void loadMusicSummaries();
      }
    })
    .catch(() => {
      // Leave it unloaded; the next play tries again.
    })
    .finally(() => inFlight.delete(trackId));
  inFlight.set(trackId, request);
  return request;
}

/** The track's map, or undefined when there isn't one (yet). */
export function useMusicMap(trackId: TrackId | null): MusicMap | undefined {
  return useMusicMaps((s) =>
    trackId === null ? undefined : (s.maps.get(trackId) ?? undefined),
  );
}

export function musicMapOf(trackId: TrackId | null): MusicMap | undefined {
  if (trackId === null) return undefined;
  return useMusicMaps.getState().maps.get(trackId) ?? undefined;
}
