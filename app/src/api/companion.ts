import { invoke } from "@tauri-apps/api/core";
import type { AndroidUpdateDownload } from "../bindings/AndroidUpdateDownload";
import type { AndroidUpdateProgress } from "../bindings/AndroidUpdateProgress";
import type { AndroidUpdateStatus } from "../bindings/AndroidUpdateStatus";
import type { CompanionAudioQuality } from "../bindings/CompanionAudioQuality";
import type { CompanionClientStatus } from "../bindings/CompanionClientStatus";
import type { CompanionDownloadSummary } from "../bindings/CompanionDownloadSummary";
import type { CompanionHost } from "../bindings/CompanionHost";
import type { CompanionSetSheets } from "../bindings/CompanionSetSheets";
import type { CompanionServerStatus } from "../bindings/CompanionServerStatus";
import type { DeviceId } from "../bindings/DeviceId";
import type { HostId } from "../bindings/HostId";
import type { MirrorPreview } from "../bindings/MirrorPreview";
import type { MirrorProgress } from "../bindings/MirrorProgress";
import type { MirrorStatus } from "../bindings/MirrorStatus";
import type { PairingPayload } from "../bindings/PairingPayload";
import type { ServerMirrorReport } from "../bindings/ServerMirrorReport";
import type { SyncSummary } from "../bindings/SyncSummary";
import type { TrackId } from "../bindings/TrackId";
import { channel } from "./invoke";

export const companionCommands = {
  companionServerStatus: () =>
    invoke<CompanionServerStatus>("companion_server_status"),
  companionStartServer: (port: number | null = null) =>
    invoke<CompanionServerStatus>("companion_start_server", { port }),
  companionStopServer: () =>
    invoke<CompanionServerStatus>("companion_stop_server"),
  companionCreatePairing: () =>
    invoke<PairingPayload>("companion_create_pairing"),
  companionRevokeDevice: (deviceId: DeviceId) =>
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
    hostId: HostId | null,
  ) =>
    invoke<SyncSummary>("companion_pair", {
      baseUrls,
      code,
      deviceName,
      hostId,
    }),
  companionDismissRejectedOp: (id: number) =>
    invoke<boolean>("companion_dismiss_rejected_op", { id }),
  /** The planned sets kept from each paired desktop. */
  companionSetSheets: () =>
    invoke<CompanionSetSheets[]>("companion_set_sheets"),
  companionUnpair: (hostId: HostId) =>
    invoke<boolean>("companion_unpair", { hostId }),
  companionSetAddress: (hostId: HostId, baseUrl: string) =>
    invoke<CompanionHost>("companion_set_address", { hostId, baseUrl }),
  companionPrepareTrack: (trackId: TrackId) =>
    invoke<void>("companion_prepare_track", { trackId }),
  companionSync: (hostId: HostId) =>
    invoke<SyncSummary>("companion_sync", { hostId }),
  companionSetPrefs: (
    hostId: HostId,
    audioQuality: CompanionAudioQuality,
    cacheLimitMb: number,
  ) =>
    invoke<CompanionHost>("companion_set_prefs", {
      hostId,
      audioQuality,
      cacheLimitMb,
    }),
  companionPinVibe: (hostId: HostId, vibeSlug: string, pinned: boolean) =>
    invoke<string[]>("companion_pin_vibe", { hostId, vibeSlug, pinned }),
  companionDownloadPinned: (hostId: HostId) =>
    invoke<CompanionDownloadSummary>("companion_download_pinned", { hostId }),
  /** Tracks whose stored map a paired desktop's map replaced since the last
   * call, after first fetching the desktop's newly listed maps for
   * `trackIds`. Empty on a desktop. */
  companionChangedMusicMaps: (trackIds: TrackId[]) =>
    invoke<TrackId[]>("companion_changed_music_maps", { trackIds }),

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
    hostId: HostId,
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
  mirrorPreview: (hostId: HostId) =>
    invoke<MirrorPreview>("mirror_preview", { hostId }),
  /** Downloads and links what is missing. Rejects with `busy` if one runs. */
  mirrorRun: (
    hostId: HostId,
    onProgress?: (progress: MirrorProgress) => void,
  ) =>
    invoke<ServerMirrorReport>("mirror_run", {
      hostId,
      onProgress: channel(onProgress),
    }),
  mirrorCancel: () => invoke<void>("mirror_cancel"),
  /** Stops mirroring. Every file and track stays. */
  mirrorUnlink: (hostId: HostId) => invoke<void>("mirror_unlink", { hostId }),
  /**
   * Points a mirror at its server's new address (without a `code`), or pairs
   * again with a new code. The folder, choices, links and queued edits stay.
   * Rejects with `busy` while a pass runs.
   */
  mirrorReconnect: (hostId: HostId, baseUrls: string[], code: string | null) =>
    invoke<MirrorStatus>("mirror_reconnect", { hostId, baseUrls, code }),

  androidUpdateCheck: () => invoke<AndroidUpdateStatus>("android_update_check"),
  androidUpdateDownload: (
    onProgress?: (progress: AndroidUpdateProgress) => void,
  ) =>
    invoke<AndroidUpdateDownload>("android_update_download", {
      onProgress: channel(onProgress),
    }),
};
