import type { RecoveryResult } from "./bindings/RecoveryResult";
import type { RecoveryChange } from "./bindings/RecoveryChange";
import type { OrganizationKind } from "./bindings/OrganizationKind";
import type { OrganizationEvent } from "./bindings/OrganizationEvent";
import type { BackupVerification } from "./bindings/BackupVerification";
import type { BackupStatus } from "./bindings/BackupStatus";
import type { BackupPolicy } from "./bindings/BackupPolicy";
import type { BackupInfo } from "./bindings/BackupInfo";
import type { LibraryHealthReport } from "./bindings/LibraryHealthReport";
import type { Definition } from "./bindings/Definition";
import type { HistoryComparison } from "./bindings/HistoryComparison";
import type { HistoryDecision } from "./bindings/HistoryDecision";
import type { ReconciliationPage } from "./bindings/ReconciliationPage";
import type { ReconciliationQuery } from "./bindings/ReconciliationQuery";
import type { HistoryImportReport } from "./bindings/HistoryImportReport";
import type { HistoryLogRow } from "./bindings/HistoryLogRow";
import type { HistoryQuery } from "./bindings/HistoryQuery";
import type { HistoryTable } from "./bindings/HistoryTable";
import type { PlayHistoryReport } from "./bindings/PlayHistoryReport";
import type { SetHistory } from "./bindings/SetHistory";
import type { SetLabel } from "./bindings/SetLabel";
import type { TrackHistory } from "./bindings/TrackHistory";
import type { SetAnalysis } from "./bindings/SetAnalysis";
import type { SetCatalog } from "./bindings/SetCatalog";
import type { TrackMapProgress } from "./bindings/TrackMapProgress";
import type { DuplicateProgress } from "./bindings/DuplicateProgress";
import type { DuplicateReport } from "./bindings/DuplicateReport";
import type { TrackMusicMap } from "./bindings/TrackMusicMap";
import { Channel, convertFileSrc, invoke } from "@tauri-apps/api/core";
import type { AndroidUpdateDownload } from "./bindings/AndroidUpdateDownload";
import type { AndroidUpdateProgress } from "./bindings/AndroidUpdateProgress";
import type { AndroidUpdateStatus } from "./bindings/AndroidUpdateStatus";
import type { AppStatus } from "./bindings/AppStatus";
import type { AppleFeatures } from "./bindings/AppleFeatures";
import type { AuditProgress } from "./bindings/AuditProgress";
import type { AuditReport } from "./bindings/AuditReport";
import type { CheckProgress } from "./bindings/CheckProgress";
import type { CheckReport } from "./bindings/CheckReport";
import type { CommandError } from "./bindings/CommandError";
import type { CollectionImportResult } from "./bindings/CollectionImportResult";
import type { CollectionStats } from "./bindings/CollectionStats";
import type { CollectionReview } from "./bindings/CollectionReview";
import type { CollectionCandidate } from "./bindings/CollectionCandidate";
import type { CollectionSource } from "./bindings/CollectionSource";
import type { CommentChange } from "./bindings/CommentChange";
import type { CompanionAudioQuality } from "./bindings/CompanionAudioQuality";
import type { CompanionClientStatus } from "./bindings/CompanionClientStatus";
import type { CompanionDownloadSummary } from "./bindings/CompanionDownloadSummary";
import type { CompanionHost } from "./bindings/CompanionHost";
import type { CompanionServerStatus } from "./bindings/CompanionServerStatus";
import type { MirrorPreview } from "./bindings/MirrorPreview";
import type { MirrorProgress } from "./bindings/MirrorProgress";
import type { MirrorStatus } from "./bindings/MirrorStatus";
import type { ServerMirrorReport } from "./bindings/ServerMirrorReport";
import type { ConvertProgress } from "./bindings/ConvertProgress";
import type { PairingPayload } from "./bindings/PairingPayload";
import type { SyncSummary } from "./bindings/SyncSummary";
import type { ConvertReport } from "./bindings/ConvertReport";
import type { ExportProgress } from "./bindings/ExportProgress";
import type { ExportReport } from "./bindings/ExportReport";
import type { ExportSettings } from "./bindings/ExportSettings";
import type { PlannedTrack } from "./bindings/PlannedTrack";
import type { Player } from "./bindings/Player";
import type { PlayerExportPlan } from "./bindings/PlayerExportPlan";
import type { UsbPlan } from "./bindings/UsbPlan";
import type { UsbProfile } from "./bindings/UsbProfile";
import type { UsbReport } from "./bindings/UsbReport";
import type { UsbSelection } from "./bindings/UsbSelection";
import type { PlayerProfile } from "./bindings/PlayerProfile";
import type { FieldValue } from "./bindings/FieldValue";
import type { FieldWrite } from "./bindings/FieldWrite";
import type { TagWritePlan } from "./bindings/TagWritePlan";
import type { TagWriteProgress } from "./bindings/TagWriteProgress";
import type { ImportCheck } from "./bindings/ImportCheck";
import type { IntegrityProgress } from "./bindings/IntegrityProgress";
import type { IntegrityRunReport } from "./bindings/IntegrityRunReport";
import type { LookupProgress } from "./bindings/LookupProgress";
import type { LookupReport } from "./bindings/LookupReport";
import type { LookupSettings } from "./bindings/LookupSettings";
import type { MediaCommand } from "./bindings/MediaCommand";
import type { MetadataField } from "./bindings/MetadataField";
import type { MetadataSuggestion } from "./bindings/MetadataSuggestion";
import type { SuggestionId } from "./bindings/SuggestionId";
import type { TrackDetails } from "./bindings/TrackDetails";
import type { LibraryRoot } from "./bindings/LibraryRoot";
import type { MirrorReport } from "./bindings/MirrorReport";
import type { RekordboxExportPlan } from "./bindings/RekordboxExportPlan";
import type { RekordboxExportReport } from "./bindings/RekordboxExportReport";
import type { RekordboxTagPlan } from "./bindings/RekordboxTagPlan";
import type { RekordboxTagReport } from "./bindings/RekordboxTagReport";
import type { RepairReport } from "./bindings/RepairReport";
import type { ReviewStatus } from "./bindings/ReviewStatus";
import type { RunningApps } from "./bindings/RunningApps";
import type { ScanProgress } from "./bindings/ScanProgress";
import type { KeyBpmImportReport } from "./bindings/KeyBpmImportReport";
import type { ScanReport } from "./bindings/ScanReport";
import type { SeratoSyncPlan } from "./bindings/SeratoSyncPlan";
import type { SeratoSyncReport } from "./bindings/SeratoSyncReport";
import type { ForensicFrameGrid } from "./bindings/ForensicFrameGrid";
import type { ForensicOpusEdge } from "./bindings/ForensicOpusEdge";
import type { ForensicWall } from "./bindings/ForensicWall";
import type { ModelWindowScore } from "./bindings/ModelWindowScore";
import type { SpectrogramImage } from "./bindings/SpectrogramImage";
import type { StageArea } from "./bindings/StageArea";
import type { TrackForensics } from "./bindings/TrackForensics";
import type { WallShape } from "./bindings/WallShape";
import type { InterruptedWrite } from "./bindings/InterruptedWrite";
import type { RestorePlan } from "./bindings/RestorePlan";
import type { RestoreReport } from "./bindings/RestoreReport";
import type { SyncBackup } from "./bindings/SyncBackup";
import type { SyncRun } from "./bindings/SyncRun";
import type { Track } from "./bindings/Track";
import type { TraktorSyncPlan } from "./bindings/TraktorSyncPlan";
import type { TraktorSyncReport } from "./bindings/TraktorSyncReport";
import type { TrackId } from "./bindings/TrackId";
import type { Vibe } from "./bindings/Vibe";
import type { VibeId } from "./bindings/VibeId";
import type { WaveformPeaks } from "./bindings/WaveformPeaks";
import type { BeatStructure } from "./bindings/BeatStructure";
import type { MusicPassProgress } from "./bindings/MusicPassProgress";
import type { MusicPassReport } from "./bindings/MusicPassReport";
import type { TrackMusicSummary } from "./bindings/TrackMusicSummary";
import type { OutputDevice } from "./bindings/OutputDevice";
import type { OutputDevices } from "./bindings/OutputDevices";
import type { PlaybackState } from "./bindings/PlaybackState";
import type { DeckSide } from "./bindings/DeckSide";
import type { DoubleAnchor } from "./bindings/DoubleAnchor";
import type { DoubleAnchorKind } from "./bindings/DoubleAnchorKind";
import type { DoubleCompatibility } from "./bindings/DoubleCompatibility";
import type { DoubleDeckSummary } from "./bindings/DoubleDeckSummary";
import type { DoubleLiveControls } from "./bindings/DoubleLiveControls";
import type { DoublePlan } from "./bindings/DoublePlan";
import type { DoublePlaybackState } from "./bindings/DoublePlaybackState";
import type { DoublePrepareRequest } from "./bindings/DoublePrepareRequest";
import type { DoubleSessionSnapshot } from "./bindings/DoubleSessionSnapshot";
import type { DoubleStretchMode } from "./bindings/DoubleStretchMode";
import type { DoubleTransitionConfig } from "./bindings/DoubleTransitionConfig";
import type { DoubleTransitionPreset } from "./bindings/DoubleTransitionPreset";
import type { EchoDivision } from "./bindings/EchoDivision";
import type { TransitionAnchor } from "./bindings/TransitionAnchor";
import type { TransitionCurve } from "./bindings/TransitionCurve";
import type { SectionKind } from "./bindings/SectionKind";
import type { TrackSection } from "./bindings/TrackSection";
import { levelColour } from "./lib/spectrogramAxes";

export type {
  ConvertProgress,
  ConvertReport,
  ExportProgress,
  ExportReport,
  ExportSettings,
  ImportCheck,
  PlannedTrack,
  Player,
  PlayerExportPlan,
  PlayerProfile,
  UsbSelection,
  UsbReport,
  UsbProfile,
  UsbPlan,
  FieldValue,
  FieldWrite,
  IntegrityProgress,
  IntegrityRunReport,
  LookupProgress,
  LookupReport,
  LookupSettings,
  MetadataField,
  MetadataSuggestion,
  RepairReport,
  SuggestionId,
  TagWritePlan,
  TagWriteProgress,
  TrackDetails,
};
export type { Conversion } from "./bindings/Conversion";
export type { ConversionPlan } from "./bindings/ConversionPlan";
export type { ExportFormat } from "./bindings/ExportFormat";
export type { FieldSource } from "./bindings/FieldSource";
export type { IntegrityCheck } from "./bindings/IntegrityCheck";
export type { LoudnessReport } from "./bindings/LoudnessReport";
export type { Provider } from "./bindings/Provider";
export type {
  AppStatus,
  AuditProgress,
  AuditReport,
  CommandError,
  CommentChange,
  LibraryRoot,
  MirrorReport,
  RekordboxExportPlan,
  RekordboxExportReport,
  RekordboxTagPlan,
  RekordboxTagReport,
  ReviewStatus,
  RunningApps,
  ScanProgress,
  ScanReport,
  ForensicFrameGrid,
  ForensicOpusEdge,
  ForensicWall,
  ModelWindowScore,
  SeratoSyncPlan,
  SeratoSyncReport,
  SpectrogramImage,
  InterruptedWrite,
  RestorePlan,
  RestoreReport,
  SyncBackup,
  SyncRun,
  Track,
  TrackForensics,
  TrackId,
  WallShape,
  TraktorSyncPlan,
  TraktorSyncReport,
  Vibe,
  VibeId,
  WaveformPeaks,
  BeatStructure,
  OutputDevice,
  OutputDevices,
  PlaybackState,
  DeckSide,
  DoubleAnchor,
  DoubleAnchorKind,
  DoubleCompatibility,
  DoubleDeckSummary,
  DoubleLiveControls,
  DoublePlan,
  DoublePlaybackState,
  DoublePrepareRequest,
  DoubleSessionSnapshot,
  DoubleStretchMode,
  DoubleTransitionConfig,
  DoubleTransitionPreset,
  EchoDivision,
  TransitionAnchor,
  TransitionCurve,
  SectionKind,
  TrackSection,
};
export type { AudioFormat } from "./bindings/AudioFormat";
export type { AudioProperties } from "./bindings/AudioProperties";
export type { DjApp } from "./bindings/DjApp";
export type { LibrarySummary } from "./bindings/LibrarySummary";
export type { MirrorFailure } from "./bindings/MirrorFailure";
export type { QualityReport } from "./bindings/QualityReport";
export type { QualityVerdict } from "./bindings/QualityVerdict";
export type { RekordboxPlaylistSummary } from "./bindings/RekordboxPlaylistSummary";
export type { RekordboxTagAction } from "./bindings/RekordboxTagAction";
export type { RekordboxTagChange } from "./bindings/RekordboxTagChange";
export type { ScanFailure } from "./bindings/ScanFailure";
export type { SeratoFilePlan } from "./bindings/SeratoFilePlan";
export type { SeratoFileAction } from "./bindings/SeratoFileAction";
export type { SeratoFolderReport } from "./bindings/SeratoFolderReport";
export type { SyncStatus } from "./bindings/SyncStatus";
export type { TrackTags } from "./bindings/TrackTags";
export type { TraktorPlaylistSummary } from "./bindings/TraktorPlaylistSummary";
export type { TraktorSkippedTrack } from "./bindings/TraktorSkippedTrack";
export type { VerdictCounts } from "./bindings/VerdictCounts";
export type { VibePath } from "./bindings/VibePath";

/** Whether a rejected `invoke` value is the backend's structured error. */
export function isCommandError(value: unknown): value is CommandError {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as CommandError).code === "string" &&
    typeof (value as CommandError).message === "string"
  );
}

/** Human-readable text for anything an `invoke` call rejects with. */
export function errorMessage(error: unknown): string {
  if (isCommandError(error)) return error.message;
  if (error instanceof Error) return error.message;
  return String(error);
}

/** Path prefix the mock backend uses for files that don't exist. */
export const MOCK_PATH_PREFIX = "mock://";

/**
 * A URL an `<audio>` element can play for a library file. In the mock
 * backend (`mock://...` paths) this is a short silent WAV data URL.
 */
export function audioSrc(path: string): string {
  if (path.startsWith(MOCK_PATH_PREFIX)) return MOCK_SILENT_WAV;
  return convertFileSrc(path);
}

/**
 * A URL an `<img>` can show for an image path returned by the backend, such
 * as `SpectrogramImage.path`. Paths starting with `mock://spectrogram` come
 * from the mock backend and become a generated gradient data URL.
 */
export function imageSrc(path: string): string {
  if (path.startsWith(MOCK_PATH_PREFIX)) return mockSpectrogramDataUrl(path);
  return convertFileSrc(path);
}

/** Half a second of 8 kHz mono 8-bit silence. */
const MOCK_SILENT_WAV = (() => {
  const samples = 4000;
  const bytes = new Uint8Array(44 + samples).fill(128);
  const view = new DataView(bytes.buffer);
  const text = (offset: number, value: string) => {
    for (let i = 0; i < value.length; i += 1) {
      bytes[offset + i] = value.charCodeAt(i);
    }
  };
  text(0, "RIFF");
  view.setUint32(4, 36 + samples, true);
  text(8, "WAVE");
  text(12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true); // PCM
  view.setUint16(22, 1, true); // mono
  view.setUint32(24, 8000, true);
  view.setUint32(28, 8000, true);
  view.setUint16(32, 1, true);
  view.setUint16(34, 8, true);
  text(36, "data");
  view.setUint32(40, samples, true);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return `data:audio/wav;base64,${btoa(binary)}`;
})();

function mockSpectrogramDataUrl(path: string): string {
  // `mock://spectrogram/<id>-<lin|log>?cutoff=<hz>` draws a dark image whose
  // energy stops at the cutoff, like a real lossy transcode.
  const cutoff = Number(/cutoff=(\d+)/.exec(path)?.[1] ?? 22050);
  const edge = Math.max(0, Math.min(1, 1 - cutoff / 22050)) * 100;
  const stop = (offset: number, db: number) => {
    const [r, g, b] = levelColour(db);
    return `<stop offset="${offset}%" stop-color="rgb(${r},${g},${b})"/>`;
  };
  const svg =
    `<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="400" ` +
    `preserveAspectRatio="none"><defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1">` +
    stop(0, -115) +
    stop(edge, -112) +
    stop(Math.min(100, edge + 3), -72) +
    stop(100, -38) +
    `</linearGradient></defs>` +
    `<rect width="1200" height="400" fill="url(#g)"/></svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

/** A progress channel; the backend streams messages to `onMessage`. */
function channel<T>(onMessage?: (message: T) => void): Channel<T> {
  const ch = new Channel<T>();
  if (onMessage) ch.onmessage = onMessage;
  return ch;
}

/**
 * Typed wrappers around Tauri commands. Argument and result types come from
 * the Rust structs via ts-rs (`src/bindings/`, regenerated by `cargo test`).
 * Every promise rejects with a `CommandError` (see `isCommandError`).
 */
export const commands = {
  libraryBackupStatus: () => invoke<BackupStatus>("library_backup_status"),
  createLibraryBackup: () => invoke<BackupInfo>("create_library_backup"),
  setLibraryBackupPolicy: (policy: BackupPolicy) =>
    invoke<BackupStatus>("set_library_backup_policy", { policy }),
  verifyLibraryBackup: (id: string) =>
    invoke<BackupVerification>("verify_library_backup", { id }),
  previewLibraryRecovery: (id: string) =>
    invoke<RecoveryChange[]>("preview_library_recovery", { id }),
  recoverLibraryOrganization: (id: string, selected: string[]) =>
    invoke<RecoveryResult>("recover_library_organization", { id, selected }),
  libraryOrganizationHistory: (before?: number, kind?: OrganizationKind) =>
    invoke<OrganizationEvent[]>("library_organization_history", {
      before,
      kind,
    }),
  exportLibraryArchive: (archive: string, snapshot?: string) =>
    invoke<BackupVerification>("export_library_archive", { archive, snapshot }),
  importLibraryArchive: (archive: string) =>
    invoke<BackupVerification>("import_library_archive", { archive }),
  libraryHealth: (refresh: boolean) =>
    invoke<LibraryHealthReport>("library_health", { refresh }),
  reviewLibraryHealth: (ids: string[], dismissed: boolean) =>
    invoke<void>("review_library_health", { ids, dismissed }),
  appStatus: () => invoke<AppStatus>("app_status"),

  /** Every track in the library, including missing ones. */
  listTracks: () => invoke<Track[]>("list_tracks"),
  /** Reloads a single track from the library. */
  getTrack: (trackId: TrackId) => invoke<Track>("get_track", { trackId }),
  findDuplicates: (
    exactOnly: boolean,
    onProgress: (progress: DuplicateProgress) => void,
  ) =>
    invoke<DuplicateReport>("find_duplicates", {
      exactOnly,
      onProgress: channel(onProgress),
    }),
  setCatalog: () => invoke<SetCatalog>("set_catalog"),
  setAddFolder: (path: string) => invoke<void>("set_add_folder", { path }),
  setRemoveFolder: (path: string) =>
    invoke<void>("set_remove_folder", { path }),
  openCredit: (url: string) => invoke<void>("open_credit", { url }),
  setOpenLink: (url: string, preferApp = false) =>
    invoke<void>("set_open_link", { url, preferApp }),
  setArtwork: (path: string) => invoke<string | null>("set_artwork", { path }),
  setAnalysis: (path: string) => invoke<SetAnalysis>("set_analysis", { path }),
  setWaveformPreview: (path: string) =>
    invoke<[number, number][] | null>("set_waveform_preview", { path }),
  setPrepareAnalysis: (path: string) =>
    invoke<null>("set_analysis", { path, prepareOnly: true }),
  setPlay: (path: string, startSec: number) =>
    invoke<PlaybackState & { artwork: string | null }>("set_play", {
      path,
      startSec,
    }),

  listVibes: () => invoke<Vibe[]>("list_vibes"),
  listRoots: () => invoke<LibraryRoot[]>("list_roots"),
  /** Also lets the webview read audio inside the folder. */
  addRoot: (path: string) => invoke<LibraryRoot>("add_root", { path }),
  /** Stops indexing a folder; its tracks stay in the library. */
  removeRoot: (id: number) => invoke<null>("remove_root", { id }),

  /** Scans every library folder. `refresh` rereads tags of unchanged files. */
  scanLibrary: (
    refresh: boolean,
    onProgress?: (progress: ScanProgress) => void,
  ) =>
    invoke<ScanReport>("scan_library", {
      refresh,
      onProgress: channel(onProgress),
    }),

  /**
   * Reads key and BPM from Serato's, Traktor's, and Rekordbox's libraries.
   * Their files are only read, so this is safe while they run.
   */
  importKeyBpm: () => invoke<KeyBpmImportReport>("import_key_bpm"),

  /**
   * Analyzes the given tracks, or every track still pending when `trackIds`
   * is null. Only one audit runs at a time (rejects with code `busy`).
   */
  auditTracks: (
    trackIds: TrackId[] | null,
    onProgress?: (progress: AuditProgress) => void,
  ) =>
    invoke<AuditReport>("audit_tracks", {
      trackIds,
      onProgress: channel(onProgress),
    }),
  /** Stops the running audit after the tracks in flight finish. */
  cancelAudit: () => invoke<null>("cancel_audit"),
  setReview: (trackId: TrackId, review: ReviewStatus) =>
    invoke<Track>("set_review", { trackId, review }),
  /** `null` until the track has been analyzed. */
  trackWaveform: (trackId: TrackId) =>
    invoke<WaveformPeaks | null>("track_waveform", { trackId }),
  /** Pass `path` to `imageSrc`. */
  renderSpectrogram: (trackId: TrackId, log: boolean) =>
    invoke<SpectrogramImage>("render_spectrogram", { trackId, log }),
  /** On-demand forensic evidence for spectrogram overlays and spectrum profile. */
  trackForensics: (trackId: TrackId) =>
    invoke<TrackForensics>("track_forensics", { trackId }),

  /** Nested vibes use `/`, for example `Dubs/Deep`. */
  createVibe: (path: string) => invoke<Vibe>("create_vibe", { path }),
  renameVibe: (vibeId: VibeId, newPath: string) =>
    invoke<Vibe>("rename_vibe", { vibeId, newPath }),
  moveVibe: (vibeId: VibeId, parentId: VibeId | null) =>
    invoke<Vibe>("move_vibe", { vibeId, parentId }),
  deleteVibe: (vibeId: VibeId) => invoke<null>("delete_vibe", { vibeId }),
  assignVibe: (trackIds: TrackId[], vibeId: VibeId) =>
    invoke<null>("assign_vibe", { trackIds, vibeId }),
  unassignVibe: (trackIds: TrackId[], vibeId: VibeId) =>
    invoke<null>("unassign_vibe", { trackIds, vibeId }),

  djAppsRunning: () => invoke<RunningApps>("dj_apps_running"),
  /** `null` plans into each volume's own `_Serato_` folder. */
  planSeratoSync: (seratoDir: string | null) =>
    invoke<SeratoSyncPlan[]>("plan_serato_sync", { seratoDir }),
  applySeratoSync: (seratoDir: string | null) =>
    invoke<SeratoSyncReport>("apply_serato_sync", { seratoDir }),
  /** `null` uses `rekordbox.xml` in Overtone's data folder. */
  planRekordboxExport: (path: string | null) =>
    invoke<RekordboxExportPlan>("plan_rekordbox_export", { path }),
  exportRekordboxXml: (path: string | null) =>
    invoke<RekordboxExportReport>("export_rekordbox_xml", { path }),
  /** `null` uses `~/Library/Pioneer/rekordbox/master.db`. Planning reads a copy. */
  planRekordboxTags: (db: string | null) =>
    invoke<RekordboxTagPlan>("plan_rekordbox_tags", { db }),
  applyRekordboxTags: (db: string | null) =>
    invoke<RekordboxTagReport>("apply_rekordbox_tags", { db }),
  /** `null` uses the only `collection.nml` Traktor has. */
  planTraktorSync: (collection: string | null) =>
    invoke<TraktorSyncPlan>("plan_traktor_sync", { collection }),
  applyTraktorSync: (collection: string | null) =>
    invoke<TraktorSyncReport>("apply_traktor_sync", { collection }),
  /** `vibe` limits the mirror to one vibe; `null` covers every track. */
  planTagMirror: (vibe: string | null) =>
    invoke<CommentChange[]>("plan_tag_mirror", { vibe }),
  applyTagMirror: (vibe: string | null) =>
    invoke<MirrorReport>("apply_tag_mirror", { vibe }),
  restoreComments: () => invoke<MirrorReport>("restore_comments"),
  syncHistory: (limit: number) => invoke<SyncRun[]>("sync_history", { limit }),
  /** The backups of the runs `syncHistory` returns for the same limit. */
  syncBackups: (limit: number) =>
    invoke<SyncBackup[]>("sync_backups", { limit }),
  /** Finishes or undoes syncs that stopped partway, and returns them all. */
  recoverSyncs: () => invoke<InterruptedWrite[]>("recover_syncs"),
  /** Stops tracking an interrupted sync, leaving the files as they are. */
  keepInterruptedSync: (id: string) =>
    invoke<null>("keep_interrupted_sync", { id }),
  planSyncRestore: (runId: number) =>
    invoke<RestorePlan>("plan_sync_restore", { runId }),
  /** Restores only if the files still match the preview with this token. */
  applySyncRestore: (runId: number, token: string) =>
    invoke<RestoreReport>("apply_sync_restore", { runId, token }),

  /** Field sources, pending suggestions, loudness, integrity, conversion. */
  trackDetails: (trackId: TrackId) =>
    invoke<TrackDetails>("track_details", { trackId }),
  /** The DJ's own value; `null` blanks the field on purpose. */
  setTrackField: (
    trackId: TrackId,
    field: MetadataField,
    value: string | null,
  ) => invoke<FieldValue>("set_track_field", { trackId, field, value }),
  /** Drops the DJ's or an accepted lookup's value; the file's shows again. */
  resetTrackField: (trackId: TrackId, field: MetadataField) =>
    invoke<FieldValue>("reset_track_field", { trackId, field }),
  listSuggestions: () => invoke<MetadataSuggestion[]>("list_suggestions"),
  /** `replace` must be true when the field already holds another value. */
  acceptSuggestion: (suggestionId: SuggestionId, replace: boolean) =>
    invoke<FieldValue>("accept_suggestion", { suggestionId, replace }),
  rejectSuggestion: (suggestionId: SuggestionId) =>
    invoke<null>("reject_suggestion", { suggestionId }),
  lookupSettings: () => invoke<LookupSettings>("lookup_settings"),
  /** `null` leaves a value as it is; an empty string removes it. */
  setLookupSettings: (
    acoustidKey: string | null,
    discogsToken: string | null,
    contact: string | null,
  ) =>
    invoke<LookupSettings>("set_lookup_settings", {
      acoustidKey,
      discogsToken,
      contact,
    }),
  /**
   * Looks up the given tracks, or every track not looked up yet for null.
   * Shares the background job slot with audits (`cancelAudit` stops it).
   */
  lookupTracks: (
    trackIds: TrackId[] | null,
    onProgress?: (progress: LookupProgress) => void,
  ) =>
    invoke<LookupReport>("lookup_tracks", {
      trackIds,
      onProgress: channel(onProgress),
    }),
  /** Checks the given tracks, or every unchecked or changed one for null. */
  checkIntegrity: (
    trackIds: TrackId[] | null,
    onProgress?: (progress: IntegrityProgress) => void,
  ) =>
    invoke<IntegrityRunReport>("check_integrity", {
      trackIds,
      onProgress: channel(onProgress),
    }),
  /** Writes copies into `folder`; never replaces an existing file. */
  exportTracks: (
    trackIds: TrackId[],
    folder: string,
    settings: ExportSettings,
    onProgress?: (progress: ExportProgress) => void,
  ) =>
    invoke<ExportReport>("export_tracks", {
      trackIds,
      folder,
      settings,
      onProgress: channel(onProgress),
    }),
  /** The players a USB export can target. */
  playerProfiles: () => invoke<PlayerProfile[]>("player_profiles"),
  /** Checks tracks against players and the drive `folder` is on. */
  planPlayerExport: (trackIds: TrackId[], folder: string, players: Player[]) =>
    invoke<PlayerExportPlan>("plan_player_export", {
      trackIds,
      folder,
      players,
    }),
  /** Copies what the players read, converts the rest; never replaces a file. */
  exportForPlayers: (
    trackIds: TrackId[],
    folder: string,
    players: Player[],
    onProgress?: (progress: ExportProgress) => void,
  ) =>
    invoke<ExportReport>("export_for_players", {
      trackIds,
      folder,
      players,
      onProgress: channel(onProgress),
    }),
  usbProfiles: () => invoke<UsbProfile[]>("usb_profiles"),
  saveUsbProfile: (profile: UsbProfile) =>
    invoke<UsbProfile>("save_usb_profile", { profile }),
  deleteUsbProfile: (name: string) =>
    invoke<void>("delete_usb_profile", { name }),
  previewUsbExport: (profile: UsbProfile, selection: UsbSelection) =>
    invoke<UsbPlan>("preview_usb_export", { profile, selection }),
  runUsbExport: (
    profile: UsbProfile,
    selection: UsbSelection,
    token: string,
    onProgress?: (progress: ExportProgress) => void,
  ) =>
    invoke<UsbReport>("run_usb_export", {
      profile,
      selection,
      token,
      onProgress: channel(onProgress),
    }),
  /** Tracks whose latest integrity check found errors in the music. */
  damagedTracks: () => invoke<TrackId[]>("damaged_tracks"),
  /** Tracks whose import check found something DJ apps are likely to refuse. */
  importProblemTracks: () => invoke<TrackId[]>("import_problem_tracks"),
  /** Tracks in vibes whose import check found something, before a sync. */
  syncPreflight: () => invoke<ImportCheck[]>("sync_preflight"),
  /** Whether the import check shows the opt-in Info-frame caution. */
  showInfoFrameCaution: () => invoke<boolean>("show_info_frame_caution"),
  setShowInfoFrameCaution: (show: boolean) =>
    invoke<boolean>("set_show_info_frame_caution", { show }),
  /** Previews repaired copies (null: every repairable track). */
  planRepair: (trackIds: TrackId[] | null) =>
    invoke<RepairReport>("plan_repair", { trackIds }),
  /** Writes verified repaired copies next to the originals. */
  repairTracks: (trackIds: TrackId[] | null) =>
    invoke<RepairReport>("repair_tracks", { trackIds }),
  /** Previews converting the given tracks, or every WAV and AIFF for null. */
  planConversion: (trackIds: TrackId[] | null) =>
    invoke<ConvertReport>("plan_conversion", { trackIds }),
  convertTracks: (
    trackIds: TrackId[] | null,
    onProgress?: (progress: ConvertProgress) => void,
  ) =>
    invoke<ConvertReport>("convert_tracks", {
      trackIds,
      onProgress: channel(onProgress),
    }),
  /** Deletes the FLAC Overtone wrote for a track (never the original). */
  discardConversion: (trackId: TrackId) =>
    invoke<boolean>("discard_conversion", { trackId }),
  /** Previews writing your and accepted values into files (null: every
   * track that has some). */
  planTagWrites: (trackIds: TrackId[] | null) =>
    invoke<TagWritePlan[]>("plan_tag_writes", { trackIds }),
  writeTags: (
    trackIds: TrackId[] | null,
    onProgress?: (progress: TagWriteProgress) => void,
  ) =>
    invoke<MirrorReport>("write_tags", {
      trackIds,
      onProgress: channel(onProgress),
    }),
  /** Puts back the values files had before Overtone wrote them. */
  restoreOriginalTags: (trackIds: TrackId[] | null) =>
    invoke<MirrorReport>("restore_original_tags", { trackIds }),

  /** Native Rust audio playback and real-time NEON DSP visualizer commands. */
  playerLoad: (trackId: TrackId, autoplay: boolean) =>
    invoke<PlaybackState & { artwork?: string | null }>("player_load", {
      trackId,
      autoplay,
    }),
  playerPlay: () => invoke<PlaybackState>("player_play"),
  playerPause: () => invoke<PlaybackState>("player_pause"),
  playerSeek: (seconds: number) =>
    invoke<PlaybackState>("player_seek", { seconds }),
  playerSetVolume: (volume: number) =>
    invoke<PlaybackState>("player_set_volume", { volume }),
  playerState: () => invoke<PlaybackState>("player_state"),
  /** The connected output devices and the one playback uses. */
  audioOutputDevices: () => invoke<OutputDevices>("audio_output_devices"),
  /** Plays through `device` from now on, or the system default with null. */
  setAudioOutputDevice: (device: OutputDevice | null) =>
    invoke<OutputDevices>("set_audio_output_device", { device }),
  /** Prepares, aligns, time-stretches, and loads a Quick Double pair. */
  doublePrepare: (request: DoublePrepareRequest) =>
    invoke<DoubleSessionSnapshot>("double_prepare", { request }),
  /** Updates Quick Double's live EQ/bass-owner/solo/nudge/bar-offset controls atomically. */
  doubleSetControls: (controls: DoubleLiveControls) =>
    invoke<DoublePlaybackState>("double_set_controls", { controls }),
  doublePlay: () => invoke<DoublePlaybackState>("double_play"),
  doublePause: () => invoke<DoublePlaybackState>("double_pause"),
  doubleSeek: (seconds: number) =>
    invoke<DoublePlaybackState>("double_seek", { seconds }),
  doubleStop: () => invoke<DoublePlaybackState>("double_stop"),
  doubleState: () => invoke<DoublePlaybackState>("double_state"),
  /** The visualizers Rust draws behind the page on this system. */
  nativeVisualizers: () => invoke<string[]>("native_visualizers"),
  /** Shows a native visualizer, resolving once its first frame is up. */
  showNativeVisualizer: (
    visualizer: string,
    area: StageArea,
    shuffled?: boolean,
    reducedMotion?: boolean,
  ) =>
    invoke<void>("show_native_visualizer", {
      visualizer,
      area,
      shuffled,
      reducedMotion,
    }),
  /** Builds a native visualizer ahead of time, so showing it is instant. */
  prepareNativeVisualizer: (visualizer: string) =>
    invoke<void>("prepare_native_visualizer", { visualizer }),
  moveNativeVisualizer: (area: StageArea) =>
    invoke<void>("move_native_visualizer", { area }),
  hideNativeVisualizer: () => invoke<void>("hide_native_visualizer"),
  /** Morphs the native visualizer to its next look. */
  nextNativeLook: () => invoke<void>("next_native_look"),
  /** Lets the brightest light in native visualizers go past white. */
  setNativeHdr: (enabled: boolean) =>
    invoke<void>("set_native_hdr", { enabled }),
  /** Tints native visualizers from the track's artwork and key. */
  setNativeCoverTint: (enabled: boolean) =>
    invoke<void>("set_native_cover_tint", { enabled }),
  /** The playing track's beats, which native visualizers follow. */
  setNativeBeats: (beats: BeatStructure | null) =>
    invoke<void>("set_native_beats", { beats }),
  /**
   * The playing track, whose stored music map and loudness audit Rust reads
   * itself for the native visualizers. `reload` asks for them again even if
   * Rust has the track, after the page's map changed.
   */
  setNativeTrack: (trackId: TrackId | null, reload: boolean) =>
    invoke<void>("set_native_track", { trackId, reload }),
  analyzeTrackBeats: (trackId: TrackId) =>
    invoke<BeatStructure>("analyze_track_beats", { trackId }),
  /** Streams commands from media keys, Control Center, and AirPods. */
  mediaSubscribe: (onCommand: (command: MediaCommand) => void) =>
    invoke<void>("media_subscribe", { onCommand: channel(onCommand) }),
  /** Keeps the display from sleeping while `awake` (the Visualizer plays). */
  setKeepDisplayAwake: (awake: boolean) =>
    invoke<void>("set_keep_display_awake", { awake }),
  /** Which Apple on-device features this Mac can use; `refresh` asks the
   * helper again instead of answering from memory. */
  appleFeatures: (refresh = false) =>
    invoke<AppleFeatures>("apple_features", { refresh }),
  /** The track's musical map (beats, labeled sections, instrument
   * activity) and what made it: Music Understanding or Overtone's own
   * analysis. Analyzes the track first if needed. Null when nothing could
   * map it or the analysis found nothing. */
  trackMusicMap: (
    trackId: TrackId,
    onProgress?: (progress: TrackMapProgress) => void,
  ) =>
    invoke<TrackMusicMap | null>("track_music_map", {
      trackId,
      onProgress: channel(onProgress),
    }),
  /** Summaries of every track with a current music map. */
  musicSummaries: () => invoke<TrackMusicSummary[]>("music_summaries"),
  /**
   * Maps the given tracks, or every track without a current map for null,
   * with Music Understanding. Shares the job slot with audits
   * (`cancelAudit` stops it); rejects with `unavailable` when this Mac
   * can't run it.
   */
  mapMusic: (
    trackIds: TrackId[] | null,
    onProgress?: (progress: MusicPassProgress) => void,
  ) =>
    invoke<MusicPassReport>("map_music", {
      trackIds,
      onProgress: channel(onProgress),
    }),
  discoverCollection: () =>
    invoke<CollectionCandidate[]>("discover_collection"),
  collectionStats: (revision: number) =>
    invoke<CollectionStats>("collection_stats", { revision }),
  /** Sources already read in this review are reused unless `rescan` is set. */
  previewCollection: (
    sources: CollectionSource[],
    combineFolders: string[],
    rescan: boolean,
  ) =>
    invoke<CollectionReview>("preview_collection", {
      sources,
      combineFolders,
      rescan,
    }),
  importCollection: (revision: number) =>
    invoke<CollectionImportResult>("import_collection", { revision }),
  importPaths: (paths: string[]) =>
    invoke<ScanReport>("import_paths", { paths }),
  /** Checks audio quality of files, folders, and archives without importing. */
  checkPaths: (
    paths: string[],
    onProgress?: (progress: CheckProgress) => void,
  ) =>
    invoke<CheckReport>("check_paths", {
      paths,
      onProgress: channel(onProgress),
    }),
  cancelCheck: () => invoke<void>("cancel_check"),
  clearCheck: () => invoke<void>("clear_check"),
  checkRenderSpectrogram: (itemId: number, log: boolean) =>
    invoke<SpectrogramImage>("check_render_spectrogram", { itemId, log }),
  checkForensics: (itemId: number) =>
    invoke<TrackForensics>("check_forensics", { itemId }),
  checkWaveform: (itemId: number) =>
    invoke<WaveformPeaks | null>("check_waveform", { itemId }),
  checkPlay: (itemId: number, autoplay: boolean) =>
    invoke<PlaybackState>("check_play", { itemId, autoplay }),
  checkRevealFile: (itemId: number) =>
    invoke<void>("check_reveal_file", { itemId }),
  companionServerStatus: () =>
    invoke<CompanionServerStatus>("companion_server_status"),
  companionStartServer: (port: number | null = null) =>
    invoke<CompanionServerStatus>("companion_start_server", { port }),
  companionStopServer: () =>
    invoke<CompanionServerStatus>("companion_stop_server"),
  companionCreatePairing: () =>
    invoke<PairingPayload>("companion_create_pairing"),
  companionRevokeDevice: (deviceId: string) =>
    invoke<boolean>("companion_revoke_device", { deviceId }),
  companionStatus: () => invoke<CompanionClientStatus>("companion_status"),
  /**
   * Pairs at the first of `baseUrls` that works. With `hostId`, only that
   * desktop will do, and this phone's earlier pairing with it is replaced.
   */
  companionPair: (
    baseUrls: string[],
    code: string,
    deviceName: string,
    hostId: string | null,
  ) =>
    invoke<SyncSummary>("companion_pair", {
      baseUrls,
      code,
      deviceName,
      hostId,
    }),
  /**
   * Imports play history from Serato, which is only read. With `refresh`,
   * only from places imported before whose files changed.
   */
  importPlayHistory: (refresh: boolean) =>
    invoke<HistoryImportReport>("import_play_history", { refresh }),
  playHistoryReport: (query: HistoryQuery) =>
    invoke<PlayHistoryReport>("play_history_report", { query }),
  playHistoryReconciliation: (query: ReconciliationQuery) =>
    invoke<ReconciliationPage>("play_history_reconciliation", { query }),
  decidePlayHistoryMatch: (
    entryId: number,
    trackId: TrackId,
    decision: HistoryDecision,
  ) =>
    invoke<void>("decide_play_history_match", { entryId, trackId, decision }),
  /** One track's plays, or null when none count in the query. */
  playHistoryTrack: (query: HistoryQuery, key: string) =>
    invoke<TrackHistory | null>("play_history_track", { query, key }),
  playHistorySet: (query: HistoryQuery, id: number) =>
    invoke<SetHistory | null>("play_history_set", { query, id }),
  /** Every load, newest first, and why those left out don't count. */
  playHistoryLog: (query: HistoryQuery) =>
    invoke<HistoryLogRow[]>("play_history_log", { query }),
  comparePlayHistory: (a: HistoryQuery, b: HistoryQuery) =>
    invoke<HistoryComparison>("compare_play_history", { a, b }),
  labelPlayHistorySet: (
    query: HistoryQuery,
    id: number,
    label: SetLabel | null,
  ) => invoke<void>("label_play_history_set", { query, id, label }),
  /** One table as CSV, or the whole report as JSON when `table` is null. */
  exportPlayHistory: (
    query: HistoryQuery,
    table: HistoryTable | null,
    path: string,
  ) => invoke<void>("export_play_history", { query, table, path }),
  playHistoryDefinitions: () =>
    invoke<Definition[]>("play_history_definitions"),
  /** Paths of the tracks' covers, for `imageSrc`. Null without one. */
  playHistoryCovers: (trackIds: TrackId[]) =>
    invoke<(string | null)[]>("play_history_covers", { trackIds }),

  /** The home servers this Mac mirrors. */
  mirrorStatus: () => invoke<MirrorStatus[]>("mirror_status"),
  /** Pairs with a home server for mirroring into the folder `root`. */
  mirrorPair: (
    baseUrls: string[],
    code: string,
    deviceName: string,
    root: string,
  ) =>
    invoke<MirrorStatus>("mirror_pair", {
      baseUrls,
      code,
      deviceName,
      root,
    }),
  mirrorSetScope: (
    hostId: string,
    root: string,
    allTracks: boolean,
    vibeSlugs: string[],
  ) =>
    invoke<MirrorStatus>("mirror_set_scope", {
      hostId,
      root,
      allTracks,
      vibeSlugs,
    }),
  /** What a pass would do, without downloading anything. */
  mirrorPreview: (hostId: string) =>
    invoke<MirrorPreview>("mirror_preview", { hostId }),
  /** Downloads and links what is missing. Rejects with `busy` if one runs. */
  mirrorRun: (
    hostId: string,
    onProgress?: (progress: MirrorProgress) => void,
  ) =>
    invoke<ServerMirrorReport>("mirror_run", {
      hostId,
      onProgress: channel(onProgress),
    }),
  mirrorCancel: () => invoke<void>("mirror_cancel"),
  /** Stops mirroring. Every file and track stays. */
  mirrorUnlink: (hostId: string) => invoke<void>("mirror_unlink", { hostId }),
  /**
   * Points a mirror at its server's new address (without a `code`), or pairs
   * again with a new code. The folder, choices, links and queued edits stay.
   * Rejects with `busy` while a pass runs.
   */
  mirrorReconnect: (hostId: string, baseUrls: string[], code: string | null) =>
    invoke<MirrorStatus>("mirror_reconnect", { hostId, baseUrls, code }),
  companionDismissRejectedOp: (id: number) =>
    invoke<boolean>("companion_dismiss_rejected_op", { id }),
  companionUnpair: (hostId: string) =>
    invoke<boolean>("companion_unpair", { hostId }),
  companionSetAddress: (hostId: string, baseUrl: string) =>
    invoke<CompanionHost>("companion_set_address", { hostId, baseUrl }),
  companionPrepareTrack: (trackId: TrackId) =>
    invoke<void>("companion_prepare_track", { trackId }),
  companionSync: (hostId: string) =>
    invoke<SyncSummary>("companion_sync", { hostId }),
  companionSetPrefs: (
    hostId: string,
    audioQuality: CompanionAudioQuality,
    cacheLimitMb: number,
  ) =>
    invoke<CompanionHost>("companion_set_prefs", {
      hostId,
      audioQuality,
      cacheLimitMb,
    }),
  companionPinVibe: (hostId: string, vibeSlug: string, pinned: boolean) =>
    invoke<string[]>("companion_pin_vibe", { hostId, vibeSlug, pinned }),
  companionDownloadPinned: (hostId: string) =>
    invoke<CompanionDownloadSummary>("companion_download_pinned", { hostId }),
  /** Tracks whose stored map a paired desktop's map replaced since the last
   * call, after first fetching the desktop's newly listed maps for
   * `trackIds`. Empty on a desktop. */
  companionChangedMusicMaps: (trackIds: TrackId[]) =>
    invoke<TrackId[]>("companion_changed_music_maps", { trackIds }),
  androidUpdateCheck: () => invoke<AndroidUpdateStatus>("android_update_check"),
  androidUpdateDownload: (
    onProgress?: (progress: AndroidUpdateProgress) => void,
  ) =>
    invoke<AndroidUpdateDownload>("android_update_download", {
      onProgress: channel(onProgress),
    }),
};
