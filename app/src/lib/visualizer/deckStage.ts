import type { DeckLayout } from "../../bindings/DeckLayout";
import type { DeckStageColors } from "../../bindings/DeckStageColors";
import type { StageArea } from "../../bindings/StageArea";
import { afterPaint } from "./nativeStage";

/** The backend calls that place the natively drawn deck view. */
export interface DeckStageBackend {
  deckLayout(
    width: number,
    height: number,
    captions: boolean,
  ): Promise<DeckLayout>;
  showDeck(
    area: StageArea,
    colors: DeckStageColors,
    reducedMotion: boolean,
    captions: boolean,
  ): Promise<void>;
  moveDeck(area: StageArea): Promise<void>;
  hideDeck(): Promise<void>;
}

const same = (a: StageArea, b: StageArea) =>
  a.x === b.x &&
  a.y === b.y &&
  a.width === b.width &&
  a.height === b.height &&
  a.page_height === b.page_height;

/**
 * Shows the deck view that Rust draws behind the page, as `NativeStage` does
 * for visualizers. `onShown` says when the picture is up and the page can
 * clear a window for it.
 */
export class DeckStage {
  /** Counts calls to show and hide, so only the latest show's answer counts. */
  private calls = 0;
  private wanted = false;
  private area: StageArea | null = null;
  /** The window's scale when `area` was sent: Rust draws in its pixels. */
  private scale = 0;
  /** What the last show asked for, to ask again with other captions. */
  private look: {
    colors: DeckStageColors;
    reducedMotion: boolean;
    captions: boolean;
  } | null = null;

  constructor(
    private readonly backend: DeckStageBackend,
    private readonly onShown: (shown: boolean) => void,
    private readonly painted: (then: () => void) => void = afterPaint,
  ) {}

  /** Rejects if the picture can't be drawn and is still wanted. */
  async show(
    area: StageArea,
    colors: DeckStageColors,
    reducedMotion: boolean,
    captions: boolean,
  ): Promise<void> {
    this.look = { colors, reducedMotion, captions };
    const call = ++this.calls;
    this.wanted = true;
    this.area = area;
    this.scale = window.devicePixelRatio;
    try {
      await this.backend.showDeck(area, colors, reducedMotion, captions);
    } catch (err) {
      if (call !== this.calls) return;
      this.hide();
      throw err;
    }
    if (call === this.calls) this.onShown(true);
  }

  /**
   * Draws with or without room for captions from now on, without taking the
   * picture down.
   */
  async recaption(captions: boolean): Promise<void> {
    if (!this.wanted || this.area === null || this.look === null) return;
    if (this.look.captions === captions) return;
    await this.show(
      this.area,
      this.look.colors,
      this.look.reducedMotion,
      captions,
    );
  }

  /** Follows the picture's place in the page. Cheap to call again. */
  move(area: StageArea): void {
    const scale = window.devicePixelRatio;
    if (
      !this.wanted ||
      (this.area !== null && same(this.area, area) && this.scale === scale)
    ) {
      return;
    }
    this.area = area;
    this.scale = scale;
    void this.backend.moveDeck(area).catch(() => undefined);
  }

  hide(): void {
    this.calls += 1;
    this.wanted = false;
    this.onShown(false);
    // Keep the picture up until the page has painted over it, rather than
    // show an empty window.
    this.painted(() => {
      if (!this.wanted) {
        void this.backend.hideDeck().catch(() => undefined);
      }
    });
  }
}
