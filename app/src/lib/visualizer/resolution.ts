/**
 * Lowers a scene's render resolution when frames arrive too slowly and raises
 * it again once there is headroom. Each scene keeps its own level, because a
 * full-screen ray-marched shader costs far more than a point cloud.
 */

/** Fractions of the full pixel ratio to try, sharpest first. */
export const RESOLUTION_STEPS = [1, 0.85, 0.7, 0.5] as const;

/** Frames should arrive at least this often (60 fps). */
const TARGET_FRAME_SEC = 1 / 60;
/** Step down when frames average slower than this over a window (~46 fps). */
const SLOW_FRAME_SEC = TARGET_FRAME_SEC * 1.3;
/** Try a sharper step only when frames average faster than this (~55 fps). */
const FAST_FRAME_SEC = TARGET_FRAME_SEC * 1.1;
/** Seconds of frames averaged before deciding to step down. */
const DOWN_WINDOW_SEC = 1;
/** Seconds of good frames before trying a sharper step, doubled after each failed try. */
const UP_WAIT_SEC = 10;
const MAX_UP_WAIT_SEC = 160;
/** Gaps longer than this are stalls (a hidden window, a first shader build), not load. */
const STALL_SEC = 0.25;

export class ResolutionGovernor {
  /** Index into `RESOLUTION_STEPS`. */
  level = 0;
  private windowTime = 0;
  private windowFrames = 0;
  private goodTime = 0;
  private upWait = UP_WAIT_SEC;
  /** The level just left by stepping up, to tell when a sharper step failed. */
  private triedFrom: number | null = null;

  get scale(): number {
    return RESOLUTION_STEPS[this.level];
  }

  /**
   * Records one frame interval. Returns true when the level changed and the
   * renderer should resize.
   */
  observe(frameSec: number): boolean {
    if (!(frameSec > 0) || frameSec > STALL_SEC) {
      this.windowTime = 0;
      this.windowFrames = 0;
      return false;
    }
    this.windowTime += frameSec;
    this.windowFrames += 1;
    if (this.windowTime < DOWN_WINDOW_SEC) return false;

    const average = this.windowTime / this.windowFrames;
    const windowSec = this.windowTime;
    this.windowTime = 0;
    this.windowFrames = 0;

    if (average > SLOW_FRAME_SEC) {
      this.goodTime = 0;
      if (this.triedFrom !== null) {
        // The sharper step couldn't hold: go back and wait longer next time.
        this.level = this.triedFrom;
        this.triedFrom = null;
        this.upWait = Math.min(MAX_UP_WAIT_SEC, this.upWait * 2);
        return true;
      }
      if (this.level < RESOLUTION_STEPS.length - 1) {
        this.level += 1;
        return true;
      }
      return false;
    }

    if (average < FAST_FRAME_SEC) {
      this.goodTime += windowSec;
    } else {
      this.goodTime = 0;
    }
    // A sharper step that has held for a full wait is the new normal.
    if (this.triedFrom !== null && this.goodTime >= this.upWait) {
      this.triedFrom = null;
    }
    if (
      this.triedFrom === null &&
      this.level > 0 &&
      this.goodTime >= this.upWait
    ) {
      this.triedFrom = this.level;
      this.level -= 1;
      this.goodTime = 0;
      return true;
    }
    return false;
  }

  /** Forget the current window, for example after switching scenes. */
  restartWindow(): void {
    this.windowTime = 0;
    this.windowFrames = 0;
    this.goodTime = 0;
  }
}
