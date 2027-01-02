import { invoke } from "@tauri-apps/api/core";
import type { Block } from "../bindings/Block";
import type { BlockId } from "../bindings/BlockId";
import type { CommentChange } from "../bindings/CommentChange";
import type { ImportCheck } from "../bindings/ImportCheck";
import type { InterruptedWrite } from "../bindings/InterruptedWrite";
import type { MirrorReport } from "../bindings/MirrorReport";
import type { RekordboxExportPlan } from "../bindings/RekordboxExportPlan";
import type { RekordboxExportReport } from "../bindings/RekordboxExportReport";
import type { RekordboxTagPlan } from "../bindings/RekordboxTagPlan";
import type { RekordboxTagReport } from "../bindings/RekordboxTagReport";
import type { RestorePlan } from "../bindings/RestorePlan";
import type { RestoreReport } from "../bindings/RestoreReport";
import type { RunningApps } from "../bindings/RunningApps";
import type { SeratoKeptOrder } from "../bindings/SeratoKeptOrder";
import type { SeratoSyncPlan } from "../bindings/SeratoSyncPlan";
import type { SeratoSyncReport } from "../bindings/SeratoSyncReport";
import type { SyncBackup } from "../bindings/SyncBackup";
import type { SyncRun } from "../bindings/SyncRun";
import type { TraktorSyncPlan } from "../bindings/TraktorSyncPlan";
import type { TraktorSyncReport } from "../bindings/TraktorSyncReport";

export const syncCommands = {
  djAppsRunning: () => invoke<RunningApps>("dj_apps_running"),
  /**
   * `null` plans into each volume's own `_Serato_` folder. `keep` names the
   * block crates to write Overtone's order over.
   */
  planSeratoSync: (seratoDir: string | null, keep: SeratoKeptOrder[]) =>
    invoke<SeratoSyncPlan[]>("plan_serato_sync", { seratoDir, keep }),
  applySeratoSync: (seratoDir: string | null, keep: SeratoKeptOrder[]) =>
    invoke<SeratoSyncReport>("apply_serato_sync", { seratoDir, keep }),
  /** Puts a block in the order of its crate in `folder`, if it is still `seen`. */
  takeSeratoOrder: (
    seratoDir: string | null,
    folder: string,
    blockId: BlockId,
    seen: string[],
  ) => invoke<Block>("take_serato_order", { seratoDir, folder, blockId, seen }),
  /** `null` uses `rekordbox.xml` in Overtone's data folder. */
  planRekordboxExport: (path: string | null) =>
    invoke<RekordboxExportPlan>("plan_rekordbox_export", { path }),
  exportRekordboxXml: (path: string | null) =>
    invoke<RekordboxExportReport>("export_rekordbox_xml", { path }),
  /** `null` uses `~/Library/Pioneer/rekordbox/master.db`. Planning reads a copy. */
  planRekordboxTags: (db: string | null) =>
    invoke<RekordboxTagPlan>("plan_rekordbox_tags", { db }),
  applyRekordboxTags: (db: string | null) =>
    invoke<RekordboxTagReport>("apply_rekordbox_tags", { db }),
  /** `null` uses the only `collection.nml` Traktor has. */
  planTraktorSync: (collection: string | null) =>
    invoke<TraktorSyncPlan>("plan_traktor_sync", { collection }),
  applyTraktorSync: (collection: string | null) =>
    invoke<TraktorSyncReport>("apply_traktor_sync", { collection }),
  /** `vibe` limits the mirror to one vibe; `null` covers every track. */
  planTagMirror: (vibe: string | null) =>
    invoke<CommentChange[]>("plan_tag_mirror", { vibe }),
  applyTagMirror: (vibe: string | null) =>
    invoke<MirrorReport>("apply_tag_mirror", { vibe }),
  restoreComments: () => invoke<MirrorReport>("restore_comments"),
  syncHistory: (limit: number) => invoke<SyncRun[]>("sync_history", { limit }),
  /** The backups of the runs `syncHistory` returns for the same limit. */
  syncBackups: (limit: number) =>
    invoke<SyncBackup[]>("sync_backups", { limit }),
  /** Finishes or undoes syncs that stopped partway, and returns them all. */
  recoverSyncs: () => invoke<InterruptedWrite[]>("recover_syncs"),
  /** Stops tracking an interrupted sync, leaving the files as they are. */
  keepInterruptedSync: (id: string) =>
    invoke<null>("keep_interrupted_sync", { id }),
  planSyncRestore: (runId: number) =>
    invoke<RestorePlan>("plan_sync_restore", { runId }),
  /** Restores only if the files still match the preview with this token. */
  applySyncRestore: (runId: number, token: string) =>
    invoke<RestoreReport>("apply_sync_restore", { runId, token }),
  /** Tracks in vibes whose import check found something, before a sync. */
  syncPreflight: () => invoke<ImportCheck[]>("sync_preflight"),
};
