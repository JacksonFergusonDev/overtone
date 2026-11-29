import { create } from "zustand";
import { backend, errorMessage } from "../lib/backend";
import type { BeatStructure, TrackId } from "../lib/types";

export type VisualizerScene =
  | "nebula"
  | "terrain"
  | "tunnel"
  | "fractal"
  | "attractor"
  | "blackHole"
  | "pulsar";

export type FractalStyle = "julia" | "kishimisu" | "kali";

export interface VisualizerState {
  scene: VisualizerScene;
  fractalStyle: FractalStyle;
  structures: ReadonlyMap<TrackId, BeatStructure>;
  analyzing: ReadonlySet<TrackId>;
  errors: ReadonlyMap<TrackId, string>;
}

const initialState: VisualizerState = {
  scene: "nebula",
  fractalStyle: "kishimisu",
  structures: new Map(),
  analyzing: new Set(),
  errors: new Map(),
};

export const useVisualizer = create<VisualizerState>(() => initialState);

export function resetVisualizer(): void {
  useVisualizer.setState(initialState, true);
}

export function setVisualizerScene(scene: VisualizerScene): void {
  useVisualizer.setState({ scene });
}

export function setFractalStyle(fractalStyle: FractalStyle): void {
  useVisualizer.setState({ fractalStyle });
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
