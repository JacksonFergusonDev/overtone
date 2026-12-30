import { open } from "../lib/fileDialog";
import { useEffect, useMemo, useState } from "react";
import { backend, errorMessage } from "../lib/backend";
import { fileName, plural } from "../lib/format";
import { comparePaths } from "../lib/vibes";
import type {
  PlannedTrack,
  Player,
  PlayerExportPlan,
  PlayerProfile,
  TrackId,
  VibeId,
} from "../lib/types";
import { confirmAction } from "../store/confirm";
import { runPlayerExport } from "../store/jobRunners";
import { useJobs } from "../store/jobs";
import { useLibrary } from "../store/library";
import { notifyError } from "../store/toasts";
import { ManagedUsbExport, UsbPlayerPicker } from "./ManagedUsbExport";
import { SyncTargetCard } from "./SyncView";

function formatBytes(bytes: number): string {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  return `${Math.max(1, Math.round(bytes / 1e6))} MB`;
}

function actionLabel(track: PlannedTrack): string {
  switch (track.action.kind) {
    case "copy":
      return "Copy";
    case "convert": {
      const s = track.action.settings;
      const rate = s.sample_rate_hz ? ` ${s.sample_rate_hz / 1000} kHz` : "";
      const bits = s.bit_depth ? ` ${s.bit_depth}-bit` : "";
      return `AIFF${bits}${rate}`;
    }
    case "skip":
      return "Left out";
  }
}

const ACTION_CLASS = {
  copy: "action-unchanged",
  convert: "action-update",
  skip: "action-delete",
} as const;

function PlanView({ plan }: { plan: PlayerExportPlan }) {
  // Copies that play as they are need no explanation; list the rest.
  const listed = plan.tracks.filter(
    (t) => t.action.kind !== "copy" || t.warnings.length > 0,
  );
  return (
    <div className="plan">
      <h3 className="plan-title truncate" title={plan.folder}>
        {plan.folder}
      </h3>
      <p className="dim num">
        {plan.copy_count} copy as they are · {plan.convert_count} convert to
        AIFF · {plan.skip_count} left out · about{" "}
        {formatBytes(plan.estimated_bytes)}
        {plan.volume &&
          plan.volume.external &&
          ` of ${formatBytes(plan.volume.available_bytes)} free`}
      </p>
      {plan.problems.map((problem) => (
        <p key={problem} className="banner banner-warn" role="alert">
          {problem}
        </p>
      ))}
      {listed.length > 0 && (
        <table className="data-table">
          <thead>
            <tr>
              <th scope="col">Track</th>
              <th scope="col" style={{ width: "9rem" }}>
                Becomes
              </th>
              <th scope="col">Why</th>
            </tr>
          </thead>
          <tbody>
            {listed.map((t) => (
              <tr key={t.track_id}>
                <td className="truncate" title={t.path}>
                  {fileName(t.path)}
                </td>
                <td>
                  <span
                    className={`action-badge ${ACTION_CLASS[t.action.kind]}`}
                  >
                    {actionLabel(t)}
                  </span>
                </td>
                <td>{[...t.reasons, ...t.warnings].join(" ")}</td>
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

/** `a`, `a and b`, or `a, b, and c`. */
function listOf(items: readonly string[]): string {
  if (items.length < 3) return items.join(" and ");
  return `${items.slice(0, -1).join(", ")}, and ${items.at(-1)}`;
}

/** Exports a vibe to a USB stick for the players you'll play on. */
export function UsbExportSection() {
  const vibes = useLibrary((s) => s.vibes);
  const tracks = useLibrary((s) => s.tracks);
  const busy = useJobs((s) => s.background.running || s.audit.running);
  const [profiles, setProfiles] = useState<PlayerProfile[]>([]);
  const [players, setPlayers] = useState<Player[]>([]);
  const [vibeId, setVibeId] = useState<VibeId | null>(null);
  const [folder, setFolder] = useState<string | null>(null);
  const [checked, setChecked] = useState<{
    key: string;
    plan: PlayerExportPlan;
  } | null>(null);
  const [checking, setChecking] = useState(false);
  const [managed, setManaged] = useState(false);
  const [managedShown, setManagedShown] = useState(false);

  useEffect(() => {
    backend
      .playerProfiles()
      .then(setProfiles, (error: unknown) =>
        notifyError(`Couldn't load the player list: ${errorMessage(error)}`),
      );
  }, []);

  const sortedVibes = useMemo(
    () => [...vibes].sort((a, b) => comparePaths(a.path, b.path)),
    [vibes],
  );

  const trackIds = useMemo((): TrackId[] => {
    if (vibeId === null) return [];
    return [...tracks.values()]
      .filter((t) => t.vibes.includes(vibeId) && t.missing_since === null)
      .map((t) => t.id);
  }, [tracks, vibeId]);

  // A check only stands for the choices it was made with.
  const key = JSON.stringify([[...players].sort(), folder, trackIds]);
  const plan = checked?.key === key ? checked.plan : null;

  const chooseFolder = async () => {
    try {
      const picked = await open({
        directory: true,
        multiple: false,
        title: "Export to…",
      });
      if (typeof picked === "string") setFolder(picked);
    } catch (error) {
      notifyError(`Couldn't open the folder picker: ${errorMessage(error)}`);
    }
  };

  const check = async () => {
    if (!folder) return;
    setChecking(true);
    try {
      const result = await backend.planPlayerExport(trackIds, folder, players);
      setChecked({ key, plan: result });
    } catch (error) {
      notifyError(`Couldn't check the export: ${errorMessage(error)}`);
    } finally {
      setChecking(false);
    }
  };

  const exportNow = async () => {
    if (!plan || !folder) return;
    const count = plan.copy_count + plan.convert_count;
    const ok = await confirmAction({
      title: `Export ${plural(count, "track")}?`,
      body: `Overtone writes new files into\n${folder}\n\nYour originals are only read, and existing files on the drive are never replaced.`,
      confirmLabel: "Export",
    });
    if (!ok) return;
    const report = await runPlayerExport(trackIds, folder, players);
    if (report) setChecked(null);
  };

  const ready = players.length > 0 && trackIds.length > 0 && folder !== null;
  const needed = [
    vibeId === null && "a vibe",
    vibeId !== null && trackIds.length === 0 && "a vibe with playable tracks",
    folder === null && "a folder on the stick",
    players.length === 0 && "at least one player",
  ].filter((item): item is string => Boolean(item));
  const exportable =
    plan !== null &&
    plan.problems.length === 0 &&
    plan.copy_count + plan.convert_count > 0;

  return (
    <SyncTargetCard
      title="USB stick"
      description="Export a vibe for the players you'll play on. Files they read are copied with their audio untouched; the rest become AIFF."
      actions={
        !managed && (
          <>
            <button
              type="button"
              className="btn"
              disabled={!ready || checking || busy}
              title={ready ? undefined : "Choose a vibe, players, and a folder"}
              onClick={() => void check()}
            >
              {checking ? "Checking…" : "Check"}
            </button>
            <button
              type="button"
              className="btn btn-primary"
              disabled={!exportable || busy}
              title={plan === null ? "Check the export first" : undefined}
              onClick={() => void exportNow()}
            >
              Export
            </button>
          </>
        )
      }
    >
      <div
        className="details-actions"
        role="group"
        aria-label="USB export mode"
      >
        <button
          type="button"
          className="btn btn-small"
          aria-pressed={!managed}
          onClick={() => setManaged(false)}
        >
          One-off
        </button>
        <button
          type="button"
          className="btn btn-small"
          aria-pressed={managed}
          onClick={() => {
            setManagedShown(true);
            setManaged(true);
          }}
        >
          Use profile
        </button>
      </div>
      {managedShown && (
        <div hidden={!managed}>
          <ManagedUsbExport players={profiles} vibes={sortedVibes} />
        </div>
      )}
      <div hidden={managed}>
        <div className="details-actions">
          <select
            aria-label="Vibe to export"
            value={vibeId ?? ""}
            onChange={(event) =>
              setVibeId(event.target.value ? Number(event.target.value) : null)
            }
          >
            <option value="">Choose a vibe…</option>
            {sortedVibes
              .filter((v) => v.track_count > 0)
              .map((v) => (
                <option key={v.id} value={v.id}>
                  {v.path} ({v.track_count})
                </option>
              ))}
          </select>
          <button
            type="button"
            className="btn btn-small"
            onClick={() => void chooseFolder()}
          >
            {folder ? "Change folder…" : "Choose folder…"}
          </button>
          {folder && (
            <span className="mono small truncate" title={folder}>
              {folder}
            </span>
          )}
        </div>
        <UsbPlayerPicker
          profiles={profiles}
          players={players}
          onChange={setPlayers}
        />
        {!ready && (
          <p className="dim small">
            To check the export, choose {listOf(needed)}.
          </p>
        )}
        {plan && <PlanView plan={plan} />}
      </div>
    </SyncTargetCard>
  );
}
