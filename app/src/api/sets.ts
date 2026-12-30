import { invoke } from "@tauri-apps/api/core";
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
  setPlay: (path: string, startSec: number) =>
    invoke<PlaybackState & { artwork: string | null }>("set_play", {
      path,
      startSec,
    }),
};
