interface OvertoneAndroidBridge {
  pickFolder?: () => void;
  takePickedFolder?: () => string | null;
  hasStorageAccess?: () => boolean;
  requestStorageAccess?: () => void;
}

declare global {
  interface Window {
    OvertoneAndroid?: OvertoneAndroidBridge;
    __overtoneFolderPicked?: () => void;
    /** Called by the Android shell on back; true if the page handled it. */
    __overtoneBack?: () => boolean;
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

/** Whether Android lets Overtone read and write music files. */
export function hasStorageAccess(): boolean {
  return window.OvertoneAndroid?.hasStorageAccess?.() ?? true;
}

/** Opens Android's storage permission screen or prompt. */
export function requestStorageAccess(): void {
  window.OvertoneAndroid?.requestStorageAccess?.();
}

/**
 * Takes the folder picker's result, or `null` if it was cancelled or there is
 * none. A result can be waiting when Android recreated the app behind the
 * picker. Throws when the picked folder has no file system path.
 */
export function takeAndroidFolder(): string | null {
  const json = window.OvertoneAndroid?.takePickedFolder?.();
  if (!json) return null;
  const { path, error } = JSON.parse(json) as { path?: string; error?: string };
  if (error === "unsupported") {
    throw new Error(
      "Overtone can only use folders on this device or its SD card.",
    );
  }
  if (error) throw new Error("This device has no folder picker.");
  return path ?? null;
}

/**
 * Opens Android's native interactive folder picker and resolves with the
 * selected POSIX path (e.g. `/storage/emulated/0/Music`), or `null` if
 * cancelled, unavailable, or already open.
 */
export function pickAndroidFolder(): Promise<string | null> {
  if (!hasAndroidFolderPicker() || window.__overtoneFolderPicked) {
    return Promise.resolve(null);
  }
  return new Promise((resolve, reject) => {
    window.__overtoneFolderPicked = () => {
      delete window.__overtoneFolderPicked;
      try {
        resolve(takeAndroidFolder());
      } catch (error) {
        reject(error as Error);
      }
    };
    window.OvertoneAndroid?.pickFolder?.();
  });
}
