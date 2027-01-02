import { blockCommands } from "./api/blocks";
import { energyCommands } from "./api/energy";
import { checkCommands } from "./api/check";
import { companionCommands } from "./api/companion";
import { doubleCommands } from "./api/double";
import { filesCommands } from "./api/files";
import { historyCommands } from "./api/history";
import { libraryCommands } from "./api/library";
import { metadataCommands } from "./api/metadata";
import { playerCommands } from "./api/player";
import { setsCommands } from "./api/sets";
import { syncCommands } from "./api/sync";
import { visualizerCommands } from "./api/visualizer";

export {
  audioSrc,
  errorMessage,
  imageSrc,
  isCommandError,
  setAssetResolvers,
  type AssetResolver,
} from "./api/invoke";
export type { MenuItemStatePayload } from "./api/library";

export type { AppStatus } from "./bindings/AppStatus";
export type { AudioFormat } from "./bindings/AudioFormat";
export type { AudioProperties } from "./bindings/AudioProperties";
export type { AuditProgress } from "./bindings/AuditProgress";
export type { AuditReport } from "./bindings/AuditReport";
export type { BeatStructure } from "./bindings/BeatStructure";
export type { CommandError } from "./bindings/CommandError";
export type { CommentChange } from "./bindings/CommentChange";
export type { Conversion } from "./bindings/Conversion";
export type { ConversionPlan } from "./bindings/ConversionPlan";
export type { ConvertProgress } from "./bindings/ConvertProgress";
export type { ConvertReport } from "./bindings/ConvertReport";
export type { DeckSide } from "./bindings/DeckSide";
export type { DjApp } from "./bindings/DjApp";
export type { DoubleAnchor } from "./bindings/DoubleAnchor";
export type { DoubleAnchorKind } from "./bindings/DoubleAnchorKind";
export type { DoubleCompatibility } from "./bindings/DoubleCompatibility";
export type { DoubleDeckSummary } from "./bindings/DoubleDeckSummary";
export type { DoubleLiveControls } from "./bindings/DoubleLiveControls";
export type { DoublePlan } from "./bindings/DoublePlan";
export type { DoublePlaybackState } from "./bindings/DoublePlaybackState";
export type { DoublePrepareRequest } from "./bindings/DoublePrepareRequest";
export type { DoubleSessionSnapshot } from "./bindings/DoubleSessionSnapshot";
export type { DoubleStretchMode } from "./bindings/DoubleStretchMode";
export type { DoubleTransitionConfig } from "./bindings/DoubleTransitionConfig";
export type { DoubleTransitionPreset } from "./bindings/DoubleTransitionPreset";
export type { EchoDivision } from "./bindings/EchoDivision";
export type { ErrorCode } from "./bindings/ErrorCode";
export type { ExportFormat } from "./bindings/ExportFormat";
export type { ExportProgress } from "./bindings/ExportProgress";
export type { ExportReport } from "./bindings/ExportReport";
export type { ExportSettings } from "./bindings/ExportSettings";
export type { FieldSource } from "./bindings/FieldSource";
export type { FieldValue } from "./bindings/FieldValue";
export type { FieldWrite } from "./bindings/FieldWrite";
export type { ForensicFrameGrid } from "./bindings/ForensicFrameGrid";
export type { ForensicOpusEdge } from "./bindings/ForensicOpusEdge";
export type { ForensicWall } from "./bindings/ForensicWall";
export type { ImportCheck } from "./bindings/ImportCheck";
export type { IntegrityCheck } from "./bindings/IntegrityCheck";
export type { IntegrityProgress } from "./bindings/IntegrityProgress";
export type { IntegrityRunReport } from "./bindings/IntegrityRunReport";
export type { InterruptedWrite } from "./bindings/InterruptedWrite";
export type { LibraryRoot } from "./bindings/LibraryRoot";
export type { LibrarySummary } from "./bindings/LibrarySummary";
export type { LookupProgress } from "./bindings/LookupProgress";
export type { LookupReport } from "./bindings/LookupReport";
export type { LookupSettings } from "./bindings/LookupSettings";
export type { LoudnessReport } from "./bindings/LoudnessReport";
export type { MetadataField } from "./bindings/MetadataField";
export type { MetadataSuggestion } from "./bindings/MetadataSuggestion";
export type { MirrorFailure } from "./bindings/MirrorFailure";
export type { MirrorReport } from "./bindings/MirrorReport";
export type { ModelWindowScore } from "./bindings/ModelWindowScore";
export type { OutputDevice } from "./bindings/OutputDevice";
export type { OutputDevices } from "./bindings/OutputDevices";
export type { PlannedTrack } from "./bindings/PlannedTrack";
export type { PlaybackState } from "./bindings/PlaybackState";
export type { Player } from "./bindings/Player";
export type { PlayerExportPlan } from "./bindings/PlayerExportPlan";
export type { PlayerProfile } from "./bindings/PlayerProfile";
export type { Provider } from "./bindings/Provider";
export type { QualityReport } from "./bindings/QualityReport";
export type { QualityVerdict } from "./bindings/QualityVerdict";
export type { RekordboxExportPlan } from "./bindings/RekordboxExportPlan";
export type { RekordboxExportReport } from "./bindings/RekordboxExportReport";
export type { RekordboxPlaylistSummary } from "./bindings/RekordboxPlaylistSummary";
export type { RekordboxTagAction } from "./bindings/RekordboxTagAction";
export type { RekordboxTagChange } from "./bindings/RekordboxTagChange";
export type { RekordboxTagPlan } from "./bindings/RekordboxTagPlan";
export type { RekordboxTagReport } from "./bindings/RekordboxTagReport";
export type { RepairReport } from "./bindings/RepairReport";
export type { RestorePlan } from "./bindings/RestorePlan";
export type { RestoreReport } from "./bindings/RestoreReport";
export type { ReviewStatus } from "./bindings/ReviewStatus";
export type { RunningApps } from "./bindings/RunningApps";
export type { ScanFailure } from "./bindings/ScanFailure";
export type { ScanProgress } from "./bindings/ScanProgress";
export type { ScanReport } from "./bindings/ScanReport";
export type { SectionKind } from "./bindings/SectionKind";
export type { SeratoFileAction } from "./bindings/SeratoFileAction";
export type { SeratoFilePlan } from "./bindings/SeratoFilePlan";
export type { SeratoFolderReport } from "./bindings/SeratoFolderReport";
export type { SeratoKeptOrder } from "./bindings/SeratoKeptOrder";
export type { SeratoReorder } from "./bindings/SeratoReorder";
export type { SeratoSyncPlan } from "./bindings/SeratoSyncPlan";
export type { SeratoSyncReport } from "./bindings/SeratoSyncReport";
export type { SpectrogramImage } from "./bindings/SpectrogramImage";
export type { SuggestionId } from "./bindings/SuggestionId";
export type { SyncBackup } from "./bindings/SyncBackup";
export type { SyncRun } from "./bindings/SyncRun";
export type { SyncStatus } from "./bindings/SyncStatus";
export type { TagWritePlan } from "./bindings/TagWritePlan";
export type { TagWriteProgress } from "./bindings/TagWriteProgress";
export type { Track } from "./bindings/Track";
export type { TrackDetails } from "./bindings/TrackDetails";
export type { TrackForensics } from "./bindings/TrackForensics";
export type { TrackId } from "./bindings/TrackId";
export type { TrackSection } from "./bindings/TrackSection";
export type { TrackTags } from "./bindings/TrackTags";
export type { TraktorPlaylistSummary } from "./bindings/TraktorPlaylistSummary";
export type { TraktorSkippedTrack } from "./bindings/TraktorSkippedTrack";
export type { TraktorSyncPlan } from "./bindings/TraktorSyncPlan";
export type { TraktorSyncReport } from "./bindings/TraktorSyncReport";
export type { TransitionAnchor } from "./bindings/TransitionAnchor";
export type { TransitionCurve } from "./bindings/TransitionCurve";
export type { UsbPlan } from "./bindings/UsbPlan";
export type { UsbProfile } from "./bindings/UsbProfile";
export type { UsbReport } from "./bindings/UsbReport";
export type { UsbSelection } from "./bindings/UsbSelection";
export type { VerdictCounts } from "./bindings/VerdictCounts";
export type { Vibe } from "./bindings/Vibe";
export type { VibeId } from "./bindings/VibeId";
export type { VibePath } from "./bindings/VibePath";
export type { WallShape } from "./bindings/WallShape";
export type { WaveformPeaks } from "./bindings/WaveformPeaks";

/**
 * Typed wrappers around Tauri commands, composed from domain modules under
 * `src/api/`. Argument and result types come from the Rust structs via ts-rs
 * (`src/bindings/`, regenerated by `cargo test`). Every promise rejects with a
 * `CommandError` (see `isCommandError`).
 */
export const commands = {
  ...libraryCommands,
  ...playerCommands,
  ...doubleCommands,
  ...blockCommands,
  ...energyCommands,
  ...syncCommands,
  ...metadataCommands,
  ...filesCommands,
  ...setsCommands,
  ...visualizerCommands,
  ...checkCommands,
  ...historyCommands,
  ...companionCommands,
};
