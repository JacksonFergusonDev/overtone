import { create } from "zustand";
import { backend, errorMessage } from "../lib/backend";
import type { BeatStructure, MusicMap, TrackId } from "../lib/types";
import type { SceneBars } from "../lib/visualizer/sceneMotion";

export type VisualizerScene =
  | "nebula"
  | "tunnel"
  | "fractal"
  | "blackHole"
  | "pulsar"
  | "ink"
  | "afterimage"
  | "synthwave"
  | "pixel"
  | "particles"
  | "lattice"
  | "mosaic"
  | "oscilloscope"
  | "subwoofer"
  | "cathedral";

export type VisualizerSelection = VisualizerScene | "shuffle";

export interface VisualizerState {
  scene: VisualizerSelection;
  sceneBars: SceneBars;
  /** The Visualizer fills the screen, with the sidebar and player bar hidden. */
  fullscreen: boolean;
  structures: ReadonlyMap<TrackId, BeatStructure>;
  /** Music Understanding maps, for tracks on Macs that have it. */
  maps: ReadonlyMap<TrackId, MusicMap>;
  analyzing: ReadonlySet<TrackId>;
  errors: ReadonlyMap<TrackId, string>;
}

const initialState: VisualizerState = {
  scene: "nebula",
  sceneBars: 8,
  fullscreen: false,
  structures: new Map(),
  maps: new Map(),
  analyzing: new Set(),
  errors: new Map(),
};

export const useVisualizer = create<VisualizerState>(() => initialState);

export function resetVisualizer(): void {
  useVisualizer.setState(initialState, true);
}

export function setVisualizerScene(scene: VisualizerSelection): void {
  useVisualizer.setState({ scene });
}

export function setVisualizerFullscreen(fullscreen: boolean): void {
  useVisualizer.setState({ fullscreen });
}

export function setSceneBars(sceneBars: SceneBars): void {
  useVisualizer.setState({ sceneBars });
}

/**
 * The track's Music Understanding map. Beat analysis computes and stores it
 * first, so this read is quick; it is null when the Mac can't run it.
 */
async function loadMusicMap(trackId: TrackId): Promise<void> {
  try {
    const map = await backend.trackMusicMap(trackId);
    if (!map) return;
    useVisualizer.setState((state) => {
      const maps = new Map(state.maps);
      maps.set(trackId, map);
      return { maps };
    });
  } catch {
    // Scenes fall back to the live analysis without a map.
  }
}

/** Runs `Beat This!` + structural segmentation once per track and caches it. */
export async function ensureBeatStructure(trackId: TrackId): Promise<void> {
  const { structures, analyzing } = useVisualizer.getState();
  if (structures.has(trackId) || analyzing.has(trackId)) return;

  useVisualizer.setState((state) => {
    const nextAnalyzing = new Set(state.analyzing);
    nextAnalyzing.add(trackId);
    const nextErrors = new Map(state.errors);
    nextErrors.delete(trackId);
    return { analyzing: nextAnalyzing, errors: nextErrors };
  });

  try {
    const result = await backend.analyzeTrackBeats(trackId);
    useVisualizer.setState((state) => {
      const nextStructures = new Map(state.structures);
      nextStructures.set(trackId, result);
      const nextAnalyzing = new Set(state.analyzing);
      nextAnalyzing.delete(trackId);
      return { structures: nextStructures, analyzing: nextAnalyzing };
    });
    await loadMusicMap(trackId);
  } catch (err) {
    useVisualizer.setState((state) => {
      const nextAnalyzing = new Set(state.analyzing);
      nextAnalyzing.delete(trackId);
      const nextErrors = new Map(state.errors);
      nextErrors.set(trackId, errorMessage(err));
      return { analyzing: nextAnalyzing, errors: nextErrors };
    });
  }
}
