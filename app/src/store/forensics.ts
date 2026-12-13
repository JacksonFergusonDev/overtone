/**
 * On-demand forensic evidence for spectrogram overlays and the aligned
 * Mean + Peak-Hold spectrum profile, cached for the session per track.
 */
import { create } from "zustand";
import { backend } from "../lib/backend";
import type { TrackForensics, TrackId } from "../lib/types";

interface ForensicsState {
  byTrack: ReadonlyMap<TrackId, TrackForensics>;
  loading: ReadonlySet<TrackId>;
}

export const useForensicsStore = create<ForensicsState>(() => ({
  byTrack: new Map(),
  loading: new Set(),
}));

const inFlight = new Map<TrackId, Promise<void>>();

export function resetForensics(): void {
  inFlight.clear();
  useForensicsStore.setState({ byTrack: new Map(), loading: new Set() }, true);
}

/** Drops cached forensics so a re-audited track is measured again on next inspect. */
export function invalidateTrackForensics(trackIds?: TrackId[] | null): void {
  if (!trackIds) {
    useForensicsStore.setState((state) =>
      state.byTrack.size === 0 ? state : { byTrack: new Map() },
    );
    return;
  }
  useForensicsStore.setState((state) => {
    let changed = false;
    const byTrack = new Map(state.byTrack);
    for (const id of trackIds) {
      if (byTrack.delete(id)) changed = true;
    }
    return changed ? { byTrack } : state;
  });
}

/** Loads forensic evidence once per track, deduplicating concurrent requests. */
export function ensureTrackForensics(trackId: TrackId): Promise<void> {
  if (useForensicsStore.getState().byTrack.has(trackId)) {
    return Promise.resolve();
  }
  const pending = inFlight.get(trackId);
  if (pending) return pending;
  useForensicsStore.setState((state) => {
    const loading = new Set(state.loading);
    loading.add(trackId);
    return { loading };
  });
  const request = backend
    .trackForensics(trackId)
    .then((data) => {
      useForensicsStore.setState((state) => {
        const byTrack = new Map(state.byTrack);
        byTrack.set(trackId, data);
        return { byTrack };
      });
    })
    .catch(() => {
      // Leave transient failures unloaded so toggling or reopening retries.
    })
    .finally(() => {
      inFlight.delete(trackId);
      useForensicsStore.setState((state) => {
        if (!state.loading.has(trackId)) return state;
        const loading = new Set(state.loading);
        loading.delete(trackId);
        return { loading };
      });
    });
  inFlight.set(trackId, request);
  return request;
}

export function useTrackForensics(
  trackId: TrackId | null,
): TrackForensics | undefined {
  return useForensicsStore((s) =>
    trackId === null ? undefined : s.byTrack.get(trackId),
  );
}

export function useTrackForensicsLoading(trackId: TrackId | null): boolean {
  return useForensicsStore((s) => trackId !== null && s.loading.has(trackId));
}
