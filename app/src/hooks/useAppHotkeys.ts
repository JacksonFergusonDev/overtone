import { useEffect } from "react";
import { useHotkeys, useHotkeysContext } from "react-hotkeys-hook";
import { digitFraction } from "../lib/waveform";
import { isTauri } from "@tauri-apps/api/core";
import { isMac } from "../lib/platform";
import { hasMenuBar } from "../menu/bridge";
import { canRun, runCommand } from "../menu/commands";
import { hotkeyOf, MENU_COMMANDS } from "../menu/spec";
import {
  auditionQuickDouble,
  goTo,
  inspectFocusedOrPlaying,
  openPalette,
  playPause,
  queueSelection,
  stepPlayback,
} from "../store/actions";
import { jumpTo, seekBy, seekFraction } from "../store/player";
import { seekDoubleBy } from "../store/quickDouble";
import { undoLatest } from "../store/toasts";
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

/** The menu bar's shortcuts, with the command each one runs. */
const COMMAND_HOTKEYS = new Map(
  MENU_COMMANDS.flatMap(({ id, key }): [string, string][] =>
    key ? [[hotkeyOf(key), id]] : [],
  ),
);
const TAG_COMMAND = "track.tag";
/** Zooming goes by the character: + and - are on other keys in each layout. */
const ZOOM_KEYS: Record<string, string> = {
  "=": "spectrogram.zoomIn",
  "+": "spectrogram.zoomIn",
  "-": "spectrogram.zoomOut",
};
const ZOOM_COMMANDS = Object.values(ZOOM_KEYS);
/** Every browser on a Mac has its own, more important, use for these. */
const MAC_BROWSER_COMMANDS = ["playback.inspect", "file.addFolder"];
const commandOf = (hotkey: string) => COMMAND_HOTKEYS.get(hotkey) ?? "";
const hotkeysWhere = (keep: (id: string) => boolean) =>
  [...COMMAND_HOTKEYS].flatMap(([hotkey, id]) => (keep(id) ? [hotkey] : []));

/**
 * The shortcuts the macOS menu bar has. There the menu runs them, and the page
 * must leave them alone so that they don't run twice, apart from one key that
 * the menu can't have. Everywhere else the page runs the same commands itself.
 */
function useCommandHotkeys(): void {
  const enabled = !hasMenuBar();
  const macBrowser = isMac() && !isTauri();
  useHotkeys(
    hotkeysWhere(
      (id) =>
        id !== TAG_COMMAND &&
        !ZOOM_COMMANDS.includes(id) &&
        !(macBrowser && MAC_BROWSER_COMMANDS.includes(id)),
    ),
    (_, { hotkey }) => runCommand(commandOf(hotkey)),
    {
      scopes: "global",
      enabled,
      // Keep the browser's own shortcut when the app has no use for the key.
      preventDefault: (_, { hotkey }) => canRun(commandOf(hotkey)),
    },
  );
  // The menu's ⌘ + answers to every key that types +, but not to ⌘ = without
  // Shift, which is the usual way to press it. The page takes that one.
  useHotkeys(
    enabled
      ? ["mod|=", "mod|+", "mod|shift|=", "mod|shift|+", "mod|-"]
      : "mod|=",
    ({ key }) => runCommand(ZOOM_KEYS[key]),
    {
      scopes: "global",
      splitKey: "|",
      useKey: true,
      enableOnFormTags: !enabled,
      preventDefault: ({ key }) => canRun(ZOOM_KEYS[key]),
    },
  );
  // Tagging also works from the search field, and says when nothing is
  // selected, like T.
  useHotkeys(
    hotkeysWhere((id) => id === TAG_COMMAND),
    () => openPalette(),
    { ...global, enabled, enableOnFormTags: true },
  );
}

/** App-wide shortcuts. They never fire while you type in a field. */
export function useGlobalHotkeys(): void {
  useHotkeys("space", playPause, {
    ...global,
    ignoreEventWhen: spaceBelongsToButton,
  });
  useHotkeys("j", () => stepPlayback(1), global);
  useHotkeys("k", () => stepPlayback(-1), global);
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
  useHotkeys("i", () => toggleInspector(), global);
  useHotkeys("shift+i", () => inspectFocusedOrPlaying(), global);
  // In a text field this is the field's own Undo.
  useHotkeys("mod+z", () => undoLatest(), global);
  useHotkeys("shift+slash", () => openModal("shortcuts"), global);
  useHotkeys("mod+4", () => goTo("settings"), global);
  useCommandHotkeys();
}
