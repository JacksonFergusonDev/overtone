interface OvertoneAndroidBridge {
  pickFolder?: () => void;
}

declare global {
  interface Window {
    OvertoneAndroid?: OvertoneAndroidBridge;
    __overtoneFolderPicked?: (path: string | null) => void;
  }
}

/**
 * Returns true when running inside an Android WebView or Android browser.
 */
export function isAndroid(): boolean {
  return (
    typeof navigator !== "undefined" && /Android/i.test(navigator.userAgent)
  );
}

/**
 * Returns true when the native Android folder picker bridge is available.
 */
export function hasAndroidFolderPicker(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.OvertoneAndroid?.pickFolder === "function"
  );
}

/**
 * Opens Android's native interactive folder picker and resolves with the
 * selected POSIX path (e.g. `/storage/emulated/0/Music`), or `null` if
 * cancelled or unavailable.
 */
export function pickAndroidFolder(): Promise<string | null> {
  if (!hasAndroidFolderPicker()) return Promise.resolve(null);
  return new Promise((resolve) => {
    window.__overtoneFolderPicked = (path: string | null) => {
      delete window.__overtoneFolderPicked;
      resolve(path);
    };
    window.OvertoneAndroid?.pickFolder?.();
  });
}
