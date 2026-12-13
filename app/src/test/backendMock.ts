/**
 * Stand-in for `src/lib/backend.ts`. Use it with
 * `vi.mock("../lib/backend", () => import("../test/backendMock"))`
 * (path relative to the test file), then configure `backend.*` per test.
 */
import { vi } from "vitest";
import type { Backend } from "../lib/backend";
import { STATUS, TRACKS, VIBES } from "./fixtures";

type Mocked<T> = { [K in keyof T]: T[K] & ReturnType<typeof vi.fn> };

function createBackend(): Mocked<Backend> {
  return {
    appStatus: vi.fn(async () => STATUS),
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
    })),
    createVibe: vi.fn(),
    renameVibe: vi.fn(),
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
    planConversion: vi.fn(),
    convertTracks: vi.fn(),
    discardConversion: vi.fn(async () => true),
    planTagWrites: vi.fn(async () => []),
    writeTags: vi.fn(),
    restoreOriginalTags: vi.fn(),
    playerLoad: vi.fn(async (_trackId: number, autoplay: boolean) => ({
      playing: autoplay,
      position_sec: 0,
      duration_sec: 210,
      volume: 0.8,
      ended: false,
      error: null,
    })),
    playerPlay: vi.fn(async () => ({
      playing: true,
      position_sec: 0,
      duration_sec: 210,
      volume: 0.8,
      ended: false,
      error: null,
    })),
    playerPause: vi.fn(async () => ({
      playing: false,
      position_sec: 0,
      duration_sec: 210,
      volume: 0.8,
      ended: false,
      error: null,
    })),
    playerSeek: vi.fn(async (seconds: number) => ({
      playing: false,
      position_sec: seconds,
      duration_sec: 210,
      volume: 0.8,
      ended: false,
      error: null,
    })),
    playerSetVolume: vi.fn(async (volume: number) => ({
      playing: false,
      position_sec: 0,
      duration_sec: 210,
      volume,
      ended: false,
      error: null,
    })),
    playerState: vi.fn(async () => ({
      playing: false,
      position_sec: 0,
      duration_sec: 210,
      volume: 0.8,
      ended: false,
      error: null,
    })),
    visualizerFrame: vi.fn(async () => new ArrayBuffer(272 * 4)),
    paceVisualizer: vi.fn(async () => ({ pixels: 1, every: 1 })),
    nativeVisualizers: vi.fn(async () => [] as string[]),
    showNativeVisualizer: vi.fn(async () => undefined),
    prepareNativeVisualizer: vi.fn(async () => undefined),
    moveNativeVisualizer: vi.fn(async () => undefined),
    hideNativeVisualizer: vi.fn(async () => undefined),
    nextNativeLook: vi.fn(async () => undefined),
    setNativeBeats: vi.fn(async () => undefined),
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

export function isCommandError(
  value: unknown,
): value is { code: string; message: string } {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as { code?: unknown }).code === "string" &&
    typeof (value as { message?: unknown }).message === "string"
  );
}

export const audioSrc = (path: string): string => `asset://${path}`;
export const imageSrc = (path: string): string => `asset://${path}`;
