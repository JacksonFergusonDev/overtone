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
import { undoLatest } from "../store/toasts";
import {
  openModal,
  toggleInspector,
  useUi,
  type Modal,
  type TableKey,
} from "../store/ui";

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

/**
 * Space belongs to a button you reached with Tab, and to playback otherwise. A
 * button that was only clicked doesn't match, so Space still plays after it.
 */
function spaceBelongsToButton(): boolean {
  return Boolean(
    document.activeElement?.matches(
      "button:focus-visible, a:focus-visible, summary:focus-visible",
    ),
  );
}

const global = { scopes: "global", preventDefault: true } as const;

/** Opens a table with the keyboard already in it, ready for the arrow keys. */
function openTable(key: TableKey): void {
  goTo(key);
  // The first visit mounts the table, so wait until it is there.
  requestAnimationFrame(() =>
    document
      .querySelector<HTMLElement>(`[role=grid][data-table="${key}"]`)
      ?.focus({ preventScroll: true }),
  );
}

/** App-wide shortcuts. They never fire while you type in a field. */
export function useGlobalHotkeys(): void {
  useHotkeys(
    "space",
    () => {
      if (useUi.getState().view === "double") toggleDoublePlay();
      else togglePlay();
    },
    { ...global, ignoreEventWhen: spaceBelongsToButton },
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
  useHotkeys("mod+z", () => undoLatest(), global);
  useHotkeys("shift+slash", () => openModal("shortcuts"), global);
  useHotkeys("mod+1", () => openTable("library"), global);
  useHotkeys("mod+2", () => openTable("review"), global);
  useHotkeys("mod+3", () => goTo("sync"), {
    ...global,
    // DJ software sync is desktop-only.
    enabled: !isAndroid(),
  });
  useHotkeys("mod+4", () => goTo("settings"), global);
  useHotkeys("mod+5", () => goTo("double"), global);
  useHotkeys("mod+6", () => goTo("sets"), global);
  useHotkeys("mod+7", () => goTo("check"), global);
  useHotkeys("mod+8", () => goTo("duplicates"), global);
  useHotkeys("mod+9", () => goTo("visualizer"), global);
}
