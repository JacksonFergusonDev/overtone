import type { StageArea } from "../../bindings/StageArea";
import type { BeatStructure, MusicMap, TrackId } from "../types";

/** Where `element` is in the page. */
export function areaOf(element: Element): StageArea {
  const { x, y, width, height } = element.getBoundingClientRect();
  return { x, y, width, height, page_height: window.innerHeight };
}

/**
 * Runs `then` once the page has painted what it's drawing now. It waits while
 * the window is hidden, and the native picture costs nothing then either.
 */
export function afterPaint(then: () => void): void {
  requestAnimationFrame(() => requestAnimationFrame(then));
}

/** The backend calls that place and steer the natively drawn visualizers. */
export interface NativeStageBackend {
  nativeVisualizers(): Promise<string[]>;
  /**
   * `shuffled` says Shuffle picked it, so the change waits for a downbeat.
   * `reducedMotion` says the person asked for less motion, so the light
   * stays in place during the change.
   */
  showNativeVisualizer(
    visualizer: string,
    area: StageArea,
    shuffled?: boolean,
    reducedMotion?: boolean,
  ): Promise<void>;
  prepareNativeVisualizer(visualizer: string): Promise<void>;
  moveNativeVisualizer(area: StageArea): Promise<void>;
  hideNativeVisualizer(): Promise<void>;
  nextNativeLook(): Promise<void>;
  setNativeBeats(beats: BeatStructure | null): Promise<void>;
  setNativeTrack(trackId: TrackId | null, reload: boolean): Promise<void>;
}

/** Why nothing draws a visualizer that only Rust can draw. */
export const NO_NATIVE_STAGE = "This system has no GPU visualizers.";

/** The message from a failed backend call. */
function reasonOf(err: unknown): string {
  if (err instanceof Error) return err.message;
  if (typeof err === "string") return err;
  if (
    typeof err === "object" &&
    err !== null &&
    "message" in err &&
    typeof err.message === "string"
  ) {
    return err.message;
  }
  return "The visualizer stopped.";
}

/**
 * Shows visualizers that Rust draws in a view behind the page. The page has
 * to be transparent there, so `onShown` says when a picture is up and the
 * page can step out of its way. The page has no copy of these visualizers,
 * so `onUnavailable` says when one can't be shown, and `unavailable` why.
 */
export class NativeStage {
  private readonly available = new Set<string>();
  /** Why each visualizer that failed to start did. */
  private readonly failed = new Map<string, string>();
  private opened = false;
  /** The answer to `open`, shared by everyone who asks. */
  private opening: Promise<void> | null = null;
  /** Why asking what this system can draw failed, if it did. */
  private openFailure: string | null = null;
  private wanted: string | null = null;
  /** Counts calls to show, so that only the latest one's answer counts. */
  private shows = 0;
  private shown: string | null = null;
  private area: StageArea | null = null;
  private beats: BeatStructure | null = null;
  /** The playing track, and the page's music map for it. */
  private track: TrackId | null = null;
  private map: MusicMap | null = null;
  /** Keeps the calls to `setNativeTrack` in the order they were made. */
  private trackCalls: Promise<unknown> = Promise.resolve();

  constructor(
    private readonly backend: NativeStageBackend,
    private readonly onShown: (shown: boolean) => void,
    private readonly onUnavailable: () => void = () => undefined,
    private readonly painted: (then: () => void) => void = afterPaint,
  ) {}

  /**
   * Asks what this system can draw natively, and has Rust build `first` so
   * that it shows at once. Rust builds the others when the first one shows.
   * Asking again waits for the same answer.
   */
  open(first: string | null = null): Promise<void> {
    this.opening ??= this.load(first);
    return this.opening;
  }

  private async load(first: string | null): Promise<void> {
    try {
      // A reloaded page may have left a visualizer running behind it.
      await this.backend.hideNativeVisualizer();
      for (const name of await this.backend.nativeVisualizers()) {
        this.available.add(name);
      }
      if (first !== null && this.available.has(first)) {
        await this.backend.prepareNativeVisualizer(first);
      }
    } catch (err) {
      // Whatever it found before the failure stays available.
      this.openFailure = reasonOf(err);
    }
    this.opened = true;
    this.onUnavailable();
  }

  /** Whether Rust can draw `visualizer`. */
  draws(visualizer: string): boolean {
    return this.available.has(visualizer) && !this.failed.has(visualizer);
  }

  /**
   * Why the native `visualizer` can't be shown, or null if it can, or if it
   * is too soon to say.
   */
  unavailable(visualizer: string): string | null {
    if (!this.opened) return null;
    if (!this.available.has(visualizer)) {
      return this.openFailure ?? NO_NATIVE_STAGE;
    }
    return this.failed.get(visualizer) ?? null;
  }

  /** Tries again the visualizers that failed, the next time they are wanted. */
  retry(): void {
    if (this.openFailure !== null) {
      this.openFailure = null;
      this.opened = false;
      this.opening = null;
      this.onUnavailable();
      void this.open();
      return;
    }
    if (this.failed.size === 0) return;
    this.failed.clear();
    this.onUnavailable();
  }

  /**
   * Shows `visualizer`, or nothing. Cheap to call every frame. `shuffled` says
   * that Shuffle chose it, which makes the change wait for a downbeat.
   */
  want(visualizer: string | null, shuffled = false): void {
    const next =
      visualizer !== null && this.area !== null && this.draws(visualizer)
        ? visualizer
        : null;
    if (next === this.wanted) return;
    this.wanted = next;
    if (next === null) {
      this.setShown(null);
      // Keep the old picture up until the page has painted over it, rather
      // than show an empty window.
      this.painted(() => {
        if (this.wanted === null) this.hide();
      });
    } else {
      void this.show(next, shuffled);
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

  /**
   * The playing track and the page's music map for it, if it has one. Rust
   * reads the stored map and the track's loudness itself, so only a change
   * of track, or of the map object (a first analysis, or a map refreshed from
   * a paired Mac), makes it look again. Cheap to call every frame.
   */
  setTrack(trackId: TrackId | null, map: MusicMap | null | undefined): void {
    const next = map ?? null;
    if (trackId === this.track && next === this.map) return;
    this.track = trackId;
    this.map = next;
    if (this.wanted !== null) this.sendTrack(true);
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

  private async show(visualizer: string, shuffled: boolean): Promise<void> {
    if (this.area === null) return;
    const call = ++this.shows;
    try {
      const reduced =
        typeof window !== "undefined" &&
        typeof window.matchMedia === "function" &&
        window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      await (reduced
        ? this.backend.showNativeVisualizer(
            visualizer,
            this.area,
            shuffled,
            true,
          )
        : shuffled
          ? this.backend.showNativeVisualizer(visualizer, this.area, true)
          : this.backend.showNativeVisualizer(visualizer, this.area));
    } catch (err) {
      if (call !== this.shows) return;
      // Asking again every frame would fail again every frame.
      this.failed.set(visualizer, reasonOf(err));
      if (this.wanted === visualizer) {
        this.wanted = null;
        this.setShown(null);
      }
      this.onUnavailable();
      return;
    }
    // Rust answers a request that a later one or a hide replaced without
    // drawing it, so only the latest answer means the picture is up.
    if (call !== this.shows) return;
    if (this.wanted === visualizer) {
      this.sendBeats();
      // Rust keeps what it has, so switching between native visualizers
      // doesn't load the track again.
      this.sendTrack(false);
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

  private sendTrack(reload: boolean): void {
    const track = this.track;
    // Loading a map takes a moment, so a slow one mustn't land after the
    // next track's.
    this.trackCalls = this.trackCalls
      .then(() => this.backend.setNativeTrack(track, reload))
      .catch(() => undefined);
  }

  private setShown(visualizer: string | null): void {
    if (this.shown === visualizer) return;
    this.shown = visualizer;
    this.onShown(visualizer !== null);
  }
}
