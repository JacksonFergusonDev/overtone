import { Fragment, useState } from "react";
import { notifySyncError } from "../hooks/useSyncPlan";
import { backend, isCommandError } from "../lib/backend";
import { formatBytes, formatDateTime } from "../lib/format";
import type {
  InterruptedWrite,
  RestoreAction,
  RestorePlan,
  SyncBackup,
  SyncRun,
} from "../lib/types";
import { confirmAction } from "../store/confirm";
import { useSyncRecovery } from "../store/syncRecovery";
import { notify } from "../store/toasts";

const APP_NAMES: Record<SyncRun["app"], string> = {
  serato: "Serato DJ",
  rekordbox: "Rekordbox",
  traktor: "Traktor",
};

const ACTIONS: Record<RestoreAction, { label: string; style: string }> = {
  bring_back: { label: "Comes back", style: "create" },
  replace: { label: "Changes back", style: "update" },
  remove: { label: "Removed", style: "delete" },
};

/** Backups of a few crates are small, so this goes below 0.1 MB. */
function backupSize(bytes: number): string {
  return bytes < 100 * 1024
    ? `${Math.max(1, Math.round(bytes / 1024))} KB`
    : formatBytes(bytes);
}

/** Syncs and restores that stopped partway and need you. */
export function InterruptedSyncs({ onChanged }: { onChanged: () => void }) {
  const interrupted = useSyncRecovery((s) => s.interrupted);
  const keep = async (write: InterruptedWrite) => {
    const ok = await confirmAction({
      title: "Keep the files as they are?",
      body: `Overtone stops trying to finish this and leaves every file${
        write.target ? ` in ${write.target}` : ""
      } the way it is now. ${
        write.damaged
          ? "The database is damaged, and this doesn't repair it."
          : "Preview a sync afterwards to see what is different."
      }${
        write.backup_path
          ? ` The files from before it stay in ${write.backup_path}.`
          : ""
      }`,
      confirmLabel: "Keep current files",
    });
    if (!ok) return;
    try {
      await backend.keepInterruptedSync(write.id);
    } catch (error) {
      notifySyncError("Couldn't keep the current files", error);
    }
    onChanged();
  };
  const restore = async (write: InterruptedWrite, runId: number) => {
    const ok = await confirmAction({
      title: "Restore the backup of this damaged database?",
      body: `Overtone replaces ${write.target} with the backup from before ${
        write.restoring ? "the restore" : "the sync"
      }. You lose changes made in Rekordbox since then. Overtone backs up the damaged files first. Keep Rekordbox closed until it finishes.`,
      confirmLabel: "Restore backup",
      danger: true,
    });
    if (!ok) return;
    try {
      await backend.keepInterruptedSync(write.id);
      const plan = await backend.planSyncRestore(runId);
      await backend.applySyncRestore(runId, plan.token);
      notify("Rekordbox backup restored.");
    } catch (error) {
      notifySyncError(
        "Couldn't restore the backup. Try again from History",
        error,
      );
    }
    onChanged();
  };
  return interrupted.map((write) => (
    <div key={write.id} className="banner banner-warn" role="alert">
      <p>{write.message}</p>
      <div className="card-actions">
        <button type="button" className="btn btn-small" onClick={onChanged}>
          Try again
        </button>
        {write.damaged && write.run_id !== null && (
          <button
            type="button"
            className="btn btn-small btn-danger"
            onClick={() => void restore(write, write.run_id!)}
          >
            Restore backup…
          </button>
        )}
        <button
          type="button"
          className="btn btn-small"
          onClick={() => void keep(write)}
        >
          Keep current files…
        </button>
      </div>
    </div>
  ));
}

function RestorePreview({
  plan,
  busy,
  onRestore,
  onClose,
}: {
  plan: RestorePlan;
  busy: boolean;
  onRestore: () => void;
  onClose: () => void;
}) {
  const app = APP_NAMES[plan.app];
  return (
    <section className="plan" aria-label="Restore preview">
      <h3 className="plan-title">{plan.target}</h3>
      <p className="dim">
        Backup from {formatDateTime(plan.made_at)} ·{" "}
        {backupSize(plan.size_bytes)} ·{" "}
        <span className="mono">{plan.backup_path}</span>
      </p>
      {!plan.changed ? (
        <p>Everything already matches this backup.</p>
      ) : (
        <>
          {plan.lost.length > 0 && (
            <div className="banner banner-warn" role="note">
              <p>You would lose these changes made since the backup:</p>
              <ul>
                {plan.lost.map((lost) => (
                  <li key={lost}>{lost}</li>
                ))}
              </ul>
            </div>
          )}
          {plan.lost_unknown && (
            <p className="banner banner-warn" role="note">
              Overtone can&apos;t tell whether the files changed since that
              sync, because this backup doesn&apos;t say how it left them. Any
              changes would be lost.
            </p>
          )}
          {plan.changes.length > 0 ? (
            <table className="data-table">
              <thead>
                <tr>
                  <th scope="col">Name in {app}</th>
                  <th scope="col">Change</th>
                  <th scope="col" className="num">
                    Tracks now
                  </th>
                  <th scope="col" className="num">
                    Tracks after
                  </th>
                </tr>
              </thead>
              <tbody>
                {plan.changes.map((change) => (
                  <tr key={change.name}>
                    <td>{change.name}</td>
                    <td>
                      <span
                        className={`action-badge action-${ACTIONS[change.action].style}`}
                      >
                        {ACTIONS[change.action].label}
                      </span>
                    </td>
                    <td className="num">{change.tracks_now ?? ""}</td>
                    <td className="num">{change.tracks_after ?? ""}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <p>
              Overtone&apos;s own crates, tags, and playlists stay the same.
            </p>
          )}
          {plan.notes.map((note) => (
            <p key={note} className="dim">
              {note}
            </p>
          ))}
          {plan.app_running && (
            <p className="banner banner-warn" role="note">
              {app} is running. Quit it, then restore.
            </p>
          )}
        </>
      )}
      <div className="card-actions">
        <button type="button" className="btn" disabled={busy} onClick={onClose}>
          Close
        </button>
        {plan.changed && (
          <button
            type="button"
            className="btn btn-danger"
            disabled={busy}
            onClick={onRestore}
          >
            {busy ? "Restoring…" : "Restore…"}
          </button>
        )}
      </div>
    </section>
  );
}

function resultText(run: SyncRun, backup: SyncBackup | undefined): string {
  switch (run.status) {
    case "succeeded":
      return backup?.is_restore ? "Restored" : "Succeeded";
    case "failed":
      return "Failed";
    case "running":
      return "Not finished";
  }
}

/** Past syncs, and putting back the backup made before one. */
export function SyncHistory({
  runs,
  backups,
  onRestored,
}: {
  runs: SyncRun[] | null;
  backups: SyncBackup[];
  onRestored: () => void;
}) {
  const [shown, setShown] = useState<{
    runId: number;
    plan: RestorePlan;
  } | null>(null);
  const [busy, setBusy] = useState<number | null>(null);

  const preview = async (runId: number) => {
    setBusy(runId);
    try {
      setShown({ runId, plan: await backend.planSyncRestore(runId) });
    } catch (error) {
      setShown(null);
      notifySyncError("Couldn't preview the restore", error);
    } finally {
      setBusy(null);
    }
  };

  const restore = async (runId: number) => {
    setBusy(runId);
    try {
      // The app may have been quit, or used, since the preview.
      const plan = await backend.planSyncRestore(runId);
      const before = shown?.plan;
      setShown({ runId, plan });
      if (plan.token !== before?.token || !plan.changed) {
        notify(
          "The files changed after the preview. Check it, then restore again.",
        );
        return;
      }
      const app = APP_NAMES[plan.app];
      if (plan.app_running) {
        notify(`Quit ${app} first, then restore.`);
        return;
      }
      const ok = await confirmAction({
        title: `Restore this ${app} backup?`,
        body: `Overtone replaces ${
          plan.app === "serato" ? "its crates in " : ""
        }${plan.target} with the backup from ${formatDateTime(plan.made_at)}.${
          plan.lost.length > 0
            ? ` You lose changes made since then (${plan.lost.join("; ")}).`
            : ""
        }${
          plan.lost_unknown
            ? " Overtone can't tell whether the files changed since that sync. Any changes would be lost."
            : ""
        } Overtone backs up what is there now first, so you can undo this from History.${
          // Rekordbox may stay open: it only reads the exported XML.
          plan.target.endsWith(".xml")
            ? ""
            : ` Keep ${app} closed until it finishes.`
        }`,
        confirmLabel: "Restore backup",
        danger: true,
      });
      if (!ok) return;
      await backend.applySyncRestore(runId, plan.token);
      setShown(null);
      notify(`${app} backup restored.`);
      onRestored();
    } catch (error) {
      notifySyncError("Couldn't restore the backup", error);
      if (isCommandError(error) && error.code === "restore_changed")
        await preview(runId);
      else onRestored();
    } finally {
      setBusy(null);
    }
  };

  return (
    <section className="card" aria-labelledby="sync-history">
      <h2 id="sync-history">History</h2>
      {runs === null ? (
        <p className="dim">Loading history…</p>
      ) : runs.length === 0 ? (
        <p className="dim">No syncs yet.</p>
      ) : (
        <>
          <p className="dim">
            Overtone keeps a backup of what each sync replaced. Restore one to
            go back to how the files were before that sync.
          </p>
          <table className="data-table sync-history">
            <thead>
              <tr>
                <th scope="col">When</th>
                <th scope="col">App</th>
                <th scope="col">Target</th>
                <th scope="col">Result</th>
                <th scope="col">Backup</th>
              </tr>
            </thead>
            <tbody>
              {runs.map((run) => {
                const backup = backups.find((b) => b.run_id === run.id);
                const open = shown?.runId === run.id ? shown.plan : null;
                return (
                  <Fragment key={run.id}>
                    <tr>
                      <td>{formatDateTime(run.started_at)}</td>
                      <td>{APP_NAMES[run.app]}</td>
                      <td className="mono truncate" title={run.target}>
                        {run.target}
                      </td>
                      <td
                        className={`status-${run.status}`}
                        title={
                          run.status === "failed"
                            ? (run.summary ?? undefined)
                            : undefined
                        }
                      >
                        {resultText(run, backup)}
                        {run.dry_run && " (preview)"}
                      </td>
                      <td title={run.backup_path ?? undefined}>
                        {backup &&
                          (backup.size_bytes === null ? (
                            <span className="dim">Missing</span>
                          ) : (
                            <span className="backup-cell">
                              <span>{backupSize(backup.size_bytes)}</span>
                              <button
                                type="button"
                                className="btn btn-small"
                                aria-label={`Preview restoring the ${APP_NAMES[run.app]} backup from ${formatDateTime(run.started_at)}`}
                                aria-expanded={open !== null}
                                disabled={busy !== null}
                                onClick={() =>
                                  open ? setShown(null) : void preview(run.id)
                                }
                              >
                                {busy === run.id && !open
                                  ? "Reading…"
                                  : "Restore…"}
                              </button>
                            </span>
                          ))}
                      </td>
                    </tr>
                    {open && (
                      <tr className="restore-row">
                        <td colSpan={5}>
                          <RestorePreview
                            plan={open}
                            busy={busy === run.id}
                            onRestore={() => void restore(run.id)}
                            onClose={() => setShown(null)}
                          />
                        </td>
                      </tr>
                    )}
                  </Fragment>
                );
              })}
            </tbody>
          </table>
        </>
      )}
    </section>
  );
}
