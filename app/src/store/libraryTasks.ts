import { create } from "zustand";
import { backend, errorMessage } from "../lib/backend";
import { open } from "../lib/fileDialog";
import type { LibraryRoot } from "../lib/types";
import { useApple } from "./apple";
import { chooseAction } from "./confirm";
import { runMusicMap } from "./jobRunners";
import { runAudit, runScan, useJobs } from "./jobs";
import { useLibrary } from "./library";
import { notify, notifyError } from "./toasts";

/** The library folders, or null before they're first read. */
export const useRoots = create<{ roots: LibraryRoot[] | null }>(() => ({
  roots: null,
}));

export function resetRoots(): void {
  useRoots.setState({ roots: null });
}

export async function loadRoots(): Promise<void> {
  try {
    useRoots.setState({ roots: await backend.listRoots() });
  } catch (error) {
    notifyError(`Couldn't list library folders: ${errorMessage(error)}`);
  }
}

/** Scans, then (for "full") audits and maps, stopping when a step is cancelled or fails. */
async function runAfterAdd(choice: "scan" | "full"): Promise<void> {
  if (useJobs.getState().scan.running) {
    notify("A scan is already running. Scan again when it finishes.");
    return;
  }
  await runScan(false);
  if (choice === "scan" || useJobs.getState().scan.error) return;
  const report = await runAudit(null);
  if (!report || report.cancelled) return;
  await runMusicMap(null);
}

/** Adds a library folder, then asks what to do with its tracks. */
export async function addLibraryPath(rawPath: string): Promise<void> {
  const trimmed = rawPath.trim();
  if (!trimmed) return;
  try {
    await backend.addRoot(trimmed);
    void loadRoots();
  } catch (error) {
    notifyError(`Couldn't add the folder: ${errorMessage(error)}`);
    return;
  }
  const choice = await chooseAction({
    title: "Folder added",
    body: `${trimmed}\n\nWhat should Overtone do with its tracks?`,
    choices: [
      { value: "scan", label: "Scan folder only", primary: true },
      { value: "full", label: "Scan, audit & map" },
    ],
    dismissLabel: "Not now",
  });
  if (choice === "scan" || choice === "full") await runAfterAdd(choice);
}

/** Adds the folder `pick` resolves to: by default, one from the system's dialog. */
export async function addLibraryFolder(
  pick: () => Promise<string | null> = () =>
    open({ directory: true, multiple: false, title: "Add a library folder" }),
): Promise<void> {
  let path: string | null;
  try {
    path = await pick();
  } catch (error) {
    notifyError(`Couldn't use the folder picker: ${errorMessage(error)}`);
    return;
  }
  if (path) await addLibraryPath(path);
}

/**
 * Audits new tracks, then maps them where the Mac can. A cancelled or failed
 * audit stops there: Cancel means stop.
 */
export async function auditPending(): Promise<void> {
  const report = await runAudit(null);
  if (!report || report.cancelled) return;
  const features = useApple.getState().features;
  if (features?.music_understanding.state === "ready") await runMusicMap(null);
}

/** Audits every track whose file is there, again. */
export async function auditAll(): Promise<void> {
  const { tracks, order } = useLibrary.getState();
  await runAudit(order.filter((id) => tracks.get(id)?.missing_since === null));
}
