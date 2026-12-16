import { open } from "@tauri-apps/plugin-dialog";
import { FolderOpen, Link2Off, RefreshCw, Search, Square } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { backend, errorMessage } from "../lib/backend";
import { parsePairingLink } from "../lib/companion";
import { formatBytes } from "../lib/format";
import { isAndroid } from "../lib/platform";
import type {
  MirrorPreview,
  MirrorProgress,
  MirrorStatus,
  ServerMirrorReport,
} from "../lib/types";
import { confirmAction } from "../store/confirm";
import { reloadTracks } from "../store/library";
import { notify, notifyError } from "../store/toasts";
import { useUi } from "../store/ui";
import { RejectedEdits } from "./RejectedEdits";

const DEVICE_NAME = "Mac mirror";

function plural(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? "" : "s"}`;
}

function reportMessage(report: ServerMirrorReport): string {
  const parts = [
    `Downloaded ${plural(report.downloaded, "track")}`,
    `linked ${plural(report.linked, "track you already had")}`,
  ];
  if (report.superseded > 0) parts.push(`${report.superseded} replaced`);
  if (report.edits_sent > 0)
    parts.push(`sent ${plural(report.edits_sent, "edit")}`);
  let text = `${parts.join(", ")}.`;
  if (report.edits_rejected > 0)
    text += ` The server didn't take ${plural(report.edits_rejected, "edit")}: see the list in this card.`;
  if (report.out_of_space && report.downloaded === 0) {
    return "Nothing was downloaded: the files don't fit on the disk. Choose fewer Vibes or free up space.";
  }
  if (report.out_of_space) {
    return `${text} Stopped: the disk is too full for the next file.`;
  }
  if (report.cancelled) return `${text} Stopped before the end.`;
  if (report.failed.length > 0) {
    return `${text} ${plural(report.failed.length, "track")} failed: ${report.failed[0].reason}`;
  }
  return text;
}

async function chooseFolder(): Promise<string | null> {
  try {
    const picked = await open({
      directory: true,
      multiple: false,
      title: "Choose the mirror folder",
    });
    return typeof picked === "string" ? picked : null;
  } catch (error) {
    notifyError(`Couldn't use the folder picker: ${errorMessage(error)}`);
    return null;
  }
}

function SetUp({ onDone }: { onDone: () => void }) {
  const [address, setAddress] = useState("");
  const [code, setCode] = useState("");
  const [root, setRoot] = useState("");
  const [busy, setBusy] = useState(false);

  // A pairing link pasted from the server's QR text fills in both fields.
  const changeAddress = (text: string) => {
    const link = parsePairingLink(text.trim());
    if (link) {
      setAddress(link.urls.join(", "));
      setCode(link.code);
    } else {
      setAddress(text);
    }
  };

  const pair = async () => {
    setBusy(true);
    try {
      const urls = address
        .split(",")
        .map((u) => u.trim())
        .filter(Boolean);
      await backend.mirrorPair(urls, code, DEVICE_NAME, root);
      notify("Paired with the server. Choose what to mirror.");
      onDone();
    } catch (error) {
      notifyError(`Couldn't pair with the server: ${errorMessage(error)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <form
      className="companion-pair-form"
      onSubmit={(event) => {
        event.preventDefault();
        void pair();
      }}
    >
      <p className="dim">
        On the server, run <code>overtone-server pair</code> and enter the
        address and code it shows. You can also paste the pairing link.
      </p>
      <label className="field">
        <span>Server address</span>
        <input
          aria-label="Server address"
          value={address}
          onChange={(e) => changeAddress(e.target.value)}
          placeholder="https://pi.example.ts.net"
        />
      </label>
      <label className="field">
        <span>6-digit pairing code</span>
        <input
          aria-label="Server pairing code"
          inputMode="numeric"
          maxLength={6}
          value={code}
          onChange={(e) => setCode(e.target.value)}
        />
      </label>
      <div className="details-actions">
        <button
          type="button"
          className="btn"
          disabled={busy}
          onClick={() => void chooseFolder().then((p) => p && setRoot(p))}
        >
          <FolderOpen size={14} aria-hidden="true" />
          Choose mirror folder
        </button>
        <span className="mono">{root || "No folder chosen"}</span>
      </div>
      <div className="details-actions">
        <button
          type="submit"
          className="btn btn-primary"
          disabled={busy || !address.trim() || code.length !== 6 || !root}
        >
          Pair with the server
        </button>
      </div>
    </form>
  );
}

function Mirror({
  status,
  onChanged,
}: {
  status: MirrorStatus;
  onChanged: () => void;
}) {
  const { host, config } = status;
  const [preview, setPreview] = useState<MirrorPreview | null>(null);
  const [progress, setProgress] = useState<MirrorProgress | null>(null);
  const [busy, setBusy] = useState(false);
  const [running, setRunning] = useState(false);

  const saveScope = async (
    allTracks: boolean,
    vibeSlugs: string[],
    root = config.root,
  ) => {
    try {
      await backend.mirrorSetScope(host.host_id, root, allTracks, vibeSlugs);
      setPreview(null);
      onChanged();
    } catch (error) {
      notifyError(`Couldn't save the choice: ${errorMessage(error)}`);
    }
  };

  const chooseScope = async (allTracks: boolean) => {
    if (allTracks) {
      const ok = await confirmAction({
        title: "Mirror every track?",
        body: "A full mirror of a large lossless library can take hundreds of gigabytes. Use Check the server first to see the size.",
        confirmLabel: "Mirror everything",
      });
      if (!ok) return;
    }
    await saveScope(allTracks, config.vibe_slugs);
  };

  const toggleVibe = (slug: string) => {
    const next = config.vibe_slugs.includes(slug)
      ? config.vibe_slugs.filter((s) => s !== slug)
      : [...config.vibe_slugs, slug];
    void saveScope(config.all_tracks, next);
  };

  const check = async () => {
    setBusy(true);
    try {
      setPreview(await backend.mirrorPreview(host.host_id));
    } catch (error) {
      notifyError(`Couldn't check the server: ${errorMessage(error)}`);
    } finally {
      setBusy(false);
    }
  };

  const run = async () => {
    setBusy(true);
    setRunning(true);
    setProgress(null);
    try {
      const report = await backend.mirrorRun(host.host_id, setProgress);
      await reloadTracks();
      setPreview(null);
      onChanged();
      notify(reportMessage(report));
    } catch (error) {
      notifyError(`Couldn't mirror: ${errorMessage(error)}`);
    } finally {
      setBusy(false);
      setRunning(false);
      setProgress(null);
    }
  };

  const unlink = async () => {
    const unsent =
      status.pending_ops > 0
        ? ` ${plural(status.pending_ops, "edit")} you haven't sent to it will be lost there: use Mirror now first to send them.`
        : "";
    const ok = await confirmAction({
      title: `Stop mirroring ${host.name}?`,
      body: `Your mirrored files and their tracks stay exactly where they are. Overtone just stops syncing with the server.${unsent}`,
      confirmLabel: "Stop mirroring",
      danger: true,
    });
    if (!ok) return;
    try {
      await backend.mirrorUnlink(host.host_id);
      onChanged();
      notify(`Stopped mirroring ${host.name}. Your files are untouched.`);
    } catch (error) {
      notifyError(`Couldn't unlink: ${errorMessage(error)}`);
    }
  };

  const plan = preview?.plan;
  const toDownload = plan ? plan.download.length + plan.superseded.length : 0;
  const tooBig =
    preview?.free_bytes != null && preview.download_bytes > preview.free_bytes;
  const slugs = new Set([
    ...config.vibe_slugs,
    ...(preview?.server_vibes.map((v) => v.slug) ?? []),
  ]);
  const vibeName = (slug: string) =>
    preview?.server_vibes.find((v) => v.slug === slug)?.path ?? slug;

  return (
    <div className="companion-host">
      <dl className="facts">
        <div>
          <dt>Server</dt>
          <dd>{host.name}</dd>
        </div>
        <div>
          <dt>Mirror folder</dt>
          <dd className="mono">{config.root}</dd>
        </div>
        <div>
          <dt>Mirrored tracks</dt>
          <dd className="num">{status.linked}</dd>
        </div>
        <div>
          <dt>Edits to send</dt>
          <dd className="num">{status.pending_ops}</dd>
        </div>
      </dl>

      <fieldset className="companion-prefs" disabled={busy}>
        <legend>What to mirror</legend>
        <label>
          <input
            type="radio"
            name="mirror-scope"
            checked={!config.all_tracks}
            onChange={() => void chooseScope(false)}
          />{" "}
          The Vibes I choose
        </label>
        <label>
          <input
            type="radio"
            name="mirror-scope"
            checked={config.all_tracks}
            onChange={() => void chooseScope(true)}
          />{" "}
          Everything on the server
        </label>
        {!config.all_tracks && (
          <div className="vibe-chip-list">
            {[...slugs].map((slug) => (
              <label key={slug}>
                <input
                  type="checkbox"
                  checked={config.vibe_slugs.includes(slug)}
                  onChange={() => toggleVibe(slug)}
                />{" "}
                {vibeName(slug)}
              </label>
            ))}
            {slugs.size === 0 && (
              <span className="dim">
                Use Check the server to see its Vibes.
              </span>
            )}
          </div>
        )}
      </fieldset>

      <div className="details-actions">
        <button
          type="button"
          className="btn"
          disabled={busy}
          onClick={() => void check()}
        >
          <Search size={14} aria-hidden="true" />
          Check the server
        </button>
        <button
          type="button"
          className="btn btn-primary"
          disabled={busy || tooBig}
          onClick={() => void run()}
        >
          <RefreshCw size={14} aria-hidden="true" />
          Mirror now
        </button>
        {running && (
          <button
            type="button"
            className="btn"
            onClick={() => void backend.mirrorCancel()}
          >
            <Square size={14} aria-hidden="true" />
            Stop
          </button>
        )}
        <button
          type="button"
          className="btn"
          disabled={busy}
          onClick={() => void unlink()}
        >
          <Link2Off size={14} aria-hidden="true" />
          Stop mirroring
        </button>
      </div>

      {running && (
        <p role="status">
          {progress && progress.total > 0
            ? `Downloading ${progress.done + 1} of ${progress.total}: ${progress.file_name}`
            : "Starting"}
        </p>
      )}

      {plan && (
        <p role="status">
          {toDownload === 0
            ? "Nothing to download."
            : `${plural(toDownload, "track")} to download (${formatBytes(preview.download_bytes)}).`}{" "}
          {plan.link.length > 0 &&
            `${plural(plan.link.length, "track")} you already have will be linked. `}
          {`${plan.already} already mirrored.`}
          {preview.free_bytes != null &&
            ` ${formatBytes(preview.free_bytes)} free.`}
          {tooBig && " That does not fit. Choose fewer Vibes or free up space."}
        </p>
      )}
      {plan && plan.unmatched.length > 0 && (
        <section className="companion-rejected" aria-label="Tracks to sort out">
          <h4>Tracks to sort out</h4>
          <ul>
            {plan.unmatched.map((u) => (
              <li key={u.remote_track_id}>
                <span>
                  {u.file_name}: {u.reason}
                </span>
              </li>
            ))}
          </ul>
        </section>
      )}

      <RejectedEdits
        title="Edits the server didn't take"
        hint="These were made on this Mac, but the server had a newer edit to the same thing, or no longer has it. They are kept for 30 days."
        edits={status.rejected_ops}
        disabled={busy}
        onDismissed={onChanged}
      />

      {status.superseded.length > 0 && (
        <section
          className="companion-rejected"
          aria-label="Replaced on the server"
        >
          <h4>Replaced on the server</h4>
          <p className="dim">
            The server has different audio for these now. The new audio came as
            a new file, and these stay for you to decide about.
          </p>
          <ul className="mono">
            {status.superseded.map((t) => (
              <li key={t.track_id}>
                <span>{t.path}</span>
              </li>
            ))}
          </ul>
        </section>
      )}
      {status.gone.length > 0 && (
        <section
          className="companion-rejected"
          aria-label="Removed from the server"
        >
          <h4>Removed from the server</h4>
          <p className="dim">
            The server no longer has these. Overtone never deletes your files,
            so they stay here.
          </p>
          <ul className="mono">
            {status.gone.map((t) => (
              <li key={t.track_id}>
                <span>{t.path}</span>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

/**
 * Settings card for mirroring a home server's library onto this Mac. A phone
 * has no mirror, and no command to ask for one.
 */
export function MirrorCard({ onChanged }: { onChanged?: () => void }) {
  return isAndroid() ? null : <DesktopMirrorCard onChanged={onChanged} />;
}

function DesktopMirrorCard({ onChanged }: { onChanged?: () => void }) {
  const visible = useUi((s) => s.view === "settings");
  const [statuses, setStatuses] = useState<MirrorStatus[] | null>(null);

  const refresh = useCallback(() => {
    backend.mirrorStatus().then(setStatuses, (error: unknown) => {
      notifyError(`Couldn't load the mirror: ${errorMessage(error)}`);
    });
  }, []);

  // Edits made in other views change how many wait to be sent.
  useEffect(() => {
    if (visible) refresh();
  }, [visible, refresh]);

  const changed = () => {
    refresh();
    onChanged?.();
  };

  return (
    <section className="card" aria-labelledby="settings-mirror">
      <header className="card-header">
        <div>
          <h2 id="settings-mirror">Home server mirror</h2>
        </div>
      </header>
      <p className="dim">
        Keep real copies of a home server&apos;s tracks in a folder on this Mac,
        so Serato, Rekordbox, and Traktor can use them. Overtone only adds
        files: it never deletes, replaces, or moves one. While this Mac mirrors
        a server, it stops hosting for phones.
      </p>
      {statuses?.length === 0 && <SetUp onDone={changed} />}
      {statuses?.map((status) => (
        <Mirror key={status.host.host_id} status={status} onChanged={changed} />
      ))}
    </section>
  );
}
