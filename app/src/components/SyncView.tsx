import { RefreshCw } from "lucide-react";
import { useEffect, type ReactNode } from "react";
import { fileName, trackTitle } from "../lib/format";
import { hasImportProblems } from "../lib/importCheck";
import type {
  ImportCheck,
  MirrorReport,
  RekordboxTagChange,
  RunningApps,
  SeratoFileAction,
  SeratoSyncPlan,
  SeratoSyncReport,
} from "../lib/types";
import { useJobs } from "../store/jobs";
import { useLibrary } from "../store/library";
import {
  COMMENT_TAGS,
  REKORDBOX_TAGS,
  REKORDBOX_XML,
  restoreCommentsWithConfirm,
  SERATO,
  takeSeratoOrder,
  toggleKeptOrder,
  TRAKTOR,
  useSyncPlan,
} from "../store/syncPlans";
import { refreshSyncStatus, useSyncStatus } from "../store/syncStatus";
import { setView, updateTable, useUi } from "../store/ui";
import { InterruptedSyncs, SyncHistory } from "./SyncHistory";
import { UsbExportSection } from "./UsbExportSection";
import { InfoButton } from "./InfoButton";
import type { InfoTopic } from "../lib/explanations";

type AppKey = keyof RunningApps;

const APP_NAMES: Record<AppKey, string> = {
  serato: "Serato DJ",
  rekordbox: "Rekordbox",
  traktor: "Traktor",
};

/** Apps Overtone syncs to and can detect. */
const MONITORED_APPS: AppKey[] = ["serato", "rekordbox", "traktor"];

/** Shared frame for one sync destination. Add a card per target app. */
export function SyncTargetCard({
  title,
  app,
  running,
  description,
  actions,
  runningNote,
  children,
  info,
}: {
  title: string;
  /** What the (i) button beside the title explains. */
  info?: InfoTopic;
  app?: AppKey;
  running?: RunningApps | null;
  description: ReactNode;
  actions?: ReactNode;
  /** Shown while `app` runs; defaults to asking you to quit it first. */
  runningNote?: ReactNode;
  children?: ReactNode;
}) {
  const isRunning = app && running ? running[app] : false;
  const headingId = `sync-${title.toLowerCase().replace(/\W+/g, "-")}`;
  return (
    <section className="card sync-card" aria-labelledby={headingId}>
      <header className="card-header">
        <div>
          <div className="heading-with-info">
            <h2 id={headingId}>{title}</h2>
            {info && <InfoButton topic={info} />}
          </div>
          <p className="dim">{description}</p>
        </div>
        <div className="card-actions">{actions}</div>
      </header>
      {isRunning && app && (
        <p className="banner banner-warn" role="note">
          {runningNote ??
            `${APP_NAMES[app]} is running. Quit it before applying, so it doesn't overwrite the changes.`}
        </p>
      )}
      {children}
    </section>
  );
}

function RunningIndicators({
  running,
  onRefresh,
}: {
  running: RunningApps | null;
  onRefresh: () => void;
}) {
  return (
    <div className="running" role="group" aria-label="DJ apps">
      {MONITORED_APPS.map((app) => {
        const state =
          running === null ? "unknown" : running[app] ? "running" : "closed";
        return (
          <span key={app} className={`app-pill app-${state}`}>
            <span className="badge-dot" aria-hidden="true" />
            {APP_NAMES[app]}:{" "}
            {state === "unknown"
              ? "Checking…"
              : state === "running"
                ? "Running"
                : "Closed"}
          </span>
        );
      })}
      <button
        type="button"
        className="icon-button"
        aria-label="Check DJ apps again"
        onClick={onRefresh}
      >
        <RefreshCw size={14} aria-hidden="true" />
      </button>
    </div>
  );
}

type SyncBusy = ReturnType<typeof useSyncPlan>["busy"];

function PreviewButton({
  busy,
  onPreview,
}: {
  busy: SyncBusy;
  onPreview: () => Promise<void>;
}) {
  return (
    <button
      type="button"
      className="btn"
      disabled={busy !== null}
      onClick={() => void onPreview()}
    >
      {busy === "plan" ? "Previewing…" : "Preview"}
    </button>
  );
}

/**
 * Applies a previewed sync. Off while a preview or write runs, or when
 * `disabled`: nothing previewed, nothing to change, or the DJ app is open.
 */
function ApplyButton({
  busy,
  disabled,
  title,
  onApply,
}: {
  busy: SyncBusy;
  disabled: boolean;
  title: string | undefined;
  onApply: () => Promise<void>;
}) {
  return (
    <button
      type="button"
      className="btn btn-primary"
      disabled={busy !== null || disabled}
      title={title}
      onClick={() => void onApply()}
    >
      {busy === "write" ? "Applying…" : "Apply"}
    </button>
  );
}

function PlaylistTable({
  playlists,
}: {
  playlists: { path: string[]; track_count: number }[];
}) {
  if (playlists.length === 0) return null;
  return (
    <table className="data-table">
      <thead>
        <tr>
          <th scope="col">Playlist</th>
          <th scope="col" className="num">
            Tracks
          </th>
        </tr>
      </thead>
      <tbody>
        {playlists.map((playlist) => (
          <tr key={playlist.path.join("/")}>
            <td className="truncate" title={playlist.path.join(" / ")}>
              {playlist.path.join(" / ")}
            </td>
            <td className="num">{playlist.track_count}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function actionText(action: SeratoFileAction): string {
  switch (action.action) {
    case "create":
      return `Create with ${action.tracks} tracks`;
    case "update":
      if (action.reordered && action.added + action.removed === 0)
        return "Change the order";
      return `Add ${action.added}, remove ${action.removed}${action.reordered ? ", change the order" : ""}`;
    case "delete":
      return `Delete (${action.tracks} tracks)`;
    case "unchanged":
      return "Unchanged";
    case "held":
      return "Left as Serato has it";
  }
}

/** Block crates put in another order in Serato, and which order to keep. */
function SeratoReorders({
  plan,
  busy,
}: {
  plan: SeratoSyncPlan;
  busy: boolean;
}) {
  const tracks = useLibrary((s) => s.tracks);
  if (plan.reorders.length === 0) return null;
  const byPath = new Map([...tracks.values()].map((t) => [t.path, t]));
  return (
    <>
      {plan.reorders.map((reorder) => {
        const headingId = `reorder-${plan.serato_dir}-${reorder.block_id}`;
        return (
          <section
            key={reorder.block_id}
            className="serato-reorder"
            aria-labelledby={headingId}
          >
            <h4 id={headingId}>Reordered in Serato: {reorder.name}</h4>
            <p className="dim">
              {reorder.block_changed
                ? "The block changed in Overtone too. This is the order in Serato:"
                : "This is the order in Serato:"}
            </p>
            <ol>
              {reorder.tracks.map((path) => {
                const track = byPath.get(path);
                return (
                  <li key={path} className="truncate" title={path}>
                    {track ? trackTitle(track) : fileName(path)}
                  </li>
                );
              })}
            </ol>
            <div className="serato-reorder-actions">
              <button
                type="button"
                className="btn"
                disabled={busy}
                onClick={() => void takeSeratoOrder(plan.serato_dir, reorder)}
              >
                Use Serato's order
              </button>
              <button
                type="button"
                className="btn"
                disabled={busy}
                aria-pressed={reorder.keep_overtone}
                onClick={() =>
                  void toggleKeptOrder(plan.serato_dir, reorder.block_id)
                }
              >
                Keep Overtone's order
              </button>
              <span className="dim" role="status">
                {reorder.keep_overtone
                  ? "Apply replaces Serato's order."
                  : "Until you choose, Apply leaves this crate as it is."}
              </span>
            </div>
          </section>
        );
      })}
    </>
  );
}

function SeratoPlanView({
  plan,
  busy,
}: {
  plan: SeratoSyncPlan;
  busy: boolean;
}) {
  const changed = plan.files.filter(
    ({ action }) => !["unchanged", "held"].includes(action.action),
  );
  return (
    <div className="plan">
      <h3 className="plan-title truncate" title={plan.serato_dir}>
        {plan.serato_dir}
      </h3>
      <p className="dim">
        Root crate <strong>{plan.root_crate}</strong> · {changed.length} of{" "}
        {plan.files.length} crate files change
      </p>
      <SeratoReorders plan={plan} busy={busy} />
      <table className="data-table">
        <thead>
          <tr>
            <th scope="col">Crate file</th>
            <th scope="col">Change</th>
            <th scope="col" className="num">
              Tracks after
            </th>
          </tr>
        </thead>
        <tbody>
          {plan.files.map((file) => (
            <tr key={file.filename} className={`action-${file.action.action}`}>
              <td className="mono truncate" title={file.filename}>
                {file.filename}
              </td>
              <td>
                <span className={`action-badge action-${file.action.action}`}>
                  {actionText(file.action)}
                </span>
              </td>
              <td className="num">{file.track_count}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {(plan.neworder.added.length > 0 || plan.neworder.removed.length > 0) && (
        <p>
          Crate order (neworder.pref):{" "}
          {plan.neworder.exists
            ? `${plan.neworder.added.length} added, ${plan.neworder.removed.length} removed`
            : "no neworder.pref, so Serato sorts crates itself"}
        </p>
      )}
      {plan.skipped_tracks.length > 0 && (
        <details>
          <summary>
            {plan.skipped_tracks.length} tracks skipped because they're on
            another drive
          </summary>
          <ul className="mono small">
            {plan.skipped_tracks.slice(0, 200).map((skipped) => (
              <li
                key={`${skipped.crate_name}:${skipped.path}`}
                title={skipped.path}
              >
                {skipped.crate_name}: {fileName(skipped.path)} (belongs to{" "}
                {skipped.serato_dir})
              </li>
            ))}
          </ul>
        </details>
      )}
      {plan.smart_crates.length > 0 && (
        <details>
          <summary>
            {plan.smart_crates.length} smart{" "}
            {plan.smart_crates.length === 1 ? "crate" : "crates"} (read-only,
            never changed)
          </summary>
          <ul className="small">
            {plan.smart_crates.map((smart) => (
              <li key={smart.filename} title={smart.filename}>
                {smart.name}: {smart.rules.length}{" "}
                {smart.rules.length === 1 ? "rule" : "rules"},{" "}
                {smart.track_count} tracks when last saved
                {smart.issues.length > 0 && " (couldn't read all of it)"}
              </li>
            ))}
          </ul>
        </details>
      )}
      {plan.warnings.map((warning) => (
        <p key={warning} className="banner banner-warn">
          {warning}
        </p>
      ))}
    </div>
  );
}

function SeratoReportView({ report }: { report: SeratoSyncReport }) {
  return (
    <div className="report" role="status">
      {report.folders.map(({ serato_dir, report: r }) => (
        <p key={serato_dir}>
          <strong className="mono">{serato_dir}</strong>: {r.created.length}{" "}
          created, {r.updated.length} updated, {r.deleted.length} deleted,{" "}
          {r.unchanged} unchanged
          {r.neworder_written && ", crate order written"}
          {r.held.length > 0 && `, ${r.held.length} left as Serato has it`}
          {r.backup_dir && (
            <>
              . Backup in <span className="mono">{r.backup_dir}</span>
            </>
          )}
        </p>
      ))}
    </div>
  );
}

function SeratoSection({ running }: { running: RunningApps | null }) {
  const { plan: plans, report, busy, preview, apply } = useSyncPlan(SERATO);
  const seratoRunning = running?.serato ?? false;
  const noChanges = plans !== null && SERATO.upToDate(plans);

  return (
    <SyncTargetCard
      title="Serato"
      info="serato"
      app="serato"
      running={running}
      description="Each vibe becomes a crate under the Overtone crate; nested vibes become subcrates."
      actions={
        <>
          <PreviewButton busy={busy} onPreview={preview} />
          <ApplyButton
            busy={busy}
            disabled={plans === null || seratoRunning || noChanges}
            title={
              seratoRunning
                ? "Quit Serato first"
                : plans === null
                  ? "Preview the changes first"
                  : undefined
            }
            onApply={apply}
          />
        </>
      }
    >
      {plans?.length === 0 && (
        <p className="dim">No _Serato_ folders found for your library.</p>
      )}
      {noChanges &&
        plans &&
        plans.length > 0 &&
        plans.every((plan) => plan.reorders.length === 0) && (
          <p className="dim">Serato is already up to date.</p>
        )}
      {plans?.map((plan) => (
        <SeratoPlanView
          key={plan.serato_dir}
          plan={plan}
          busy={busy !== null}
        />
      ))}
      {report && <SeratoReportView report={report} />}
    </SyncTargetCard>
  );
}

const PREVIEW_LIMIT = 300;

function MirrorReportView({ report }: { report: MirrorReport }) {
  return (
    <div className="report" role="status">
      <p>
        {report.written.length} written, {report.unchanged.length} unchanged,{" "}
        {report.failed.length} failed
      </p>
      {report.failed.length > 0 && (
        <ul className="small">
          {report.failed.map((failure) => (
            <li key={failure.track_id}>
              <span className="mono">{fileName(failure.path)}</span>:{" "}
              {failure.message}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function TagMirrorSection() {
  const {
    plan: changes,
    report,
    busy,
    preview,
    apply,
  } = useSyncPlan(COMMENT_TAGS);
  // The backend writes files for one job at a time.
  const jobRunning = useJobs((s) => s.background.running || s.audit.running);
  const jobNote = jobRunning
    ? "Wait for the background job to finish"
    : undefined;

  return (
    <SyncTargetCard
      title="Comment tags"
      info="commentTags"
      description="Optional: mirror vibes as hashtags such as #dubs/deep in each file's Comment, for smart crates and CDJ screens."
      actions={
        <>
          <PreviewButton busy={busy} onPreview={preview} />
          <button
            type="button"
            className="btn btn-danger"
            disabled={
              busy !== null || jobRunning || !changes || changes.length === 0
            }
            title={jobNote}
            onClick={() => void apply()}
          >
            {busy === "write" ? "Writing…" : "Apply"}
          </button>
          <button
            type="button"
            className="btn"
            disabled={busy !== null || jobRunning}
            title={jobNote}
            onClick={() => void restoreCommentsWithConfirm()}
          >
            {busy === "restore" ? "Restoring…" : "Restore originals"}
          </button>
        </>
      }
    >
      <p className="banner banner-warn">
        This writes to your audio files' Comment tags. Only Overtone's own
        #tokens change; the rest of each Comment stays as it is.
      </p>
      {changes?.length === 0 && (
        <p className="dim">Every Comment already matches your vibes.</p>
      )}
      {changes && changes.length > 0 && (
        <table className="data-table">
          <thead>
            <tr>
              <th scope="col">File</th>
              <th scope="col">Before</th>
              <th scope="col">After</th>
            </tr>
          </thead>
          <tbody>
            {changes.slice(0, PREVIEW_LIMIT).map((change) => (
              <tr key={change.track_id}>
                <td className="truncate" title={change.path}>
                  {fileName(change.path)}
                </td>
                <td className="mono">
                  {change.before ?? <span className="dim">(empty)</span>}
                </td>
                <td className="mono">
                  {change.after ?? <span className="dim">(empty)</span>}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {changes && changes.length > PREVIEW_LIMIT && (
        <p className="dim">And {changes.length - PREVIEW_LIMIT} more files.</p>
      )}
      {report && <MirrorReportView report={report} />}
    </SyncTargetCard>
  );
}

/** Writes vibes as playlists into a rekordbox.xml that Rekordbox imports. */
export function RekordboxSection({ running }: { running: RunningApps | null }) {
  const { plan, report, busy, preview, apply } = useSyncPlan(REKORDBOX_XML);

  return (
    <SyncTargetCard
      title="Rekordbox"
      info="rekordboxXml"
      app="rekordbox"
      running={running}
      runningNote="Rekordbox is running. You can still export; import the file again in Rekordbox afterwards to see the changes."
      description="Each vibe becomes a playlist under an Overtone folder in a rekordbox.xml file that Rekordbox imports."
      actions={
        <>
          <PreviewButton busy={busy} onPreview={preview} />
          <button
            type="button"
            className="btn btn-primary"
            disabled={busy !== null || plan === null || !plan.changed}
            title={plan === null ? "Preview the export first" : undefined}
            onClick={() => void apply()}
          >
            {busy === "write" ? "Exporting…" : "Export"}
          </button>
        </>
      }
    >
      <p className="dim">
        In Rekordbox, open Preferences &gt; Advanced &gt; Database and set
        rekordbox xml &gt; Imported Library to this file, then import the
        Overtone playlists from the rekordbox xml section of the sidebar. Import
        again after each export.
      </p>
      {plan && (
        <div className="plan">
          <h3 className="plan-title truncate" title={plan.path}>
            {plan.path}
          </h3>
          <p className="dim num">
            {plan.playlist_count} playlists, {plan.track_count} tracks ·{" "}
            {!plan.exists
              ? "new file"
              : plan.changed
                ? "differs from the current file"
                : "already up to date"}
          </p>
          <PlaylistTable playlists={plan.playlists} />
        </div>
      )}
      {report && (
        <div className="report" role="status">
          <p>
            {report.changed
              ? `Wrote ${report.playlist_count} playlists with ${report.track_count} tracks to `
              : "Nothing changed in "}
            <span className="mono">{report.path}</span>
            {report.backup_path && (
              <>
                . Backup in <span className="mono">{report.backup_path}</span>
              </>
            )}
          </p>
          {report.changed && report.rekordbox_running && (
            <p>
              Rekordbox is running: import the file again to pick up the
              changes.
            </p>
          )}
        </div>
      )}
    </SyncTargetCard>
  );
}

const TAG_ACTION_LABELS: Record<RekordboxTagChange["action"], string> = {
  create: "New tag",
  update: "Update",
  unchanged: "Unchanged",
  delete: "Remove tag",
};

/** Writes vibes as My Tags in Rekordbox's own database. */
export function RekordboxTagsSection({
  running,
}: {
  running: RunningApps | null;
}) {
  const { plan, report, busy, preview, apply } = useSyncPlan(REKORDBOX_TAGS);
  const blocked =
    (running?.rekordbox ?? false) ||
    (plan !== null && (plan.rekordbox_running || plan.agent_running));
  const tagRows = plan?.tags.filter((tag) => tag.action !== "unchanged") ?? [];

  return (
    <SyncTargetCard
      title="Rekordbox My Tags"
      info="rekordboxTags"
      app="rekordbox"
      running={running}
      runningNote="Rekordbox is running. Quit it, including rekordboxAgent in the menu bar, before applying. You can still preview."
      description="Each vibe becomes a My Tag in an Overtone category of Rekordbox's own database, so you can filter by vibe without importing anything."
      actions={
        <>
          <PreviewButton busy={busy} onPreview={preview} />
          <ApplyButton
            busy={busy}
            disabled={plan === null || !plan.changed || blocked}
            title={
              plan === null
                ? "Preview the changes first"
                : blocked
                  ? "Quit Rekordbox and rekordboxAgent first"
                  : undefined
            }
            onApply={apply}
          />
        </>
      }
    >
      {plan && (
        <div className="plan">
          <h3 className="plan-title truncate" title={plan.db_path}>
            {plan.db_path}
          </h3>
          <p className="dim num">
            {plan.changed
              ? `${plan.added} tag assignments added, ${plan.removed} removed${
                  plan.create_category ? " · creates the Overtone category" : ""
                }`
              : "already up to date"}
          </p>
          {plan.agent_running && !plan.rekordbox_running && (
            <p className="banner banner-warn" role="note">
              rekordboxAgent is running. Quit it from the menu bar before
              applying.
            </p>
          )}
          {tagRows.length > 0 && (
            <table className="data-table">
              <thead>
                <tr>
                  <th scope="col">My Tag</th>
                  <th scope="col">Change</th>
                  <th scope="col" className="num">
                    Tracks after
                  </th>
                </tr>
              </thead>
              <tbody>
                {tagRows.map((tag) => (
                  <tr key={tag.name}>
                    <td className="truncate" title={tag.name}>
                      {tag.name}
                    </td>
                    <td>
                      {TAG_ACTION_LABELS[tag.action]}
                      {(tag.added > 0 || tag.removed > 0) &&
                        ` (+${tag.added} / -${tag.removed})`}
                    </td>
                    <td className="num">{tag.track_count}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {plan.skipped_tracks.length > 0 && (
            <details>
              <summary>
                {plan.skipped_tracks.length} tracks aren't in Rekordbox and are
                left out. Import them in Rekordbox, then sync again.
              </summary>
              <ul className="mono small">
                {plan.skipped_tracks.slice(0, 200).map((path) => (
                  <li key={path} className="truncate" title={path}>
                    {fileName(path)}
                  </li>
                ))}
              </ul>
            </details>
          )}
        </div>
      )}
      {report && (
        <div className="report" role="status">
          <p>
            {report.changed ? `Updated My Tags in ` : "Nothing changed in "}
            <span className="mono">{report.db_path}</span>
            {report.backup_dir && (
              <>
                . Backup in <span className="mono">{report.backup_dir}</span>
              </>
            )}
          </p>
        </div>
      )}
    </SyncTargetCard>
  );
}

/** Writes vibes as playlists into Traktor's collection.nml. */
export function TraktorSection({ running }: { running: RunningApps | null }) {
  const { plan, report, busy, preview, apply } = useSyncPlan(TRAKTOR);
  const traktorRunning = running?.traktor ?? false;

  return (
    <SyncTargetCard
      title="Traktor"
      info="traktor"
      app="traktor"
      running={running}
      runningNote="Traktor is running. Quit it before applying: Traktor rewrites its collection when it closes, which would undo the sync."
      description="Each vibe becomes a playlist under an Overtone folder in Traktor's collection. Your own playlists stay as they are."
      actions={
        <>
          <PreviewButton busy={busy} onPreview={preview} />
          <ApplyButton
            busy={busy}
            disabled={plan === null || !plan.changed || traktorRunning}
            title={
              plan === null
                ? "Preview the changes first"
                : traktorRunning
                  ? "Quit Traktor first"
                  : undefined
            }
            onApply={apply}
          />
        </>
      }
    >
      {plan && (
        <div className="plan">
          <h3 className="plan-title truncate" title={plan.collection}>
            {plan.collection}
          </h3>
          <p className="dim num">
            {plan.playlists.length} playlists, {plan.track_count} tracks ·{" "}
            {!plan.changed
              ? "already up to date"
              : plan.has_existing_folder
                ? "updates the Overtone folder"
                : "adds an Overtone folder"}
          </p>
          <PlaylistTable playlists={plan.playlists} />
          {plan.skipped_tracks.length > 0 && (
            <details>
              <summary>
                {plan.skipped_tracks.length} tracks aren't in Traktor's
                collection and are left out. Add them in Traktor, then sync
                again.
              </summary>
              <ul className="mono small">
                {plan.skipped_tracks.slice(0, 200).map((track) => (
                  <li
                    key={track.track_id}
                    className="truncate"
                    title={track.path}
                  >
                    {fileName(track.path)}
                  </li>
                ))}
              </ul>
            </details>
          )}
        </div>
      )}
      {report && (
        <div className="report" role="status">
          <p>
            {report.changed
              ? `Wrote ${report.playlist_count} playlists with ${report.track_count} tracks to `
              : "Nothing changed in "}
            <span className="mono">{report.collection}</span>
            {report.backup_path && (
              <>
                . Backup in <span className="mono">{report.backup_path}</span>
              </>
            )}
          </p>
        </div>
      )}
    </SyncTargetCard>
  );
}

/** Warns about tracks in vibes that DJ apps may refuse to import. */
function ImportWarning({ checks }: { checks: ImportCheck[] | null }) {
  if (!checks) return null;
  const problems = checks.filter(hasImportProblems).length;
  if (problems === 0) return null;
  return (
    <p className="banner banner-warn" role="note">
      {problems === 1
        ? "1 track in your vibes may not import into DJ apps"
        : `${problems} tracks in your vibes may not import into DJ apps`}{" "}
      (wrong extension, truncation, or broken tags). Syncing still includes
      them.{" "}
      <button
        type="button"
        className="link-button"
        onClick={() => {
          updateTable("library", { importProblems: true });
          setView("library");
        }}
      >
        Show them
      </button>
    </p>
  );
}

export function SyncView() {
  const visible = useUi((s) => s.view === "sync");
  const { running, runs, backups, preflight } = useSyncStatus();

  useEffect(() => {
    if (visible) refreshSyncStatus();
  }, [visible]);

  return (
    <div className="view scroll-view">
      <header className="view-header">
        <h1 className="view-title">Sync</h1>
        <RunningIndicators running={running} onRefresh={refreshSyncStatus} />
      </header>
      <p className="dim lead">
        Preview what changes in each DJ app, then apply. Overtone backs up every
        file before it writes.
      </p>
      <InterruptedSyncs onChanged={refreshSyncStatus} />
      <ImportWarning checks={preflight} />
      <SeratoSection running={running} />
      <RekordboxSection running={running} />
      <RekordboxTagsSection running={running} />
      <TraktorSection running={running} />
      <UsbExportSection />
      <TagMirrorSection />
      <SyncHistory
        runs={runs}
        backups={backups}
        onRestored={refreshSyncStatus}
      />
    </div>
  );
}
