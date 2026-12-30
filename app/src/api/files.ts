import { invoke } from "@tauri-apps/api/core";
import type { ConvertProgress } from "../bindings/ConvertProgress";
import type { ConvertReport } from "../bindings/ConvertReport";
import type { ExportProgress } from "../bindings/ExportProgress";
import type { ExportReport } from "../bindings/ExportReport";
import type { ExportSettings } from "../bindings/ExportSettings";
import type { IntegrityProgress } from "../bindings/IntegrityProgress";
import type { IntegrityRunReport } from "../bindings/IntegrityRunReport";
import type { Player } from "../bindings/Player";
import type { PlayerExportPlan } from "../bindings/PlayerExportPlan";
import type { PlayerProfile } from "../bindings/PlayerProfile";
import type { RepairReport } from "../bindings/RepairReport";
import type { TrackId } from "../bindings/TrackId";
import type { UsbPlan } from "../bindings/UsbPlan";
import type { UsbProfile } from "../bindings/UsbProfile";
import type { UsbReport } from "../bindings/UsbReport";
import type { UsbSelection } from "../bindings/UsbSelection";
import { channel } from "./invoke";

export const filesCommands = {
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
};
