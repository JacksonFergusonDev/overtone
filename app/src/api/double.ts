import { invoke } from "@tauri-apps/api/core";
import type { DeckMove } from "../bindings/DeckMove";
import type { DoubleLiveControls } from "../bindings/DoubleLiveControls";
import type { DoublePlaybackState } from "../bindings/DoublePlaybackState";
import type { DoublePrepareRequest } from "../bindings/DoublePrepareRequest";
import type { DoubleSessionSnapshot } from "../bindings/DoubleSessionSnapshot";

export const doubleCommands = {
  /** Prepares, aligns, time-stretches, and loads a Quick Double pair. */
  doublePrepare: (request: DoublePrepareRequest) =>
    invoke<DoubleSessionSnapshot>("double_prepare", { request }),
  /** Updates Quick Double's live EQ/bass-owner/solo/nudge/bar-offset controls atomically. */
  doubleSetControls: (controls: DoubleLiveControls) =>
    invoke<DoublePlaybackState>("double_set_controls", { controls }),
  /**
   * The moves `controls` make on a loaded pair's timeline, for the deck view's
   * captions and stepping.
   */
  deckMoves: (
    controls: DoubleLiveControls,
    barSec: number,
    preRollBars: number,
    postDropBars: number,
  ) =>
    invoke<DeckMove[]>("deck_moves", {
      controls,
      barSec,
      preRollBars,
      postDropBars,
    }),
  doublePlay: () => invoke<DoublePlaybackState>("double_play"),
  doublePause: () => invoke<DoublePlaybackState>("double_pause"),
  doubleSeek: (seconds: number) =>
    invoke<DoublePlaybackState>("double_seek", { seconds }),
  doubleStop: () => invoke<DoublePlaybackState>("double_stop"),
  doubleState: () => invoke<DoublePlaybackState>("double_state"),
};
