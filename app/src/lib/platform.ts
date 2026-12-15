interface OvertoneAndroidBridge {
  pickFolder?: () => void;
  takePickedFolder?: () => string | null;
  pickFiles?: () => void;
  takePickedFiles?: () => string | null;
  hasStorageAccess?: () => boolean;
  requestStorageAccess?: () => void;
}

declare global {
  interface Window {
    OvertoneAndroid?: OvertoneAndroidBridge;
    __overtoneFolderPicked?: () => void;
    __overtoneFilesPicked?: () => void;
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
 * Returns true when the native Android multi-file picker bridge is available.
 */
export function hasAndroidFilePicker(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.OvertoneAndroid?.pickFiles === "function"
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

/**
 * Takes the Android file picker's result, or `null` if cancelled or absent.
 */
export function takeAndroidFiles(): string[] | null {
  const json = window.OvertoneAndroid?.takePickedFiles?.();
  if (!json) return null;
  const { paths, error } = JSON.parse(json) as {
    paths?: string[];
    error?: string;
  };
  if (error === "unreadable") {
    throw new Error("Couldn't read the selected files.");
  }
  if (error) throw new Error("This device has no file picker.");
  return paths && paths.length > 0 ? paths : null;
}

/**
 * Opens Android's native multi-file picker and resolves with POSIX paths
 * (resolved directly from storage or staged into app cache), or `null` if
 * cancelled, unavailable, or already open.
 */
export function pickAndroidFiles(): Promise<string[] | null> {
  if (!hasAndroidFilePicker() || window.__overtoneFilesPicked) {
    return Promise.resolve(null);
  }
  return new Promise((resolve, reject) => {
    window.__overtoneFilesPicked = () => {
      delete window.__overtoneFilesPicked;
      try {
        resolve(takeAndroidFiles());
      } catch (error) {
        reject(error as Error);
      }
    };
    window.OvertoneAndroid?.pickFiles?.();
  });
}
