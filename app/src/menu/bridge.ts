/** Keeps the macOS menu bar in step with the app, and runs what it asks for. */
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useFileDialog } from "../lib/fileDialog";
import { isMac } from "../lib/platform";
import { selectedTrackIds } from "../store/actions";
import { useApple } from "../store/apple";
import { useCheck } from "../store/check";
import { useDetails } from "../store/details";
import { useDuplicates } from "../store/duplicates";
import { ensurePlayed, useHistory } from "../store/history";
import { useJobs } from "../store/jobs";
import { useLibrary } from "../store/library";
import { useMusicMaps } from "../store/musicMaps";
import { usePlayer, type PlayerState } from "../store/player";
import { useQueue } from "../store/queue";
import { useQuickDouble, type QuickDoubleStore } from "../store/quickDouble";
import { useSets } from "../store/sets";
import {
  COMMENT_TAGS,
  REKORDBOX_TAGS,
  REKORDBOX_XML,
  SERATO,
  TRAKTOR,
} from "../store/syncPlans";
import { useSyncRecovery } from "../store/syncRecovery";
import { useTheme } from "../store/theme";
import { useToasts } from "../store/toasts";
import { useUi } from "../store/ui";
import { useVisualizer } from "../store/visualizer";
import { menuItems, runCommand, type ItemState } from "./commands";
import { subscribeViewCommands } from "./registry";

/** The event with a chosen item's id. Also in `src-tauri/src/menu.rs`. */
const MENU_COMMAND = "menu-command";

/** Changes this close together are reported once. */
const SETTLE_MS = 20;

/** Whether this is the Mac app, whose menu bar runs the ⌘ shortcuts. */
export function hasMenuBar(): boolean {
  return isTauri() && isMac();
}

/** The clock moves several times a second and no item depends on it. */
function onlyClockMoved<T extends PlayerState | QuickDoubleStore>(
  state: T,
  before: T,
): boolean {
  return (Object.keys(state) as (keyof T)[]).every(
    (key) => key === "position" || state[key] === before[key],
  );
}

let sent: Promise<unknown> = Promise.resolve();

/** Sends a report once the one before it has arrived, so they stay in order. */
function send(items: Record<string, ItemState>): Promise<boolean> {
  const sending = sent.then(async () => {
    try {
      await invoke("menu_state", { items });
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

  const stores = [
    useApple,
    useCheck,
    useDetails,
    useDuplicates,
    useFileDialog,
    useHistory,
    useJobs,
    useLibrary,
    useMusicMaps,
    useQueue,
    useSets,
    useSyncRecovery,
    useTheme,
    useToasts,
    useUi,
    useVisualizer,
    SERATO.use,
    REKORDBOX_XML.use,
    REKORDBOX_TAGS.use,
    TRAKTOR.use,
    COMMENT_TAGS.use,
  ];
  const stops = stores.map((store) => store.subscribe(changed));
  stops.push(
    usePlayer.subscribe((state, before) => {
      if (!onlyClockMoved(state, before)) changed();
    }),
    useQuickDouble.subscribe((state, before) => {
      if (!onlyClockMoved(state, before)) changed();
    }),
  );
  stops.push(subscribeViewCommands(changed));

  // Show Play History needs to know which tracks have one. Reading that takes
  // a moment in a long history, so wait until a track is selected.
  let askedPlayed = false;
  stops.push(
    useUi.subscribe(() => {
      if (askedPlayed || selectedTrackIds().length === 0) return;
      askedPlayed = true;
      void ensurePlayed();
    }),
  );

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
