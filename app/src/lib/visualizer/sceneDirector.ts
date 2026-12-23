import type {
  VisualizerScene,
  VisualizerSelection,
} from "../../store/visualizer";
import {
  BarCadence,
  SceneShuffle,
  type SceneBars,
  type SceneClock,
} from "./sceneMotion";

/**
 * Picks which visualizer shows and when its look changes, from the track's
 * bars and sections. Rust draws every visualizer (`crates/visualizer`).
 */
export class SceneDirector {
  private readonly cadence = new BarCadence();
  private readonly shuffle: SceneShuffle<VisualizerScene>;
  private selection: VisualizerSelection;
  private bars: SceneBars = 8;
  private scene: VisualizerScene;
  private chosenByShuffle = false;

  /** Shuffle goes through `scenes`, skipping any that `usable` rejects. */
  constructor(
    scenes: readonly VisualizerScene[],
    private readonly usable: (scene: VisualizerScene) => boolean = () => true,
  ) {
    this.scene = scenes[0];
    this.selection = this.scene;
    this.shuffle = new SceneShuffle(scenes);
  }

  /** The visualizer to show, which Shuffle picks for itself. */
  get currentScene(): VisualizerScene {
    return this.scene;
  }

  /**
   * Whether Shuffle picked the visualizer on screen by itself, so that the
   * change to it can wait for a downbeat. Clicking one, or choosing Shuffle
   * yourself, does not count.
   */
  get shuffled(): boolean {
    return this.chosenByShuffle;
  }

  setScene(selection: VisualizerSelection): void {
    if (this.selection === selection) return;
    this.selection = selection;
    this.chosenByShuffle = false;
    this.cadence.reset();
    if (selection === "shuffle") this.shuffle.reset();
    this.scene = selection === "shuffle" ? this.nextShuffled() : selection;
  }

  setSceneBars(bars: SceneBars): void {
    if (this.bars === bars) return;
    this.bars = bars;
    this.cadence.reset();
  }

  /**
   * Follows the track to `clock`. True when a new phrase or section has
   * started, so the look is due to change; Shuffle changes visualizer too.
   */
  advance(clock: SceneClock | null): boolean {
    const due = this.cadence.advance(clock, this.bars);
    if (due && this.selection === "shuffle") {
      this.scene = this.nextShuffled();
      this.chosenByShuffle = true;
    }
    return due;
  }

  private nextShuffled(): VisualizerScene {
    return this.shuffle.next(this.scene, this.usable);
  }
}
