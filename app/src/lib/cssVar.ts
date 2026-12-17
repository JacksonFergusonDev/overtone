/**
 * A CSS variable's current value, for drawing on a canvas. Canvases don't
 * follow CSS, so whatever calls this must redraw when `useTheme` changes.
 */
export function cssVar(name: string, fallback: string): string {
  if (typeof getComputedStyle !== "function") return fallback;
  const value = getComputedStyle(document.documentElement)
    .getPropertyValue(name)
    .trim();
  return value || fallback;
}
