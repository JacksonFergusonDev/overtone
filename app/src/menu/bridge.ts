/** Keeps the macOS menu bar in step with the app, and runs what it asks for. */
import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { backend } from "../lib/backend";
import { isMac } from "../lib/platform";
import {
  menuItems,
  runCommand,
  subscribeMenuDependencies,
  type ItemState,
} from "./commands";
import { subscribeViewCommands } from "./registry";

/** The event with a chosen item's id. Also in `src-tauri/src/menu.rs`. */
const MENU_COMMAND = "menu-command";

/** Changes this close together are reported once. */
const SETTLE_MS = 20;

/** Whether this is the Mac app, whose menu bar runs the ⌘ shortcuts. */
export function hasMenuBar(): boolean {
  return isTauri() && isMac();
}

let sent: Promise<unknown> = Promise.resolve();

/** Sends a report once the one before it has arrived, so they stay in order. */
function send(items: Record<string, ItemState>): Promise<boolean> {
  const sending = sent.then(async () => {
    try {
      await backend.menuState(items);
      return true;
    } catch (error) {
      console.warn("Couldn't update the menu bar", error);
      return false;
    }
  });
  sent = sending;
  return sending;
}

/** Connects the page to the menu bar until the returned function is called. */
export function connectMenuBar(): () => void {
  let connected = true;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let reporting = false;
  /** The last report the menu took, to leave out those that change nothing. */
  let shown = "";

  const report = async () => {
    if (reporting) return;
    reporting = true;
    // Whatever changed while a report was on its way goes into the next one.
    while (connected) {
      const items = menuItems();
      const next = JSON.stringify(items);
      if (next === shown || !(await send(items))) break;
      shown = next;
    }
    reporting = false;
  };

  const changed = () => {
    timer ??= setTimeout(() => {
      timer = undefined;
      void report();
    }, SETTLE_MS);
  };

  const stops = [
    subscribeMenuDependencies(changed),
    subscribeViewCommands(changed),
  ];

  // Listen first: an item is off until its first report, so none can be
  // chosen before the page hears it.
  const listening = listen<string>(MENU_COMMAND, ({ payload }) => {
    if (connected) runCommand(payload);
  });
  listening.then(changed, (error: unknown) =>
    console.warn("Couldn't listen to the menu bar", error),
  );

  return () => {
    connected = false;
    clearTimeout(timer);
    for (const stop of stops) stop();
    void listening.then((stop) => stop()).catch(() => undefined);
    void send({});
  };
}
