import { invoke } from "@tauri-apps/api/core";
import type { AppleFeatures } from "../bindings/AppleFeatures";
import type { BeatStructure } from "../bindings/BeatStructure";
import type { DeckLayout } from "../bindings/DeckLayout";
import type { DeckStageColors } from "../bindings/DeckStageColors";
import type { MusicPassProgress } from "../bindings/MusicPassProgress";
import type { MusicPassReport } from "../bindings/MusicPassReport";
import type { StageArea } from "../bindings/StageArea";
import type { TrackId } from "../bindings/TrackId";
import type { TrackMapProgress } from "../bindings/TrackMapProgress";
import type { TrackMusicMap } from "../bindings/TrackMusicMap";
import type { TrackMusicSummary } from "../bindings/TrackMusicSummary";
import { channel } from "./invoke";

let lastClaim = 0;

/**
 * A number that only grows, across page reloads too. The visualizers and the
 * deck view share one native stage, and the backend runs their requests on
 * separate threads: an older one must not undo a newer one.
 */
function claim(): number {
  lastClaim = Math.max(lastClaim + 1, Date.now());
  return lastClaim;
}

export const visualizerCommands = {
  /** The visualizers Rust draws behind the page on this system. */
  nativeVisualizers: () => invoke<string[]>("native_visualizers"),
  /** Shows a native visualizer, resolving once its first frame is up. */
  showNativeVisualizer: (
    visualizer: string,
    area: StageArea,
    shuffled?: boolean,
    reducedMotion?: boolean,
  ) =>
    invoke<void>("show_native_visualizer", {
      visualizer,
      area,
      shuffled,
      reducedMotion,
      claim: claim(),
    }),
  /** Builds a native visualizer ahead of time, so showing it is instant. */
  prepareNativeVisualizer: (visualizer: string) =>
    invoke<void>("prepare_native_visualizer", { visualizer }),
  moveNativeVisualizer: (area: StageArea) =>
    invoke<void>("move_native_visualizer", { area, claim: claim() }),
  hideNativeVisualizer: () =>
    invoke<void>("hide_native_visualizer", { claim: claim() }),
  /** Where the deck view's controls go in a picture of this size. */
  deckLayout: (width: number, height: number, captions: boolean) =>
    invoke<DeckLayout>("deck_layout", { width, height, captions }),
  /** Shows the deck view behind the page, resolving once it is up. */
  showDeck: (
    area: StageArea,
    colors: DeckStageColors,
    reducedMotion: boolean,
    captions: boolean,
  ) =>
    invoke<void>("show_deck", {
      area,
      colors,
      reducedMotion,
      captions,
      claim: claim(),
    }),
  moveDeck: (area: StageArea) =>
    invoke<void>("move_deck", { area, claim: claim() }),
  hideDeck: () => invoke<void>("hide_deck", { claim: claim() }),
  /** Morphs the native visualizer to its next look. */
  nextNativeLook: () => invoke<void>("next_native_look"),
  /** Lets the brightest light in native visualizers go past white. */
  setNativeHdr: (enabled: boolean) =>
    invoke<void>("set_native_hdr", { enabled }),
  /** Tints native visualizers from the track's artwork and key. */
  setNativeCoverTint: (enabled: boolean) =>
    invoke<void>("set_native_cover_tint", { enabled }),
  /** The playing track's beats, which native visualizers follow. */
  setNativeBeats: (beats: BeatStructure | null) =>
    invoke<void>("set_native_beats", { beats }),
  /**
   * The playing track, whose stored music map and loudness audit Rust reads
   * itself for the native visualizers. `reload` asks for them again even if
   * Rust has the track, after the page's map changed.
   */
  setNativeTrack: (trackId: TrackId | null, reload: boolean) =>
    invoke<void>("set_native_track", { trackId, reload }),
  analyzeTrackBeats: (trackId: TrackId) =>
    invoke<BeatStructure>("analyze_track_beats", { trackId }),
  /** Keeps the display from sleeping while `awake` (the Visualizer plays). */
  setKeepDisplayAwake: (awake: boolean) =>
    invoke<void>("set_keep_display_awake", { awake }),
  /** Which Apple on-device features this Mac can use; `refresh` asks the
   * helper again instead of answering from memory. */
  appleFeatures: (refresh = false) =>
    invoke<AppleFeatures>("apple_features", { refresh }),
  /** The track's musical map (beats, labeled sections, instrument
   * activity) and what made it: Music Understanding or Overtone's own
   * analysis. Analyzes the track first if needed. Null when nothing could
   * map it or the analysis found nothing. */
  trackMusicMap: (
    trackId: TrackId,
    onProgress?: (progress: TrackMapProgress) => void,
  ) =>
    invoke<TrackMusicMap | null>("track_music_map", {
      trackId,
      onProgress: channel(onProgress),
    }),
  /** Summaries of every track with a current music map. */
  musicSummaries: () => invoke<TrackMusicSummary[]>("music_summaries"),
  /**
   * Maps the given tracks, or every track without a current map for null,
   * with Music Understanding. Shares the job slot with audits
   * (`cancelAudit` stops it); rejects with `unavailable` when this Mac
   * can't run it.
   */
  mapMusic: (
    trackIds: TrackId[] | null,
    onProgress?: (progress: MusicPassProgress) => void,
  ) =>
    invoke<MusicPassReport>("map_music", {
      trackIds,
      onProgress: channel(onProgress),
    }),
};
