import { useMemo } from "react";
import { create, type StoreApi, type UseBoundStore } from "zustand";
import { backend } from "../lib/backend";
import type {
  CommentChange,
  MirrorReport,
  RekordboxExportPlan,
  RekordboxExportReport,
  RekordboxTagPlan,
  RekordboxTagReport,
  SeratoKeptOrder,
  SeratoReorder,
  SeratoSyncPlan,
  SeratoSyncReport,
  TraktorSyncPlan,
  TraktorSyncReport,
} from "../lib/types";
import { edit, loadBlocks } from "./blocks";
import { confirmAction, type ConfirmRequest } from "./confirm";
import { reloadTracks, useLibrary } from "./library";
import { notifySyncError } from "./syncRecovery";
import { refreshSyncStatus } from "./syncStatus";
import { notify } from "./toasts";

/** What a sync target reads and writes. */
interface SyncTarget<Plan, Report> {
  plan: () => Promise<Plan>;
  /** Whether applying the plan would change nothing. */
  upToDate: (plan: Plan) => boolean;
  /** Whether the plan asks you to choose something, so it has to stay up. */
  hasChoices?: (plan: Plan) => boolean;
  confirm: (plan: Plan) => ConfirmRequest;
  write: () => Promise<Report>;
  /** The files or the history may have changed, even when writing failed. */
  onTried: () => void;
  previewError: string;
  writeError: string;
}

interface PlanState<Plan, Report> {
  plan: Plan | null;
  report: Report | null;
  busy: "plan" | "check" | "write" | "restore" | null;
}

/**
 * One sync target's preview, and applying what it shows. The backend plans
 * again when it writes, so applying first checks that the preview still
 * matches. If it doesn't, the new changes are shown instead of written.
 */
export interface SyncPlan<Plan, Report> {
  use: UseBoundStore<StoreApi<PlanState<Plan, Report>>>;
  upToDate: (plan: Plan) => boolean;
  preview: () => Promise<void>;
  apply: () => Promise<void>;
  reset: () => void;
}

function syncPlan<Plan, Report>(
  target: SyncTarget<Plan, Report>,
): SyncPlan<Plan, Report> {
  const idle: PlanState<Plan, Report> = {
    plan: null,
    report: null,
    busy: null,
  };
  const use = create<PlanState<Plan, Report>>(() => idle);

  // Nothing to apply also turns Apply off, so don't keep saying so once the
  // library has changed.
  useLibrary.subscribe((state, before) => {
    if (state.tracks === before.tracks && state.vibes === before.vibes) return;
    const { plan } = use.getState();
    if (plan !== null && target.upToDate(plan) && !target.hasChoices?.(plan))
      use.setState({ plan: null });
  });

  const preview = async () => {
    if (use.getState().busy !== null) return;
    use.setState({ busy: "plan" });
    try {
      use.setState({ plan: await target.plan(), report: null });
    } catch (error) {
      notifySyncError(target.previewError, error);
    } finally {
      use.setState({ busy: null });
    }
  };

  const apply = async () => {
    const { plan, busy } = use.getState();
    if (plan === null || busy !== null) return;
    use.setState({ busy: "check" });
    try {
      const fresh = await target.plan();
      if (JSON.stringify(fresh) !== JSON.stringify(plan)) {
        use.setState({ plan: fresh });
        notify(
          "The changes are different from the preview. Check them, then apply again.",
        );
        return;
      }
      if (!(await confirmAction(target.confirm(fresh)))) return;
      use.setState({ busy: "write" });
      use.setState({ report: await target.write(), plan: null });
      target.onTried();
    } catch (error) {
      notifySyncError(target.writeError, error);
      // A sync that stopped partway shows a banner and a line in History.
      target.onTried();
    } finally {
      use.setState({ busy: null });
    }
  };

  return {
    use,
    upToDate: target.upToDate,
    preview,
    apply,
    reset: () => use.setState(idle, true),
  };
}

/** A target's preview for a component. */
export function useSyncPlan<Plan, Report>(target: SyncPlan<Plan, Report>) {
  const state = target.use();
  return useMemo(
    () => ({ ...state, preview: target.preview, apply: target.apply }),
    [state, target],
  );
}

/** Reordered block crates that the next apply writes Overtone's order over. */
export const useKeptOrders = create<{ kept: SeratoKeptOrder[] }>(() => ({
  kept: [],
}));

/** Vibes as crates in each `_Serato_` folder. */
export const SERATO = syncPlan<SeratoSyncPlan[], SeratoSyncReport>({
  plan: () => backend.planSeratoSync(null, useKeptOrders.getState().kept),
  upToDate: (plans) =>
    plans.every(
      (plan) =>
        plan.files.every(({ action }) =>
          ["unchanged", "held"].includes(action.action),
        ) &&
        plan.neworder.added.length === 0 &&
        plan.neworder.removed.length === 0,
    ),
  hasChoices: (plans) => plans.some((plan) => plan.reorders.length > 0),
  confirm: (plans) => ({
    title: "Write Serato crates?",
    body: `Overtone backs up each _Serato_ folder first, then writes ${plans.length} ${
      plans.length === 1 ? "folder" : "folders"
    } as previewed. Keep Serato closed until it finishes.${heldNote(plans)}`,
    confirmLabel: "Apply to Serato",
  }),
  write: async () => {
    const report = await backend.applySeratoSync(
      null,
      useKeptOrders.getState().kept,
    );
    useKeptOrders.setState({ kept: [] });
    notify("Serato crates written.");
    return report;
  },
  previewError: "Couldn't preview the Serato sync",
  writeError: "Serato sync failed",
  onTried: refreshSyncStatus,
});

function heldNote(plans: SeratoSyncPlan[]): string {
  const held = plans.flatMap((plan) =>
    plan.reorders.filter((reorder) => !reorder.keep_overtone),
  );
  if (held.length === 0) return "";
  const names = held.map((reorder) => `“${reorder.name}”`).join(", ");
  return `\n\nReordered in Serato and left as ${held.length === 1 ? "it is" : "they are"}: ${names}.`;
}

/** Keeps Overtone's order for a reordered crate, or stops doing so. */
export async function toggleKeptOrder(
  folder: string,
  reorder: SeratoReorder,
): Promise<void> {
  if (SERATO.use.getState().busy !== null) return;
  const { kept } = useKeptOrders.getState();
  const { block_id, tracks: seen } = reorder;
  const others = kept.filter(
    (keep) => keep.serato_dir !== folder || keep.block_id !== block_id,
  );
  // A Keep of an older order no longer shows as chosen, so choosing again
  // replaces it.
  useKeptOrders.setState({
    kept: reorder.keep_overtone
      ? others
      : [...others, { serato_dir: folder, block_id, seen }],
  });
  await SERATO.preview();
}

/** Puts a block in the order its crate has in Serato, then previews again. */
export async function takeSeratoOrder(
  folder: string,
  reorder: SeratoReorder,
): Promise<void> {
  const { use } = SERATO;
  if (use.getState().busy !== null) return;
  use.setState({ busy: "check" });
  try {
    await edit(() =>
      backend.takeSeratoOrder(null, folder, reorder.block_id, reorder.tracks),
    );
    // A Keep chosen earlier must not carry over to a later change.
    useKeptOrders.setState(({ kept }) => ({
      kept: kept.filter((keep) => keep.block_id !== reorder.block_id),
    }));
    notify(`“${reorder.name}” now has Serato's order.`);
    await loadBlocks();
  } catch (error) {
    notifySyncError("Couldn't use Serato's order", error);
  } finally {
    use.setState({ busy: null });
  }
  await SERATO.preview();
}

/** Vibes as playlists in a `rekordbox.xml`. */
export const REKORDBOX_XML = syncPlan<
  RekordboxExportPlan,
  RekordboxExportReport
>({
  plan: () => backend.planRekordboxExport(null),
  upToDate: (plan) => !plan.changed,
  confirm: (plan) => ({
    title: "Write rekordbox.xml?",
    body: `Overtone writes ${plan.playlist_count} playlists with ${plan.track_count} tracks to\n${plan.path}${
      plan.exists ? "\n\nThe current file is backed up first." : ""
    }`,
    confirmLabel: "Export",
  }),
  write: () => backend.exportRekordboxXml(null),
  previewError: "Couldn't preview the Rekordbox export",
  writeError: "Rekordbox export failed",
  onTried: refreshSyncStatus,
});

/** Vibes as My Tags in Rekordbox's own database. */
export const REKORDBOX_TAGS = syncPlan<RekordboxTagPlan, RekordboxTagReport>({
  plan: () => backend.planRekordboxTags(null),
  upToDate: (plan) => !plan.changed,
  confirm: (plan) => ({
    title: "Update Rekordbox's database?",
    body: `Overtone writes ${plan.tags.length} My Tags into the Overtone category of\n${plan.db_path}\n\nIt backs up the database first, edits and checks a copy, then replaces the original. Your own My Tags stay as they are.`,
    confirmLabel: "Apply",
  }),
  write: () => backend.applyRekordboxTags(null),
  previewError: "Couldn't preview the My Tag sync",
  writeError: "My Tag sync failed",
  onTried: refreshSyncStatus,
});

/** Vibes as playlists in Traktor's `collection.nml`. */
export const TRAKTOR = syncPlan<TraktorSyncPlan, TraktorSyncReport>({
  plan: () => backend.planTraktorSync(null),
  upToDate: (plan) => !plan.changed,
  confirm: (plan) => ({
    title: "Update Traktor's collection?",
    body: `Overtone writes ${plan.playlists.length} playlists with ${plan.track_count} tracks into the Overtone folder of\n${plan.collection}\n\nNothing else in the collection changes, and the file is backed up first.`,
    confirmLabel: "Apply",
  }),
  write: () => backend.applyTraktorSync(null),
  previewError: "Couldn't preview the Traktor sync",
  writeError: "Traktor sync failed",
  onTried: refreshSyncStatus,
});

/** Vibes as hashtags in each file's Comment. */
export const COMMENT_TAGS = syncPlan<CommentChange[], MirrorReport>({
  plan: () => backend.planTagMirror(null),
  upToDate: (changes) => changes.length === 0,
  confirm: (changes) => ({
    title: "Write Comment tags?",
    body: `This rewrites the Comment tag in ${changes.length} audio files. Overtone keeps each original Comment so you can restore it.`,
    confirmLabel: "Write tags",
    danger: true,
  }),
  write: () => backend.applyTagMirror(null),
  previewError: "Couldn't preview Comment tags",
  writeError: "Couldn't write Comment tags",
  onTried: () => {
    refreshSyncStatus();
    void reloadTracks();
  },
});

/** Puts back the Comment each file had before Overtone first changed it. */
export async function restoreCommentsWithConfirm(): Promise<void> {
  const { use } = COMMENT_TAGS;
  if (use.getState().busy !== null) return;
  const ok = await confirmAction({
    title: "Restore original Comments?",
    body: "This writes back the Comment each file had before Overtone first changed it.",
    confirmLabel: "Restore",
    danger: true,
  });
  if (!ok) return;
  use.setState({ busy: "restore" });
  try {
    use.setState({ report: await backend.restoreComments(), plan: null });
    refreshSyncStatus();
    await reloadTracks();
  } catch (error) {
    notifySyncError("Couldn't write Comment tags", error);
  } finally {
    use.setState({ busy: null });
  }
}

export function resetSyncPlans(): void {
  for (const target of [
    SERATO,
    REKORDBOX_XML,
    REKORDBOX_TAGS,
    TRAKTOR,
    COMMENT_TAGS,
  ]) {
    target.reset();
  }
  useKeptOrders.setState({ kept: [] });
}
