import { create } from "zustand";
import { syncWindowToTheme } from "../lib/windowTheme";

export const THEMES = ["overtone", "instrument", "sleeve"] as const;
export type Theme = (typeof THEMES)[number];

const THEME_KEY = "overtone.theme";
const DEFAULT_THEME: Theme = "overtone";

/** The theme saved by an earlier session, or the default. */
export function savedTheme(): Theme {
  try {
    const saved = localStorage.getItem(THEME_KEY);
    return THEMES.find((theme) => theme === saved) ?? DEFAULT_THEME;
  } catch {
    return DEFAULT_THEME;
  }
}

/** Selects the theme's rules in `themes/`. The default theme has none. */
function applyTheme(theme: Theme): void {
  document.documentElement.dataset.theme = theme;
  syncWindowToTheme(theme);
}

export const useTheme = create<{ theme: Theme }>(() => ({
  theme: savedTheme(),
}));

// Applied on import, before the first render, so the app never flashes the
// default theme at someone who chose another.
applyTheme(useTheme.getState().theme);

export function setTheme(theme: Theme): void {
  // The attribute goes first: canvases read its colors when they redraw.
  applyTheme(theme);
  useTheme.setState({ theme });
  try {
    localStorage.setItem(THEME_KEY, theme);
  } catch {
    // Without storage the theme just isn't remembered.
  }
}
