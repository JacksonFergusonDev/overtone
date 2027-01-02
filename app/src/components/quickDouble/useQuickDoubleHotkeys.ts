import { useHotkeys } from "react-hotkeys-hook";
import { focusSearch } from "../../store/actions";
import {
  cycleTransitionPreset,
  flipBassOwner,
  jumpDoublePreRoll,
  nudgeDeckB,
  shiftDeckBBars,
  stepMove,
  toggleCaptions,
  toggleDeck,
  toggleDeckSolo,
  toggleHoldAtMoves,
  toggleLoopMove,
  toggleStretchMode,
  toggleTune,
  toggleWithoutCurrent,
  useQuickDouble,
} from "../../store/quickDouble";

/** Runs `toggle` only while the deck view is open to show what it did. */
function onDeck(toggle: () => void) {
  if (useQuickDouble.getState().deckOpen) toggle();
}

export function useQuickDoubleHotkeys(active: boolean): void {
  const scoped = {
    scopes: "global",
    enabled: active,
    preventDefault: true,
  } as const;

  useHotkeys("a", () => toggleDeckSolo("a"), scoped);
  useHotkeys("b", () => toggleDeckSolo("b"), scoped);
  useHotkeys("x", () => flipBassOwner(), scoped);
  useHotkeys("e", () => cycleTransitionPreset(), scoped);
  useHotkeys("t", toggleTune, scoped);
  useHotkeys("v", toggleDeck, scoped);
  useHotkeys("m", toggleStretchMode, scoped);
  // For the deck view; without it, stepping and looping do nothing.
  useHotkeys("p", () => stepMove(-1), scoped);
  useHotkeys("n", () => stepMove(1), scoped);
  useHotkeys("l", toggleLoopMove, scoped);
  useHotkeys("w", toggleWithoutCurrent, scoped);
  useHotkeys("h", () => onDeck(toggleHoldAtMoves), scoped);
  useHotkeys("c", () => onDeck(toggleCaptions), scoped);
  useHotkeys(
    ["r", "shift+r"],
    (event) => jumpDoublePreRoll(event.shiftKey ? 16 : 8),
    scoped,
  );
  useHotkeys("0", () => jumpDoublePreRoll(0), scoped);
  useHotkeys(
    [",", "<", "shift+,"],
    (event) => nudgeDeckB(event.shiftKey || event.key === "<" ? -1 : -5),
    { ...scoped, useKey: true, delimiter: "|" },
  );
  useHotkeys(
    [".", ">", "shift+."],
    (event) => nudgeDeckB(event.shiftKey || event.key === ">" ? 1 : 5),
    { ...scoped, useKey: true, delimiter: "|" },
  );
  useHotkeys(
    ["[", "{", "shift+["],
    (event) => shiftDeckBBars(event.shiftKey || event.key === "{" ? -4 : -1),
    { ...scoped, useKey: true, delimiter: "|" },
  );
  useHotkeys(
    ["]", "}", "shift+]"],
    (event) => shiftDeckBBars(event.shiftKey || event.key === "}" ? 4 : 1),
    { ...scoped, useKey: true, delimiter: "|" },
  );
  useHotkeys("slash", focusSearch, scoped);
}
