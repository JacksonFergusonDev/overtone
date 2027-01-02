import { invoke } from "@tauri-apps/api/core";
import type { IdentifiedSong } from "../bindings/IdentifiedSong";
import type { IdentifyProvider } from "../bindings/IdentifyProvider";
import type { PlaybackState } from "../bindings/PlaybackState";
import type { SetAnalysis } from "../bindings/SetAnalysis";
import type { SetCatalog } from "../bindings/SetCatalog";

export const setsCommands = {
  setCatalog: () => invoke<SetCatalog>("set_catalog"),
  setAddFolder: (path: string) => invoke<void>("set_add_folder", { path }),
  setRemoveFolder: (path: string) =>
    invoke<void>("set_remove_folder", { path }),
  setOpenLink: (url: string, preferApp = false) =>
    invoke<void>("set_open_link", { url, preferApp }),
  setArtwork: (path: string) => invoke<string | null>("set_artwork", { path }),
  setAnalysis: (path: string) => invoke<SetAnalysis>("set_analysis", { path }),
  setWaveformPreview: (path: string) =>
    invoke<[number, number][] | null>("set_waveform_preview", { path }),
  setPrepareAnalysis: (path: string) =>
    invoke<null>("set_analysis", { path, prepareOnly: true }),
  /** The service songs are identified with; null while it's off. */
  identifyProvider: () => invoke<IdentifyProvider | null>("identify_provider"),
  setIdentifyProvider: (provider: IdentifyProvider | null) =>
    invoke<null>("set_identify_provider", { provider }),
  /** Names the song at a moment of a set; null without a match. */
  identifySetSong: (path: string, positionSec: number) =>
    invoke<IdentifiedSong | null>("identify_set_song", { path, positionSec }),
  setPlay: (path: string, startSec: number) =>
    invoke<PlaybackState & { artwork: string | null }>("set_play", {
      path,
      startSec,
    }),
};
