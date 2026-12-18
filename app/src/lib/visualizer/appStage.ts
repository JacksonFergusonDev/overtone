import { backend } from "../backend";
import { isAndroid } from "../platform";
import { NativeStage } from "./nativeStage";

/** How long after launch to open the GPU, so the first paint goes first. */
export const OPEN_AFTER_LAUNCH_MS = 1000;

const listeners = new Set<() => void>();

/**
 * The app's one native stage, for as long as the app runs, like the native
 * view behind the page.
 */
export const appStage = new NativeStage(
  backend,
  (shown) =>
    document.documentElement.classList.toggle("native-visualizer", shown),
  () => {
    for (const listener of listeners) listener();
  },
);

/** Calls `listener` whenever which visualizers can be shown changes. */
export function onStageChange(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/**
 * Opens the GPU and builds every native visualizer soon after launch, so the
 * Visualizer is ready the first time you open it. Android has no GPU until
 * the Visualizer first shows its surface, so it opens there instead.
 */
export function openStageAfterLaunch(): () => void {
  if (isAndroid()) return () => undefined;
  const timer = window.setTimeout(() => {
    void appStage.open();
  }, OPEN_AFTER_LAUNCH_MS);
  return () => window.clearTimeout(timer);
}
