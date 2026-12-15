import type { StageArea } from "../../bindings/StageArea";
import type { BeatStructure } from "../types";

/** Where `element` is in the page. */
export function areaOf(element: Element): StageArea {
  const { x, y, width, height } = element.getBoundingClientRect();
  return { x, y, width, height, page_height: window.innerHeight };
}

/**
 * Runs `then` once the page has painted what it's drawing now. It waits while
 * the window is hidden, and the native picture costs nothing then either.
 */
function afterPaint(then: () => void): void {
  requestAnimationFrame(() => requestAnimationFrame(then));
}

/** The backend calls that place and steer the natively drawn visualizers. */
export interface NativeStageBackend {
  nativeVisualizers(): Promise<string[]>;
  showNativeVisualizer(visualizer: string, area: StageArea): Promise<void>;
  prepareNativeVisualizer(visualizer: string): Promise<void>;
  moveNativeVisualizer(area: StageArea): Promise<void>;
  hideNativeVisualizer(): Promise<void>;
  nextNativeLook(): Promise<void>;
  setNativeBeats(beats: BeatStructure | null): Promise<void>;
}

/**
 * Shows visualizers that Rust draws in a view behind the page. The page has
 * to be transparent there, so `onShown` says when a picture is up and the
 * page can step out of its way.
 */
export class NativeStage {
  private readonly available = new Set<string>();
  private wanted: string | null = null;
  private shown: string | null = null;
  private area: StageArea | null = null;
  private beats: BeatStructure | null = null;

  constructor(
    private readonly backend: NativeStageBackend,
    private readonly onShown: (shown: boolean) => void,
    private readonly painted: (then: () => void) => void = afterPaint,
  ) {}

  /** Asks what this system can draw natively. */
  async open(): Promise<void> {
    try {
      // A reloaded page may have left a visualizer running behind it.
      await this.backend.hideNativeVisualizer();
      for (const name of await this.backend.nativeVisualizers()) {
        this.available.add(name);
      }
      for (const name of this.available) {
        await this.backend.prepareNativeVisualizer(name);
      }
    } catch {
      // The page draws everything itself.
    }
  }

  /** Whether Rust draws `visualizer`, rather than the page. */
  draws(visualizer: string): boolean {
    return this.available.has(visualizer);
  }

  get visible(): boolean {
    return this.shown !== null;
  }

  /** Shows `visualizer`, or nothing. Cheap to call every frame. */
  want(visualizer: string | null): void {
    const next =
      visualizer !== null && this.area !== null && this.draws(visualizer)
        ? visualizer
        : null;
    if (next === this.wanted) return;
    this.wanted = next;
    if (next === null) {
      this.setShown(null);
      // The page may spend a while building its own scene. Keep the old
      // picture up behind it until then, rather than an empty window.
      this.painted(() => {
        if (this.wanted === null) this.hide();
      });
    } else {
      void this.show(next);
    }
  }

  /** Where the visualizer goes in the page. */
  place(area: StageArea): void {
    const was = this.area;
    if (
      area.width <= 0 ||
      area.height <= 0 ||
      (was?.x === area.x &&
        was.y === area.y &&
        was.width === area.width &&
        was.height === area.height &&
        was.page_height === area.page_height)
    ) {
      return;
    }
    this.area = area;
    if (this.wanted !== null) {
      void this.backend.moveNativeVisualizer(area).catch(() => undefined);
    }
  }

  setBeats(beats: BeatStructure | null): void {
    if (beats === this.beats) return;
    this.beats = beats;
    if (this.wanted !== null) this.sendBeats();
  }

  nextLook(): void {
    if (this.shown !== null) {
      void this.backend.nextNativeLook().catch(() => undefined);
    }
  }

  close(): void {
    this.want(null);
    this.hide();
  }

  private async show(visualizer: string): Promise<void> {
    if (this.area === null) return;
    try {
      await this.backend.showNativeVisualizer(visualizer, this.area);
    } catch {
      // Let the page draw it from now on.
      this.available.delete(visualizer);
      if (this.wanted === visualizer) {
        this.wanted = null;
        this.setShown(null);
      }
      return;
    }
    if (this.wanted === visualizer) {
      this.sendBeats();
      this.setShown(visualizer);
    } else if (this.wanted === null) {
      // Hidden again while it started, perhaps before it heard so.
      this.hide();
    }
  }

  private hide(): void {
    void this.backend.hideNativeVisualizer().catch(() => undefined);
  }

  private sendBeats(): void {
    void this.backend.setNativeBeats(this.beats).catch(() => undefined);
  }

  private setShown(visualizer: string | null): void {
    if (this.shown === visualizer) return;
    this.shown = visualizer;
    this.onShown(visualizer !== null);
  }
}
