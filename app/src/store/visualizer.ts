import { create } from "zustand";
import { backend, errorMessage } from "../lib/backend";
import type { BeatStructure, TrackId } from "../lib/types";
import type { SceneBars } from "../lib/visualizer/sceneMotion";
import { replaceTrack } from "./library";
import { ensureMusicMap } from "./musicMaps";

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
  analyzing: ReadonlySet<TrackId>;
  errors: ReadonlyMap<TrackId, string>;
}

const initialState: VisualizerState = {
  scene: "nebula",
  sceneBars: 8,
  fullscreen: false,
  structures: new Map(),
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
    // Beat analysis may have saved a fused BPM or review flag to the library.
    if (
      result.grid_review !== null ||
      result.model_used.includes("+apple_music_understanding")
    ) {
      void backend
        .getTrack(trackId)
        .then(replaceTrack)
        .catch(() => {
          // Library refresh is best-effort; the Visualizer already has the grid.
        });
    }
    // Beat analysis stored the map, so this read is quick.
    await ensureMusicMap(trackId);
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
