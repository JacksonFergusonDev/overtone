import { useEffect, useState } from "react";
import { errorMessage, isCommandError } from "../lib/backend";
import { confirmAction, type ConfirmRequest } from "../store/confirm";
import { useLibrary } from "../store/library";
import { notify, notifyError } from "../store/toasts";

/** What a sync target reads and writes. Keep it outside the component. */
export interface SyncTarget<Plan, Report> {
  plan: () => Promise<Plan>;
  /** Whether applying the plan would change nothing. */
  upToDate: (plan: Plan) => boolean;
  confirm: (plan: Plan) => ConfirmRequest;
  write: () => Promise<Report>;
  previewError: string;
  writeError: string;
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
 * One sync target's preview, and applying what it shows. The backend plans
 * again when it writes, so applying first checks that the preview still
 * matches. If it doesn't, the new changes are shown instead of written.
 */
export function useSyncPlan<Plan, Report>(
  target: SyncTarget<Plan, Report>,
  /** The files or the history may have changed, even when writing failed. */
  onTried: () => void,
) {
  const [plan, setPlan] = useState<Plan | null>(null);
  const [report, setReport] = useState<Report | null>(null);
  const [busy, setBusy] = useState<"plan" | "check" | "write" | null>(null);

  // Nothing to apply also turns Apply off, so don't keep saying so once the
  // library has changed.
  useEffect(
    () =>
      useLibrary.subscribe((state, before) => {
        if (state.tracks === before.tracks && state.vibes === before.vibes)
          return;
        setPlan((shown) =>
          shown !== null && target.upToDate(shown) ? null : shown,
        );
      }),
    [target],
  );

  const preview = async () => {
    setBusy("plan");
    try {
      setPlan(await target.plan());
      setReport(null);
    } catch (error) {
      notifySyncError(target.previewError, error);
    } finally {
      setBusy(null);
    }
  };

  const apply = async () => {
    if (plan === null) return;
    setBusy("check");
    try {
      const fresh = await target.plan();
      if (JSON.stringify(fresh) !== JSON.stringify(plan)) {
        setPlan(fresh);
        notify(
          "The changes are different from the preview. Check them, then apply again.",
        );
        return;
      }
      if (!(await confirmAction(target.confirm(fresh)))) return;
      setBusy("write");
      setReport(await target.write());
      setPlan(null);
      onTried();
    } catch (error) {
      notifySyncError(target.writeError, error);
      // A sync that stopped partway shows a banner and a line in History.
      onTried();
    } finally {
      setBusy(null);
    }
  };

  return { plan, setPlan, report, setReport, busy, setBusy, preview, apply };
}
