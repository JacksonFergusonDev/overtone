import * as THREE from "three";
import type { FractalStyle } from "../../store/visualizer";
import type { LiveBeatState, ParsedVisualizerFrame } from "./frame";
import { createJuliaFractalScene } from "./juliaFractal";
import { createKaliFractalScene } from "./kaliFractal";
import { createKishimisuFractalScene } from "./kishimisuFractal";
import type { SceneContext, VisualizerSceneModule } from "./scene";

export interface FractalSceneModule extends VisualizerSceneModule {
  setStyle(style: FractalStyle): void;
}

/**
 * Composite 2D fractal visualizer exposing three distinct, calm, hypnotic
 * GPU fractal styles: Inigo Quilez Distance-Estimated Julia, Kishimisu
 * Recursive Neon Folding, and Kali 2D Orbital Filaments.
 */
export function createFractalScene(ctx: SceneContext): FractalSceneModule {
  const group = new THREE.Group();
  const styles: Record<FractalStyle, VisualizerSceneModule> = {
    julia: createJuliaFractalScene(ctx),
    kishimisu: createKishimisuFractalScene(ctx),
    kali: createKaliFractalScene(ctx),
  };

  group.add(styles.julia.group, styles.kishimisu.group, styles.kali.group);

  let activeStyle: FractalStyle = "kishimisu";

  function applyVisibility(): void {
    styles.julia.group.visible = activeStyle === "julia";
    styles.kishimisu.group.visible = activeStyle === "kishimisu";
    styles.kali.group.visible = activeStyle === "kali";
  }

  applyVisibility();

  return {
    group,
    setStyle(style: FractalStyle): void {
      activeStyle = style;
      applyVisibility();
    },
    update(
      dt: number,
      elapsed: number,
      intensity: number,
      frame: ParsedVisualizerFrame,
      beat: LiveBeatState,
      sceneCtx: SceneContext,
    ): void {
      styles[activeStyle].update(dt, elapsed, intensity, frame, beat, sceneCtx);
    },
    resize(width: number, height: number): void {
      styles.julia.resize?.(width, height);
      styles.kishimisu.resize?.(width, height);
      styles.kali.resize?.(width, height);
    },
    dispose(): void {
      styles.julia.dispose();
      styles.kishimisu.dispose();
      styles.kali.dispose();
    },
  };
}
