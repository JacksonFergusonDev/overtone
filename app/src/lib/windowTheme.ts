import { isTauri } from "@tauri-apps/api/core";
import { cssVar } from "./cssVar";

/**
 * Gives the desktop window the theme's colors. macOS draws the title bar (the
 * strip with the window buttons and "Overtone") over the window's background
 * color, so it follows `--bg`, and the light or dark appearance sets the
 * color of the title and buttons. Call it after the theme's attribute is set,
 * so `--bg` already holds the new theme's value.
 *
 * Mobile windows don't grant these calls, and a browser has no window to
 * color, so both quietly do nothing.
 */
export function syncWindowToTheme(): void {
  if (!isTauri()) return;
  const background = cssVar("--bg", "#0b1120");
  const scheme = cssVar("color-scheme", "dark") === "light" ? "light" : "dark";
  void import("@tauri-apps/api/window")
    .then(async ({ getCurrentWindow }) => {
      const win = getCurrentWindow();
      await win.setTheme(scheme);
      await win.setBackgroundColor(background);
    })
    .catch(() => undefined);
}
