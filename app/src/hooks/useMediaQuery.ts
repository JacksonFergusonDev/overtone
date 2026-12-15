import { useCallback, useSyncExternalStore } from "react";

/** The single-column layout. Matches the phone rules in styles.css. */
export const PHONE_LAYOUT = "(max-width: 720px)";
/** Where table rows need to be tall enough to tap. */
export const TOUCH_ROWS = "(max-width: 720px), (pointer: coarse)";

const list = (query: string): MediaQueryList | undefined =>
  // jsdom has no matchMedia.
  typeof window.matchMedia === "function"
    ? window.matchMedia(query)
    : undefined;

export function matchesMedia(query: string): boolean {
  return list(query)?.matches ?? false;
}

/** Whether a media query matches, kept up to date. */
export function useMediaQuery(query: string): boolean {
  const subscribe = useCallback(
    (onChange: () => void) => {
      const media = list(query);
      media?.addEventListener("change", onChange);
      return () => media?.removeEventListener("change", onChange);
    },
    [query],
  );
  return useSyncExternalStore(subscribe, () => matchesMedia(query));
}
