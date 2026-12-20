import { backend } from "../backend";
import { isMac } from "../platform";
import { useVisualizer } from "../../store/visualizer";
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

async function openStage(): Promise<void> {
  const { scene, hdr } = useVisualizer.getState();
  // A visualizer is built for standard or HDR output, so Rust has to know
  // which before it builds the first.
  if (hdr) await backend.setNativeHdr(true).catch(() => undefined);
  await appStage.open(scene === "shuffle" ? null : scene);
}

/**
 * Opens the GPU and builds the selected visualizer soon after launch, so the
 * Visualizer is ready the first time you open it. The others wait until then,
 * to save their memory if you never do. Only on macOS for now,
 * where the system keeps compiled shaders, so building costs little. Windows
 * compiles them again on every launch, Linux would move the web view into
 * its overlay while you use the app, and Android has no GPU until the
 * Visualizer first shows its surface: there it opens with the Visualizer.
 */
export function openStageAfterLaunch(): () => void {
  if (!isMac()) return () => undefined;
  const timer = window.setTimeout(() => {
    void openStage();
  }, OPEN_AFTER_LAUNCH_MS);
  return () => window.clearTimeout(timer);
}
