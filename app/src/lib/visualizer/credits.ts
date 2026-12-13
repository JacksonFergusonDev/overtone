import type { VisualizerScene } from "../../store/visualizer";

/** Whose work a visualizer builds on. */
export interface VisualizerCredit {
  /** The visualizer's name in Overtone. */
  label: string;
  author: string;
  /** What it takes from them, read before "by" and the author. */
  work: string;
  /** Each address also has to be allowed in `capabilities/default.json`. */
  url: string;
}

export const VISUALIZER_CREDITS: Partial<
  Record<VisualizerScene, VisualizerCredit>
> = {
  fractal: {
    label: "Fractal",
    author: "Kishimisu",
    work: "Inspired by the shader art",
    url: "https://www.shadertoy.com/user/kishimisu",
  },
  cathedral: {
    label: "Cathedral",
    author: "Martin",
    work: "Ported from the MilkDrop preset Underwater Cathedral",
    url: "https://github.com/projectM-visualizer/presets-cream-of-the-crop/blob/master/Geometric/Cathedral/Martin%20-%20underwater%20cathedral.milk",
  },
};
