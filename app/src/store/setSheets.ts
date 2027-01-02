/** Planned sets from paired computers, which a phone shows but can't change. */
import { create } from "zustand";
import { backend, errorMessage } from "../lib/backend";
import { isAndroid } from "../lib/platform";
import { plural } from "../lib/format";
import type {
  CompanionSetSheets,
  HostId,
  SetPlanId,
  SyncSummary,
} from "../lib/types";
import { clearWaveforms, reloadTracks } from "./library";
import { refreshChangedMusicMaps } from "./musicMaps";
import { notify, notifyError } from "./toasts";

interface SetSheetsState {
  loaded: boolean;
  error: string | null;
  /** One for each paired computer that was synced since it could send sets. */
  hosts: readonly CompanionSetSheets[];
  /** Whether a computer is paired, also one that hasn't sent any sets. */
  paired: boolean;
  selected: { host: HostId; set: SetPlanId } | null;
  syncing: boolean;
}

const initialState: SetSheetsState = {
  loaded: false,
  error: null,
  hosts: [],
  paired: false,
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
    const [hosts, status] = await Promise.all([
      backend.companionSetSheets(),
      backend.companionStatus(),
    ]);
    useSetSheets.setState({
      loaded: true,
      error: null,
      hosts,
      paired: status.hosts.length > 0,
    });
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

/** What a sync did, in a sentence or two. */
export function syncMessage({
  import: imported,
  ops_pushed,
  ops_skipped,
  set_sheets_error,
}: SyncSummary) {
  const parts = [
    imported.unchanged
      ? "Already up to date"
      : `Synced ${plural(imported.tracks_imported, "track")}`,
  ];
  if (ops_pushed > 0) parts.push(`sent ${plural(ops_pushed, "edit")}`);
  const sentences = [`${parts.join(" and ")}.`];
  if (ops_skipped > 0)
    sentences.push(
      `${plural(ops_skipped, "edit")} didn't apply because your Mac had a newer one or no longer has the item.`,
    );
  if (set_sheets_error !== null)
    sentences.push(`Your planned sets weren't updated: ${set_sheets_error}`);
  return sentences.join(" ");
}

/** Syncs with every paired computer, for the latest planned sets. */
export async function syncSetSheets(): Promise<void> {
  if (useSetSheets.getState().syncing) return;
  useSetSheets.setState({ syncing: true });
  try {
    const { hosts } = await backend.companionStatus();
    for (const { host } of hosts) {
      try {
        notify(syncMessage(await backend.companionSync(host.host_id)));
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
