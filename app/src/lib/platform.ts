import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWebview, type DragDropEvent } from "@tauri-apps/api/webview";
import { backend } from "./backend";

export { isTauri, type DragDropEvent };

interface OvertoneAndroidBridge {
  deviceName?: () => string | null;
  pickFolder?: () => void;
  takePickedFolder?: () => string | null;
  openSoundCloudSearch?: (term: string) => boolean;
  pickSetsFolder?: () => void;
  takePickedSetsFolder?: () => string | null;
  pickCheckFolder?: () => void;
  takePickedCheckFolder?: () => string | null;
  pickCheckFiles?: () => void;
  takePickedCheckFiles?: () => string | null;
  hasStorageAccess?: () => boolean;
  requestStorageAccess?: () => void;
  canInstallPackages?: () => boolean;
  installApk?: (path: string) => string;
}

declare global {
  interface Window {
    OvertoneAndroid?: OvertoneAndroidBridge;
    __overtoneFolderPicked?: () => void;
    __overtoneSetsFolderPicked?: () => void;
    /** Called by the Android shell on back; true if the page handled it. */
    __overtoneBack?: () => boolean;
    __overtoneCheckPicked?: () => void;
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

/** Whether this is a Mac, where shortcuts use ⌘ and ⌥. */
export function isMac(): boolean {
  return typeof navigator !== "undefined" && /Mac/i.test(navigator.userAgent);
}

/** Names a shortcut's keys the way this computer's keyboard does. */
export function keyLabel(keys: string, mac = isMac()): string {
  if (mac) return keys;
  return keys.replace(/⌘ ?/g, "Ctrl ").replace(/⌥ ?/g, "Alt ");
}

/** What the system's file browser is called. */
export function fileManagerName(mac = isMac()): string {
  return mac ? "Finder" : "the file manager";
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
  return parseAndroidFolder(window.OvertoneAndroid?.takePickedFolder?.());
}

function parseAndroidFolder(json: string | null | undefined): string | null {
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

export function openAndroidSoundCloudSearch(term: string): boolean {
  return window.OvertoneAndroid?.openSoundCloudSearch?.(term) ?? false;
}

export function openAndroidSetsFolder(): void {
  window.OvertoneAndroid?.pickSetsFolder?.();
}

export function hasAndroidSetsFolderPicker(): boolean {
  return typeof window.OvertoneAndroid?.pickSetsFolder === "function";
}

/** Sets has a separate Android result so a recreated activity cannot add it to Library. */
export function listenForAndroidSetsFolder(
  onPick: (path: string) => void,
  onError: (error: unknown) => void,
): () => void {
  const deliver = () => {
    try {
      const result = parseAndroidFolder(
        window.OvertoneAndroid?.takePickedSetsFolder?.(),
      );
      if (result) onPick(result);
    } catch (error) {
      onError(error);
    }
  };
  window.__overtoneSetsFolderPicked = deliver;
  deliver();
  return () => {
    if (window.__overtoneSetsFolderPicked === deliver)
      delete window.__overtoneSetsFolderPicked;
  };
}

/** Files or a folder picked for **Check** on Android. */
export interface AndroidCheckPick {
  paths: string[];
  /** Names of picked files that couldn't be read. */
  failed: string[];
}

/**
 * Opens Android's file or folder picker for **Check**. Returns whether the
 * picker exists. Its result goes to {@link listenForAndroidCheckPicks}.
 */
export function openAndroidCheckPicker(kind: "files" | "folder"): boolean {
  const bridge = window.OvertoneAndroid;
  if (kind === "files") {
    if (!bridge?.pickCheckFiles) return false;
    bridge.pickCheckFiles();
  } else {
    if (!bridge?.pickCheckFolder) return false;
    bridge.pickCheckFolder();
  }
  return true;
}

/** Takes the waiting **Check** picks, or `null` if there are none. */
function takeAndroidCheckPick(): AndroidCheckPick | null {
  const bridge = window.OvertoneAndroid;
  const folder = parseAndroidFolder(bridge?.takePickedCheckFolder?.());
  if (folder) return { paths: [folder], failed: [] };
  const json = bridge?.takePickedCheckFiles?.();
  if (!json) return null;
  const {
    paths = [],
    failed = [],
    error,
  } = JSON.parse(json) as Partial<AndroidCheckPick> & { error?: string };
  if (error) throw new Error("This device has no file picker.");
  return paths.length + failed.length > 0 ? { paths, failed } : null;
}

/**
 * Calls `onPick` whenever a **Check** picker closes, with `null` if it was
 * cancelled, and right away if a result is already waiting. A result can come
 * long after the picker closed, while files are copied, or after Android
 * recreated the app behind it. Returns a function that stops listening.
 */
export function listenForAndroidCheckPicks(
  onPick: (pick: AndroidCheckPick | null) => void,
  onError: (error: unknown) => void,
): () => void {
  const deliver = (): void => {
    let pick: AndroidCheckPick | null;
    try {
      pick = takeAndroidCheckPick();
    } catch (error) {
      onError(error);
      return;
    }
    onPick(pick);
  };
  window.__overtoneCheckPicked = deliver;
  deliver();
  return () => {
    if (window.__overtoneCheckPicked === deliver) {
      delete window.__overtoneCheckPicked;
    }
  };
}

export type AndroidInstallResult =
  | { status: "launched" }
  | { status: "needs_permission" }
  | { status: "unavailable" }
  | { status: "error"; message: string };

/** Whether Android allows Overtone to launch APK installs. */
export function canInstallAndroidPackages(): boolean {
  return window.OvertoneAndroid?.canInstallPackages?.() ?? false;
}

/** Triggers Android's package installer for a downloaded APK inside cacheDir/updates. */
export function installAndroidApk(path: string): AndroidInstallResult {
  const bridge = window.OvertoneAndroid;
  if (typeof bridge?.installApk !== "function")
    return { status: "unavailable" };
  let raw: string;
  try {
    // Android's WebView requires the injected object as the method receiver.
    raw = bridge.installApk(path);
  } catch (error) {
    return {
      status: "error",
      message: error instanceof Error ? error.message : String(error),
    };
  }
  if (raw === "launched") return { status: "launched" };
  if (raw === "needs_permission") return { status: "needs_permission" };
  if (raw.startsWith("error:")) {
    return { status: "error", message: raw.slice("error:".length) };
  }
  return { status: "error", message: raw || "unknown installer error" };
}

/**
 * Listens for native window drag-and-drop events when running inside Tauri.
 * Returns `null` in plain browser contexts without Tauri internals.
 */
export function subscribeDragDrop(
  handler: (payload: DragDropEvent) => void,
): Promise<() => void> | null {
  if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) {
    return null;
  }
  return getCurrentWebview().onDragDropEvent((event) => handler(event.payload));
}

/** Whether a call to keep the display awake is in effect. */
let displayAwake = false;

/** Keeps the display awake while `awake`; repeated calls are free. */
export function keepDisplayAwake(awake: boolean): void {
  if (awake === displayAwake) return;
  displayAwake = awake;
  void backend.setKeepDisplayAwake(awake).catch(() => {
    displayAwake = false;
  });
}
