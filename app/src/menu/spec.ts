/**
 * The macOS menu bar's contents, from the file the app builds it from. The
 * page takes its ⌘ shortcuts and their help from here too, so they can't
 * differ from the menu.
 */
import spec from "../../src-tauri/menu.json";

export interface MenuCommand {
  id: string;
  title: string;
  /** A shortcut, as `Cmd+K`. The + key is `Plus`. */
  key?: string;
  check?: boolean;
  background?: boolean;
  /** Opened by the app itself, so the page has nothing to run. */
  url?: string;
}

export interface MenuGroup {
  title: string;
  role?: string;
  items: MenuEntry[];
}

export type MenuEntry =
  MenuCommand | MenuGroup | { system: string } | { separator: boolean };

export const MENUS: readonly MenuGroup[] = spec as MenuGroup[];

function commandsIn(entries: readonly MenuEntry[]): MenuCommand[] {
  return entries.flatMap((entry) =>
    "items" in entry ? commandsIn(entry.items) : "id" in entry ? [entry] : [],
  );
}

export const MENU_COMMANDS: readonly MenuCommand[] = commandsIn(MENUS);

const byId = new Map(MENU_COMMANDS.map((command) => [command.id, command]));

/** `Cmd+Shift+K` as help shows it: `⌘ Shift K`. */
export function shortcutLabel(key: string): string {
  return key.replace("Cmd", "⌘").replaceAll("+", " ").replace("Plus", "+");
}

/** A command's shortcut as help shows it. */
export function shortcutOf(id: string): string | undefined {
  const key = byId.get(id)?.key;
  return key && shortcutLabel(key);
}

const KEY_NAMES: Record<string, string> = {
  ",": "comma",
};

/** `Cmd+,` as react-hotkeys-hook writes it: `mod+comma`. */
export function hotkeyOf(key: string): string {
  return key
    .split("+")
    .map((part) =>
      part === "Cmd" ? "mod" : (KEY_NAMES[part] ?? part.toLowerCase()),
    )
    .join("+");
}
