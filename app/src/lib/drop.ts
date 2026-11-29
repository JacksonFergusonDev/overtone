import type { Track, TrackId } from "./types";

/**
 * The track to play after a drop: for the first dropped item that has one,
 * the dropped file itself, or the first track (by path) inside a dropped
 * folder, preferring tracks the drop just added. Matches whole paths only,
 * so a same-named file elsewhere in the library is never picked.
 */
export function droppedTrackId(
  paths: readonly string[],
  tracks: ReadonlyMap<TrackId, Pick<Track, "path">>,
  beforeIds: ReadonlySet<TrackId>,
): TrackId | null {
  const entries = [...tracks].sort(([, a], [, b]) =>
    a.path < b.path ? -1 : a.path > b.path ? 1 : 0,
  );
  for (const dropped of paths) {
    const folder = dropped.endsWith("/") ? dropped : `${dropped}/`;
    const matches = entries.filter(
      ([, track]) => track.path === dropped || track.path.startsWith(folder),
    );
    const added = matches.find(([id]) => !beforeIds.has(id));
    const chosen = added ?? matches[0];
    if (chosen) return chosen[0];
  }
  return null;
}
