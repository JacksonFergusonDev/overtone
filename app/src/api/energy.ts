import { invoke } from "@tauri-apps/api/core";
import type { TrackEnergy } from "../bindings/TrackEnergy";
import type { TrackId } from "../bindings/TrackId";
import type { TrackSections } from "../bindings/TrackSections";

export const energyCommands = {
  listTrackEnergy: () => invoke<TrackEnergy[]>("list_track_energy"),
  /** Gives the tracks a level from 1 to 5, or clears it with `null`. */
  setTrackEnergy: (trackIds: TrackId[], level: number | null) =>
    invoke<null>("set_track_energy", { trackIds, level }),
  /** Sections from stored maps. Tracks with no map are left out. */
  trackSections: (trackIds: TrackId[]) =>
    invoke<TrackSections[]>("track_sections", { trackIds }),
};
