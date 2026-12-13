import type { PagePace } from "../../bindings/PagePace";

/**
 * Tells Rust how long each frame took and hears how much to draw. The policy
 * is `crates/visualizer/src/pace.rs`, shared with the native visualizers.
 */
export type AskPace = (
  visualizer: string,
  frames: number[],
  disturbed: boolean,
) => Promise<PagePace>;

/** Seconds of frames to send at once. */
const REPORT_SEC = 0.5;

const FULL: PagePace = { pixels: 1, every: 1 };

/** Remembers how much of each scene to draw, since some cost far more. */
export class ScenePaces {
  private readonly paces = new Map<string, PagePace>();
  private scene = "";
  private frames: number[] = [];
  private time = 0;
  private turn = 0;

  constructor(private readonly ask: AskPace) {}

  get current(): PagePace {
    return this.paces.get(this.scene) ?? FULL;
  }

  /** Turns to `scene`. Its first frames don't count: they may be slow. */
  start(scene: string): void {
    this.scene = scene;
    this.frames = [];
    this.send(true);
  }

  /** Records the seconds between the last two frames. */
  observe(seconds: number): void {
    this.frames.push(seconds);
    this.time += seconds;
    if (this.time >= REPORT_SEC) this.send(false);
  }

  /** Call once for each animation frame. True when it should be left out. */
  skips(): boolean {
    this.turn = (this.turn + 1) % this.current.every;
    return this.turn !== 0;
  }

  private send(disturbed: boolean): void {
    const { scene, frames } = this;
    this.frames = [];
    this.time = 0;
    this.ask(scene, frames, disturbed)
      .then((pace) => this.paces.set(scene, pace))
      .catch(() => {
        // Keep drawing the same as before.
      });
  }
}
