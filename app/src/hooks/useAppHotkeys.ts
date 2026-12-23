import { useEffect } from "react";
import { useHotkeys, useHotkeysContext } from "react-hotkeys-hook";
import { isAndroid } from "../lib/platform";
import { digitFraction } from "../lib/waveform";
import {
  auditionQuickDouble,
  goTo,
  inspectFocusedOrPlaying,
  openPalette,
  queueSelection,
} from "../store/actions";
import {
  jumpTo,
  seekBy,
  seekFraction,
  skip,
  togglePlay,
} from "../store/player";
import {
  seekDoubleBy,
  stepCandidateB,
  toggleDoublePlay,
} from "../store/quickDouble";
import { openModal, toggleInspector, useUi, type Modal } from "../store/ui";

/** Scopes active when no modal is open. */
export const BASE_SCOPES = ["global", "table", "inspector"];

const MODAL_SCOPES: Record<Exclude<Modal, null>, string> = {
  palette: "palette",
  shortcuts: "modal",
  confirm: "modal",
  scanner: "modal",
};

/** Turns off the app's shortcuts while a modal (palette, dialog) is open. */
export function useModalScopes(): void {
  const modal = useUi((s) => s.modal);
  const { enableScope, disableScope } = useHotkeysContext();
  useEffect(() => {
    if (modal === null) {
      BASE_SCOPES.forEach(enableScope);
      return;
    }
    BASE_SCOPES.forEach(disableScope);
    enableScope(MODAL_SCOPES[modal]);
    return () => disableScope(MODAL_SCOPES[modal]);
  }, [modal, enableScope, disableScope]);
}

const global = { scopes: "global", preventDefault: true } as const;

/** App-wide shortcuts. They never fire while you type in a field. */
export function useGlobalHotkeys(): void {
  useHotkeys(
    "space",
    () => {
      if (useUi.getState().view === "double") toggleDoublePlay();
      else togglePlay();
    },
    global,
  );
  useHotkeys(
    "j",
    () => {
      if (useUi.getState().view === "double") stepCandidateB(1);
      else skip(1);
    },
    global,
  );
  useHotkeys(
    "k",
    () => {
      if (useUi.getState().view === "double") stepCandidateB(-1);
      else skip(-1);
    },
    global,
  );
  useHotkeys(
    ["left", "shift+left"],
    (event) => {
      const delta = event.shiftKey ? -15 : -5;
      if (useUi.getState().view === "double") seekDoubleBy(delta);
      else seekBy(event.shiftKey ? -30 : -5);
    },
    global,
  );
  useHotkeys(
    ["right", "shift+right"],
    (event) => {
      const delta = event.shiftKey ? 15 : 5;
      if (useUi.getState().view === "double") seekDoubleBy(delta);
      else seekBy(event.shiftKey ? 30 : 5);
    },
    global,
  );
  // With a track map: Option jumps by phrase, Option-Shift by section.
  useHotkeys(
    ["alt+left", "alt+shift+left"],
    (event) => {
      if (useUi.getState().view === "double") return;
      jumpTo(event.shiftKey ? "section" : "phrase", -1);
    },
    global,
  );
  useHotkeys(
    ["alt+right", "alt+shift+right"],
    (event) => {
      if (useUi.getState().view === "double") return;
      jumpTo(event.shiftKey ? "section" : "phrase", 1);
    },
    global,
  );
  useHotkeys(
    ["1", "2", "3", "4", "5", "6", "7", "8", "9"],
    (event) => {
      if (useUi.getState().view === "double") return;
      const fraction = digitFraction(event.code.replace("Digit", ""));
      if (fraction !== null) seekFraction(fraction);
    },
    global,
  );
  useHotkeys(
    "d",
    () => {
      if (useUi.getState().view === "double") return;
      auditionQuickDouble();
    },
    global,
  );
  useHotkeys(
    "t",
    () => {
      if (useUi.getState().view === "double") return;
      openPalette();
    },
    global,
  );
  useHotkeys(
    ["q", "shift+q"],
    (event) => {
      if (useUi.getState().view === "double") return;
      queueSelection(event.shiftKey ? "next" : "last");
    },
    global,
  );
  // Cmd+K also works from the search field.
  useHotkeys("mod+k", () => openPalette(), {
    ...global,
    enableOnFormTags: true,
  });
  useHotkeys("i", () => toggleInspector(), global);
  useHotkeys("shift+i", () => inspectFocusedOrPlaying(), global);
  useHotkeys("shift+slash", () => openModal("shortcuts"), global);
  useHotkeys("mod+1", () => goTo("library"), global);
  useHotkeys("mod+2", () => goTo("review"), global);
  useHotkeys("mod+3", () => goTo("sync"), {
    ...global,
    // DJ software sync is desktop-only.
    enabled: !isAndroid(),
  });
  useHotkeys("mod+4", () => goTo("settings"), global);
  useHotkeys("mod+5", () => goTo("double"), global);
}
