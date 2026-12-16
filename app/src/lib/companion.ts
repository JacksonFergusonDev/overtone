import type { Track } from "./types";

/** Whether the track's file is on a paired desktop, not on this device. */
export function isDesktopTrack(track: Track): boolean {
  return track.path.startsWith("companion://");
}
