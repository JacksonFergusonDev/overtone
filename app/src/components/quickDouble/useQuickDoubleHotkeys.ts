import { useHotkeys } from "react-hotkeys-hook";
import { focusSearch } from "../../store/actions";
import {
  cycleTransitionPreset,
  flipBassOwner,
  jumpDoublePreRoll,
  nudgeDeckB,
  shiftDeckBBars,
  toggleDeck,
  toggleDeckSolo,
  toggleStretchMode,
  toggleTune,
} from "../../store/quickDouble";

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
