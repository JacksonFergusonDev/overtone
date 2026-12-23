import { open } from "@tauri-apps/plugin-dialog";
import { FolderPlus, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState, type ReactNode } from "react";
import { backend, errorMessage } from "../lib/backend";
import { formatDateTime, plural } from "../lib/format";
import {
  hasAndroidFolderPicker,
  hasStorageAccess,
  isAndroid,
  pickAndroidFolder,
  requestStorageAccess,
  takeAndroidFolder,
} from "../lib/platform";
import type { LibraryRoot, OutputDevices } from "../lib/types";
import { VISUALIZER_CREDITS } from "../lib/visualizer/credits";
import { goTo } from "../store/actions";
import { chooseAction, confirmAction } from "../store/confirm";
import { useApple } from "../store/apple";
import { refreshCached, runMusicMap } from "../store/details";
import {
  cancelAudit,
  runAudit,
  runScan,
  scanFraction,
  scanLabel,
  useJobs,
} from "../store/jobs";
import { useLibrary } from "../store/library";
import { notify, notifyError } from "../store/toasts";
import { useUi } from "../store/ui";
import { AndroidUpdateCard } from "./AndroidUpdateSettings";
import { AppearanceCard } from "./AppearanceSettings";
import { AppleCard, MusicMapCard } from "./AppleSettings";
import { CompanionCard } from "./CompanionSettings";
import { MirrorCard } from "./MirrorSettings";
import { FilesCard, LookupCard } from "./FilesSettings";
import { VisualizerCreditLink } from "./VisualizerCreditLink";

const ANDROID_DEFAULT_MUSIC_DIR = "/storage/emulated/0/Music";

export function ProgressBar({
  value,
  label,
}: {
  value: number | null;
  label: string;
}) {
  return (
    <div className="progress">
      <div
        className={`progress-track${value === null ? " indeterminate" : ""}`}
        role="progressbar"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={value === null ? undefined : Math.round(value * 100)}
      >
        <div
          className="progress-fill"
          style={{ width: value === null ? undefined : `${value * 100}%` }}
        />
      </div>
      <span className="progress-label num">{label}</span>
    </div>
  );
}

/** Asks for Android's storage permission while Overtone doesn't have it. */
function StorageAccessNotice() {
  const [granted, setGranted] = useState(hasStorageAccess);

  useEffect(() => {
    // Granting it happens in system settings, so look again on return.
    const check = () => setGranted(hasStorageAccess());
    document.addEventListener("visibilitychange", check);
    window.addEventListener("focus", check);
    return () => {
      document.removeEventListener("visibilitychange", check);
      window.removeEventListener("focus", check);
    };
  }, []);

  if (granted) return null;
  return (
    <div className="banner banner-warn storage-access">
      <span>
        Overtone needs access to your files to scan music and save tags.
      </span>
      <button type="button" className="btn" onClick={requestStorageAccess}>
        Allow access
      </button>
    </div>
  );
}

/** Scans, then (for "full") audits and maps, stopping when a step is cancelled or fails. */
async function runAfterAdd(choice: "scan" | "full"): Promise<void> {
  if (useJobs.getState().scan.running) {
    notify("A scan is already running. Scan again when it finishes.");
    return;
  }
  await runScan(false);
  if (choice === "scan" || useJobs.getState().scan.error) return;
  const report = await runAudit(null);
  if (!report || report.cancelled) return;
  await runMusicMap(null);
}

function Folders() {
  const visible = useUi((s) => s.view === "settings");
  const android = isAndroid();
  const androidPicker = android && hasAndroidFolderPicker();
  const [roots, setRoots] = useState<LibraryRoot[] | null>(null);
  const [androidPath, setAndroidPath] = useState(ANDROID_DEFAULT_MUSIC_DIR);

  const refresh = useCallback(() => {
    backend
      .listRoots()
      .then(setRoots, (error: unknown) =>
        notifyError(`Couldn't list library folders: ${errorMessage(error)}`),
      );
  }, []);

  useEffect(() => {
    if (visible) refresh();
  }, [visible, refresh]);

  const addPath = useCallback(
    async (rawPath: string) => {
      const trimmed = rawPath.trim();
      if (!trimmed) return;
      try {
        await backend.addRoot(trimmed);
        refresh();
      } catch (error) {
        notifyError(`Couldn't add the folder: ${errorMessage(error)}`);
        return;
      }
      const choice = await chooseAction({
        title: "Folder added",
        body: `${trimmed}\n\nWhat should Overtone do with its tracks?`,
        choices: [
          { value: "scan", label: "Scan folder only", primary: true },
          { value: "full", label: "Scan, audit & map" },
        ],
        dismissLabel: "Not now",
      });
      if (choice === "scan" || choice === "full") await runAfterAdd(choice);
    },
    [refresh],
  );

  useEffect(() => {
    // Picked before Android recreated the app behind the folder picker.
    try {
      const path = takeAndroidFolder();
      if (path) void addPath(path);
    } catch (error) {
      notifyError(`Couldn't add the folder: ${errorMessage(error)}`);
    }
  }, [addPath]);

  const add = async () => {
    let path: string | null;
    try {
      if (androidPicker) {
        path = await pickAndroidFolder();
      } else {
        const picked = await open({
          directory: true,
          multiple: false,
          title: "Add a library folder",
        });
        path = typeof picked === "string" ? picked : null;
      }
    } catch (error) {
      notifyError(`Couldn't use the folder picker: ${errorMessage(error)}`);
      return;
    }
    if (!path) return;
    await addPath(path);
  };

  const remove = async (root: LibraryRoot) => {
    const ok = await confirmAction({
      title: "Stop indexing this folder?",
      body: `${root.path}\n\nOvertone stops scanning it. Your audio files aren't touched.`,
      confirmLabel: "Remove folder",
      danger: true,
    });
    if (!ok) return;
    try {
      await backend.removeRoot(root.id);
      refresh();
    } catch (error) {
      notifyError(`Couldn't remove the folder: ${errorMessage(error)}`);
    }
  };

  return (
    <section className="card" aria-labelledby="settings-folders">
      <header className="card-header">
        <h2 id="settings-folders">Library folders</h2>
        {(!android || androidPicker) && (
          <button type="button" className="btn" onClick={() => void add()}>
            <FolderPlus size={14} aria-hidden="true" />{" "}
            {androidPicker ? "Choose folder" : "Add folder"}
          </button>
        )}
      </header>
      {android && <StorageAccessNotice />}
      {android && (
        <form
          className="android-folder-form"
          onSubmit={(event) => {
            event.preventDefault();
            void addPath(androidPath);
          }}
        >
          <input
            type="text"
            className="mono"
            aria-label="Music folder path"
            value={androidPath}
            onChange={(event) => setAndroidPath(event.target.value)}
            placeholder={ANDROID_DEFAULT_MUSIC_DIR}
          />
          <button type="submit" className="btn" disabled={!androidPath.trim()}>
            <FolderPlus size={14} aria-hidden="true" />{" "}
            {androidPicker ? "Add path" : "Add folder"}
          </button>
        </form>
      )}
      {roots === null ? (
        <p className="dim">Loading folders…</p>
      ) : roots.length === 0 ? (
        <p className="dim">
          No folders yet. Add the folder that holds your music.
        </p>
      ) : (
        <ul className="root-list">
          {roots.map((root) => (
            <li key={root.id}>
              <span className="mono truncate" title={root.path}>
                {root.path}
              </span>
              <span className="dim small">
                added {formatDateTime(root.added_at)}
              </span>
              <button
                type="button"
                className="icon-button"
                aria-label={`Remove ${root.path}`}
                onClick={() => void remove(root)}
              >
                <Trash2 size={14} aria-hidden="true" />
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function Scan() {
  const scan = useJobs((s) => s.scan);
  const [refresh, setRefresh] = useState(false);
  const report = scan.report;
  return (
    <section className="card" aria-labelledby="settings-scan">
      <header className="card-header">
        <div>
          <h2 id="settings-scan">Scan</h2>
          <p className="dim">
            Finds new, changed, and missing files in your library folders.
          </p>
        </div>
        <div className="card-actions">
          <label className="checkbox">
            <input
              type="checkbox"
              checked={refresh}
              onChange={(event) => setRefresh(event.target.checked)}
            />
            Refresh all tags
          </label>
          <button
            type="button"
            className="btn btn-primary"
            disabled={scan.running}
            onClick={() => void runScan(refresh)}
          >
            {scan.running ? "Scanning…" : "Scan"}
          </button>
        </div>
      </header>
      {scan.running && (
        <ProgressBar
          value={scanFraction(scan.progress)}
          label={scanLabel(scan.progress)}
        />
      )}
      {report && (
        <div className="report" role="status">
          <p className="num">
            {report.added} added, {report.updated} updated, {report.unchanged}{" "}
            unchanged, {report.missing} missing in{" "}
            {(report.elapsed_ms / 1000).toFixed(1)} s
          </p>
          {report.unavailable_roots.map((root) => (
            <p key={root} className="banner banner-warn">
              Couldn't reach <span className="mono">{root}</span>. Its tracks
              were left as they were.
            </p>
          ))}
          {report.failed.length > 0 && (
            <details>
              <summary>
                {plural(report.failed.length, "file")} couldn't be fully read
              </summary>
              <ul className="small">
                {report.failed.slice(0, 200).map((failure) => (
                  <li key={failure.path}>
                    <span className="mono">{failure.path}</span>:{" "}
                    {failure.reason}
                  </li>
                ))}
              </ul>
            </details>
          )}
        </div>
      )}
    </section>
  );
}

/** Opt-in import check findings, stored at every scan and shown on request. */
function ImportCheckCard() {
  const visible = useUi((s) => s.view === "settings");
  const [show, setShow] = useState<boolean | null>(null);

  useEffect(() => {
    if (!visible) return;
    backend
      .showInfoFrameCaution()
      .then(setShow, (error: unknown) =>
        notifyError(
          `Couldn't read import check settings: ${errorMessage(error)}`,
        ),
      );
  }, [visible]);

  const change = async (next: boolean) => {
    try {
      setShow(await backend.setShowInfoFrameCaution(next));
      await refreshCached();
    } catch (error) {
      notifyError(`Couldn't save: ${errorMessage(error)}`);
    }
  };

  return (
    <section className="card" aria-labelledby="settings-import-check">
      <header className="card-header">
        <div>
          <h2 id="settings-import-check">Import check</h2>
          <p className="dim">
            Each scan checks files for what DJ apps may refuse to import.
          </p>
        </div>
      </header>
      <label className="checkbox">
        <input
          type="checkbox"
          checked={show ?? false}
          disabled={show === null}
          onChange={(event) => void change(event.target.checked)}
        />
        Show when an MP3's Info frame may shift cues between Traktor and
        Rekordbox
      </label>
      <p className="dim small">
        Common in MP3s encoded with FFmpeg. These files import fine, but Traktor
        plays the first frame as audio and Rekordbox skips it, so cues can sit
        26 ms apart between the two apps.
      </p>
    </section>
  );
}

/** The output device Overtone plays through, apart from the system's. */
function PlaybackCard() {
  const visible = useUi((s) => s.view === "settings");
  const [outputs, setOutputs] = useState<OutputDevices | null>(null);

  useEffect(() => {
    if (!visible) return;
    // Read again on every visit: devices come and go.
    backend
      .audioOutputDevices()
      .then(setOutputs, (error: unknown) =>
        notifyError(`Couldn't list output devices: ${errorMessage(error)}`),
      );
  }, [visible]);

  const selected = outputs?.selected ?? null;
  const missing =
    selected !== null &&
    !outputs?.devices.some((device) => device.id === selected.id);
  const defaultName = outputs?.devices.find(
    (device) => device.id === outputs.default_id,
  )?.name;

  const change = async (id: string) => {
    if (!outputs) return;
    const device =
      id === "" ? null : (outputs.devices.find((d) => d.id === id) ?? selected);
    try {
      setOutputs(await backend.setAudioOutputDevice(device));
    } catch (error) {
      notifyError(`Couldn't change the output device: ${errorMessage(error)}`);
    }
  };

  return (
    <section className="card" aria-labelledby="settings-playback">
      <header className="card-header">
        <div>
          <h2 id="settings-playback">Playback</h2>
          <p className="dim">
            Choose a device to preview through, such as a controller's headphone
            output, without changing the system output for other apps.
          </p>
        </div>
      </header>
      <div className="details-actions">
        <select
          aria-label="Output device"
          value={selected?.id ?? ""}
          disabled={outputs === null}
          onChange={(event) => void change(event.target.value)}
        >
          <option value="">
            System default{defaultName ? ` (${defaultName})` : ""}
          </option>
          {outputs?.devices.map((device) => (
            <option key={device.id} value={device.id}>
              {device.name}
            </option>
          ))}
          {missing && (
            <option value={selected.id}>{selected.name} (disconnected)</option>
          )}
        </select>
      </div>
      {missing && (
        <p className="dim small">
          {selected.name} isn't connected, so Overtone plays through the system
          default until you reconnect it and press play.
        </p>
      )}
    </section>
  );
}

function Audit() {
  const audit = useJobs((s) => s.audit);
  // Another job holds the backend's one job slot.
  const blocked = useJobs((s) => s.background.running);
  const progress = audit.progress;
  const report = audit.report;
  // New tracks get their maps right after the audit, where the Mac can.
  // A cancelled or failed audit stops there: Cancel means stop.
  const auditPending = async () => {
    const report = await runAudit(null);
    if (!report || report.cancelled) return;
    const features = useApple.getState().features;
    if (features?.music_understanding.state === "ready") {
      await runMusicMap(null);
    }
  };
  const auditAll = () => {
    const { tracks, order } = useLibrary.getState();
    void runAudit(order.filter((id) => tracks.get(id)?.missing_since === null));
  };
  return (
    <section className="card" aria-labelledby="settings-audit">
      <header className="card-header">
        <div>
          <h2 id="settings-audit">Quality audit</h2>
          <p className="dim">
            Spectral analysis flags likely transcodes for you to check by ear.
            Files are never changed.
          </p>
        </div>
        <div className="card-actions">
          {audit.running ? (
            <button
              type="button"
              className="btn"
              disabled={audit.cancelling}
              onClick={() => void cancelAudit()}
            >
              {audit.cancelling ? "Cancelling…" : "Cancel"}
            </button>
          ) : (
            <>
              <button
                type="button"
                className="btn btn-primary"
                disabled={blocked}
                onClick={() => void auditPending()}
              >
                Audit pending tracks
              </button>
              <button
                type="button"
                className="btn"
                disabled={blocked}
                onClick={auditAll}
              >
                Re-audit all
              </button>
            </>
          )}
        </div>
      </header>
      {audit.running && (
        <ProgressBar
          value={
            progress && progress.total > 0
              ? progress.done / progress.total
              : null
          }
          label={
            progress
              ? `Analyzed ${progress.done.toLocaleString()} of ${progress.total.toLocaleString()}`
              : "Starting audit…"
          }
        />
      )}
      {report && (
        <div className="report" role="status">
          <p className="num">
            {report.analyzed} analyzed in{" "}
            {(report.elapsed_ms / 1000).toFixed(1)} s: {report.verdicts.pass}{" "}
            pass, {report.verdicts.warning} warning, {report.verdicts.suspect}{" "}
            suspect, {report.verdicts.inconclusive} inconclusive,{" "}
            {report.verdicts.unchecked} couldn't be analyzed
          </p>
          {report.flagged.length > 0 && (
            <p>
              {plural(report.flagged.length, "track")}{" "}
              {report.flagged.length === 1 ? "was" : "were"} flagged.{" "}
              <button
                type="button"
                className="link-button"
                onClick={() => goTo("review")}
              >
                Open Needs review
              </button>
            </p>
          )}
        </div>
      )}
    </section>
  );
}

const GROUPS = [
  ["library", "Library"],
  ["analysis", "Analysis"],
  ["metadata", "Metadata and files"],
  ["playback", "Playback"],
  ["appearance", "Appearance"],
  ["devices", "Devices"],
  ["about", "About"],
] as const;

type GroupId = (typeof GROUPS)[number][0];

const groupDomId = (id: GroupId) => `settings-group-${id}`;

/** Jumps to a group, since the page is several windows long. */
function SettingsNav() {
  return (
    <nav className="settings-nav" aria-label="Settings sections">
      {GROUPS.map(([id, label]) => (
        <button
          key={id}
          type="button"
          className="chip"
          onClick={() => {
            const group = document.getElementById(groupDomId(id));
            group?.scrollIntoView?.({ block: "start" });
            group?.focus({ preventScroll: true });
          }}
        >
          {label}
        </button>
      ))}
    </nav>
  );
}

function Group({ id, children }: { id: GroupId; children: ReactNode }) {
  return (
    <div
      id={groupDomId(id)}
      className="settings-group"
      role="group"
      aria-label={GROUPS.find(([group]) => group === id)?.[1]}
      tabIndex={-1}
    >
      {children}
    </div>
  );
}

function AboutCard() {
  const status = useLibrary((s) => s.status);
  return (
    <section className="card" aria-labelledby="settings-about">
      <h2 id="settings-about">About</h2>
      <dl className="facts">
        <div>
          <dt>Version</dt>
          <dd className="num">{status?.version}</dd>
        </div>
        <div>
          <dt>Library</dt>
          <dd className="mono truncate" title={status?.library_path}>
            {status?.library_path}
          </dd>
        </div>
        <div>
          <dt>Schema</dt>
          <dd className="num">{status?.library.schema_version}</dd>
        </div>
        {Object.values(VISUALIZER_CREDITS).map((credit) => (
          <div key={credit.label}>
            <dt>{credit.label} visualizer</dt>
            <dd>
              <VisualizerCreditLink credit={credit} />
            </dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

export function SettingsView() {
  const [mirrorChanges, setMirrorChanges] = useState(0);
  return (
    <div className="view scroll-view settings-view">
      <header className="view-header">
        <h1 className="view-title">Settings</h1>
      </header>
      <SettingsNav />
      <Group id="library">
        <Folders />
        <Scan />
        <ImportCheckCard />
      </Group>
      <Group id="analysis">
        <Audit />
        <MusicMapCard />
        <AppleCard />
      </Group>
      <Group id="metadata">
        <LookupCard />
        <FilesCard />
      </Group>
      <Group id="playback">
        <PlaybackCard />
      </Group>
      <Group id="appearance">
        <AppearanceCard />
      </Group>
      <Group id="devices">
        <CompanionCard mirrorChanges={mirrorChanges} />
        <MirrorCard onChanged={() => setMirrorChanges((n) => n + 1)} />
      </Group>
      <Group id="about">
        <AndroidUpdateCard />
        <AboutCard />
      </Group>
    </div>
  );
}
