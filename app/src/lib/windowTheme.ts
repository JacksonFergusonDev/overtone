import { isTauri } from "@tauri-apps/api/core";
import type { Theme } from "../store/theme";

/**
 * Each theme's page color (its `--bg`) and whether it's light or dark. A test
 * checks these against the stylesheets. They're written out here rather than
 * read from CSS because the theme is applied before the stylesheets load.
 */
export const WINDOW_COLORS: Record<
  Theme,
  { background: string; scheme: "light" | "dark" }
> = {
  overtone: { background: "#0b1120", scheme: "dark" },
  instrument: { background: "#000000", scheme: "dark" },
  sleeve: { background: "#f4f0e6", scheme: "light" },
};

/**
 * Gives the desktop window the theme's colors. The title bar is transparent
 * (`titleBarStyle` in tauri.conf.json), so macOS shows the window's
 * background color through it, and the light or dark appearance sets the
 * color of the title and window buttons.
 *
 * Mobile windows don't grant these calls, and a browser has no window to
 * color, so both quietly do nothing.
 */
export function syncWindowToTheme(theme: Theme): void {
  if (!isTauri()) return;
  const { background, scheme } = WINDOW_COLORS[theme];
  void import("@tauri-apps/api/window")
    .then(async ({ getCurrentWindow }) => {
      const win = getCurrentWindow();
      await win.setTheme(scheme);
      await win.setBackgroundColor(background);
    })
    .catch(() => undefined);
}
