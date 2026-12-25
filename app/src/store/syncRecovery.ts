import { create } from "zustand";
import { backend, errorMessage, isCommandError } from "../lib/backend";
import type { InterruptedWrite } from "../lib/types";
import { notify, notifyError } from "./toasts";
import { setView } from "./ui";

interface SyncRecoveryState {
  /** Syncs and restores that stopped partway and aren't settled yet. */
  interrupted: InterruptedWrite[];
}

export const useSyncRecovery = create<SyncRecoveryState>(() => ({
  interrupted: [],
}));

export function resetSyncRecovery(): void {
  useSyncRecovery.setState({ interrupted: [] });
}

/** Shows why a sync failed, including a job the page didn't know about. */
export function notifySyncError(what: string, error: unknown): void {
  notifyError(
    isCommandError(error) && error.code === "busy"
      ? "Another background job is using your files. Try again when it finishes."
      : `${what}: ${errorMessage(error)}`,
  );
}

/**
 * Finishes or undoes syncs that a crash cut off, says which, and keeps the
 * ones that have to wait. While a sync is running there's no telling, so
 * what was known stays.
 */
export async function recoverSyncs(): Promise<void> {
  let found: InterruptedWrite[];
  try {
    found = await backend.recoverSyncs();
  } catch (error) {
    if (isCommandError(error) && error.code === "sync_busy") return;
    throw error;
  }
  const settled = (write: InterruptedWrite) =>
    write.state === "finished" || write.state === "undone";
  for (const write of found.filter(settled)) notify(write.message);
  useSyncRecovery.setState({
    interrupted: found.filter((write) => !settled(write)),
  });
}

/** `recoverSyncs` when Overtone starts, pointing to the Sync view. */
export async function recoverSyncsAtStart(): Promise<void> {
  try {
    await recoverSyncs();
  } catch {
    // The Sync view tries again and shows what's wrong.
    return;
  }
  if (useSyncRecovery.getState().interrupted.length > 0) {
    notify("A sync or restore stopped partway.", {
      label: "Show",
      onSelect: () => setView("sync"),
    });
  }
}
