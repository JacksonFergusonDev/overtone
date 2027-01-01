/**
 * What each command of the macOS menu bar does, and when it's available. The
 * functions are the ones the app's own buttons and keys call, and they still
 * show their previews and confirmations. Elsewhere than on the Mac, the page
 * takes its ⌘ (Ctrl) shortcuts from this table too.
 */
import { useFileDialog } from "../lib/fileDialog";
import { closeContextMenu } from "../store/contextMenu";
import { useUi } from "../store/ui";
import { doubleDomain } from "./domains/double";
import { libraryDomain } from "./domains/library";
import { navigationDomain } from "./domains/navigation";
import { playbackDomain } from "./domains/playback";
import { syncDomain } from "./domains/sync";
import { toolsDomain } from "./domains/tools";
import type { Command, MenuDomain, MenuStoreDependency } from "./domains/types";
import { VIEW_COMMAND_IDS, viewCommand, type ViewCommandId } from "./registry";
import { MENU_COMMANDS } from "./spec";

export type { Command, MenuDomain, MenuStoreDependency };

const DOMAINS: readonly MenuDomain[] = [
  navigationDomain,
  libraryDomain,
  playbackDomain,
  doubleDomain,
  syncDomain,
  toolsDomain,
];

const COMMANDS: Record<string, Command> = Object.assign(
  {},
  ...DOMAINS.map((domain) => domain.commands),
);

/**
 * Subscribes to every Zustand store that any registered menu domain (or the
 * dialog-open gate) depends on, deduplicating shared stores across domains.
 */
export function subscribeMenuDependencies(onChange: () => void): () => void {
  const seen = new Set<object>();
  const stops: (() => void)[] = [];

  const register = (dep: MenuStoreDependency) => {
    const key = "subscribeFiltered" in dep ? dep.store : dep;
    if (seen.has(key)) return;
    seen.add(key);
    stops.push(
      "subscribeFiltered" in dep
        ? dep.subscribeFiltered(onChange)
        : dep.subscribe(onChange),
    );
  };

  // Core stores used by `dialogOpen()`.
  register(useUi);
  register(useFileDialog);
  for (const domain of DOMAINS) {
    for (const store of domain.stores) {
      register(store);
    }
  }

  return () => {
    for (const stop of stops) stop();
  };
}

const isViewCommand = (id: string): id is ViewCommandId =>
  (VIEW_COMMAND_IDS as readonly string[]).includes(id);

/** Every id this table or a view can run, for the test against the menu. */
export const COMMAND_IDS: readonly string[] = [
  ...Object.keys(COMMANDS),
  ...VIEW_COMMAND_IDS,
];

/** Whether a dialog waits for an answer, so that nothing else may start. */
function dialogOpen(): boolean {
  const ui = useUi.getState();
  return (
    ui.modal !== null || ui.treeFullscreen || useFileDialog.getState().open > 0
  );
}

function commandOf(id: string): Command | undefined {
  if (!isViewCommand(id)) return COMMANDS[id];
  const command = viewCommand(id);
  return (
    command && {
      run: command.run,
      enabled: () => command.enabled !== false,
      checked: () => command.checked ?? false,
    }
  );
}

export function canRun(id: string): boolean {
  const command = commandOf(id);
  return (
    command !== undefined && !dialogOpen() && (command.enabled?.() ?? true)
  );
}

/** Runs a command if the app's own control for it would work now. */
export function runCommand(id: string): void {
  if (!canRun(id)) return;
  closeContextMenu();
  commandOf(id)?.run();
}

/** What the menu shows for an item. */
export interface ItemState {
  enabled: boolean;
  checked?: boolean;
  title?: string;
}

/** The state of every item the page runs. */
export function menuItems(): Record<string, ItemState> {
  const items: Record<string, ItemState> = {};
  for (const { id, check, url } of MENU_COMMANDS) {
    if (url) continue;
    const command = commandOf(id);
    const item: ItemState = { enabled: canRun(id) };
    if (check) item.checked = command?.checked?.() ?? false;
    const title = command?.title?.();
    if (title !== undefined) item.title = title;
    items[id] = item;
  }
  return items;
}
