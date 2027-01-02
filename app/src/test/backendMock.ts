/**
 * Stand-in for `src/lib/backend.ts`. Use it with
 * `vi.mock("../lib/backend", () => import("../test/backendMock"))`
 * (path relative to the test file), then configure `backend.*` per test.
 */
import { vi } from "vitest";
import type { CommandError } from "../api";
import { mockBlocks } from "../dev/mockBlocks";
import type { Backend } from "../lib/backend";
import { defaultTransitionConfig } from "../lib/quickDouble";
import type {
  DoublePlaybackState,
  DoubleTransitionConfig,
  PlaybackState,
  TrackId,
} from "../lib/types";
import { STATUS, TRACKS, VIBES } from "./fixtures";
import { emptyHistory } from "./playHistory";

type Mocked<T> = { [K in keyof T]: T[K] & ReturnType<typeof vi.fn> };

function createBackend(): Mocked<Backend> {
  const blocks = mockBlocks();
  let player: PlaybackState = {
    playing: false,
    position_sec: 0,
    duration_sec: 210,
    volume: 0.8,
    ended: false,
    error: null,
  };
  let doublePlayback: DoublePlaybackState = {
    active: true,
    playing: false,
    position_sec: 11,
    duration_sec: 66,
    drop_sec: 22,
    ended: false,
    transition: defaultTransitionConfig("double_drop"),
    bass_owner: "a",
    solo: null,
    nudge_ms: -3.5,
    bar_offset_b: 0,
    error: null,
  };

  return {
    listBlocks: vi.fn(blocks.listBlocks),
    createBlock: vi.fn(blocks.createBlock),
    renameBlock: vi.fn(blocks.renameBlock),
    setBlockNotes: vi.fn(blocks.setBlockNotes),
    setBlockTracks: vi.fn(blocks.setBlockTracks),
    deleteBlock: vi.fn(blocks.deleteBlock),
    listTransitions: vi.fn(blocks.listTransitions),
    saveTransition: vi.fn(blocks.saveTransition),
    annotateTransition: vi.fn(blocks.annotateTransition),
    deleteTransition: vi.fn(blocks.deleteTransition),
    noteTransition: vi.fn(blocks.noteTransition),
    listSetPlans: vi.fn(blocks.listSetPlans),
    createSetPlan: vi.fn(blocks.createSetPlan),
    renameSetPlan: vi.fn(blocks.renameSetPlan),
    updateSetPlanNotes: vi.fn(blocks.updateSetPlanNotes),
    updateSetPlanBlocks: vi.fn(blocks.updateSetPlanBlocks),
    deleteSetPlan: vi.fn(blocks.deleteSetPlan),
    listTrackEnergy: vi.fn(blocks.listTrackEnergy),
    setTrackEnergy: vi.fn(blocks.setTrackEnergy),
    trackSections: vi.fn(async () => []),
    discoverCollection: vi.fn().mockResolvedValue([]),
    collectionStats: vi.fn().mockResolvedValue({
      tracks: 11,
      bytes: 1000,
      sampled: 11,
      unreadable: 0,
      formats: { flac: 11 },
      extensions: { flac: 11 },
      sample_rates: { 44100: 11 },
      bitrate_min_kbps: 700,
      bitrate_average_kbps: 850,
      bitrate_max_kbps: 1000,
    }),
    previewCollection: vi.fn(),
    importCollection: vi.fn(),
    appStatus: vi.fn(async () => STATUS),
    libraryBackupStatus: vi.fn(async () => ({
      directory: "/overtone/library.sqlite.backups",
      policy: { max_snapshots: 20, max_bytes: 2 * 1024 * 1024 * 1024 },
      snapshots: [],
    })),
    createLibraryBackup: vi.fn(),
    setLibraryBackupPolicy: vi.fn(),
    verifyLibraryBackup: vi.fn(),
    previewLibraryRecovery: vi.fn().mockResolvedValue([]),
    recoverLibraryOrganization: vi.fn(),
    libraryOrganizationHistory: vi.fn().mockResolvedValue([]),
    exportLibraryArchive: vi.fn(),
    importLibraryArchive: vi.fn(),
    libraryHealth: vi.fn(async () => ({
      captured_at: Date.now(),
      findings: [],
      snapshots: [],
    })),
    reviewLibraryHealth: vi.fn(async () => undefined),
    findDuplicates: vi.fn(async () => ({
      pairs: [],
      failed: [],
      compared: 0,
      cancelled: false,
    })),
    listTracks: vi.fn(async () => TRACKS),
    getTrack: vi.fn(
      async (trackId: number) =>
        TRACKS.find((t) => t.id === trackId) ?? TRACKS[0],
    ),
    setCatalog: vi.fn(async () => ({
      folders: [],
      recordings: [],
      unavailable: [],
    })),
    setAddFolder: vi.fn(),
    setRemoveFolder: vi.fn(),
    openCredit: vi.fn(async () => undefined),
    menuState: vi.fn(async () => undefined),
    setOpenLink: vi.fn(async () => undefined),
    setArtwork: vi.fn(async () => null),
    setAnalysis: vi.fn(),
    setWaveformPreview: vi.fn(async () => null),
    setPrepareAnalysis: vi.fn(async () => null),
    setPlay: vi.fn(),
    identifyProvider: vi.fn(async () => null),
    setIdentifyProvider: vi.fn(async () => null),
    identifySetSong: vi.fn(),
    listVibes: vi.fn(async () => VIBES),
    damagedTracks: vi.fn(async () => []),
    importProblemTracks: vi.fn(async () => []),
    syncPreflight: vi.fn(async () => []),
    showInfoFrameCaution: vi.fn(async () => false),
    setShowInfoFrameCaution: vi.fn(async (show: boolean) => show),
    planRepair: vi.fn(),
    repairTracks: vi.fn(),
    listRoots: vi.fn(async () => []),
    addRoot: vi.fn(),
    removeRoot: vi.fn(async () => null),
    scanLibrary: vi.fn(),
    importKeyBpm: vi.fn(async () => ({ imports: [] })),
    auditTracks: vi.fn(),
    cancelAudit: vi.fn(async () => null),
    setReview: vi.fn(),
    trackWaveform: vi.fn(async () => null),
    renderSpectrogram: vi.fn(() => new Promise(() => {})),
    trackForensics: vi.fn(async () => ({
      sample_rate_hz: 44_100,
      nyquist_hz: 22_050,
      duration_sec: 300,
      expected_cutoff_hz: 20_800,
      expected_cutoff_label: "44.1 kHz lossless",
      wall: null,
      opus_edge: null,
      content_edge_hz: 21_500,
      mean_db: Array.from({ length: 64 }, () => -48),
      hold_db: Array.from({ length: 64 }, () => -34),
      frame_grid: null,
      padded_spans: [],
      model_windows: [],
      lame_lowpass_hz: null,
    })),
    createVibe: vi.fn(),
    renameVibe: vi.fn(),
    moveVibe: vi.fn(),
    deleteVibe: vi.fn(async () => null),
    assignVibe: vi.fn(async () => null),
    unassignVibe: vi.fn(async () => null),
    djAppsRunning: vi.fn(async () => ({
      serato: false,
      rekordbox: false,
      traktor: false,
    })),
    appleFeatures: vi.fn(async () => ({
      music_understanding: { state: "unsupported" as const, message: null },
      foundation_models: { state: "unsupported" as const, message: null },
    })),
    trackMusicMap: vi.fn(async () => null),
    musicSummaries: vi.fn(async () => []),
    mapMusic: vi.fn(),
    planSeratoSync: vi.fn(async () => []),
    applySeratoSync: vi.fn(),
    takeSeratoOrder: vi.fn(),
    planRekordboxExport: vi.fn(),
    exportRekordboxXml: vi.fn(),
    planRekordboxTags: vi.fn(),
    applyRekordboxTags: vi.fn(),
    planTraktorSync: vi.fn(),
    applyTraktorSync: vi.fn(),
    planTagMirror: vi.fn(async () => []),
    applyTagMirror: vi.fn(),
    restoreComments: vi.fn(),
    syncHistory: vi.fn(async () => []),
    syncBackups: vi.fn(async () => []),
    recoverSyncs: vi.fn(async () => []),
    keepInterruptedSync: vi.fn(async () => null),
    planSyncRestore: vi.fn(),
    applySyncRestore: vi.fn(),
    importPlayHistory: vi.fn(async () => ({
      sources: [],
      sessions_added: 0,
      entries_added: 0,
      entries_updated: 0,
    })),
    playHistoryReconciliation: vi.fn(async () => ({ rows: [], total: 0 })),
    decidePlayHistoryMatch: vi.fn(async () => undefined),
    playHistoryReport: vi.fn(async (query) => emptyHistory(query)),
    playHistoryTrack: vi.fn(async () => null),
    playHistorySet: vi.fn(async () => null),
    playHistoryLog: vi.fn(async () => []),
    comparePlayHistory: vi.fn(),
    labelPlayHistorySet: vi.fn(async () => undefined),
    exportPlayHistory: vi.fn(async () => undefined),
    playHistoryDefinitions: vi.fn(async () => []),
    playHistoryCovers: vi.fn(async (ids: TrackId[]) => ids.map(() => null)),
    trackDetails: vi.fn(async (trackId: number) => ({
      track_id: trackId,
      fields: [],
      suggestions: [],
      loudness: null,
      integrity: null,
      conversion: null,
      unwritten: [],
      restorable: false,
    })),
    setTrackField: vi.fn(),
    resetTrackField: vi.fn(),
    listSuggestions: vi.fn(async () => []),
    acceptSuggestion: vi.fn(),
    rejectSuggestion: vi.fn(async () => null),
    lookupSettings: vi.fn(async () => ({
      acoustid_key_set: false,
      discogs_token_set: false,
      contact: null,
      providers: ["musicbrainz"],
    })),
    setLookupSettings: vi.fn(),
    lookupTracks: vi.fn(),
    checkIntegrity: vi.fn(),
    exportTracks: vi.fn(),
    playerProfiles: vi.fn(async () => []),
    planPlayerExport: vi.fn(),
    exportForPlayers: vi.fn(),
    usbProfiles: vi.fn().mockResolvedValue([]),
    saveUsbProfile: vi.fn(),
    deleteUsbProfile: vi.fn(),
    previewUsbExport: vi.fn(),
    runUsbExport: vi.fn(),
    planConversion: vi.fn(),
    convertTracks: vi.fn(),
    discardConversion: vi.fn(async () => true),
    planTagWrites: vi.fn(async () => []),
    writeTags: vi.fn(),
    restoreOriginalTags: vi.fn(),
    playerLoad: vi.fn(async (_trackId: number, autoplay: boolean) => {
      player = {
        ...player,
        playing: autoplay,
        position_sec: 0,
        duration_sec: 210,
        ended: false,
        error: null,
      };
      return { ...player };
    }),
    playerPlay: vi.fn(async () => {
      player = { ...player, playing: true, ended: false };
      return { ...player };
    }),
    playerPause: vi.fn(async () => {
      player = { ...player, playing: false };
      return { ...player };
    }),
    playerSeek: vi.fn(async (seconds: number) => {
      player = { ...player, position_sec: seconds, ended: false };
      return { ...player };
    }),
    playerSetVolume: vi.fn(async (volume: number) => {
      player = { ...player, volume };
      return { ...player };
    }),
    playerState: vi.fn(async () => ({ ...player })),
    nativeVisualizers: vi.fn(async () => [] as string[]),
    showNativeVisualizer: vi.fn(async () => undefined),
    prepareNativeVisualizer: vi.fn(async () => undefined),
    moveNativeVisualizer: vi.fn(async () => undefined),
    hideNativeVisualizer: vi.fn(async () => undefined),
    nextNativeLook: vi.fn(async () => undefined),
    setNativeBeats: vi.fn(async () => undefined),
    setNativeTrack: vi.fn(async () => undefined),
    setNativeHdr: vi.fn(async () => undefined),
    setNativeCoverTint: vi.fn(async () => undefined),
    audioOutputDevices: vi.fn(async () => ({
      devices: [
        { id: "coreaudio:speakers", name: "MacBook Pro Speakers" },
        { id: "coreaudio:ddj", name: "DDJ-FLX4" },
      ],
      default_id: "coreaudio:speakers",
      selected: null as { id: string; name: string } | null,
    })),
    setAudioOutputDevice: vi.fn(
      async (device: { id: string; name: string } | null) => ({
        devices: [
          { id: "coreaudio:speakers", name: "MacBook Pro Speakers" },
          { id: "coreaudio:ddj", name: "DDJ-FLX4" },
        ],
        default_id: "coreaudio:speakers",
        selected: device,
      }),
    ),
    doublePrepare: vi.fn(
      async (request: {
        track_a: number;
        track_b: number;
        anchor_a_id: string | null;
        anchor_b_id: string | null;
        pre_roll_bars: number;
        post_drop_bars: number;
        transition: DoubleTransitionConfig;
        bass_owner: "a" | "b";
        stretch_mode: "master_tempo" | "repitch";
        bar_offset_b: number;
        nudge_ms: number | null;
        autoplay: boolean;
      }) => {
        const barSec = (4 * 60) / 174;
        // As the app does, decode far enough to hold a long window.
        const preBars = Math.max(
          request.pre_roll_bars,
          Math.ceil(request.transition.duration_bars),
        );
        const dropSec = preBars * barSec;
        const totalSec = (preBars + request.post_drop_bars) * barSec;
        const nudge = request.nudge_ms ?? -3.5;
        const downbeats = Array.from({ length: 170 }, (_, bar) => bar * barSec);
        const free = (id: string | null) => {
          const ms = /^at:(\d+)$/.exec(id ?? "")?.[1];
          if (ms === undefined) return [];
          const sec = Number(ms) / 1000;
          return [
            {
              id: id as string,
              label: `Bar ${Math.floor(sec / barSec + 0.01) + 1}`,
              kind: "free" as const,
              position_sec: sec,
              snapped_sec: sec,
              color: null,
            },
          ];
        };
        const loaded = {
          active: true,
          playing: request.autoplay,
          position_sec: Math.max(0, dropSec - 8 * barSec),
          duration_sec: totalSec,
          drop_sec: dropSec,
          ended: false,
          transition: request.transition,
          bass_owner: request.bass_owner,
          solo: null,
          nudge_ms: nudge,
          bar_offset_b: request.bar_offset_b,
          error: null,
        };
        // The engine keeps a playing library track.
        if (!player.playing) doublePlayback = loaded;
        return {
          plan: {
            deck_a: {
              track_id: request.track_a,
              bpm: 174,
              duration_sec: 240,
              anchors: [
                {
                  id: "drop-1",
                  label: "Drop 1",
                  kind: "drop" as const,
                  position_sec: 44.1,
                  snapped_sec: 44.1,
                  color: null,
                },
                {
                  id: "cue-1",
                  label: "Cue 1: Intro",
                  kind: "serato_cue" as const,
                  position_sec: 22.05,
                  snapped_sec: 22.05,
                  color: "#38bdf8",
                },
                ...free(request.anchor_a_id),
              ],
              downbeats,
              selected_anchor_id: request.anchor_a_id ?? "drop-1",
              anchor_sec: 44.1,
              window_start_sec: 44.1 - dropSec,
              window_end_sec: 44.1 + request.post_drop_bars * barSec,
              bar_sec: barSec,
              drop_lufs: -9.5,
              trim_db: -2.5,
              has_music_map: false,
              beats_estimated: false,
              sections: [
                {
                  start_sec: 44.1,
                  end_sec: 110,
                  kind: "drop" as const,
                  energy: 0.95,
                },
              ],
            },
            deck_b: {
              track_id: request.track_b,
              bpm: 172,
              duration_sec: 240,
              anchors: [
                {
                  id: "drop-1",
                  label: "Drop 1",
                  kind: "drop" as const,
                  position_sec: 44.6,
                  snapped_sec: 44.6,
                  color: null,
                },
                ...free(request.anchor_b_id),
              ],
              downbeats,
              selected_anchor_id: request.anchor_b_id ?? "drop-1",
              anchor_sec: 44.6,
              window_start_sec: 44.6 - dropSec,
              window_end_sec: 44.6 + request.post_drop_bars * barSec,
              bar_sec: (4 * 60) / 172,
              drop_lufs: -10.5,
              trim_db: -1.5,
              has_music_map: false,
              beats_estimated: false,
              sections: [
                {
                  start_sec: 44.6,
                  end_sec: 112,
                  kind: "drop" as const,
                  energy: 0.92,
                },
              ],
            },
            compatibility: {
              bpm_a: 174,
              bpm_b: 172,
              folded_bpm_b: 172,
              octave_factor: 1,
              stretch_pct: (174 / 172 - 1) * 100,
              stretch_warning: false,
              harmonic: true,
              same_key: true,
              camelot_a: "8A",
              camelot_b: "8A",
              vocal_clash_bars: 0,
              vocal_clash_spans: [],
              grid_review_a: null,
              grid_review_b: null,
              variable_tempo_a: false,
              variable_tempo_b: false,
              score: 91,
            },
            pre_roll_bars: preBars,
            post_drop_bars: request.post_drop_bars,
            bar_duration_sec: barSec,
            drop_timeline_sec: dropSec,
            timeline_duration_sec: totalSec,
            auto_micro_offset_ms: -3.5,
            nudge_ms: nudge,
            bar_offset_b: request.bar_offset_b,
            transition: request.transition,
            bass_owner: request.bass_owner,
            stretch_mode: request.stretch_mode,
          },
          state: player.playing
            ? { ...loaded, active: false, playing: false }
            : { ...loaded },
        };
      },
    ),
    doubleSetControls: vi.fn(
      async (controls: {
        transition: DoubleTransitionConfig;
        bass_owner: "a" | "b";
        solo: "a" | "b" | null;
        nudge_ms: number;
        bar_offset_b: number;
      }) => {
        doublePlayback = {
          ...doublePlayback,
          active: true,
          transition: controls.transition,
          bass_owner: controls.bass_owner,
          solo: controls.solo,
          nudge_ms: controls.nudge_ms,
          bar_offset_b: controls.bar_offset_b,
        };
        return { ...doublePlayback };
      },
    ),
    doublePlay: vi.fn(async () => {
      doublePlayback = {
        ...doublePlayback,
        active: true,
        playing: true,
        ended: false,
      };
      return { ...doublePlayback };
    }),
    doublePause: vi.fn(async () => {
      doublePlayback = { ...doublePlayback, playing: false };
      return { ...doublePlayback };
    }),
    doubleSeek: vi.fn(async (seconds: number) => {
      doublePlayback = {
        ...doublePlayback,
        position_sec: seconds,
        ended: false,
      };
      return { ...doublePlayback };
    }),
    doubleStop: vi.fn(async () => {
      doublePlayback = {
        active: false,
        playing: false,
        position_sec: 0,
        duration_sec: 0,
        drop_sec: 0,
        ended: false,
        transition: defaultTransitionConfig("double_drop"),
        bass_owner: "a",
        solo: null,
        nudge_ms: 0,
        bar_offset_b: 0,
        error: null,
      };
      return { ...doublePlayback };
    }),
    doubleState: vi.fn(async () => ({ ...doublePlayback })),
    mediaSubscribe: vi.fn(async () => undefined),
    setKeepDisplayAwake: vi.fn(async () => undefined),
    analyzeTrackBeats: vi.fn(async () => ({
      bpm: 128,
      beats: [0, 0.46875, 0.9375, 1.40625],
      downbeats: [0],
      phrase_boundaries: [0],
      sections: [
        { start_sec: 0, end_sec: 210, kind: "drop" as const, energy: 0.85 },
      ],
      duration_sec: 210,
      model_used: "beat_this_small",
      grid_review: null,
    })),
    importPaths: vi.fn(async () => ({
      added: 1,
      updated: 0,
      unchanged: 0,
      missing: 0,
      deferred: 0,
      cancelled: false,
      failed: [],
      unavailable_roots: [],
      import: {
        checked: 1,
        with_findings: 0,
        with_problems: 0,
        failed: [],
        elapsed_ms: 0,
      },
      elapsed_ms: 5,
    })),
    checkPaths: vi.fn(async () => ({
      items: [],
      failures: [],
      verdicts: {
        pass: 0,
        warning: 0,
        suspect: 0,
        inconclusive: 0,
        unchecked: 0,
      },
      analyzed: 0,
      skipped: 0,
      cancelled: false,
      analyzer_version: 6,
      elapsed_ms: 1,
      decoded_with_ffmpeg: 0,
      ffmpeg_available: true,
    })),
    cancelCheck: vi.fn(async () => undefined),
    clearCheck: vi.fn(async () => undefined),
    checkRenderSpectrogram: vi.fn(async (_itemId: number, log: boolean) => ({
      path: "/tmp/check-spec.png",
      report: {
        verdict: "pass" as const,
        cutoff_hz: 21500,
        confidence: 0.9,
        reason: "Full-band lossless audio.",
        analyzer_version: 6,
        analyzed_at: 0,
        review: "unreviewed" as const,
        reviewed_at: null,
        spectral_verdict: "pass" as const,
        spectral_confidence: 0.9,
        model: null,
        bit_depth_padded: false,
      },
      log_frequency: log,
    })),
    checkForensics: vi.fn(async () => ({
      sample_rate_hz: 44100,
      nyquist_hz: 22050,
      duration_sec: 180,
      expected_cutoff_hz: null,
      expected_cutoff_label: null,
      wall: null,
      opus_edge: null,
      content_edge_hz: 21500,
      mean_db: Array.from({ length: 64 }, () => -60),
      hold_db: Array.from({ length: 64 }, () => -40),
      frame_grid: null,
      padded_spans: [],
      model_windows: [],
      lame_lowpass_hz: null,
    })),
    checkWaveform: vi.fn(async () => ({
      buckets: Array.from(
        { length: 64 },
        () => [-0.5, 0.5] as [number, number],
      ),
    })),
    checkPlay: vi.fn(async (_itemId: number, autoplay: boolean) => {
      player = {
        ...player,
        playing: autoplay,
        position_sec: 0,
        duration_sec: 180,
        ended: false,
        error: null,
      };
      return { loaded: true, ...player };
    }),
    checkRevealFile: vi.fn(async () => undefined),
    companionServerStatus: vi.fn(async () => ({
      running: false,
      port: null,
      host_id: "mock-host-1",
      host_name: "Mock MacBook Air",
      urls: [],
      devices: [],
      transcode_available: true,
    })),
    companionStartServer: vi.fn(async () => ({
      running: true,
      port: 4242,
      host_id: "mock-host-1",
      host_name: "Mock MacBook Air",
      urls: ["http://192.168.1.42:4242"],
      devices: [],
      transcode_available: true,
    })),
    companionStopServer: vi.fn(async () => ({
      running: false,
      port: null,
      host_id: "mock-host-1",
      host_name: "Mock MacBook Air",
      urls: [],
      devices: [],
      transcode_available: true,
    })),
    companionCreatePairing: vi.fn(async () => ({
      protocol_version: 1,
      host_id: "mock-host-1",
      host_name: "Mock MacBook Air",
      urls: ["http://192.168.1.42:4242"],
      code: "123456",
      expires_at: Date.now() + 300_000,
    })),
    companionRevokeDevice: vi.fn(async () => true),
    companionStatus: vi.fn(async () => ({ hosts: [] })),
    companionPair: vi.fn(async () => ({
      host_id: "mock-host-1",
      ops_pushed: 0,
      ops_skipped: 0,
      set_sheets_error: null,
      import: {
        server_rev: 1,
        unchanged: false,
        tracks_imported: 0,
        tracks_removed: 0,
        vibes_synced: 0,
      },
    })),
    mirrorStatus: vi.fn(async () => []),
    mirrorPair: vi.fn(async () => {
      throw new Error("mirrorPair was not mocked");
    }),
    mirrorSetScope: vi.fn(async () => {
      throw new Error("mirrorSetScope was not mocked");
    }),
    mirrorPreview: vi.fn(async () => {
      throw new Error("mirrorPreview was not mocked");
    }),
    mirrorRun: vi.fn(async () => {
      throw new Error("mirrorRun was not mocked");
    }),
    mirrorCancel: vi.fn(async () => undefined),
    mirrorUnlink: vi.fn(async () => undefined),
    mirrorReconnect: vi.fn(async () => {
      throw new Error("mirrorReconnect was not mocked");
    }),
    companionDismissRejectedOp: vi.fn(async () => true),
    companionSetSheets: vi.fn(async () => []),
    companionUnpair: vi.fn(async () => true),
    companionSetAddress: vi.fn(async () => ({
      host_id: "mock-host-1",
      name: "Mock MacBook Air",
      base_url: "http://192.168.1.42:4242",
      last_rev: 1,
      last_synced_at: Date.now(),
      audio_quality: "original" as const,
      cache_limit_mb: 4096,
      created_at: Date.now(),
    })),
    companionPrepareTrack: vi.fn(async () => undefined),
    companionSync: vi.fn(async () => ({
      host_id: "mock-host-1",
      ops_pushed: 0,
      ops_skipped: 0,
      set_sheets_error: null,
      import: {
        server_rev: 1,
        unchanged: false,
        tracks_imported: 0,
        tracks_removed: 0,
        vibes_synced: 0,
      },
    })),
    companionSetPrefs: vi.fn(async () => ({
      host_id: "mock-host-1",
      name: "Mock MacBook Air",
      base_url: "http://192.168.1.42:4242",
      last_rev: 1,
      last_synced_at: Date.now(),
      audio_quality: "original" as const,
      cache_limit_mb: 4096,
      created_at: Date.now(),
    })),
    companionPinVibe: vi.fn(async () => []),
    companionDownloadPinned: vi.fn(async () => ({
      downloaded: 0,
      failed: 0,
      cache_bytes: 0,
      error: null,
      maps_fetched: 0,
    })),
    companionChangedMusicMaps: vi.fn(async (): Promise<TrackId[]> => []),
    androidUpdateCheck: vi.fn(async () => ({
      current_version_code: 1000,
      current_commit_sha: null,
      latest: {
        version_code: 10042,
        commit_sha: "9876543210fed",
        built_at: "2026-12-16T18:00:00Z",
        apk_url:
          "https://github.com/JacksonFergusonDev/overtone/releases/download/android-10042/overtone-aarch64-10042.apk",
        apk_sha256: "a".repeat(64),
        apk_size: 42_000_000,
      },
      update_available: true,
    })),
    androidUpdateDownload: vi.fn(async () => ({
      path: "/data/user/0/com.jacksonferguson.overtone/cache/updates/overtone-aarch64.apk",
      manifest: {
        version_code: 10042,
        commit_sha: "9876543210fed",
        built_at: "2026-12-16T18:00:00Z",
        apk_url:
          "https://github.com/JacksonFergusonDev/overtone/releases/download/android-10042/overtone-aarch64-10042.apk",
        apk_sha256: "a".repeat(64),
        apk_size: 42_000_000,
      },
    })),
  } as unknown as Mocked<Backend>;
}

export const backend = createBackend();

/** Restores every mock to the default fixtures. Call in `beforeEach`. */
export function resetBackend(): void {
  Object.assign(backend, createBackend());
}

export function errorMessage(error: unknown): string {
  if (typeof error === "object" && error !== null && "message" in error) {
    return String((error as { message: unknown }).message);
  }
  return String(error);
}

export function isCommandError(value: unknown): value is CommandError {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as { code?: unknown }).code === "string" &&
    typeof (value as { message?: unknown }).message === "string"
  );
}

export const audioSrc = (path: string): string => `asset://${path}`;
export const imageSrc = (path: string): string => `asset://${path}`;
