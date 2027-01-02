import {
  cycleTransitionPreset,
  flipBassOwner,
  jumpDoublePreRoll,
  nudgeDeckB,
  shiftDeckBBars,
  stepMove,
  swapDoubleDecks,
  toggleCaptions,
  toggleCaptionsWhy,
  toggleDeckSolo,
  toggleHoldAtMoves,
  toggleLoopMove,
  toggleStretchMode,
  toggleDeck,
  toggleTune,
  toggleVocalDucking,
  toggleWithoutCurrent,
  useQuickDouble,
} from "../../store/quickDouble";
import { useUi } from "../../store/ui";
import {
  ignorePositionTicks,
  showing,
  type Command,
  type MenuDomain,
} from "./types";

const double = () => useQuickDouble.getState();

/** A control of the pair in Quick Double, while it's showing. */
const onDouble = (run: () => void, checked?: () => boolean): Command => ({
  run,
  enabled: () => showing("double") && double().plan !== null,
  checked,
});

/** A command of the deck view, while it's open. */
const onDeck = (run: () => void, checked?: () => boolean): Command => ({
  run,
  enabled: () =>
    showing("double") && double().plan !== null && double().deckOpen,
  checked,
});

export const doubleDomain: MenuDomain = {
  stores: [useUi, ignorePositionTicks(useQuickDouble)],
  commands: {
    "double.solo.a": onDouble(
      () => toggleDeckSolo("a"),
      () => double().solo === "a",
    ),
    "double.solo.b": onDouble(
      () => toggleDeckSolo("b"),
      () => double().solo === "b",
    ),
    "double.bass": onDouble(flipBassOwner),
    "double.swap": {
      run: swapDoubleDecks,
      enabled: () =>
        showing("double") && double().plan !== null && !double().loading,
    },
    "double.transition": onDouble(cycleTransitionPreset),
    "double.ducking": onDouble(
      toggleVocalDucking,
      () => double().transition.vocal_ducking,
    ),
    "double.masterTempo": onDouble(
      toggleStretchMode,
      () => double().stretchMode === "master_tempo",
    ),
    "double.tune": onDouble(toggleTune, () => double().tuneOpen),
    "double.deck": onDouble(toggleDeck, () => double().deckOpen),
    "double.previousMove": onDeck(() => stepMove(-1)),
    "double.nextMove": onDeck(() => stepMove(1)),
    "double.loopMove": onDeck(toggleLoopMove, () => double().loopStop !== null),
    "double.holdMoves": onDeck(toggleHoldAtMoves, () => double().holdAtMoves),
    "double.without": onDeck(
      toggleWithoutCurrent,
      () => double().without !== null,
    ),
    "double.captions": onDeck(toggleCaptions, () => double().captionsOn),
    "double.captionsWhy": onDeck(toggleCaptionsWhy, () => double().captionsWhy),
    "double.drop": onDouble(() => jumpDoublePreRoll(0)),
    "double.before8": onDouble(() => jumpDoublePreRoll(8)),
    "double.before16": onDouble(() => jumpDoublePreRoll(16)),
    "double.barEarlier": onDouble(() => shiftDeckBBars(-1)),
    "double.barLater": onDouble(() => shiftDeckBBars(1)),
    "double.nudgeEarlier": onDouble(() => nudgeDeckB(-5)),
    "double.nudgeLater": onDouble(() => nudgeDeckB(5)),
  },
};
