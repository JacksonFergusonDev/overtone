import { create } from "zustand";
import { backend, errorMessage } from "../lib/backend";
import type {
  ImportCheck,
  RunningApps,
  SyncBackup,
  SyncRun,
} from "../lib/types";
import { notifySyncError, recoverSyncs } from "./syncRecovery";
import { notifyError } from "./toasts";

const HISTORY_LENGTH = 20;

/** What the Sync view shows apart from each app's preview. */
interface SyncStatusState {
  running: RunningApps | null;
  runs: SyncRun[] | null;
  backups: SyncBackup[];
  preflight: ImportCheck[] | null;
}

const initialState: SyncStatusState = {
  running: null,
  runs: null,
  backups: [],
  preflight: null,
};

export const useSyncStatus = create<SyncStatusState>(() => initialState);

export function resetSyncStatus(): void {
  useSyncStatus.setState(initialState, true);
}

/** Reads it all again, and settles syncs that a crash cut off. */
export function refreshSyncStatus(): void {
  const set = useSyncStatus.setState;
  backend.djAppsRunning().then(
    (running) => set({ running }),
    (error: unknown) =>
      notifyError(
        `Couldn't check which DJ apps are running: ${errorMessage(error)}`,
      ),
  );
  // Settling a sync that a crash cut off changes its line in the history.
  void recoverSyncs()
    .catch((error: unknown) =>
      notifySyncError("Couldn't check for interrupted syncs", error),
    )
    .then(() => {
      backend.syncHistory(HISTORY_LENGTH).then(
        (runs) => set({ runs }),
        () => set({ runs: [] }),
      );
      backend.syncBackups(HISTORY_LENGTH).then(
        (backups) => set({ backups }),
        () => set({ backups: [] }),
      );
    });
  backend.syncPreflight().then(
    (preflight) => set({ preflight }),
    () => set({ preflight: null }),
  );
}
