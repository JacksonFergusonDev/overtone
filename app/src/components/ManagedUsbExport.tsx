import { useEffect, useMemo, useState } from "react";
import { backend, errorMessage } from "../lib/backend";
import { open } from "../lib/fileDialog";
import { fileName, plural } from "../lib/format";
import type {
  Player,
  PlayerProfile,
  UsbAction,
  UsbLayout,
  UsbPlan,
  UsbProfile,
  UsbReport,
  Vibe,
  VibeId,
} from "../lib/types";
import { confirmAction } from "../store/confirm";
import { runUsbExport } from "../store/jobRunners";
import { useJobs } from "../store/jobs";
import { notify, notifyError } from "../store/toasts";

export function UsbPlayerPicker({
  profiles,
  players,
  onChange,
}: {
  profiles: PlayerProfile[];
  players: Player[];
  onChange: (players: Player[]) => void;
}) {
  return (
    <fieldset className="player-picker">
      <legend className="dim small">Players in the booth</legend>
      {profiles.map((profile) => (
        <label key={profile.id} className="checkbox">
          <input
            type="checkbox"
            checked={players.includes(profile.player)}
            onChange={(event) =>
              onChange(
                event.target.checked
                  ? [...players, profile.player]
                  : players.filter((player) => player !== profile.player),
              )
            }
          />
          {profile.name}
        </label>
      ))}
    </fieldset>
  );
}

const EMPTY: UsbProfile = {
  name: "",
  folder: "",
  players: [],
  recursive: true,
  layout: "vibe_folders",
  playlist: false,
  device_library: false,
};

const STATUS: Record<UsbAction, string> = {
  add: "Add",
  update: "Update",
  unchanged: "Unchanged",
  missing: "Missing source",
  conflict: "Changed on drive",
  skipped: "Left out",
};

const STATUS_CLASS: Record<UsbAction, string> = {
  add: "action-create",
  update: "action-update",
  unchanged: "action-unchanged",
  missing: "action-delete",
  conflict: "action-delete",
  skipped: "action-delete",
};

const writes = (action: UsbAction | undefined) =>
  action === "add" || action === "update";

function formatSpace(bytes: number): string {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  if (bytes >= 1e6) return `${Math.ceil(bytes / 1e6)} MB`;
  return `${Math.ceil(bytes / 1e3)} KB`;
}

function formatTime(seconds: number): string {
  return seconds < 60
    ? plural(seconds, "second")
    : plural(Math.ceil(seconds / 60), "minute");
}

function Preview({ plan }: { plan: UsbPlan }) {
  const count = (action: UsbAction) =>
    plan.entries.filter((entry) => entry.action === action).length;
  const listed = plan.entries.filter(
    (entry) => entry.action !== "unchanged" || entry.message,
  );
  const entries = [
    ...listed,
    ...(plan.playlist ? [plan.playlist] : []),
    ...(plan.device_library ? [plan.device_library] : []),
  ];
  const skipped = count("skipped");
  return (
    <div className="plan">
      <h3 className="plan-title truncate" title={plan.folder}>
        {plan.folder}
      </h3>
      <p className="dim num">
        {count("add")} to add · {count("update")} to update ·{" "}
        {count("unchanged")} unchanged · {count("missing")} missing sources ·{" "}
        {count("conflict")} changed on drive
        {skipped > 0 && ` · ${skipped} left out`}
      </p>
      <p className="dim small">
        About {formatSpace(plan.estimated_bytes)} needed ·{" "}
        {formatTime(plan.estimated_seconds)} to write
        {plan.volume &&
          ` · ${formatSpace(plan.volume.available_bytes)} free on ${plan.volume.mount_point}`}
      </p>
      {plan.retained > 0 && (
        <p className="dim small">
          {plural(plan.retained, "previously exported file")} outside this
          selection will stay on the drive.
        </p>
      )}
      {plan.problems.map((problem) => (
        <p key={problem} className="banner banner-warn" role="alert">
          {problem}
        </p>
      ))}
      {entries.length > 0 && (
        <table className="data-table">
          <thead>
            <tr>
              <th scope="col">File</th>
              <th scope="col">Change</th>
              <th scope="col">Details</th>
            </tr>
          </thead>
          <tbody>
            {entries.map((entry) => (
              <tr key={entry.path ?? entry.source}>
                <td className="truncate" title={entry.path ?? entry.source}>
                  {entry.path ?? fileName(entry.source)}
                </td>
                <td>
                  <span
                    className={`action-badge ${STATUS_CLASS[entry.action]}`}
                  >
                    {STATUS[entry.action]}
                  </span>
                </td>
                <td>{entry.message}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {plan.notes.map((note) => (
        <p key={note} className="dim small">
          {note}
        </p>
      ))}
    </div>
  );
}

function ExportResult({ report }: { report: UsbReport }) {
  return (
    <div role="status">
      {report.tracks.cancelled && (
        <p className="dim small">Check again to resume the export.</p>
      )}
      {report.tracks.failures.map((failure, index) => (
        <p key={`${failure.track_id}-${index}`} className="banner banner-warn">
          {failure.message}
        </p>
      ))}
      {report.playlist_error && (
        <p className="banner banner-warn">{report.playlist_error}</p>
      )}
      {report.device_library_error && (
        <p className="banner banner-warn">{report.device_library_error}</p>
      )}
    </div>
  );
}

export function ManagedUsbExport({
  players,
  vibes,
}: {
  players: PlayerProfile[];
  vibes: Vibe[];
}) {
  const busy = useJobs(
    (state) => state.background.running || state.audit.running,
  );
  const [profiles, setProfiles] = useState<UsbProfile[]>([]);
  const [selectedName, setSelectedName] = useState("");
  const [draft, setDraft] = useState<UsbProfile>(EMPTY);
  const [vibeId, setVibeId] = useState<VibeId | null>(null);
  const [checking, setChecking] = useState(false);
  const [saving, setSaving] = useState(false);
  const [checked, setChecked] = useState<{ key: string; plan: UsbPlan } | null>(
    null,
  );
  const [report, setReport] = useState<UsbReport | null>(null);

  const handleLoadError = (error: unknown) =>
    notifyError(`Couldn't load USB profiles: ${errorMessage(error)}`);

  useEffect(() => {
    void backend.usbProfiles().then(setProfiles, handleLoadError);
  }, []);

  const profile = useMemo(
    () => ({
      ...draft,
      name: draft.name.trim(),
      players: [...draft.players].sort(),
    }),
    [draft],
  );
  const selection = { vibe_id: vibeId, track_ids: [] };
  const key = JSON.stringify([profile, selection]);
  const plan = checked?.key === key ? checked.plan : null;
  const configured = Boolean(
    profile.name && profile.folder && profile.players.length,
  );
  const blocked = busy || saving || checking;
  const blockingProblem = !plan || plan.problems.length > 0;
  const exportable =
    !blockingProblem &&
    (plan.entries.some((entry) => writes(entry.action)) ||
      writes(plan.playlist?.action) ||
      writes(plan.device_library?.action));

  const chooseProfile = (name: string) => {
    setSelectedName(name);
    setDraft(profiles.find((profile) => profile.name === name) ?? EMPTY);
    setChecked(null);
    setReport(null);
  };

  const chooseFolder = async () => {
    try {
      const picked = await open({
        directory: true,
        multiple: false,
        title: "Choose USB export folder",
      });
      if (typeof picked === "string")
        setDraft((current) => ({ ...current, folder: picked }));
    } catch (error) {
      notifyError(`Couldn't open the folder picker: ${errorMessage(error)}`);
    }
  };

  const save = async () => {
    setSaving(true);
    try {
      const saved = await backend.saveUsbProfile(profile);
      setDraft(saved);
      setSelectedName(saved.name);
      await backend.usbProfiles().then(setProfiles, handleLoadError);
      notify(`Saved USB profile ${saved.name}`);
    } catch (error) {
      notifyError(`Couldn't save the USB profile: ${errorMessage(error)}`);
    } finally {
      setSaving(false);
    }
  };

  const remove = async () => {
    const ok = await confirmAction({
      title: `Remove USB profile ${selectedName}?`,
      body: "Files on the drive will stay where they are.",
      confirmLabel: "Remove profile",
    });
    if (!ok) return;
    setSaving(true);
    try {
      await backend.deleteUsbProfile(selectedName);
      chooseProfile("");
      await backend.usbProfiles().then(setProfiles, handleLoadError);
    } catch (error) {
      notifyError(`Couldn't remove the USB profile: ${errorMessage(error)}`);
    } finally {
      setSaving(false);
    }
  };

  const check = async () => {
    setChecking(true);
    setChecked(null);
    setReport(null);
    try {
      setChecked({
        key,
        plan: await backend.previewUsbExport(profile, selection),
      });
    } catch (error) {
      notifyError(`Couldn't check the USB export: ${errorMessage(error)}`);
    } finally {
      setChecking(false);
    }
  };

  const exportNow = async () => {
    if (!plan) return;
    const copies = plan.entries.filter((entry) => writes(entry.action)).length;
    const title = copies
      ? `Write ${plural(copies, "track copy", "track copies")}?`
      : writes(plan.device_library?.action)
        ? "Write CDJ Device Library?"
        : "Write the playlist?";
    const ok = await confirmAction({
      title,
      body: `Overtone will apply the changes shown for\n${plan.folder}\n\nCopies you changed outside Overtone will stay on the drive.`,
      confirmLabel: "Export",
    });
    if (!ok) return;
    const result = await runUsbExport(profile, selection, plan.token);
    setReport(result);
    setChecked(null);
  };

  return (
    <>
      <div className="details-actions">
        <select
          aria-label="Saved USB profile"
          value={selectedName}
          disabled={blocked}
          onChange={(event) => chooseProfile(event.target.value)}
        >
          <option value="">New USB profile…</option>
          {profiles.map((item) => (
            <option key={item.name}>{item.name}</option>
          ))}
        </select>
        <input
          aria-label="USB profile name"
          placeholder="Profile name"
          value={draft.name}
          onChange={(event) => setDraft({ ...draft, name: event.target.value })}
        />
        <button
          type="button"
          className="btn btn-small"
          disabled={!configured || blocked}
          onClick={() => void save()}
        >
          Save profile
        </button>
        {selectedName && (
          <button
            type="button"
            className="btn btn-small"
            disabled={blocked}
            onClick={() => void remove()}
          >
            Remove profile…
          </button>
        )}
      </div>
      <div className="details-actions">
        <button
          type="button"
          className="btn btn-small"
          onClick={() => void chooseFolder()}
        >
          {draft.folder ? "Change destination…" : "Choose destination…"}
        </button>
        {draft.folder && (
          <span className="mono small truncate" title={draft.folder}>
            {draft.folder}
          </span>
        )}
      </div>
      <UsbPlayerPicker
        profiles={players}
        players={draft.players}
        onChange={(players) => setDraft({ ...draft, players })}
      />
      <div className="details-actions">
        <label>
          Folder layout{" "}
          <select
            value={draft.layout}
            onChange={(event) =>
              setDraft({ ...draft, layout: event.target.value as UsbLayout })
            }
          >
            <option value="flat">One folder</option>
            <option value="vibe_folders">Vibe folders</option>
          </select>
        </label>
        <label className="checkbox">
          <input
            type="checkbox"
            checked={draft.recursive}
            onChange={(event) =>
              setDraft({ ...draft, recursive: event.target.checked })
            }
          />
          Include nested vibes
        </label>
        <label className="checkbox">
          <input
            type="checkbox"
            checked={draft.playlist}
            onChange={(event) =>
              setDraft({ ...draft, playlist: event.target.checked })
            }
          />
          Write M3U8 playlist
        </label>
        <label className="checkbox">
          <input
            type="checkbox"
            checked={draft.device_library}
            onChange={(event) =>
              setDraft({ ...draft, device_library: event.target.checked })
            }
          />
          Write CDJ Device Library
        </label>
      </div>
      <div className="details-actions">
        <select
          aria-label="Vibe for profile export"
          value={vibeId ?? ""}
          onChange={(event) =>
            setVibeId(event.target.value ? Number(event.target.value) : null)
          }
        >
          <option value="">Choose a vibe…</option>
          {vibes.map((vibe) => (
            <option key={vibe.id} value={vibe.id}>
              {vibe.path}
            </option>
          ))}
        </select>
        <button
          type="button"
          className="btn"
          disabled={!configured || vibeId === null || blocked}
          onClick={() => void check()}
        >
          {checking ? "Checking…" : "Check changes"}
        </button>
        <button
          type="button"
          className="btn btn-primary"
          disabled={!exportable || blocked}
          onClick={() => void exportNow()}
        >
          Export changes
        </button>
      </div>
      {plan && <Preview plan={plan} />}
      {report && <ExportResult report={report} />}
    </>
  );
}
