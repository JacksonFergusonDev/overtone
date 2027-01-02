/** Planned sets from paired computers, which a phone shows but can't change. */
import { create } from "zustand";
import { backend, errorMessage } from "../lib/backend";
import { isAndroid } from "../lib/platform";
import type { CompanionSetSheets, HostId, SetPlanId } from "../lib/types";
import { clearWaveforms, reloadTracks } from "./library";
import { refreshChangedMusicMaps } from "./musicMaps";
import { notifyError } from "./toasts";

interface SetSheetsState {
  loaded: boolean;
  error: string | null;
  /** One for each paired computer that was synced since it could send sets. */
  hosts: readonly CompanionSetSheets[];
  selected: { host: HostId; set: SetPlanId } | null;
  syncing: boolean;
}

const initialState: SetSheetsState = {
  loaded: false,
  error: null,
  hosts: [],
  selected: null,
  syncing: false,
};

export const useSetSheets = create<SetSheetsState>(() => initialState);

export function resetSetSheets(): void {
  useSetSheets.setState(initialState, true);
}

export async function loadSetSheets(): Promise<void> {
  if (!isAndroid()) return;
  try {
    const hosts = await backend.companionSetSheets();
    useSetSheets.setState({ loaded: true, error: null, hosts });
  } catch (error) {
    useSetSheets.setState({ error: errorMessage(error) });
  }
}

export function selectSetSheet(selected: SetSheetsState["selected"]): void {
  useSetSheets.setState({ selected });
}

/**
 * Shows what a sync changed. Waveforms may have been recomputed, and the
 * desktop may have mapped tracks already shown.
 */
export async function reloadAfterSync(): Promise<void> {
  clearWaveforms();
  await Promise.all([reloadTracks(), loadSetSheets()]);
  void refreshChangedMusicMaps();
}

/** Syncs with every paired computer, for the latest planned sets. */
export async function syncSetSheets(): Promise<void> {
  if (useSetSheets.getState().syncing) return;
  useSetSheets.setState({ syncing: true });
  try {
    const { hosts } = await backend.companionStatus();
    for (const { host } of hosts) {
      try {
        await backend.companionSync(host.host_id);
      } catch (error) {
        notifyError(`Couldn't sync with ${host.name}: ${errorMessage(error)}`);
      }
    }
    await reloadAfterSync();
  } catch (error) {
    notifyError(`Sync failed: ${errorMessage(error)}`);
  } finally {
    useSetSheets.setState({ syncing: false });
  }
}
