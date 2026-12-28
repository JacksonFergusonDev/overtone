import { create } from "zustand";
import { backend, errorMessage } from "../lib/backend";
import { open } from "../lib/fileDialog";
import { fileName, plural, trackTitle } from "../lib/format";
import type {
  ExportFormat,
  ExportSettings,
  MetadataField,
  MetadataSuggestion,
  MirrorReport,
  Player,
  Track,
  TrackDetails,
  TrackId,
  UsbProfile,
  UsbSelection,
} from "../lib/types";
import { confirmAction } from "./confirm";
import { useJobs } from "./jobs";
import { reloadTracks, useLibrary } from "./library";
import { notify, notifyError } from "./toasts";

/**
 * Per-track details (field sources, suggestions, loudness, integrity,
 * conversion) and the background jobs that change them: lookups,
 * integrity checks, exports, and conversions. Details are cached by track
 * so the inspector draws the last known values at once.
 */
interface DetailsState {
  details: ReadonlyMap<TrackId, TrackDetails>;
}

export const useDetails = create<DetailsState>(() => ({ details: new Map() }));

export function resetDetails(): void {
  useDetails.setState({ details: new Map() });
}

export async function loadDetails(trackId: TrackId): Promise<void> {
  try {
    const found = await backend.trackDetails(trackId);
    useDetails.setState((s) => {
      const next = new Map(s.details);
      next.set(trackId, found);
      return { details: next };
    });
  } catch (error) {
    notifyError(`Couldn't load track details: ${errorMessage(error)}`);
  }
}

/** Reloads every cached track's details, keeping the old ones on screen
 * until the new ones arrive. */
export async function refreshCached(): Promise<void> {
  const ids = [...useDetails.getState().details.keys()];
  await Promise.all(ids.map((id) => loadDetails(id)));
}

export async function setField(
  trackId: TrackId,
  field: MetadataField,
  value: string | null,
): Promise<void> {
  try {
    await backend.setTrackField(trackId, field, value);
  } catch (error) {
    notifyError(`Couldn't save ${field}: ${errorMessage(error)}`);
  }
  await loadDetails(trackId);
}

export async function resetField(
  trackId: TrackId,
  field: MetadataField,
): Promise<void> {
  try {
    await backend.resetTrackField(trackId, field);
  } catch (error) {
    notifyError(`Couldn't reset ${field}: ${errorMessage(error)}`);
  }
  await loadDetails(trackId);
}

export async function decideSuggestion(
  suggestion: MetadataSuggestion,
  decision: "accept" | "replace" | "reject",
): Promise<void> {
  try {
    if (decision === "reject") await backend.rejectSuggestion(suggestion.id);
    else await backend.acceptSuggestion(suggestion.id, decision === "replace");
  } catch (error) {
    notifyError(errorMessage(error));
  }
  await loadDetails(suggestion.track_id);
}

export type BackgroundKind =
  | "lookup"
  | "integrity"
  | "export"
  | "convert"
  | "write"
  | "repair"
  | "music"
  | "grids";

const LABEL: Record<BackgroundKind, string> = {
  lookup: "Looking up",
  integrity: "Checking files",
  export: "Exporting",
  convert: "Converting",
  write: "Writing tags",
  repair: "Repairing",
  music: "Mapping tracks",
  grids: "Checking beat grids",
};

/** The running background job's progress line, or null. */
export function backgroundLabel(
  job = useJobs.getState().background,
): string | null {
  if (!job.running || !job.kind) return null;
  const count =
    job.total > 0
      ? ` ${job.done.toLocaleString()} of ${job.total.toLocaleString()}`
      : "…";
  return `${LABEL[job.kind]}${count}`;
}

async function run<T>(
  kind: BackgroundKind,
  work: (
    onProgress: (p: { done: number; total: number }) => void,
  ) => Promise<T>,
  summary: (report: T) => string | null,
): Promise<T | null> {
  const jobs = useJobs.getState();
  if (jobs.background.running || jobs.audit.running) {
    notifyError("Another background job is running; wait for it or cancel it.");
    return null;
  }
  useJobs.setState({
    background: { kind, running: true, done: 0, total: 0, cancelling: false },
  });
  try {
    const report = await work((p) =>
      useJobs.setState((s) => ({
        background: { ...s.background, done: p.done, total: p.total },
      })),
    );
    const message = summary(report);
    if (message) notify(message);
    return report;
  } catch (error) {
    notifyError(`${LABEL[kind]} failed: ${errorMessage(error)}`);
    return null;
  } finally {
    useJobs.setState({
      background: {
        kind: null,
        running: false,
        done: 0,
        total: 0,
        cancelling: false,
      },
    });
    await reloadTracks();
    await refreshCached();
  }
}

export const runLookup = (trackIds: TrackId[] | null) =>
  run(
    "lookup",
    (onProgress) => backend.lookupTracks(trackIds, onProgress),
    (r) =>
      `Looked up ${plural(r.looked_up, "track")}: ${r.matched} matched, ${plural(r.suggestions_added, "suggestion")} to review`,
  );

/**
 * Maps the given tracks, or every track without a current map for null,
 * with Music Understanding, then compares beat grids for those not yet
 * compared. Says nothing when there was nothing to do.
 */
export const runMusicMap = (trackIds: TrackId[] | null) =>
  run(
    "music",
    (onProgress) =>
      backend.mapMusic(trackIds, (p) => {
        if (p.stage === "grids") {
          useJobs.setState((s) => ({
            background: { ...s.background, kind: "grids" },
          }));
        }
        onProgress(p);
      }),
    (r) => {
      if (r.analyzed === 0 && r.grids_checked === 0 && !r.stopped) {
        if (r.grid_failed.length === 0) return null;
      }
      const parts: string[] = [];
      if (r.analyzed > 0)
        parts.push(`Mapped ${r.mapped} of ${plural(r.analyzed, "track")}`);
      if (r.grids_checked > 0)
        parts.push(
          `Checked ${plural(r.grids_checked, "beat grid")}, ${r.grids_flagged} to check by ear`,
        );
      if (r.failed.length > 0)
        parts.push(`${r.failed.length} couldn't be read`);
      if (r.grid_failed.length > 0)
        parts.push(
          `${plural(r.grid_failed.length, "beat grid")} couldn't be checked`,
        );
      if (r.skipped > 0) parts.push(`${r.skipped} left for next time`);
      return parts.join(", ") || null;
    },
  );

export const runIntegrity = (trackIds: TrackId[] | null) =>
  run(
    "integrity",
    (onProgress) => backend.checkIntegrity(trackIds, onProgress),
    (r) =>
      `Checked ${plural(r.checked, "file")}: ${r.damaged.length} with errors in the music, ${r.edge_only} with harmless junk at the edges${
        r.unsupported > 0
          ? `, ${r.unsupported} couldn't be checked (format not supported)`
          : ""
      }`,
  );

export const runExport = (
  trackIds: TrackId[],
  folder: string,
  settings: ExportSettings,
) =>
  run(
    "export",
    (onProgress) =>
      backend.exportTracks(trackIds, folder, settings, onProgress),
    (r) =>
      `Exported ${plural(r.exported.length, "copy", "copies")}${r.failures.length ? `, ${r.failures.length} failed` : ""}`,
  );

export const runPlayerExport = (
  trackIds: TrackId[],
  folder: string,
  players: Player[],
) =>
  run(
    "export",
    (onProgress) =>
      backend.exportForPlayers(trackIds, folder, players, onProgress),
    (r) =>
      `Exported ${plural(r.exported.length, "track")}${r.skipped.length ? `, ${r.skipped.length} left out` : ""}${r.failures.length ? `, ${r.failures.length} failed` : ""}`,
  );

export const runUsbExport = (
  profile: UsbProfile,
  selection: UsbSelection,
  token: string,
) =>
  run(
    "export",
    (onProgress) => backend.runUsbExport(profile, selection, token, onProgress),
    (r) =>
      `${r.tracks.cancelled ? "Export paused after writing" : "Exported"} ${plural(r.tracks.exported.length, "copy", "copies")}, ${r.unchanged} unchanged${r.playlist_written ? ", playlist written" : ""}${r.device_library_written ? ", CDJ Device Library written" : ""}${r.tracks.failures.length ? `, ${r.tracks.failures.length} failed` : ""}`,
  );

export const runConvert = (trackIds: TrackId[] | null) =>
  run(
    "convert",
    (onProgress) => backend.convertTracks(trackIds, onProgress),
    (r) =>
      `Converted and verified ${plural(r.converted.length, "track")} to FLAC${r.failures.length ? `, ${r.failures.length} failed` : ""}`,
  );

/** `cdj` is AIFF as every CDJ plays it. */
export type ExportPreset = ExportFormat | "cdj";

export const EXPORT_FORMATS: { format: ExportPreset; label: string }[] = [
  { format: "cdj", label: "CDJ (AIFF 16-bit, 44.1 kHz)" },
  { format: "aac", label: "AAC (.m4a)" },
  { format: "mp3", label: "MP3 320" },
  { format: "flac", label: "FLAC" },
  { format: "aiff", label: "AIFF" },
  { format: "wav", label: "WAV" },
];

/** Asks for a folder and writes a copy of the track there. */
export async function exportCopy(
  trackId: TrackId,
  format: ExportPreset,
): Promise<void> {
  let folder: string | null;
  try {
    const picked = await open({
      directory: true,
      multiple: false,
      title: "Export a copy to…",
    });
    folder = typeof picked === "string" ? picked : null;
  } catch (error) {
    notifyError(`Couldn't open the folder picker: ${errorMessage(error)}`);
    return;
  }
  if (!folder) return;
  const settings =
    format === "cdj"
      ? {
          format: "aiff" as const,
          bitrate_kbps: null,
          sample_rate_hz: 44_100,
          bit_depth: 16,
        }
      : { format, bitrate_kbps: null, sample_rate_hz: null, bit_depth: null };
  await runExport([trackId], folder, settings);
}

/** Whether a track can become a FLAC: a WAV or AIFF whose file is there. */
export function isConvertible(track: Track): boolean {
  const { format } = track.properties;
  return (
    track.missing_since === null && (format === "wav" || format === "aiff")
  );
}

/**
 * Names a track in a question about it. The selection can move on while a
 * preview loads, so the highlighted row doesn't say which one is meant.
 */
function namedTrack(trackId: TrackId, path?: string): string {
  const track = useLibrary.getState().tracks.get(trackId);
  const file = fileName(path ?? track?.path ?? "");
  const title = track && trackTitle(track);
  return title && title !== file ? `“${title}” (${file})` : file;
}

/** Shows what a conversion writes and leaves out, then converts on confirm. */
export async function convertWithConfirm(trackId: TrackId): Promise<void> {
  let plan;
  try {
    plan = await backend.planConversion([trackId]);
  } catch (error) {
    notifyError(errorMessage(error));
    return;
  }
  const item = plan.planned[0];
  if (!item) {
    notifyError(plan.skipped[0]?.reason ?? "This track can't be converted.");
    return;
  }
  const lines = [
    namedTrack(trackId, item.source),
    `Writes ${fileName(item.output)} next to the original, checked sample for sample. The original isn't touched and stays the track your DJ software uses until relocation.`,
  ];
  if (item.serato.length)
    lines.push(`Serato data carried over: ${item.serato.join(", ")}.`);
  if (item.dropped.length)
    lines.push(`Not carried over: ${item.dropped.join(", ")}.`);
  const ok = await confirmAction({
    title: "Convert to FLAC?",
    body: lines.join("\n\n"),
    confirmLabel: "Convert",
  });
  if (ok) await runConvert([trackId]);
}

/** The same for every WAV and AIFF track. */
export async function convertAllWithConfirm(): Promise<void> {
  let plan;
  try {
    plan = await backend.planConversion(null);
  } catch (error) {
    notifyError(errorMessage(error));
    return;
  }
  if (plan.planned.length === 0) {
    notify("No WAV or AIFF tracks to convert.");
    return;
  }
  const dropped = new Set(plan.planned.flatMap((p) => p.dropped));
  const lines = [
    `${plural(plan.planned.length, "track")} will get a FLAC next to the original, checked sample for sample, with tags, artwork, and Serato cues carried over. Originals aren't touched and stay the tracks your DJ software uses until relocation.`,
  ];
  if (dropped.size) lines.push(`Not carried over: ${[...dropped].join(", ")}.`);
  if (plan.skipped.length)
    lines.push(`${plural(plan.skipped.length, "track")} will be skipped.`);
  const ok = await confirmAction({
    title: "Convert WAV and AIFF to FLAC?",
    body: lines.join("\n\n"),
    confirmLabel: "Convert",
  });
  if (ok) await runConvert(null);
}

/** Asks, then deletes the copy that a conversion or a repair made. */
export async function discardCopyWithConfirm(trackId: TrackId): Promise<void> {
  // The menu bar can ask before the inspector has loaded the track.
  if (!useDetails.getState().details.has(trackId)) await loadDetails(trackId);
  const details = useDetails.getState().details.get(trackId);
  if (!details) return;
  if (!details.conversion) {
    notify(`${namedTrack(trackId)} has no copy to discard.`);
    return;
  }
  const copy = fileName(details.conversion.output_path);
  const ok = await confirmAction({
    title: "Discard the copy?",
    body: `This deletes ${copy}, the copy of ${namedTrack(trackId)}. The original isn't touched.`,
    confirmLabel: "Discard",
    danger: true,
  });
  if (!ok) return;
  try {
    await backend.discardConversion(trackId);
  } catch (error) {
    notifyError(`Couldn't discard the copy: ${errorMessage(error)}`);
  }
  await loadDetails(trackId);
}

function failures(r: MirrorReport): string {
  if (!r.failed.length) return "";
  // A partial restore did change the file, so it isn't "unchanged".
  const partly = r.failed.filter((f) => f.code === "restore_incomplete");
  const untouched = r.failed.filter((f) => f.code !== "restore_incomplete");
  const parts = [];
  if (untouched.length)
    parts.push(
      `; ${untouched.length} not written, unchanged (${untouched[0].message})`,
    );
  if (partly.length)
    parts.push(
      `; ${partly.length} not restored exactly (${partly[0].message})`,
    );
  return parts.join("");
}

export const runRepair = (trackIds: TrackId[] | null) =>
  run(
    "repair",
    () => backend.repairTracks(trackIds),
    (r) =>
      `Repaired and verified ${plural(r.repaired.length, "track")}; the copies wait for relocation${r.failures.length ? `, ${r.failures.length} failed` : ""}`,
  );

/** Shows what a repair writes and leaves out, then repairs on confirm. */
export async function repairWithConfirm(
  trackIds: TrackId[] | null,
): Promise<void> {
  let plan;
  try {
    plan = await backend.planRepair(trackIds);
  } catch (error) {
    notifyError(errorMessage(error));
    return;
  }
  if (plan.planned.length === 0) {
    notifyError(plan.skipped[0]?.reason ?? "Nothing to repair.");
    return;
  }
  const lines =
    plan.planned.length === 1
      ? [
          namedTrack(plan.planned[0].track_id, plan.planned[0].source),
          `Writes ${fileName(plan.planned[0].output)} next to the original, with the audio verified byte for byte. The original isn't touched and stays the track your DJ software uses until relocation.`,
        ]
      : [
          `Writes ${plan.planned.length} repaired copies next to their originals, with the audio verified byte for byte. The originals aren't touched and stay the tracks your DJ software uses until relocation.`,
        ];
  const dropped = [...new Set(plan.planned.flatMap((p) => p.dropped))];
  if (dropped.length) lines.push(`Left out: ${dropped.join(", ")}.`);
  const ok = await confirmAction({
    title:
      plan.planned.length === 1 ? "Repair this file?" : "Repair these files?",
    body: lines.join("\n\n"),
    confirmLabel: "Repair",
  });
  if (ok) await runRepair(trackIds);
}

export const runWriteTags = (trackIds: TrackId[] | null) =>
  run(
    "write",
    (onProgress) => backend.writeTags(trackIds, onProgress),
    (r) =>
      `Wrote your values into ${plural(r.written.length, "file")}${r.unchanged.length ? `, ${r.unchanged.length} already matched` : ""}${failures(r)}`,
  );

const FIELD_NAME: Partial<Record<MetadataField, string>> = {
  album_artist: "Album artist",
  bpm: "BPM",
};

function fieldName(field: MetadataField): string {
  return FIELD_NAME[field] ?? field.charAt(0).toUpperCase() + field.slice(1);
}

/** Previews writing your and accepted values into files, asks, and writes. */
export async function writeTagsWithConfirm(
  trackIds: TrackId[] | null,
): Promise<void> {
  let plans;
  try {
    plans = await backend.planTagWrites(trackIds);
  } catch (error) {
    notifyError(errorMessage(error));
    return;
  }
  if (plans.length === 0) {
    notify("Every file already holds your values.");
    return;
  }
  const changes = plans.flatMap((p) => p.changes);
  const lines =
    plans.length === 1
      ? [
          namedTrack(plans[0].track_id, plans[0].path),
          ...changes.map(
            (c) =>
              `${fieldName(c.field)}: ${c.before ?? "blank"} → ${c.after ?? "blank"}${c.note ? ` (${c.note})` : ""}`,
          ),
        ]
      : [
          `${plural(changes.length, "value")} in ${plural(plans.length, "file")}.`,
        ];
  const rounded = changes.filter((c) => c.note).length;
  if (plans.length > 1 && rounded > 0) {
    lines.push(
      `${plural(rounded, "M4A BPM")} with decimals will also be rounded to a whole number in the file's tmpo item.`,
    );
  }
  lines.push(
    "Each write is checked before it replaces the file: Serato cues, artwork, other tags, and the audio stay exactly as they are. Overtone keeps the original values so you can restore them.",
  );
  const ok = await confirmAction({
    title: plans.length === 1 ? "Write to the file?" : "Write to files?",
    body: lines.join("\n\n"),
    confirmLabel: "Write",
  });
  if (ok) await runWriteTags(trackIds);
}

export const runRestoreTags = (trackIds: TrackId[] | null) =>
  run(
    "write",
    () => backend.restoreOriginalTags(trackIds),
    (r) =>
      `Restored the original values in ${plural(r.written.length, "file")}${failures(r)}`,
  );

/** Asks, then puts back the values the file had before Overtone wrote to it. */
export async function restoreTagsWithConfirm(trackId: TrackId): Promise<void> {
  // The menu bar can ask before the inspector has loaded the track.
  if (!useDetails.getState().details.has(trackId)) await loadDetails(trackId);
  const details = useDetails.getState().details.get(trackId);
  if (!details) return;
  if (!details.restorable) {
    notify(`Overtone hasn't changed the metadata of ${namedTrack(trackId)}.`);
    return;
  }
  const ok = await confirmAction({
    title: "Restore the original metadata?",
    body: `${namedTrack(trackId)}\n\nThis writes back the values the file had before Overtone first changed them. The audio stays exactly as it is.`,
    confirmLabel: "Restore",
    danger: true,
  });
  if (ok) await runRestoreTags([trackId]);
}

export async function cancelBackground(): Promise<void> {
  useJobs.setState((s) => ({
    background: { ...s.background, cancelling: true },
  }));
  try {
    await backend.cancelAudit();
  } catch (error) {
    notifyError(`Couldn't cancel: ${errorMessage(error)}`);
  }
}
