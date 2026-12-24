import { open } from "@tauri-apps/plugin-dialog";
import {
  FolderOpen,
  Link2Off,
  RefreshCw,
  Search,
  Square,
  Wifi,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { backend, errorMessage } from "../lib/backend";
import { parsePairingLink } from "../lib/companion";
import { formatBytes } from "../lib/format";
import { isAndroid } from "../lib/platform";
import type {
  MirrorPreview,
  MirrorProgress,
  MirrorStatus,
  MirrorVibe,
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

function missingVibeSentence(name: string): string {
  const sentence = name.charAt(0).toUpperCase() + name.slice(1);
  return `${sentence} is no longer on the server, so nothing is mirrored for it.`;
}

function reportMessage(report: ServerMirrorReport): string {
  const parts = [
    `Downloaded ${plural(report.downloaded, "track")}`,
    `linked ${plural(report.linked, "track you already had")}`,
  ];
  if (report.moved > 0)
    parts.push(`${plural(report.moved, "track")} moved on the server`);
  if (report.superseded > 0) parts.push(`${report.superseded} replaced`);
  if (report.edits_sent > 0)
    parts.push(`sent ${plural(report.edits_sent, "edit")}`);
  let text = `${parts.join(", ")}.`;
  if (report.edits_rejected > 0)
    text += ` The server didn't take ${plural(report.edits_rejected, "edit")}: see the list in this card.`;
  for (const slug of report.missing_vibes) {
    text += ` ${missingVibeSentence(slug)}`;
  }
  if (report.stopped) return `${text} Stopped: ${report.stopped}`;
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

function progressText(progress: MirrorProgress | null): string {
  if (!progress || progress.total === 0) return "Starting";
  // The last report comes after the last file.
  if (progress.done >= progress.total) return "Finishing";
  return `Downloading ${progress.done + 1} of ${progress.total}: ${progress.file_name}`;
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
        {root ? (
          <span className="mono">{root}</span>
        ) : (
          <span className="dim">No folder chosen</span>
        )}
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

/** Asks for a server's new address, or a new code, without losing the mirror. */
function ReconnectForm({
  host,
  busy,
  onSubmit,
}: {
  host: MirrorStatus["host"];
  busy: boolean;
  onSubmit: (addresses: string[], code: string) => void;
}) {
  const [address, setAddress] = useState(host.base_url);
  const [code, setCode] = useState("");
  const [problem, setProblem] = useState<string | null>(null);

  // A pairing link pasted from the server's QR text fills in both fields, if
  // it is for this server. The field holds the old address, so a link pasted
  // into it arrives after that text.
  const changeAddress = (text: string) => {
    const start = text.indexOf("overtone://");
    const link = parsePairingLink(text.slice(Math.max(start, 0)).trim());
    if (!link) {
      setAddress(text);
      setProblem(null);
    } else if (link.hostId !== host.host_id) {
      setProblem(`That pairing link is for another server, not ${host.name}.`);
    } else {
      setAddress(link.urls.join(", "));
      setCode(link.code);
      setProblem(null);
    }
  };

  return (
    <form
      className="companion-pair-form"
      onSubmit={(event) => {
        event.preventDefault();
        onSubmit(
          address
            .split(",")
            .map((u) => u.trim())
            .filter(Boolean),
          code.trim(),
        );
      }}
    >
      <p className="dim">
        Use this when the server has a new address, or was reset or stopped
        accepting this Mac. Your folder, Vibe choices, and unsent edits stay.
      </p>
      <label className="field">
        <span>Server address</span>
        <input
          aria-label="New server address"
          value={address}
          onChange={(e) => changeAddress(e.target.value)}
          required
        />
      </label>
      <label className="field">
        <span>New 6-digit pairing code (only if the server asks for one)</span>
        <input
          aria-label="New pairing code"
          inputMode="numeric"
          maxLength={6}
          value={code}
          onChange={(e) => setCode(e.target.value)}
        />
      </label>
      {problem && <p role="alert">{problem}</p>}
      <div className="details-actions">
        <button
          type="submit"
          className="btn btn-primary"
          disabled={
            busy ||
            !address.trim() ||
            (code.trim() !== "" && code.trim().length !== 6)
          }
        >
          {code.trim() ? "Pair again" : "Save address"}
        </button>
      </div>
    </form>
  );
}

/** What is chosen to mirror, as the user sees it right now. */
interface Choice {
  all: boolean;
  slugs: string[];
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
  // The server's Vibes live apart from the plan: a change of choice makes the
  // plan stale, but the list to choose from stays.
  const [serverVibes, setServerVibes] = useState<MirrorVibe[]>([]);
  const [missingVibes, setMissingVibes] = useState<string[]>([]);
  const [progress, setProgress] = useState<MirrorProgress | null>(null);
  const [busy, setBusy] = useState(false);
  const [running, setRunning] = useState(false);
  const [reconnecting, setReconnecting] = useState(false);

  // A click shows at once. Each change is built on the latest choice, not on
  // the last one loaded, and saved in order, so quick clicks all count.
  const [choice, setChoice] = useState<Choice>({
    all: config.all_tracks,
    slugs: config.vibe_slugs,
  });
  const latest = useRef(choice);
  const stored = useRef(choice);
  const queue = useRef<Promise<void>>(Promise.resolve());
  const inFlight = useRef(0);
  const [saving, setSaving] = useState(0);

  useEffect(() => {
    latest.current = choice;
  }, [choice]);
  useEffect(() => {
    stored.current = { all: config.all_tracks, slugs: config.vibe_slugs };
  }, [config]);

  // What the backend holds changes by itself too: a pass follows a Vibe the
  // server renamed. It is taken over unless a click is still being saved.
  const [seen, setSeen] = useState(config);
  if (config !== seen) {
    setSeen(config);
    if (saving === 0) {
      setChoice({ all: config.all_tracks, slugs: config.vibe_slugs });
    }
  }

  const change = (next: Choice) => {
    latest.current = next;
    setChoice(next);
    setPreview(null);
    inFlight.current += 1;
    setSaving((n) => n + 1);
    queue.current = queue.current.then(async () => {
      try {
        const saved = await backend.mirrorSetScope(
          host.host_id,
          config.root,
          next.all,
          next.slugs,
        );
        stored.current = {
          all: saved.config.all_tracks,
          slugs: saved.config.vibe_slugs,
        };
        onChanged();
      } catch (error) {
        notifyError(`Couldn't save the choice: ${errorMessage(error)}`);
        // Back to what is stored, unless a later click has more to say.
        if (inFlight.current === 1) {
          latest.current = stored.current;
          setChoice(stored.current);
        }
      } finally {
        inFlight.current -= 1;
        setSaving((n) => n - 1);
      }
    });
  };

  const chooseScope = async (all: boolean) => {
    if (all) {
      const ok = await confirmAction({
        title: "Mirror every track?",
        body: "A full mirror of a large lossless library can take hundreds of gigabytes. Use Check the server first to see the size.",
        confirmLabel: "Mirror everything",
      });
      if (!ok) return;
    }
    change({ all, slugs: latest.current.slugs });
  };

  const toggleVibe = (slug: string) => {
    const { all, slugs } = latest.current;
    change({
      all,
      slugs: slugs.includes(slug)
        ? slugs.filter((s) => s !== slug)
        : [...slugs, slug],
    });
  };

  const check = async () => {
    setBusy(true);
    try {
      const checked = await backend.mirrorPreview(host.host_id);
      setPreview(checked);
      setServerVibes(checked.server_vibes);
      setMissingVibes(checked.plan.missing_vibes);
      // Looking at the server may have saved a Vibe that was renamed there.
      onChanged();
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
      setMissingVibes(report.missing_vibes);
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

  const reconnect = async (addresses: string[], code: string) => {
    setBusy(true);
    try {
      await backend.mirrorReconnect(host.host_id, addresses, code || null);
      setReconnecting(false);
      onChanged();
      notify(
        code
          ? `Paired again with ${host.name}.`
          : `Reconnected to ${host.name}.`,
      );
    } catch (error) {
      notifyError(`Couldn't reconnect: ${errorMessage(error)}`);
    } finally {
      setBusy(false);
    }
  };

  const unlink = async () => {
    const unsent =
      status.pending_ops > 0
        ? ` ${plural(status.pending_ops, "edit")} you haven't sent to it will be lost there: use Mirror now first to send them.`
        : "";
    const ok = await confirmAction({
      title: `Stop mirroring ${host.name}?`,
      body: `Your mirrored files and their tracks stay exactly where they are. Overtone just stops syncing with the server.${unsent} If only its address changed, use Reconnect instead.`,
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
  const toLink = plan ? plan.link.length + plan.replaced.length : 0;
  const tooBig = preview != null && !preview.fits;
  const slugs = new Set([...choice.slugs, ...serverVibes.map((v) => v.slug)]);
  const vibeName = (slug: string) =>
    serverVibes.find((v) => v.slug === slug)?.path ?? slug;
  // Only what is chosen counts: a Vibe the user took out needs no warning.
  const missing = choice.all
    ? []
    : missingVibes.filter((slug) => choice.slugs.includes(slug));
  // The server must not be asked while a choice is still on its way to being
  // saved: the pass would use the old one.
  const waiting = busy || saving > 0;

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
            checked={!choice.all}
            onChange={() => void chooseScope(false)}
          />{" "}
          The Vibes I choose
        </label>
        <label>
          <input
            type="radio"
            name="mirror-scope"
            checked={choice.all}
            onChange={() => void chooseScope(true)}
          />{" "}
          Everything on the server
        </label>
        {!choice.all && (
          <div className="vibe-chip-list">
            {[...slugs].map((slug) => (
              <label key={slug}>
                <input
                  type="checkbox"
                  checked={choice.slugs.includes(slug)}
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
          disabled={waiting}
          onClick={() => void check()}
        >
          <Search size={14} aria-hidden="true" />
          Check the server
        </button>
        <button
          type="button"
          className="btn btn-primary"
          disabled={waiting || tooBig}
          onClick={() => void run()}
        >
          <RefreshCw size={14} aria-hidden="true" />
          Mirror now
        </button>
        {running && (
          <button
            type="button"
            className="btn"
            onClick={() =>
              void backend
                .mirrorCancel()
                .catch((error: unknown) =>
                  notifyError(
                    `Couldn't stop the mirror: ${errorMessage(error)}`,
                  ),
                )
            }
          >
            <Square size={14} aria-hidden="true" />
            Stop
          </button>
        )}
        <button
          type="button"
          className="btn"
          aria-expanded={reconnecting}
          disabled={busy}
          onClick={() => setReconnecting(!reconnecting)}
        >
          <Wifi size={14} aria-hidden="true" />
          Reconnect
        </button>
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

      {reconnecting && (
        <ReconnectForm
          host={host}
          busy={busy}
          onSubmit={(addresses, code) => void reconnect(addresses, code)}
        />
      )}

      {running && <p role="status">{progressText(progress)}</p>}

      {plan && (
        <p role="status">
          {toDownload === 0
            ? "Nothing to download."
            : `${plural(toDownload, "track")} to download (${formatBytes(preview.download_bytes)}).`}{" "}
          {toLink > 0 &&
            `${plural(toLink, "track")} you already have will be linked. `}
          {plan.moved.length > 0 &&
            `${plural(plan.moved.length, "track")} moved on the server will keep ${plan.moved.length === 1 ? "its" : "their"} file. `}
          {`${plan.already} already mirrored.`}
          {preview.free_bytes != null &&
            ` ${formatBytes(preview.free_bytes)} free.`}
          {tooBig &&
            " That does not fit with the space a pass leaves free. Choose fewer Vibes or free up space."}
        </p>
      )}
      {missing.length > 0 && (
        <section
          className="companion-rejected"
          aria-label="Vibes the server no longer has"
        >
          <h4>Vibes the server no longer has</h4>
          <ul>
            {missing.map((slug) => (
              <li key={slug}>
                <span>{missingVibeSentence(vibeName(slug))}</span>
              </li>
            ))}
          </ul>
          <p className="dim">Untick one to stop choosing it.</p>
        </section>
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
            The server has different audio for these now. The new audio has a
            file of its own, and these stay for you to decide about.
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

  // Answers can arrive out of order, and an old one must not replace a new one.
  const asked = useRef(0);
  const refresh = useCallback(() => {
    const mine = ++asked.current;
    backend.mirrorStatus().then(
      (loaded) => {
        if (mine === asked.current) setStatuses(loaded);
      },
      (error: unknown) => {
        notifyError(`Couldn't load the mirror: ${errorMessage(error)}`);
      },
    );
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
