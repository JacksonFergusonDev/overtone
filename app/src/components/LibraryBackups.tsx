import { open, save } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import type { BackupReason } from "../bindings/BackupReason";
import type { BackupStatus } from "../bindings/BackupStatus";
import type { OrganizationEvent } from "../bindings/OrganizationEvent";
import type { OrganizationKind } from "../bindings/OrganizationKind";
import type { RecoveryChange } from "../bindings/RecoveryChange";
import { backend, errorMessage } from "../lib/backend";
import { formatDateTime, plural } from "../lib/format";
import { confirmAction } from "../store/confirm";
import { refreshCached } from "../store/details";
import { loadMusicSummaries, reloadTracks } from "../store/library";
import { loadRoots } from "../store/libraryTasks";
import { useUi } from "../store/ui";

const MIB = 1024 * 1024;
const PAGE_SIZE = 50;
const archiveFilters = [
  {
    name: "Overtone library backup",
    extensions: ["overtone-backup", "sqlite"],
  },
];

const reasons: Record<BackupReason, string> = {
  automatic: "Automatic",
  manual: "Manual",
  before_migration: "Before migration",
  before_bulk_edit: "Before bulk edit",
  before_recovery: "Before recovery",
};

const kinds: Record<OrganizationKind, string> = {
  vibe: "Vibe",
  membership: "Membership",
  review: "Quality review",
  override: "Metadata override",
};

function historyValue(value: string | null, kind: OrganizationKind) {
  if (kind === "override" && value !== null) {
    try {
      const stored = JSON.parse(value) as {
        value: string | null;
        provider: string | null;
      };
      const text = stored.value ?? "Cleared";
      return stored.provider ? `${text} (${stored.provider})` : text;
    } catch {
      return value;
    }
  }
  return showValue(value, kind);
}

function showValue(value: string | null, kind: OrganizationKind) {
  if (kind !== "review") return value ?? "None";
  switch (value) {
    case "unreviewed":
      return "Unreviewed";
    case "verified_ok":
      return "Verified OK";
    case "replace_wanted":
      return "Replace wanted";
    default:
      return value ?? "None";
  }
}

function ChangeValues({
  previous,
  previousLabel,
  current,
  currentLabel = "Current",
}: {
  previous: string;
  previousLabel: string;
  current: string;
  currentLabel?: string;
}) {
  return (
    <dl className="backup-values">
      <div>
        <dt>{previousLabel}</dt>
        <dd>{previous}</dd>
      </div>
      <div>
        <dt>{currentLabel}</dt>
        <dd>{current}</dd>
      </div>
    </dl>
  );
}

function DifferenceList({
  preview,
  selected,
  disabled,
  onToggle,
}: {
  preview: RecoveryChange[];
  selected: Set<string>;
  disabled: boolean;
  onToggle: (id: string) => void;
}) {
  const [search, setSearch] = useState("");
  const [offset, setOffset] = useState(0);
  const matches = preview.filter(({ label, track_path, kind }) =>
    [label, track_path, kinds[kind]].some((value) =>
      value?.toLocaleLowerCase().includes(search.trim().toLocaleLowerCase()),
    ),
  );
  return (
    <div className="backup-preview">
      <label className="backup-field">
        Filter differences
        <input
          type="search"
          value={search}
          onChange={(event) => {
            setSearch(event.target.value);
            setOffset(0);
          }}
        />
      </label>
      <ul className="backup-list">
        {matches.slice(offset, offset + PAGE_SIZE).map((item) => (
          <li key={item.id}>
            <label className="backup-choice">
              <input
                type="checkbox"
                checked={selected.has(item.id)}
                disabled={disabled || item.unavailable !== null}
                onChange={() => onToggle(item.id)}
              />
              <span>
                {item.label}
                {item.kind !== "review" && (
                  <span className="dim"> · {kinds[item.kind]}</span>
                )}
              </span>
            </label>
            {item.track_path && (
              <p className="dim backup-path">{item.track_path}</p>
            )}
            <ChangeValues
              previous={showValue(item.snapshot, item.kind)}
              previousLabel="Snapshot"
              current={showValue(item.current, item.kind)}
            />
            {item.unavailable && <p className="dim">{item.unavailable}</p>}
          </li>
        ))}
      </ul>
      {matches.length === 0 && <p className="dim">No matching differences.</p>}
      {matches.length > PAGE_SIZE && (
        <div className="backup-actions">
          <button
            type="button"
            className="btn"
            disabled={offset === 0}
            onClick={() => setOffset(offset - PAGE_SIZE)}
          >
            Previous
          </button>
          <span className="dim">
            {offset + 1}–{Math.min(offset + PAGE_SIZE, matches.length)} of{" "}
            {matches.length}
          </span>
          <button
            type="button"
            className="btn"
            disabled={offset + PAGE_SIZE >= matches.length}
            onClick={() => setOffset(offset + PAGE_SIZE)}
          >
            Next
          </button>
        </div>
      )}
    </div>
  );
}

export function LibraryBackupsCard() {
  const visible = useUi((s) => s.view === "settings");
  const [mode, setMode] = useState<"snapshots" | "history">("snapshots");
  const [status, setStatus] = useState<BackupStatus | null>(null);
  const [snapshot, setSnapshot] = useState("");
  const [keep, setKeep] = useState("");
  const [limit, setLimit] = useState("");
  const [preview, setPreview] = useState<RecoveryChange[] | null>(null);
  const [selected, setSelected] = useState(new Set<string>());
  const [history, setHistory] = useState<OrganizationEvent[]>([]);
  const [moreHistory, setMoreHistory] = useState(false);
  const [kind, setKind] = useState<OrganizationKind | "">("");
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  const [notice, setNotice] = useState("");

  function acceptStatus(update: BackupStatus) {
    setKeep(String(update.policy.max_snapshots));
    setLimit(String(update.policy.max_bytes / MIB));
    setStatus(update);
    setSnapshot((previous) =>
      update.snapshots.some(({ id }) => previous === id)
        ? previous
        : (update.snapshots[0]?.id ?? ""),
    );
  }

  useEffect(() => {
    if (!visible) return;
    let disposed = false;
    void backend
      .libraryBackupStatus()
      .then((result) => {
        if (!disposed) acceptStatus(result);
      })
      .catch((error: unknown) => {
        if (!disposed) setFailure(errorMessage(error));
      });
    return () => {
      disposed = true;
    };
  }, [visible]);

  async function run(operation: () => Promise<void>) {
    setBusy(true);
    setFailure("");
    setNotice("");
    try {
      await operation();
    } catch (error) {
      setFailure(errorMessage(error));
    } finally {
      setBusy(false);
    }
  }

  function clearPreview() {
    setPreview(null);
    setSelected(new Set());
  }

  function chooseSnapshot(id: string) {
    setSnapshot(id);
    clearPreview();
    setFailure("");
    setNotice("");
  }

  function showHistory(filter: OrganizationKind | "", before?: number) {
    return run(async () => {
      const events = await backend.libraryOrganizationHistory(
        before,
        filter || undefined,
      );
      setHistory((previous) =>
        before === undefined ? events : [...previous, ...events],
      );
      setMoreHistory(events.length === PAGE_SIZE);
    });
  }

  async function savePolicy() {
    if (!status) return;
    const maxSnapshots = Number(keep);
    const maxBytes = Number(limit) * MIB;
    if (
      !Number.isSafeInteger(maxSnapshots) ||
      maxSnapshots < 1 ||
      maxSnapshots > 0xffffffff ||
      !Number.isSafeInteger(maxBytes) ||
      maxBytes < MIB
    ) {
      setFailure(
        "Enter a positive snapshot count and a storage limit of at least 1 MiB.",
      );
      return;
    }
    if (
      (maxSnapshots < status.policy.max_snapshots ||
        maxBytes < status.policy.max_bytes) &&
      !(await confirmAction({
        title: "Reduce backup retention?",
        body: "Overtone will remove older snapshots that exceed the new limits.",
        confirmLabel: "Save limits",
        danger: true,
      }))
    )
      return;
    await run(async () => {
      acceptStatus(
        await backend.setLibraryBackupPolicy({
          max_snapshots: maxSnapshots,
          max_bytes: maxBytes,
        }),
      );
      clearPreview();
      setNotice("Backup limits saved.");
    });
  }

  async function recover() {
    if (
      !(await confirmAction({
        title: "Recover selected changes?",
        body: `Recover ${plural(selected.size, "change")} from this snapshot. Overtone will first save the current library.`,
        confirmLabel: "Recover changes",
      }))
    )
      return;
    await run(async () => {
      const result = await backend.recoverLibraryOrganization(snapshot, [
        ...selected,
      ]);
      clearPreview();
      setNotice(`Recovered ${plural(result.applied, "change")}.`);
      await Promise.all([
        reloadTracks(),
        backend.libraryBackupStatus().then(acceptStatus),
      ]);
      await refreshCached();
    });
  }

  function exportArchive(id?: string) {
    return run(async () => {
      const file = await save({
        defaultPath: "Overtone Library.overtone-backup",
        filters: archiveFilters,
      });
      if (!file) return;
      await backend.exportLibraryArchive(file, id);
      setNotice("Library archive exported and verified.");
    });
  }

  function importArchive() {
    return run(async () => {
      const file = await open({ multiple: false, filters: archiveFilters });
      if (typeof file !== "string") return;
      if (
        !(await confirmAction({
          title: "Import this library archive?",
          body: "Overtone can import a library archive into a new, empty library. Keep the music separately and make it available at its saved paths. Pair your companion devices again after import.",
          confirmLabel: "Import library",
        }))
      )
        return;
      await backend.importLibraryArchive(file);
      clearPreview();
      setNotice("Library archive imported.");
      await Promise.all([
        reloadTracks(),
        loadRoots(),
        loadMusicSummaries(),
        backend.libraryBackupStatus().then(acceptStatus),
      ]);
      await refreshCached();
    });
  }

  return (
    <section
      className="card library-backups"
      aria-labelledby="library-backup-title"
      aria-busy={busy}
    >
      <h2 id="library-backup-title">Library backups</h2>
      <p className="dim">
        Save and recover your library organization. Archives include library
        data and history. Keep your audio files separately.
      </p>
      <div className="backup-actions" role="group" aria-label="Backup views">
        <button
          type="button"
          className="btn"
          aria-pressed={mode === "snapshots"}
          disabled={busy}
          onClick={() => setMode("snapshots")}
        >
          Snapshots
        </button>
        <button
          type="button"
          className="btn"
          aria-pressed={mode === "history"}
          disabled={busy}
          onClick={() => {
            setMode("history");
            void showHistory(kind);
          }}
        >
          Change history
        </button>
      </div>
      {failure && (
        <p className="banner banner-warn" role="alert">
          {failure}
        </p>
      )}
      {notice && <p role="status">{notice}</p>}
      {busy && (
        <p className="dim" role="status">
          Working on library backups…
        </p>
      )}
      <div className="backup-content" hidden={mode !== "snapshots"}>
        <div className="backup-actions">
          <button
            type="button"
            className="btn"
            disabled={busy}
            onClick={() =>
              void run(async () => {
                const copy = await backend.createLibraryBackup();
                acceptStatus(await backend.libraryBackupStatus());
                chooseSnapshot(copy.id);
                setNotice("Snapshot saved.");
              })
            }
          >
            Create snapshot
          </button>
          <button
            type="button"
            className="btn"
            disabled={busy}
            onClick={() => void exportArchive()}
          >
            Export library
          </button>
          <button
            type="button"
            className="btn"
            disabled={busy}
            onClick={() => void importArchive()}
          >
            Import library
          </button>
        </div>
        {status && (
          <>
            <form
              className="backup-actions"
              onSubmit={(event) => {
                event.preventDefault();
                void savePolicy();
              }}
            >
              <label className="backup-field">
                Snapshots to keep
                <input
                  type="number"
                  inputMode="numeric"
                  min={1}
                  step={1}
                  value={keep}
                  disabled={busy}
                  onChange={(event) => setKeep(event.target.value)}
                />
              </label>
              <label className="backup-field">
                Storage limit (MiB)
                <input
                  type="number"
                  inputMode="numeric"
                  min={1}
                  step={1}
                  value={limit}
                  disabled={busy}
                  onChange={(event) => setLimit(event.target.value)}
                />
              </label>
              <button
                type="submit"
                className="btn"
                disabled={
                  busy ||
                  (Number(keep) === status.policy.max_snapshots &&
                    Number(limit) * MIB === status.policy.max_bytes)
                }
              >
                Save limits
              </button>
            </form>
            <p className="dim">
              The latest snapshot is kept even if it exceeds the storage limit.
            </p>
          </>
        )}
        {status && status.snapshots.length === 0 && (
          <p className="dim">No snapshots yet.</p>
        )}
        {status && status.snapshots.length > 0 && (
          <>
            <label className="backup-field backup-picker">
              Snapshot
              <select
                value={snapshot}
                disabled={busy}
                onChange={(event) => chooseSnapshot(event.target.value)}
              >
                {status.snapshots.map(({ id, created_at, reason, bytes }) => (
                  <option value={id} key={id}>
                    {formatDateTime(created_at)} · {reasons[reason]} ·{" "}
                    {(bytes / MIB).toFixed(1)} MiB
                  </option>
                ))}
              </select>
            </label>
            <div className="backup-actions">
              <button
                type="button"
                className="btn"
                disabled={busy || !snapshot}
                onClick={() =>
                  void run(async () => {
                    clearPreview();
                    setPreview(await backend.previewLibraryRecovery(snapshot));
                  })
                }
              >
                Compare with current library
              </button>
              <button
                type="button"
                className="btn"
                disabled={busy || !snapshot}
                onClick={() =>
                  void run(async () => {
                    await backend.verifyLibraryBackup(snapshot);
                    setNotice(
                      "Snapshot restored successfully in a temporary library.",
                    );
                  })
                }
              >
                Verify
              </button>
              <button
                type="button"
                className="btn"
                disabled={busy || !snapshot}
                onClick={() => void exportArchive(snapshot)}
              >
                Export snapshot
              </button>
            </div>
          </>
        )}
        {preview?.length === 0 && (
          <p className="dim">No organization differences.</p>
        )}
        {preview && preview.length > 0 && (
          <>
            <p className="dim">
              For a deleted or moved branch, select the related Vibes and the
              memberships you want to recover.
            </p>
            <DifferenceList
              key={snapshot}
              preview={preview}
              selected={selected}
              disabled={busy}
              onToggle={(id) =>
                setSelected((previous) => {
                  const next = new Set(previous);
                  if (next.has(id)) next.delete(id);
                  else next.add(id);
                  return next;
                })
              }
            />
            <button
              type="button"
              className="btn btn-primary"
              disabled={busy || selected.size === 0}
              onClick={() => void recover()}
            >
              Recover selected{selected.size > 0 ? ` (${selected.size})` : ""}
            </button>
          </>
        )}
      </div>
      <div className="backup-content" hidden={mode !== "history"}>
        <label className="backup-field">
          Change type
          <select
            value={kind}
            disabled={busy}
            onChange={(event) => {
              const filter = event.target.value as OrganizationKind | "";
              setKind(filter);
              setHistory([]);
              void showHistory(filter);
            }}
          >
            <option value="">All changes</option>
            {Object.entries(kinds).map(([id, label]) => (
              <option key={id} value={id}>
                {label}
              </option>
            ))}
          </select>
        </label>
        {!busy && history.length === 0 && (
          <p className="dim">No changes recorded.</p>
        )}
        <ul className="backup-list">
          {history.map((event) => (
            <li key={event.id}>
              <p>
                {event.label}{" "}
                <span className="dim">
                  {" "}
                  · {formatDateTime(event.occurred_at)}
                </span>
              </p>
              {event.track_path && (
                <p className="dim backup-path">{event.track_path}</p>
              )}
              <ChangeValues
                previous={historyValue(event.previous, event.kind)}
                previousLabel="Before"
                current={historyValue(event.current, event.kind)}
                currentLabel="After"
              />
            </li>
          ))}
        </ul>
        {moreHistory && (
          <button
            type="button"
            className="btn"
            disabled={busy}
            onClick={() => void showHistory(kind, history.at(-1)?.id)}
          >
            Older changes
          </button>
        )}
      </div>
    </section>
  );
}
