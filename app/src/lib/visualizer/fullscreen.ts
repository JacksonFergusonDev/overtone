import { isTauri } from "@tauri-apps/api/core";

/**
 * Puts the app window into or out of fullscreen. In the desktop app this is
 * the macOS fullscreen space of the Tauri window; in a browser (the mock
 * backend) it is the document's element fullscreen.
 */
export async function setWindowFullscreen(on: boolean): Promise<void> {
  if (isTauri()) {
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      await getCurrentWindow().setFullscreen(on);
    } catch {
      // Mobile windows do not grant or support desktop window fullscreen;
      // the caller still toggles the immersive CSS layout.
    }
    return;
  }
  if (typeof document === "undefined") return;
  if (on && !document.fullscreenElement) {
    await document.documentElement.requestFullscreen?.();
  } else if (!on && document.fullscreenElement) {
    await document.exitFullscreen?.();
  }
}

/**
 * Calls `onChange` whenever the window enters or leaves fullscreen, including
 * through the green window button or Control-Command-F. Returns an unsubscribe.
 */
export function watchWindowFullscreen(
  onChange: (fullscreen: boolean) => void,
): () => void {
  let disposed = false;
  if (isTauri()) {
    let unlisten: (() => void) | null = null;
    let lastFull = false;
    void import("@tauri-apps/api/window").then(({ getCurrentWindow }) => {
      const win = getCurrentWindow();
      void win
        .isFullscreen()
        .then((full) => {
          lastFull = full;
        })
        .catch(() => undefined);
      void win
        .onResized(() => {
          void win
            .isFullscreen()
            .then((full) => {
              if (disposed || full === lastFull) return;
              lastFull = full;
              onChange(full);
            })
            .catch(() => undefined);
        })
        .then((fn) => {
          if (disposed) fn();
          else unlisten = fn;
        })
        .catch(() => undefined);
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }
  if (typeof document === "undefined") return () => undefined;
  const listener = () => onChange(Boolean(document.fullscreenElement));
  document.addEventListener("fullscreenchange", listener);
  return () => document.removeEventListener("fullscreenchange", listener);
}
