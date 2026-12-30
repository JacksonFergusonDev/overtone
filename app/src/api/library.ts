import { invoke } from "@tauri-apps/api/core";
import type { AppStatus } from "../bindings/AppStatus";
import type { AuditProgress } from "../bindings/AuditProgress";
import type { AuditReport } from "../bindings/AuditReport";
import type { BackupInfo } from "../bindings/BackupInfo";
import type { BackupPolicy } from "../bindings/BackupPolicy";
import type { BackupStatus } from "../bindings/BackupStatus";
import type { BackupVerification } from "../bindings/BackupVerification";
import type { CollectionCandidate } from "../bindings/CollectionCandidate";
import type { CollectionImportResult } from "../bindings/CollectionImportResult";
import type { CollectionReview } from "../bindings/CollectionReview";
import type { CollectionSource } from "../bindings/CollectionSource";
import type { CollectionStats } from "../bindings/CollectionStats";
import type { DuplicateProgress } from "../bindings/DuplicateProgress";
import type { DuplicateReport } from "../bindings/DuplicateReport";
import type { KeyBpmImportReport } from "../bindings/KeyBpmImportReport";
import type { LibraryHealthReport } from "../bindings/LibraryHealthReport";
import type { LibraryRoot } from "../bindings/LibraryRoot";
import type { OrganizationEvent } from "../bindings/OrganizationEvent";
import type { OrganizationKind } from "../bindings/OrganizationKind";
import type { RecoveryChange } from "../bindings/RecoveryChange";
import type { RecoveryResult } from "../bindings/RecoveryResult";
import type { ReviewStatus } from "../bindings/ReviewStatus";
import type { ScanProgress } from "../bindings/ScanProgress";
import type { ScanReport } from "../bindings/ScanReport";
import type { SpectrogramImage } from "../bindings/SpectrogramImage";
import type { Track } from "../bindings/Track";
import type { TrackForensics } from "../bindings/TrackForensics";
import type { TrackId } from "../bindings/TrackId";
import type { Vibe } from "../bindings/Vibe";
import type { VibeId } from "../bindings/VibeId";
import type { WaveformPeaks } from "../bindings/WaveformPeaks";
import { channel } from "./invoke";

export interface MenuItemStatePayload {
  enabled: boolean;
  checked?: boolean;
  title?: string;
}

export const libraryCommands = {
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
  openCredit: (url: string) => invoke<void>("open_credit", { url }),
  /** Updates the native macOS menu bar items' enabled/checked/title state. */
  menuState: (items: Record<string, MenuItemStatePayload>) =>
    invoke<void>("menu_state", { items }),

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
};
