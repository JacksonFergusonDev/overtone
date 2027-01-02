import type { IdentifyProvider } from "../bindings/IdentifyProvider";
import type { BackupInfo } from "../bindings/BackupInfo";
import type { BackupPolicy } from "../bindings/BackupPolicy";
import type { CheckFailure } from "../bindings/CheckFailure";
import type { CheckProgress } from "../bindings/CheckProgress";
import type { CheckReport } from "../bindings/CheckReport";
import type { CheckedFile } from "../bindings/CheckedFile";
import type { DjSet } from "../bindings/DjSet";
import type { RecoveryChange } from "../bindings/RecoveryChange";
import type { OrganizationEvent } from "../bindings/OrganizationEvent";
import type { CollectionReview } from "../bindings/CollectionReview";
import type { HealthFinding } from "../bindings/HealthFinding";
import type { LibraryHealthReport } from "../bindings/LibraryHealthReport";
import type { SetAnalysis } from "../bindings/SetAnalysis";
import { mockCollectionReview } from "./collectionMock";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { setBackend, type Backend } from "../lib/backend";
import { installMockAssetResolvers } from "./mockAssets";
import { mockBlocks, mockSections } from "./mockBlocks";
import { mockSetSheets } from "./mockSetSheets";
import { mockKeyBpm } from "./keyBpm";
import { createPlayHistoryMock } from "./playHistoryMock";
import { createMetadataMock } from "./mockMetadata";
import { defaultTransitionConfig } from "../lib/quickDouble";
import type {
  CompanionHost,
  CompanionRejectedOp,
  MirrorPreview,
  MirrorStatus,
  ServerMirrorReport,
  CompanionServerStatus,
  SyncSummary,
} from "../lib/types";
import type { KeyBpmImportReport, KeyBpmReading } from "../lib/types";
import type {
  AppStatus,
  AuditReport,
  AudioFormat,
  CommandError,
  CommentChange,
  DjApp,
  DoubleAnchor,
  DoublePlaybackState,
  ErrorCode,
  LibraryRoot,
  MirrorReport,
  OutputDevice,
  PlaybackState,
  QualityReport,
  QualityVerdict,
  RunningApps,
  ScanProgress,
  ScanReport,
  SeratoFilePlan,
  SeratoKeptOrder,
  SeratoReorder,
  SeratoSyncPlan,
  RekordboxExportPlan,
  RekordboxExportReport,
  SeratoSyncReport,
  RekordboxTagPlan,
  RekordboxTagReport,
  TraktorSyncPlan,
  TraktorSyncReport,
  SpectrogramImage,
  InterruptedWrite,
  RestorePlan,
  RestoreReport,
  SyncBackup,
  SyncRun,
  Track,
  TrackForensics,
  TrackId,
  Vibe,
  VibeId,
  VerdictCounts,
  WaveformPeaks,
} from "../api";

/**
 * In-memory stand-in for the Rust backend, used by `pnpm dev` in a browser
 * and by tests. It answers every command in the IPC contract with
 * deterministic, plausible data (about 200 tracks) and applies mutations to
 * that data, so the UI behaves like the real app.
 *
 * Conventions the UI should know about:
 * - Track paths look like `mock://music/<name>.<ext>`; `audioSrc` turns them
 *   into a silent WAV so the player works.
 * - `renderSpectrogram` returns `mock://spectrogram/<id>-<lin|log>?cutoff=<hz>`;
 *   `imageSrc` turns that into a generated gradient image.
 * - Progress channels stream like the real ones (the handler is called per
 *   event, with a short delay between audit tracks).
 */

const ANALYZER_VERSION = 2;
const NOW = 1_780_000_000_000;
const DAY = 86_400_000;

/** Small deterministic PRNG (mulberry32). */
function seeded(seed: number): () => number {
  let a = seed;
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const ARTISTS = [
  "Sub Focus",
  "Nu:Tone",
  "Hybrid Minds",
  "Culture Shock",
  "Break",
  "Fred V",
  "Camo & Krooked",
  "Mefjus",
  "Noisia",
  "Philth",
  "Dimension",
  "Wilkinson",
  "Calibre",
  "Etherwood",
  "Lenzman",
  "High Contrast",
  "Logistics",
  "Danny Byrd",
  "Metrik",
  "Rudimental",
];
const TITLES = [
  "Midnight Run",
  "Afterglow",
  "Signal Lost",
  "Cold Water",
  "Gravity Well",
  "Neon Streets",
  "Hold On",
  "Deep End",
  "Low Light",
  "Backdraft",
  "Static",
  "Ghost Notes",
  "Horizon",
  "Burn It Down",
  "Echo Chamber",
  "Slow Motion",
  "Overdrive",
  "Fault Lines",
  "Daybreak",
  "Undertow",
];
const MIXES = [
  "Original Mix",
  "Extended Mix",
  "VIP",
  "Club Mix",
  "Dub",
  "Radio Edit",
];
const KEYS = [
  "1A",
  "2A",
  "3A",
  "4A",
  "5A",
  "6A",
  "7A",
  "8A",
  "9A",
  "10A",
  "11A",
  "12A",
  "1B",
  "5B",
  "8B",
  "11B",
];
const FORMATS: AudioFormat[] = ["mp3", "mp3", "flac", "flac", "wav", "aiff"];
const LABELS = [
  "Hospital",
  "Ram",
  "Viper",
  "Metalheadz",
  "Shogun Audio",
  "Critical",
  "Technique",
];

const VIBE_PATHS = [
  "Dubs",
  "Dubs/Deep",
  "Rollers",
  "Warmup",
  "Peak Time",
  "Peak Time/Big Room",
];

interface Internal {
  tracks: Track[];
  vibes: Vibe[];
  roots: LibraryRoot[];
  waveforms: Map<number, WaveformPeaks>;
  history: SyncRun[];
  /** Set with `?interrupted` or `?interrupted=damaged` in the address. */
  interrupted: InterruptedWrite[];
  /** Crate sizes as last synced to Serato, by vibe id. */
  synced: Map<number, number>;
  /** What the last mock Rekordbox export contained, or null before one. */
  rekordboxExported: string | null;
  /** What the last mock Traktor sync contained, or null before one. */
  traktorSynced: string | null;
  /** What the last mock My Tag sync contained, or null before one. */
  tagsSynced: string | null;
  /** Original Comments recorded before the first tag mirror write. */
  snapshots: Map<number, string | null>;
  auditRunning: boolean;
  cancelAudit: boolean;
  nextVibeId: number;
  nextRootId: number;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function fail(code: ErrorCode, message: string): never {
  const error: CommandError = { code, message };
  throw error;
}

function report(
  verdict: QualityVerdict,
  cutoff: number | null,
  rand: () => number,
): QualityReport {
  const reasons: Partial<Record<QualityVerdict, string>> = {
    pass: "Full-band content up to the Nyquist limit.",
    warning: `Energy falls off sharply near ${Math.round((cutoff ?? 19000) / 100) / 10} kHz; this may be a lossy source.`,
    suspect: `Hard lowpass at ${Math.round((cutoff ?? 16000) / 100) / 10} kHz, typical of an MP3 transcode.`,
    inconclusive: "Too quiet or too short to judge.",
    unchecked: "The file couldn't be decoded.",
  };
  const confidence =
    verdict === "unchecked"
      ? null
      : Math.round((0.6 + rand() * 0.39) * 100) / 100;
  // The trained model agrees with Suspects and clears the rest.
  const lossy = verdict === "suspect";
  return {
    verdict,
    cutoff_hz: verdict === "unchecked" ? null : cutoff,
    confidence,
    reason: reasons[verdict] ?? null,
    analyzer_version: ANALYZER_VERSION,
    analyzed_at: NOW - Math.floor(rand() * 20) * DAY,
    review: "unreviewed",
    reviewed_at: null,
    spectral_verdict: verdict === "unchecked" ? null : verdict,
    spectral_confidence: confidence,
    bit_depth_padded: false,
    model:
      verdict === "unchecked"
        ? null
        : {
            model: "lossprint 1.0",
            transcode_probability: lossy ? 0.998 : 0.004,
            encoder: lossy ? "mp3" : null,
            bitrate_kbps: lossy ? 192 : null,
          },
  };
}

function generate(): Internal {
  const rand = seeded(20260101);
  const pick = <T>(list: readonly T[]): T =>
    list[Math.floor(rand() * list.length)] as T;
  const roots: LibraryRoot[] = [
    { id: 1, path: "/Users/dj/Music/Overtone", added_at: NOW - 90 * DAY },
    { id: 2, path: "/Volumes/Gigs/Crates", added_at: NOW - 40 * DAY },
  ];
  const vibes: Vibe[] = VIBE_PATHS.map((path, index) => ({
    id: (index + 1) as VibeId,
    path,
    created_at: NOW - (60 - index) * DAY,
    track_count: 0,
  }));

  const tracks: Track[] = [];
  for (let i = 1; i <= 200; i += 1) {
    const format = pick(FORMATS);
    const lossy = format === "mp3";
    const artist = pick(ARTISTS);
    const title = `${pick(TITLES)} (${pick(MIXES)})`;
    const roll = rand();
    // About 10% are not analyzed yet, 15% flagged, and the rest pass.
    let quality: QualityReport | null;
    if (roll < 0.1) {
      quality = null;
    } else if (roll < 0.17) {
      quality = report("suspect", 15_800 + Math.floor(rand() * 400), rand);
    } else if (roll < 0.25) {
      quality = report("warning", 18_500 + Math.floor(rand() * 1200), rand);
    } else if (roll < 0.27) {
      quality = report("inconclusive", null, rand);
    } else if (roll < 0.28) {
      quality = report("unchecked", null, rand);
    } else {
      quality = report(
        "pass",
        lossy ? 20_000 : 21_900 + Math.floor(rand() * 100),
        rand,
      );
    }
    if (
      quality &&
      (quality.verdict === "warning" || quality.verdict === "suspect") &&
      rand() < 0.3
    ) {
      quality.review = rand() < 0.5 ? "verified_ok" : "replace_wanted";
      quality.reviewed_at = NOW - Math.floor(rand() * 5) * DAY;
    }
    const duration = 150_000 + Math.floor(rand() * 240_000);
    const vibeIds: VibeId[] = [];
    for (const vibe of vibes) {
      if (rand() < (vibe.path.includes("/") ? 0.06 : 0.12))
        vibeIds.push(vibe.id);
    }
    const bpm = 120 + Math.floor(rand() * 56);
    const tagBpm = rand() < 0.97 ? bpm : null;
    const tagKey = rand() < 0.95 ? pick(KEYS) : null;
    // Tracks without tags get Serato's analysis; a few disagree with
    // Rekordbox, as real libraries do.
    const others: KeyBpmReading[] = [];
    if (tagKey === null || tagBpm === null) {
      others.push({ source: "serato", bpm, key: pick(KEYS) });
    } else if (rand() < 0.05) {
      others.push({ source: "rekordbox", bpm: bpm / 2, key: pick(KEYS) });
    }
    tracks.push({
      id: i as TrackId,
      path: `mock://music/${artist} - ${title.replace(/[()]/g, "")}.${format}`,
      file_size: Math.floor((duration / 1000) * (lossy ? 40_000 : 700_000)),
      modified_at: NOW - Math.floor(rand() * 300) * DAY,
      audio_hash: rand().toString(16).slice(2, 18),
      properties: {
        format,
        sample_rate_hz:
          format === "wav" || format === "aiff"
            ? 44_100
            : pick([44_100, 48_000]),
        bit_depth: lossy ? null : pick([16, 24]),
        channels: 2,
        bitrate_kbps: lossy ? pick([192, 256, 320]) : null,
        duration_ms: duration,
      },
      tags: {
        title,
        artist,
        album: rand() < 0.6 ? `${pick(TITLES)} EP` : null,
        album_artist: null,
        remixer: null,
        label: pick(LABELS),
        genre: pick(["Drum & Bass", "Liquid", "Neurofunk", "Jungle"]),
        year: 2015 + Math.floor(rand() * 11),
        bpm: tagBpm,
        key: tagKey,
        comment:
          rand() < 0.2
            ? pick([
                "Promo copy",
                "Bought on Beatport",
                "From the Hospital pack",
              ])
            : null,
        grouping: null,
        catalog_number: null,
        isrc: null,
        release_date: null,
        track_number: null,
        disc_number: null,
      },
      key_bpm: mockKeyBpm(tagBpm, tagKey, "file", others),
      vibes: vibeIds,
      quality,
      added_at: NOW - Math.floor(rand() * 200) * DAY,
      missing_since: i % 53 === 0 ? NOW - 3 * DAY : null,
    });
  }
  for (const vibe of vibes) {
    vibe.track_count = tracks.filter((t) => t.vibes.includes(vibe.id)).length;
  }
  return {
    tracks,
    vibes,
    roots,
    waveforms: new Map(),
    history: [],
    interrupted: mockInterrupted(),
    synced: new Map(),
    rekordboxExported: null,
    traktorSynced: null,
    tagsSynced: null,
    snapshots: new Map(),
    auditRunning: false,
    cancelAudit: false,
    nextVibeId: vibes.length + 1,
    nextRootId: 3,
  };
}

function mockInterrupted(): InterruptedWrite[] {
  const kind = new URLSearchParams(window.location.search).get("interrupted");
  if (kind === null) return [];
  const damaged = kind === "damaged";
  const target = "/mock/Pioneer/rekordbox/master.db";
  const backup = "/mock/backups/rekordbox-db/1";
  return [
    {
      id: "mock-interrupted",
      app: "rekordbox",
      target,
      started_at: Date.now() - 3_600_000,
      restoring: false,
      state: damaged ? "needs_decision" : "waiting_for_app",
      message: damaged
        ? `Overtone stopped partway through a sync to ${target}, and the database is damaged, most likely because Rekordbox opened at that moment. Keeping the current files won't repair it. Restore the backup from before that instead. The files from before it are in ${backup}.`
        : `Overtone stopped partway through a sync to ${target}. Quit Rekordbox, and Overtone will finish it.`,
      backup_path: backup,
      run_id: damaged ? 1 : null,
      damaged,
    },
  ];
}

function waveformFor(id: number): WaveformPeaks {
  const rand = seeded(id * 7919);
  const buckets: [number, number][] = [];
  const buildAt = 0.08 + rand() * 0.1;
  for (let i = 0; i < 1200; i += 1) {
    const t = i / 1200;
    const section =
      t < buildAt ? 0.45 : Math.sin(t * Math.PI * 6) > 0.6 ? 0.55 : 0.95;
    const fade = Math.min(1, t * 20, (1 - t) * 20);
    const amp = Math.min(1, section * fade * (0.8 + rand() * 0.2));
    buckets.push([-amp * (0.85 + rand() * 0.15), amp]);
  }
  return { buckets };
}

function slug(path: string): string {
  return path.toLowerCase().replace(/\s+/g, "-");
}

function hashtags(vibes: Vibe[], ids: VibeId[]): string {
  return vibes
    .filter((v) => ids.includes(v.id))
    .map((v) => `#${slug(v.path)}`)
    .sort()
    .join(" ");
}

/** The Comment a track gets: its text with all Overtone hashtags replaced. */
function mirroredComment(state: Internal, track: Track): string | null {
  const known = new Set(state.vibes.map((v) => `#${slug(v.path)}`));
  const kept = (track.tags.comment ?? "")
    .split(/\s+/)
    .filter((word) => word && !known.has(word))
    .join(" ");
  const tags = hashtags(state.vibes, track.vibes);
  const next = [kept, tags].filter(Boolean).join(" ");
  return next === "" ? null : next;
}

function countVerdicts(verdicts: QualityVerdict[]): VerdictCounts {
  const counts: VerdictCounts = {
    pass: 0,
    warning: 0,
    suspect: 0,
    inconclusive: 0,
    unchecked: 0,
  };
  for (const verdict of verdicts) counts[verdict] += 1;
  return counts;
}

/**
 * Builds a statically checked `Backend` implementation with fresh in-memory
 * data. `installMockBackend` wires one into `lib/backend.ts` for browser dev
 * mode; tests can call its methods directly.
 */
export function createMockBackend(): Backend {
  const clone = <T>(value: T): T => structuredClone(value);
  const state = generate();

  // One desktop and one phone, paired or not.
  const companion = {
    running: false,
    paired: false,
    pins: [] as string[],
    // Edits the Mac turned down, so the list can be previewed.
    rejected: [
      {
        id: 1,
        host_id: "mock-host-1",
        kind: "vibe_assign",
        payload: JSON.stringify({
          kind: "vibe_assign",
          remote_track_id: 7,
          vibe_slug: "dubs",
        }),
        reason: "a newer edit to this was already applied",
        created_at: Date.now() - 3_600_000,
        rejected_at: Date.now() - 3_000_000,
      },
      {
        id: 2,
        host_id: "mock-host-1",
        kind: "set_field_override",
        payload: JSON.stringify({
          kind: "set_field_override",
          remote_track_id: 9,
          field: "title",
          value: "Edited on the phone",
        }),
        reason: "a newer edit to this was already applied",
        created_at: Date.now() - 7_200_000,
        rejected_at: Date.now() - 3_000_000,
      },
    ] as CompanionRejectedOp[],
    host: {
      host_id: "mock-host-1",
      name: "Mock MacBook Air",
      base_url: "http://192.168.1.42:4242",
      last_rev: 1,
      last_synced_at: Date.now(),
      audio_quality: "original",
      cache_limit_mb: 4096,
      created_at: Date.now(),
    } as CompanionHost,
  };

  function companionServer(): CompanionServerStatus {
    const { running, host } = companion;
    return {
      running,
      port: running ? 4242 : null,
      host_id: host.host_id,
      host_name: host.name,
      urls: running
        ? ["http://192.168.1.42:4242", "http://100.101.102.103:4242"]
        : [],
      devices: [],
      transcode_available: true,
    };
  }

  // The home server this Mac mirrors, so the card can be previewed.
  const mirror = {
    paired: false,
    root: "/Users/you/Music/Home server",
    all: false,
    vibes: ["dubs"],
  };

  function mirrorStatus(): MirrorStatus[] {
    return mirror.paired
      ? [
          {
            host: { ...companion.host, name: "Home server" },
            config: {
              host_id: companion.host.host_id,
              root: mirror.root,
              all_tracks: mirror.all,
              vibe_slugs: mirror.vibes,
              vibe_ids: {},
            },
            linked: 18,
            superseded: [
              {
                track_id: 4,
                path: `${mirror.root}/Old mix.flac`,
              },
            ],
            gone: [
              { track_id: 9, path: `${mirror.root}/Removed on server.flac` },
            ],
            pending_ops: 3,
            rejected_ops: companion.rejected,
          },
        ]
      : [];
  }

  function companionSync(tracks: number, vibes: number): SyncSummary {
    return {
      host_id: companion.host.host_id,
      ops_pushed: 0,
      ops_skipped: 0,
      set_sheets_error: null,
      import: {
        server_rev: 1,
        unchanged: false,
        tracks_imported: tracks,
        tracks_removed: 0,
        vibes_synced: vibes,
      },
    };
  }
  const healthExamples = [
    {
      category: "audio",
      severity: "warning",
      title: "Review audio quality",
      detail:
        "Listen and check the spectrogram around the high-frequency cutoff.",
      action: "quality",
    },
    {
      category: "metadata",
      severity: "warning",
      title: "BPM sources disagree",
      detail: "174 BPM (file tags), 87 BPM (Serato).",
      action: "metadata",
    },
    {
      category: "files",
      severity: "error",
      title: "Missing file",
      detail: "Check whether its drive is connected.",
      action: "files",
    },
    {
      category: "compatibility",
      severity: "error",
      title: "Damaged Serato data",
      detail: "The embedded Serato beatgrid could not be read.",
      action: "sync",
    },
    {
      category: "organization",
      severity: "notice",
      title: "No vibe assigned",
      detail: "Review the track and assign a vibe if it belongs in one.",
      action: "vibes",
    },
    {
      category: "artwork",
      severity: "notice",
      title: "Low-resolution artwork",
      detail: "The cover is 160 × 160 pixels.",
      action: "artwork",
    },
    {
      category: "analysis",
      severity: "notice",
      title: "Analysis out of date",
      detail: "Run the quality audit to update the result.",
      action: "analysis",
    },
  ] satisfies Pick<
    HealthFinding,
    "category" | "severity" | "title" | "detail" | "action"
  >[];
  const health: LibraryHealthReport = {
    captured_at: Date.UTC(2026, 10, 15, 12),
    findings: healthExamples.map((example, index) => {
      const track = state.tracks[index];
      return {
        ...example,
        id: `example-${index}`,
        subject: track.tags.title ?? track.path,
        path: track.path,
        track_id: track.id,
        vibe_id: null,
        dismissed: false,
      };
    }),
    snapshots: [],
  };
  const captureHealth = (at: number) => {
    health.captured_at = at;
    health.snapshots.push({
      captured_at: at,
      counts: health.findings.map(({ category, dismissed }) => ({
        category,
        open: dismissed ? 0 : 1,
        dismissed: dismissed ? 1 : 0,
      })),
    });
  };
  captureHealth(health.captured_at);
  let collectionReview: CollectionReview | null = null;
  let collectionRevision = 0;
  const find = (id: TrackId): Track => {
    const track = state.tracks.find((t) => t.id === id);
    return track ?? fail("not_found", `no track with id ${String(id)}`);
  };
  const vibeById = (id: VibeId): Vibe =>
    state.vibes.find((v) => v.id === id) ??
    fail("not_found", `no vibe with id ${String(id)}`);
  const refreshCounts = () => {
    for (const vibe of state.vibes) {
      vibe.track_count = state.tracks.filter((t) =>
        t.vibes.includes(vibe.id),
      ).length;
    }
  };
  const summary = (): AppStatus => ({
    version: "0.1.0-mock",
    library_path: "/mock/library.sqlite",
    library: {
      schema_version: 1,
      track_count: state.tracks.length,
      missing_count: state.tracks.filter((t) => t.missing_since !== null)
        .length,
      vibe_count: state.vibes.length,
      needs_review_count: state.tracks.filter(
        (t) =>
          (t.quality?.verdict === "warning" ||
            t.quality?.verdict === "suspect") &&
          t.quality.review === "unreviewed",
      ).length,
    },
  });
  const checkPath = (path: unknown): string => {
    const text = typeof path === "string" ? path.trim() : "";
    if (
      text === "" ||
      /%%|#|:|\\/.test(text) ||
      text.split("/").some((s) => s.trim() === "")
    ) {
      return fail("invalid_vibe", `"${text}" isn't a valid vibe name`);
    }
    return text
      .split("/")
      .map((s) => s.trim())
      .join("/");
  };
  const renameMockVibe = (vibe: Vibe, newPath: unknown): Vibe => {
    const next = checkPath(newPath);
    const old = vibe.path;
    if (
      next.startsWith(`${old}/`) ||
      state.vibes.some((v) => v.id !== vibe.id && v.path === next)
    ) {
      fail("vibe_exists", `Can't move “${old}” to “${next}”`);
    }
    for (const v of state.vibes) {
      if (v.path === old || v.path.startsWith(`${old}/`))
        v.path = next + v.path.slice(old.length);
    }
    return vibe;
  };
  const rekordboxSignature = () =>
    JSON.stringify(
      state.vibes.map((v) => [
        v.path,
        state.tracks
          .filter((t) => t.vibes.includes(v.id) && t.missing_since === null)
          .map((t) => t.id),
      ]),
    );
  const planRekordbox = (path: unknown): RekordboxExportPlan => {
    const playlists = state.vibes
      .map((v) => ({
        path: v.path.split("/"),
        track_count: state.tracks.filter(
          (t) => t.vibes.includes(v.id) && t.missing_since === null,
        ).length,
      }))
      .filter((p) => p.track_count > 0);
    const tracks = new Set(
      state.tracks
        .filter((t) => t.vibes.length > 0 && t.missing_since === null)
        .map((t) => t.id),
    );
    const exists = state.rekordboxExported !== null;
    return {
      path: typeof path === "string" ? path : "/mock/data/rekordbox.xml",
      track_count: tracks.size,
      playlist_count: playlists.length,
      playlists,
      changed: state.rekordboxExported !== rekordboxSignature(),
      exists,
    };
  };
  const planTags = (db: unknown): RekordboxTagPlan => {
    const fresh = state.tagsSynced === null;
    const changed = state.tagsSynced !== rekordboxSignature();
    const tags = state.vibes.map((v) => {
      const count = state.tracks.filter(
        (t) => t.vibes.includes(v.id) && t.missing_since === null,
      ).length;
      return {
        name: v.path,
        action: (fresh
          ? "create"
          : changed
            ? "update"
            : "unchanged") as RekordboxTagPlan["tags"][number]["action"],
        track_count: count,
        added: changed ? count : 0,
        removed: 0,
      };
    });
    return {
      db_path:
        typeof db === "string"
          ? db
          : "/mock/Library/Pioneer/rekordbox/master.db",
      create_category: fresh,
      tags,
      added: tags.reduce((n, t) => n + t.added, 0),
      removed: 0,
      skipped_tracks: [],
      changed,
      rekordbox_running: false,
      agent_running: false,
    };
  };
  const planTraktor = (collection: unknown): TraktorSyncPlan => {
    const base = planRekordbox(null);
    // Pretend every tenth tagged track hasn't been imported into Traktor.
    const skipped = state.tracks
      .filter(
        (t) =>
          t.vibes.length > 0 && t.missing_since === null && t.id % 10 === 0,
      )
      .map((t) => ({
        track_id: t.id,
        path: t.path,
        reason: "not in Traktor's collection",
      }));
    return {
      collection:
        typeof collection === "string"
          ? collection
          : "/mock/Documents/Native Instruments/Traktor 4.1.0/collection.nml",
      traktor_version: "20",
      playlists: base.playlists,
      track_count: base.track_count - skipped.length,
      skipped_tracks: skipped,
      changed: state.traktorSynced !== rekordboxSignature(),
      has_existing_folder: state.traktorSynced !== null,
    };
  };
  const recordSync = (app: DjApp, target: string, summaryText: string) => {
    state.history.unshift({
      id: state.history.length + 1,
      app,
      target,
      dry_run: false,
      status: "succeeded",
      started_at: Date.now() - 1500,
      finished_at: Date.now(),
      backup_path: `/mock/backups/${app}/${Date.now()}`,
      summary: summaryText,
    });
  };
  const planRestore = (runId: number): RestorePlan => {
    const run = state.history.find((r) => r.id === runId);
    if (!run?.backup_path)
      throw { code: "restore", message: "this sync has no backup" };
    return {
      run_id: run.id,
      app: run.app,
      target: run.target,
      backup_path: run.backup_path,
      made_at: run.started_at,
      size_bytes: 2_400_000,
      changed: true,
      app_running: false,
      changes: [
        {
          name: "Dubs / Deep",
          action: "replace",
          tracks_now: 14,
          tracks_after: 11,
        },
        {
          name: "Rollers",
          action: "remove",
          tracks_now: 9,
          tracks_after: null,
        },
        {
          name: "Old Favourites",
          action: "bring_back",
          tracks_now: null,
          tracks_after: 22,
        },
      ],
      lost:
        run.app === "rekordbox"
          ? ["Tracks: 3 added, 1 changed", "Cue points and loops: 12 added"]
          : [],
      lost_unknown: run.app === "serato",
      notes: [
        "Your vibes in Overtone stay as they are, so the next sync writes them again.",
      ],
      token: String(run.id),
    };
  };
  const blocks = mockBlocks();
  /** Set once the reordered crate's order was chosen. */
  let reorderSettled = false;
  // After the first apply, the DJ has turned the first block around in Serato.
  const seratoReorders = async (
    keep: readonly SeratoKeptOrder[],
  ): Promise<SeratoReorder[]> => {
    const block = (await blocks.listBlocks()).find((b) => b.tracks.length > 1);
    if (!block || reorderSettled || state.synced.size === 0) return [];
    return [
      {
        block_id: block.id,
        name: block.name,
        filename: `Overtone%%Blocks%%${block.name}.crate`,
        tracks: block.tracks
          .map((entry) => state.tracks.find((t) => t.id === entry.track_id))
          .flatMap((track) => (track ? [track.path] : []))
          .reverse(),
        block_changed: false,
        keep_overtone: keep.some((k) => k.block_id === block.id),
      },
    ];
  };
  const planSerato = async (
    dir: unknown,
    keep: readonly SeratoKeptOrder[] = [],
  ): Promise<SeratoSyncPlan[]> => {
    const reorders = await seratoReorders(keep);
    const files: SeratoFilePlan[] = state.vibes.map((vibe) => {
      const tracks = state.tracks.filter(
        (t) => t.vibes.includes(vibe.id) && t.missing_since === null,
      );
      const filename = `Overtone%%${vibe.path.replace(/\//g, "%%")}.crate`;
      const before = state.synced.get(vibe.id);
      if (before === undefined) {
        return {
          filename,
          action: { action: "create", tracks: tracks.length },
          track_count: tracks.length,
        };
      }
      if (before === tracks.length) {
        return {
          filename,
          action: { action: "unchanged" },
          track_count: tracks.length,
        };
      }
      return {
        filename,
        action: {
          action: "update",
          added: Math.max(0, tracks.length - before),
          removed: Math.max(0, before - tracks.length),
          reordered: false,
        },
        track_count: tracks.length,
      };
    });
    for (const reorder of reorders) {
      files.push({
        filename: reorder.filename,
        action: reorder.keep_overtone
          ? { action: "update", added: 0, removed: 0, reordered: true }
          : { action: "held" },
        track_count: reorder.tracks.length,
      });
    }
    return [
      {
        reorders,
        serato_dir: typeof dir === "string" ? dir : "/Users/dj/Music/_Serato_",
        root_crate: "Overtone",
        files,
        neworder: {
          exists: true,
          added: state.synced.size === 0 ? ["Overtone"] : [],
          removed: [],
        },
        skipped_tracks: [],
        smart_crates: [],
        warnings: [],
      },
    ];
  };

  const history = createPlayHistoryMock(() => state, seeded(77), NOW);
  const backupPolicy: BackupPolicy = {
    max_snapshots: 20,
    max_bytes: 2147483648,
  };
  const backupSnapshots: BackupInfo[] = [
    {
      id: "example-1",
      created_at: NOW - DAY,
      reason: "automatic",
      bytes: 3 * 1024 * 1024,
    },
    {
      id: "example-2",
      created_at: NOW - 2 * DAY,
      reason: "before_bulk_edit",
      bytes: 3 * 1024 * 1024,
    },
  ];
  const backupStatus = () => ({
    policy: backupPolicy,
    snapshots: backupSnapshots,
    directory: "/Overtone/library.sqlite.backups",
  });
  let backupChanges: RecoveryChange[] = [
    {
      id: "vibe-example",
      kind: "vibe",
      label: "Late Night/Dub",
      track_path: null,
      snapshot: "Late Night/Dub",
      current: null,
      unavailable: null,
    },
    {
      id: "membership-example",
      kind: "membership",
      label: "Late Night/Dub",
      track_path: "/Music/Dub Expressions.flac",
      snapshot: "Assigned",
      current: null,
      unavailable: null,
    },
    {
      id: "review-example",
      kind: "review",
      label: "Quality review",
      track_path: "/Music/West End.flac",
      snapshot: "verified_ok",
      current: "unreviewed",
      unavailable: null,
    },
  ];
  const backupEvents: OrganizationEvent[] = [
    {
      id: 2,
      occurred_at: NOW,
      kind: "vibe",
      label: "Late Night/Dub",
      track_path: null,
      previous: "Late Night/Dub",
      current: null,
    },
    {
      id: 1,
      occurred_at: NOW - DAY,
      kind: "membership",
      label: "Late Night/Dub",
      track_path: "/Music/Dub Expressions.flac",
      previous: null,
      current: "Assigned",
    },
  ];
  function mockBackup(reason: BackupInfo["reason"]) {
    const backup: BackupInfo = {
      id: `example-${backupSnapshots.length + 1}`,
      created_at: NOW,
      reason,
      bytes: 3 * 1024 * 1024,
    };
    backupSnapshots.unshift(backup);
    return backup;
  }

  const buildForensics = (
    sr: number,
    durationMs: number | null,
    format: AudioFormat | null,
    bitrateKbps: number | null,
    quality: QualityReport | null,
  ): TrackForensics => {
    const nyquist = sr / 2;
    const cutoff = quality?.cutoff_hz ?? nyquist * 0.96;
    const flagged =
      quality?.verdict === "suspect" || quality?.verdict === "warning";
    const points = 256;
    const mean_db: number[] = [];
    const hold_db: number[] = [];
    for (let i = 0; i < points; i += 1) {
      const hz = (i / (points - 1)) * nyquist;
      const base = -34 - 22 * (hz / nyquist);
      const drop = hz > cutoff ? -48 * Math.min(1, (hz - cutoff) / 400) : 0;
      const mean = Math.max(-120, Math.min(0, base + drop));
      const hold = Math.max(-120, Math.min(0, mean + 14));
      mean_db.push(mean);
      hold_db.push(hold);
    }
    return {
      sample_rate_hz: sr,
      nyquist_hz: nyquist,
      duration_sec: (durationMs ?? 240_000) / 1000,
      expected_cutoff_hz: format === "mp3" ? 19_500 : 20_800,
      expected_cutoff_label:
        format === "mp3"
          ? `${bitrateKbps ?? 320} kbps MP3`
          : `${(sr / 1000).toFixed(1)} kHz lossless`,
      wall: flagged
        ? {
            kind: quality?.verdict === "suspect" ? "hard" : "soft",
            cutoff_hz: cutoff,
            shelf_end_hz: cutoff < 16_500 ? cutoff + 700 : cutoff,
            drop_db: 28,
            steepness_db_per_oct: quality?.verdict === "suspect" ? 620 : 180,
            floor_spread_db: 1.4,
            hold_gap_db: 26,
            sporadic_content_to_hz: null,
          }
        : null,
      opus_edge: null,
      content_edge_hz: cutoff,
      mean_db,
      hold_db,
      frame_grid: null,
      padded_spans: [],
      model_windows: [],
      lame_lowpass_hz: null,
    };
  };

  const planTagMirror = (vibe: string | null): CommentChange[] => {
    const scope =
      vibe === null ? null : state.vibes.find((v) => v.path === vibe);
    if (vibe !== null && !scope)
      fail("not_found", `no vibe named ${String(vibe)}`);
    return state.tracks
      .filter(
        (t) =>
          t.missing_since === null && (!scope || t.vibes.includes(scope.id)),
      )
      .map((t) => ({
        track_id: t.id,
        path: t.path,
        before: t.tags.comment,
        after: mirroredComment(state, t),
      }))
      .filter((change) => change.before !== change.after);
  };

  let mockPlayer: PlaybackState = {
    playing: false,
    position_sec: 0,
    duration_sec: 210,
    volume: 0.8,
    ended: false,
    error: null,
  };

  let checkItems: CheckedFile[] = [];
  let checkRunning = false;
  let checkCancel = false;
  const findCheckItem = (itemId: number): CheckedFile => {
    const item = checkItems.find((entry) => entry.id === itemId);
    return (
      item ?? fail("not_found", `no checked item with id ${String(itemId)}`)
    );
  };

  const setFolders: string[] = [];
  const setRecordings: DjSet[] = [];
  let identifyProvider: IdentifyProvider | null = null;
  const normalizeFolder = (path: string): string =>
    path.length > 1 ? path.replace(/\/+$/, "") : path;
  const makeMockSet = (folder: string): DjSet => {
    const folderName = folder.split("/").filter(Boolean).at(-1) ?? "Sets";
    const fileName = `${folderName} Live Mix.flac`;
    const fullPath = `${folder}/${fileName}`;
    return {
      path: fullPath,
      folder,
      relative_path: fileName,
      title: `${folderName} Live Mix`,
      properties: {
        format: "flac",
        sample_rate_hz: 44_100,
        bit_depth: 16,
        channels: 2,
        bitrate_kbps: null,
        duration_ms: 3_600_000,
      },
      tags: {
        title: `${folderName} Live Mix`,
        artist: "Mock DJ",
        album: null,
        album_artist: null,
        remixer: null,
        label: null,
        genre: "Drum & Bass",
        year: 2026,
        bpm: 174,
        key: null,
        comment: null,
        grouping: null,
        catalog_number: null,
        isrc: null,
        release_date: null,
        track_number: null,
        disc_number: null,
      },
      added_at: NOW,
      modified_at: NOW,
      revision: "1",
      chapters: [
        { start_sec: 0, title: "Intro" },
        { start_sec: 900, title: "Peak Section" },
        { start_sec: 2_400, title: "Closing" },
      ],
      chapters_from_cue: false,
      source_url: null,
      description: null,
    };
  };
  const setSeed = (path: string): number => {
    let hash = 0;
    for (let i = 0; i < path.length; i += 1) {
      hash = (Math.imul(hash, 31) + path.charCodeAt(i)) | 0;
    }
    return Math.abs(hash) + 1;
  };

  const metadata = createMetadataMock({
    tracks: () => state.tracks,
    vibes: () => state.vibes,
    find,
    fail,
    sleep,
    now: () => NOW,
    jobs: {
      running: () => state.auditRunning,
      start: () => {
        state.auditRunning = true;
        state.cancelAudit = false;
      },
      stop: () => {
        state.auditRunning = false;
      },
      cancelled: () => state.cancelAudit,
    },
  });

  let mockOutputDevice: OutputDevice | null = null;
  let mockDoubleState: DoublePlaybackState = {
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

  const mock = {
    ...metadata,
    importPlayHistory: async (refresh) => clone(history.import(refresh)),
    playHistoryReconciliation: async (query) =>
      clone(history.reconciliation(query)),
    decidePlayHistoryMatch: async (entryId, trackId, decision) => {
      history.decide(entryId, trackId, decision);
    },
    playHistoryReport: async (query) => clone(history.report(query)),
    playHistoryTrack: async (query, key) => clone(history.track(query, key)),
    playHistorySet: async (query, id) => clone(history.set(query, id)),
    playHistoryLog: async (query) => clone(history.log(query)),
    comparePlayHistory: async (a, b) => clone(history.compare(a, b)),
    labelPlayHistorySet: async (_query, id, label) => {
      history.label(id, label);
    },
    exportPlayHistory: async () => undefined,
    playHistoryDefinitions: async () => clone(history.definitions()),
    playHistoryCovers: async (trackIds) => trackIds.map(() => null),
    appStatus: async () => clone(summary()),
    libraryBackupStatus: async () => clone(backupStatus()),
    createLibraryBackup: async () => clone(mockBackup("manual")),
    setLibraryBackupPolicy: async (policy) => {
      Object.assign(backupPolicy, policy);
      backupSnapshots.splice(backupPolicy.max_snapshots);
      return clone(backupStatus());
    },
    verifyLibraryBackup: async () => ({ schema_version: 32 }),
    previewLibraryRecovery: async () => clone(backupChanges),
    recoverLibraryOrganization: async (_id, selected) => {
      backupChanges = backupChanges.filter(
        (item) => !selected.includes(item.id),
      );
      return clone({
        applied: selected.length,
        backup: mockBackup("before_recovery"),
      });
    },
    libraryOrganizationHistory: async (before, kind) =>
      clone(
        backupEvents.filter(
          (event) =>
            (before == null || event.id < before) &&
            (kind == null || event.kind === kind),
        ),
      ),
    exportLibraryArchive: async () => ({ schema_version: 32 }),
    importLibraryArchive: async () => ({ schema_version: 32 }),
    libraryHealth: async (refresh) => {
      if (refresh) captureHealth(Date.now());
      return clone(health);
    },
    reviewLibraryHealth: async (ids, dismissed) => {
      const reviewed = new Set(ids);
      for (const finding of health.findings) {
        if (reviewed.has(finding.id)) finding.dismissed = dismissed;
      }
    },
    setCatalog: async () =>
      clone({
        folders: [...setFolders],
        recordings: setRecordings,
        unavailable: [],
      }),
    setAddFolder: async (path) => {
      const normalized = normalizeFolder(path);
      if (!setFolders.includes(normalized)) {
        setFolders.push(normalized);
        setRecordings.push(makeMockSet(normalized));
      }
    },
    setRemoveFolder: async (path) => {
      const normalized = normalizeFolder(path);
      const idx = setFolders.indexOf(normalized);
      if (idx >= 0) setFolders.splice(idx, 1);
      for (let i = setRecordings.length - 1; i >= 0; i -= 1) {
        if (setRecordings[i].folder === normalized) setRecordings.splice(i, 1);
      }
    },
    setArtwork: async () => null,
    setAnalysis: async (path): Promise<SetAnalysis> => {
      const rec = setRecordings.find((entry) => entry.path === path);
      return clone({
        duration_sec: (rec?.properties.duration_ms ?? 3_600_000) / 1000,
        waveform: waveformFor(setSeed(path)).buckets,
        stereo: "stereo",
        full_scale_percent: 0.4,
        bass_percent: 38.2,
        stereo_difference_db: -6.4,
        skipped_packets: 0,
      });
    },
    setWaveformPreview: async (path) =>
      clone(waveformFor(setSeed(path)).buckets),
    setPrepareAnalysis: async () => null,
    identifyProvider: async () => identifyProvider,
    setIdentifyProvider: async (provider) => {
      identifyProvider = provider;
      return null;
    },
    identifySetSong: async (_path, positionSec) => {
      await new Promise((resolve) => setTimeout(resolve, 800));
      // Every third minute holds a song nobody knows.
      if (Math.floor(positionSec / 60) % 3 === 2) return null;
      const track =
        state.tracks[Math.floor(positionSec / 60) % state.tracks.length];
      return {
        provider: "shazam",
        title: track.tags.title ?? "Untitled",
        artist: track.tags.artist ?? "",
        isrc: null,
        url: "https://www.shazam.com/",
        speed_percent: 2.3,
        heard_at_sec: Math.max(0, positionSec - 12),
      };
    },
    setPlay: async (path, startSec) => {
      const rec = setRecordings.find((entry) => entry.path === path);
      const durationSec = (rec?.properties.duration_ms ?? 3_600_000) / 1000;
      mockPlayer = {
        ...mockPlayer,
        playing: true,
        position_sec: Math.max(0, startSec),
        duration_sec: durationSec,
        ended: false,
        error: null,
      };
      return { ...mockPlayer, artwork: null };
    },
    menuState: async () => undefined,
    openCredit: async (url) => {
      if (typeof window !== "undefined") {
        window.open(url, "_blank", "noopener,noreferrer");
      }
    },
    setOpenLink: async (url) => {
      if (typeof window !== "undefined") {
        window.open(url, "_blank", "noopener,noreferrer");
      }
    },
    listTracks: async () => clone(state.tracks),
    getTrack: async (trackId) => clone(find(trackId)),
    findDuplicates: async () => ({
      pairs: [],
      failed: [],
      compared: 0,
      cancelled: false,
    }),
    listVibes: async () => clone(state.vibes),
    listRoots: async () => clone(state.roots),
    addRoot: async (path) => {
      if (!path.startsWith("/")) {
        fail(
          "invalid_root",
          `can't add ${path} as a library folder: not found`,
        );
      }
      const root: LibraryRoot = {
        id: state.nextRootId,
        path: path.replace(/\/$/, ""),
        added_at: Date.now(),
      };
      state.nextRootId += 1;
      state.roots.push(root);
      return clone(root);
    },
    removeRoot: async (id) => {
      state.roots = state.roots.filter((r) => r.id !== id);
      return null;
    },
    scanLibrary: async (
      refresh,
      onProgress?: (progress: ScanProgress) => void,
    ): Promise<ScanReport> => {
      const total = state.tracks.length;
      onProgress?.({ phase: "walking", found: total });
      onProgress?.({ phase: "processing", done: total, total });
      onProgress?.({ phase: "saving", done: total, total });
      await sleep(20);
      return {
        added: 0,
        updated: refresh ? total : 0,
        unchanged: refresh ? 0 : total,
        missing: state.tracks.filter((t) => t.missing_since !== null).length,
        deferred: 0,
        cancelled: false,
        failed: [],
        unavailable_roots: [],
        import: {
          checked: total,
          with_findings: 0,
          with_problems: 0,
          failed: [],
          elapsed_ms: 30,
        },
        elapsed_ms: 420,
      };
    },
    auditTracks: async (trackIds, onProgress): Promise<AuditReport> => {
      if (state.auditRunning) fail("busy", "an audit is already running");
      state.auditRunning = true;
      state.cancelAudit = false;
      try {
        const ids =
          trackIds ??
          state.tracks.filter((t) => t.quality === null).map((t) => t.id);
        const rand = seeded(ids.length + 17);
        const verdicts: QualityVerdict[] = [];
        const flagged: TrackId[] = [];
        for (const [index, id] of ids.entries()) {
          if (state.cancelAudit) break;
          await sleep(8);
          const track = find(id);
          const roll = rand();
          const verdict: QualityVerdict =
            roll < 0.1 ? "suspect" : roll < 0.2 ? "warning" : "pass";
          const cutoff =
            verdict === "suspect"
              ? 16_000
              : verdict === "warning"
                ? 19_000
                : 22_000;
          track.quality = {
            ...report(verdict, cutoff, rand),
            review: track.quality?.review ?? "unreviewed",
          };
          verdicts.push(verdict);
          if (verdict !== "pass") flagged.push(track.id);
          onProgress?.({
            done: index + 1,
            total: ids.length,
            track_id: track.id,
            verdict,
          });
        }
        const cancelled = verdicts.length < ids.length;
        return {
          analyzed: verdicts.length,
          skipped: ids.length - verdicts.length,
          cancelled,
          verdicts: countVerdicts(verdicts),
          flagged,
          analyzer_version: ANALYZER_VERSION,
          elapsed_ms: verdicts.length * 8,
          decoded_with_ffmpeg: 0,
          ffmpeg_available: true,
        };
      } finally {
        state.auditRunning = false;
      }
    },
    cancelAudit: async () => {
      state.cancelAudit = true;
      return null;
    },
    setReview: async (trackId, review) => {
      const track = find(trackId);
      if (track.quality) {
        track.quality = {
          ...track.quality,
          review,
          reviewed_at: review === "unreviewed" ? null : Date.now(),
        };
      }
      return clone(track);
    },
    trackWaveform: async (trackId) => {
      const track = find(trackId);
      if (track.quality === null || track.quality.verdict === "unchecked")
        return null;
      let peaks = state.waveforms.get(track.id);
      if (!peaks) {
        peaks = waveformFor(track.id);
        state.waveforms.set(track.id, peaks);
      }
      return clone(peaks);
    },
    renderSpectrogram: async (trackId, log): Promise<SpectrogramImage> => {
      const track = find(trackId);
      track.quality ??= report("pass", 21_900, seeded(track.id));
      const axis = log ? "log" : "lin";
      return clone({
        path: `mock://spectrogram/${track.id}-${axis}?cutoff=${Math.round(track.quality.cutoff_hz ?? 22_050)}`,
        report: track.quality,
        log_frequency: log,
      });
    },
    trackForensics: async (trackId): Promise<TrackForensics> => {
      const track = find(trackId);
      return clone(
        buildForensics(
          track.properties.sample_rate_hz ?? 44_100,
          track.properties.duration_ms,
          track.properties.format,
          track.properties.bitrate_kbps,
          track.quality,
        ),
      );
    },
    ...blocks,
    // Every fifth track has no map.
    trackSections: async (trackIds) =>
      trackIds
        .filter((id) => id % 5 !== 0)
        .map((track_id) => ({
          track_id,
          sections: mockSections(
            (find(track_id).properties.duration_ms ?? 0) / 1000,
          ),
        })),
    createVibe: async (path) => {
      const text = checkPath(path);
      const existing = state.vibes.find((v) => v.path === text);
      if (existing) return clone(existing);
      const vibe: Vibe = {
        id: state.nextVibeId as VibeId,
        path: text,
        created_at: Date.now(),
        track_count: 0,
      };
      state.nextVibeId += 1;
      state.vibes.push(vibe);
      return clone(vibe);
    },
    discoverCollection: async () => [
      { kind: "folder", path: "/mock/Collection", count: 11, limited: false },
      {
        kind: "serato",
        path: "/mock/_Serato_/Subcrates",
        count: 2,
        limited: false,
      },
      { kind: "rekordbox", path: "/mock/rekordbox.xml" },
    ],
    collectionStats: async () => ({
      tracks: 11,
      bytes: 240_000_000,
      sampled: 11,
      unreadable: 0,
      formats: { flac: 7, mp3: 4 },
      extensions: { flac: 7, mp3: 4 },
      sample_rates: { 44100: 10, 48000: 1 },
      bitrate_min_kbps: 320,
      bitrate_average_kbps: 761,
      bitrate_max_kbps: 1100,
    }),
    previewCollection: async (sources, combineFolders) => {
      collectionReview = mockCollectionReview(
        sources,
        combineFolders,
        ++collectionRevision,
      );
      return clone(collectionReview);
    },
    importCollection: async (revision) => {
      if (!collectionReview || collectionReview.revision !== revision) {
        return fail("collection_changed", "Refresh the collection preview.");
      }
      const { new_tracks, assignments } = collectionReview.preview;
      collectionReview = null;
      return {
        indexed: new_tracks,
        assigned: assignments,
        saved_rules: true,
        warnings: [],
        backup: null,
      };
    },
    moveVibe: async (vibeId, parentId) => {
      const vibe = vibeById(vibeId);
      const name = vibe.path.split("/").at(-1);
      const parent = parentId == null ? null : vibeById(parentId);
      return clone(
        renameMockVibe(vibe, parent ? `${parent.path}/${name}` : String(name)),
      );
    },
    renameVibe: async (vibeId, newPath) =>
      clone(renameMockVibe(vibeById(vibeId), newPath)),
    deleteVibe: async (vibeId) => {
      const vibe = vibeById(vibeId);
      const doomed = new Set(
        state.vibes
          .filter(
            (v) => v.path === vibe.path || v.path.startsWith(`${vibe.path}/`),
          )
          .map((v) => v.id),
      );
      state.vibes = state.vibes.filter((v) => !doomed.has(v.id));
      for (const track of state.tracks)
        track.vibes = track.vibes.filter((id) => !doomed.has(id));
      return null;
    },
    assignVibe: async (trackIds, vibeId) => {
      const vibe = vibeById(vibeId);
      for (const id of trackIds) {
        const track = find(id);
        if (!track.vibes.includes(vibe.id))
          track.vibes = [...track.vibes, vibe.id];
      }
      refreshCounts();
      return null;
    },
    unassignVibe: async (trackIds, vibeId) => {
      const vibe = vibeById(vibeId);
      for (const id of trackIds) {
        const track = find(id);
        track.vibes = track.vibes.filter((v) => v !== vibe.id);
      }
      refreshCounts();
      return null;
    },
    // The browser mock is "a Mac without Apple's frameworks", so every
    // Apple feature stays hidden, as it would on an older Mac.
    appleFeatures: async () => ({
      music_understanding: { state: "unsupported", message: null },
      foundation_models: { state: "unsupported", message: null },
    }),
    // Music Understanding is unsupported in the mock, so there is no map.
    trackMusicMap: async () => null,
    musicSummaries: async () => [],
    mapMusic: async () =>
      fail("unavailable", "Music Understanding isn't available on this Mac"),
    djAppsRunning: async (): Promise<RunningApps> => ({
      serato: false,
      rekordbox: false,
      traktor: false,
    }),
    planSeratoSync: async (seratoDir, keep) =>
      clone(await planSerato(seratoDir, keep)),
    takeSeratoOrder: async (_seratoDir, _folder, blockId) => {
      const block = (await blocks.listBlocks()).find((b) => b.id === blockId);
      reorderSettled = true;
      return blocks.setBlockTracks(
        blockId,
        [...(block?.tracks ?? [])].reverse(),
      );
    },
    applySeratoSync: async (seratoDir, keep): Promise<SeratoSyncReport> => {
      const plans = await planSerato(seratoDir, keep);
      reorderSettled ||= plans.some((plan) =>
        plan.reorders.some((reorder) => reorder.keep_overtone),
      );
      const folders = plans.map((plan) => {
        const names = (kind: SeratoFilePlan["action"]["action"]) =>
          plan.files
            .filter((f) => f.action.action === kind)
            .map((f) => f.filename);
        return {
          serato_dir: plan.serato_dir,
          report: {
            backup_dir: `/mock/backups/serato/${Date.now()}`,
            created: names("create"),
            updated: names("update"),
            deleted: names("delete"),
            unchanged: names("unchanged").length,
            neworder_written: true,
            held: names("held"),
          },
        };
      });
      for (const vibe of state.vibes) {
        state.synced.set(
          vibe.id,
          state.tracks.filter(
            (t) => t.vibes.includes(vibe.id) && t.missing_since === null,
          ).length,
        );
      }
      for (const plan of plans)
        recordSync("serato", plan.serato_dir, `${plan.files.length} crates`);
      return { folders };
    },
    importKeyBpm: async (): Promise<KeyBpmImportReport> => ({
      imports: [
        {
          source: "serato",
          status: "imported",
          paths: ["/mock/Serato/Library/master.sqlite"],
          tracks_read: state.tracks.length,
          matched: state.tracks.length,
          message: null,
        },
        {
          source: "traktor",
          status: "not_found",
          paths: [],
          tracks_read: 0,
          matched: 0,
          message: null,
        },
        {
          source: "rekordbox",
          status: "imported",
          paths: ["/mock/Pioneer/rekordbox/master.db"],
          tracks_read: 40,
          matched: 40,
          message: null,
        },
      ],
    }),
    planRekordboxExport: async (path) => clone(planRekordbox(path)),
    exportRekordboxXml: async (path): Promise<RekordboxExportReport> => {
      const plan = planRekordbox(path);
      const exportReport: RekordboxExportReport = {
        path: plan.path,
        track_count: plan.track_count,
        playlist_count: plan.playlist_count,
        changed: plan.changed,
        backup_path:
          plan.changed && plan.exists
            ? `/mock/backups/rekordbox/${Date.now()}/rekordbox.xml`
            : null,
        rekordbox_running: false,
      };
      state.rekordboxExported = rekordboxSignature();
      recordSync("rekordbox", plan.path, `${plan.playlist_count} playlists`);
      return exportReport;
    },
    planRekordboxTags: async (db) => clone(planTags(db)),
    applyRekordboxTags: async (db): Promise<RekordboxTagReport> => {
      const plan = planTags(db);
      state.tagsSynced = rekordboxSignature();
      if (plan.changed)
        recordSync("rekordbox", plan.db_path, `${plan.tags.length} My Tags`);
      return {
        db_path: plan.db_path,
        changed: plan.changed,
        created_category: plan.create_category,
        created_tags: plan.tags
          .filter((t) => t.action === "create")
          .map((t) => t.name),
        deleted_tags: [],
        added: plan.added,
        removed: plan.removed,
        skipped_tracks: plan.skipped_tracks,
        backup_dir: plan.changed
          ? `/mock/backups/rekordbox-db/${Date.now()}`
          : null,
      };
    },
    planTraktorSync: async (collection) => clone(planTraktor(collection)),
    applyTraktorSync: async (collection): Promise<TraktorSyncReport> => {
      const plan = planTraktor(collection);
      state.traktorSynced = rekordboxSignature();
      if (plan.changed)
        recordSync(
          "traktor",
          plan.collection,
          `${plan.playlists.length} playlists`,
        );
      return {
        collection: plan.collection,
        playlist_count: plan.playlists.length,
        track_count: plan.track_count,
        skipped_tracks: plan.skipped_tracks,
        changed: plan.changed,
        backup_path: plan.changed
          ? `/mock/backups/traktor/${Date.now()}/collection.nml`
          : null,
      };
    },
    planTagMirror: async (vibe) => clone(planTagMirror(vibe)),
    applyTagMirror: async (vibe): Promise<MirrorReport> => {
      const changes = planTagMirror(vibe);
      for (const change of changes) {
        const track = find(change.track_id);
        if (!state.snapshots.has(track.id))
          state.snapshots.set(track.id, track.tags.comment);
        track.tags = { ...track.tags, comment: change.after };
      }
      if (changes.length > 0)
        recordSync("serato", "tag mirror", `${changes.length} files`);
      return {
        written: changes.map((c) => c.track_id),
        unchanged: [],
        failed: [],
      };
    },
    restoreComments: async (): Promise<MirrorReport> => {
      const written: TrackId[] = [];
      for (const [id, comment] of state.snapshots) {
        const track = find(id);
        track.tags = { ...track.tags, comment };
        written.push(track.id);
      }
      state.snapshots.clear();
      return { written, unchanged: [], failed: [] };
    },
    syncHistory: async (limit) => clone(state.history.slice(0, limit)),
    syncBackups: async (limit): Promise<SyncBackup[]> =>
      state.history
        .slice(0, limit)
        .filter((run) => run.backup_path !== null)
        .map((run) => ({
          run_id: run.id,
          size_bytes: run.app === "serato" ? 48_000 : 2_400_000,
          is_restore: run.summary === "restore",
        })),
    recoverSyncs: async () => clone(state.interrupted),
    keepInterruptedSync: async (id) => {
      state.interrupted = state.interrupted.filter((write) => write.id !== id);
      return null;
    },
    planSyncRestore: async (runId) => clone(planRestore(runId)),
    applySyncRestore: async (runId): Promise<RestoreReport> => {
      const plan = planRestore(runId);
      recordSync(plan.app, plan.target, "restore");
      return {
        app: plan.app,
        target: plan.target,
        changed: true,
        restored_from: plan.backup_path,
        restored_run: plan.run_id,
        backup_path: state.history[0]?.backup_path ?? null,
      };
    },
    playerLoad: async (_trackId, autoplay) => {
      mockPlayer = {
        ...mockPlayer,
        playing: autoplay,
        position_sec: 0,
        duration_sec: 210,
        ended: false,
        error: null,
      };
      return { ...mockPlayer };
    },
    playerPlay: async () => {
      mockPlayer = { ...mockPlayer, playing: true, ended: false };
      return { ...mockPlayer };
    },
    playerPause: async () => {
      mockPlayer = { ...mockPlayer, playing: false };
      return { ...mockPlayer };
    },
    playerSeek: async (seconds) => {
      mockPlayer = {
        ...mockPlayer,
        position_sec: Math.max(0, seconds),
        ended: false,
      };
      return { ...mockPlayer };
    },
    playerSetVolume: async (volume) => {
      mockPlayer = { ...mockPlayer, volume };
      return { ...mockPlayer };
    },
    playerState: async () => ({ ...mockPlayer }),
    // Visualizers need the desktop app: Rust draws them.
    nativeVisualizers: async () => [],
    showNativeVisualizer: async () => undefined,
    prepareNativeVisualizer: async () => undefined,
    moveNativeVisualizer: async () => undefined,
    hideNativeVisualizer: async () => undefined,
    nextNativeLook: async () => undefined,
    setNativeBeats: async () => undefined,
    setNativeTrack: async () => undefined,
    setNativeHdr: async () => undefined,
    setNativeCoverTint: async () => undefined,
    mediaSubscribe: async () => undefined,
    setKeepDisplayAwake: async () => undefined,
    audioOutputDevices: async () => ({
      devices: [
        { id: "coreaudio:speakers", name: "MacBook Pro Speakers" },
        { id: "coreaudio:ddj", name: "DDJ-FLX4" },
      ],
      default_id: "coreaudio:speakers",
      selected: mockOutputDevice ? { ...mockOutputDevice } : null,
    }),
    setAudioOutputDevice: async (device) => {
      mockOutputDevice = device ? { ...device } : null;
      return {
        devices: [
          { id: "coreaudio:speakers", name: "MacBook Pro Speakers" },
          { id: "coreaudio:ddj", name: "DDJ-FLX4" },
        ],
        default_id: "coreaudio:speakers",
        selected: mockOutputDevice ? { ...mockOutputDevice } : null,
      };
    },
    doublePrepare: async (req) => {
      if (req.track_a === req.track_b) {
        fail(
          "invalid_pair",
          "Choose two different tracks for Deck A and Deck B.",
        );
      }
      const trackA = find(req.track_a);
      const trackB = find(req.track_b);
      const bpmA = trackA.key_bpm.bpm ?? 174;
      const bpmB = trackB.key_bpm.bpm ?? 172;
      let octaveFactor = 1;
      if (Math.abs(bpmA / (bpmB * 2) - 1) < Math.abs(bpmA / bpmB - 1)) {
        octaveFactor = 2;
      } else if (
        Math.abs(bpmA / (bpmB * 0.5) - 1) < Math.abs(bpmA / bpmB - 1)
      ) {
        octaveFactor = 0.5;
      }
      const foldedB = bpmB * octaveFactor;
      const stretchPct = (bpmA / foldedB - 1) * 100;
      const barA = (4 * 60) / bpmA;
      const barB = (4 * 60) / foldedB;
      // As the app does, decode far enough to hold a long window.
      const transition = req.transition;
      const preBars = Math.max(
        req.pre_roll_bars || 16,
        transition &&
          transition.duration_bars - transition.offset_bars >
            (req.pre_roll_bars || 16)
          ? 68
          : 0,
      );
      const postBars = Math.max(
        req.post_drop_bars || 32,
        req.transition &&
          req.transition.duration_bars + req.transition.offset_bars >
            (req.post_drop_bars || 32)
          ? 72
          : 0,
      );
      const dropTimelineSec = preBars * barA;
      const timelineDurationSec = (preBars + postBars) * barA;
      const anchorsA = [
        {
          id: "drop-1",
          label: "Drop 1",
          kind: "drop" as const,
          position_sec: 44.1,
          snapped_sec: 44.1,
          color: null,
        },
        {
          id: "drop-2",
          label: "Drop 2",
          kind: "drop" as const,
          position_sec: 132.4,
          snapped_sec: 132.4,
          color: null,
        },
        {
          id: "cue-1",
          label: "Cue 1: Double In",
          kind: "serato_cue" as const,
          position_sec: 22.05,
          snapped_sec: 22.05,
          color: "#38bdf8",
        },
      ];
      const anchorsB = [
        {
          id: "drop-1",
          label: "Drop 1",
          kind: "drop" as const,
          position_sec: 44.6,
          snapped_sec: 44.6,
          color: null,
        },
        {
          id: "cue-1",
          label: "Cue 1: Main Hook",
          kind: "serato_cue" as const,
          position_sec: 66.9,
          snapped_sec: 66.9,
          color: "#f472b6",
        },
      ];
      // A free point (`at:<ms>`) joins the list, as the app does.
      const select = (
        anchors: DoubleAnchor[],
        id: string | null,
        barSec: number,
      ) => {
        const ms = /^at:(\d+)$/.exec(id ?? "")?.[1];
        if (ms !== undefined) {
          const sec = Number(ms) / 1000;
          anchors.push({
            id: id as string,
            label: `Bar ${Math.round(sec / barSec) + 1}`,
            kind: "free",
            position_sec: sec,
            snapped_sec: sec,
            color: null,
          });
        }
        return anchors.find((a) => a.id === id) ?? anchors[0];
      };
      const selA = select(anchorsA, req.anchor_a_id, barA);
      const selB = select(anchorsB, req.anchor_b_id, barB);
      const downbeats = (barSec: number) =>
        Array.from({ length: 128 }, (_, bar) => bar * barSec);
      const autoMicro = -3.5;
      const nudge = req.nudge_ms ?? autoMicro;
      const startSec = Math.max(
        0,
        dropTimelineSec - Math.min(8, preBars) * barA,
      );
      const camA = trackA.key_bpm.key?.camelot ?? null;
      const camB = trackB.key_bpm.key?.camelot ?? null;
      const sameKey = camA !== null && camA === camB;
      mockDoubleState = {
        active: true,
        playing: req.autoplay,
        position_sec: startSec,
        duration_sec: timelineDurationSec,
        drop_sec: dropTimelineSec,
        ended: false,
        transition: req.transition,
        bass_owner: req.bass_owner,
        solo: null,
        nudge_ms: nudge,
        bar_offset_b: req.bar_offset_b,
        error: null,
      };
      return clone({
        plan: {
          deck_a: {
            track_id: trackA.id,
            bpm: bpmA,
            duration_sec: (trackA.properties.duration_ms ?? 210_000) / 1000,
            anchors: anchorsA,
            selected_anchor_id: selA.id,
            downbeats: downbeats(barA),
            anchor_sec: selA.snapped_sec,
            window_start_sec: selA.snapped_sec - preBars * barA,
            window_end_sec: selA.snapped_sec + postBars * barA,
            bar_sec: barA,
            drop_lufs: -9.4,
            trim_db: -2.6,
            has_music_map: true,
            beats_estimated: false,
            sections: [
              { start_sec: 0, end_sec: 22.05, kind: "intro", energy: 0.3 },
              {
                start_sec: 22.05,
                end_sec: 44.1,
                kind: "buildup",
                energy: 0.65,
              },
              { start_sec: 44.1, end_sec: 110.3, kind: "drop", energy: 0.98 },
              {
                start_sec: 110.3,
                end_sec: 210,
                kind: "breakdown",
                energy: 0.45,
              },
            ],
          },
          deck_b: {
            track_id: trackB.id,
            bpm: bpmB,
            duration_sec: (trackB.properties.duration_ms ?? 210_000) / 1000,
            anchors: anchorsB,
            selected_anchor_id: selB.id,
            downbeats: downbeats(barB),
            anchor_sec: selB.snapped_sec,
            window_start_sec: selB.snapped_sec - preBars * barB,
            window_end_sec: selB.snapped_sec + postBars * barB,
            bar_sec: barB,
            drop_lufs: -10.8,
            trim_db: -1.2,
            has_music_map: false,
            beats_estimated: false,
            sections: [
              { start_sec: 0, end_sec: 22.3, kind: "intro", energy: 0.25 },
              {
                start_sec: 22.3,
                end_sec: 44.6,
                kind: "buildup",
                energy: 0.6,
              },
              { start_sec: 44.6, end_sec: 112.0, kind: "drop", energy: 0.95 },
              {
                start_sec: 112.0,
                end_sec: 210,
                kind: "outro",
                energy: 0.35,
              },
            ],
          },
          compatibility: {
            bpm_a: bpmA,
            bpm_b: bpmB,
            folded_bpm_b: foldedB,
            octave_factor: octaveFactor,
            stretch_pct: stretchPct,
            stretch_warning: Math.abs(stretchPct) > 6,
            harmonic:
              camA && camB
                ? sameKey || camA.slice(0, -1) === camB.slice(0, -1)
                : null,
            same_key: sameKey,
            camelot_a: camA,
            camelot_b: camB,
            vocal_clash_bars: 0,
            vocal_clash_spans: [],
            grid_review_a: trackA.key_bpm.bpm_review,
            grid_review_b: trackB.key_bpm.bpm_review,
            variable_tempo_a: false,
            variable_tempo_b: false,
            score: 88,
          },
          pre_roll_bars: preBars,
          post_drop_bars: postBars,
          bar_duration_sec: barA,
          drop_timeline_sec: dropTimelineSec,
          timeline_duration_sec: timelineDurationSec,
          auto_micro_offset_ms: autoMicro,
          nudge_ms: nudge,
          bar_offset_b: req.bar_offset_b,
          transition: req.transition,
          bass_owner: req.bass_owner,
          stretch_mode: req.stretch_mode,
        },
        state: { ...mockDoubleState },
      });
    },
    doubleSetControls: async (c) => {
      mockDoubleState = {
        ...mockDoubleState,
        transition: c.transition,
        bass_owner: c.bass_owner,
        solo: c.solo,
        nudge_ms: c.nudge_ms,
        bar_offset_b: c.bar_offset_b,
      };
      return clone(mockDoubleState);
    },
    doublePlay: async () => {
      mockDoubleState = { ...mockDoubleState, playing: true, ended: false };
      return clone(mockDoubleState);
    },
    doublePause: async () => {
      mockDoubleState = { ...mockDoubleState, playing: false };
      return clone(mockDoubleState);
    },
    doubleSeek: async (seconds) => {
      mockDoubleState = {
        ...mockDoubleState,
        position_sec: Math.max(0, seconds),
        ended: false,
      };
      return clone(mockDoubleState);
    },
    doubleStop: async () => {
      mockDoubleState = {
        ...mockDoubleState,
        active: false,
        playing: false,
        position_sec: 0,
      };
      return clone(mockDoubleState);
    },
    doubleState: async () => clone(mockDoubleState),
    analyzeTrackBeats: async () => ({
      bpm: 128,
      beats: Array.from({ length: 64 }, (_, i) => i * (60 / 128)),
      downbeats: Array.from({ length: 16 }, (_, i) => i * 4 * (60 / 128)),
      phrase_boundaries: [0, 15, 30, 45],
      sections: [
        { start_sec: 0, end_sec: 15, kind: "intro", energy: 0.25 },
        { start_sec: 15, end_sec: 30, kind: "buildup", energy: 0.6 },
        { start_sec: 30, end_sec: 45, kind: "drop", energy: 0.95 },
        { start_sec: 45, end_sec: 210, kind: "breakdown", energy: 0.45 },
      ],
      duration_sec: 210,
      model_used: "beat_this_small",
      grid_review: null,
    }),
    importPaths: async () => ({
      added: 0,
      updated: 0,
      unchanged: 0,
      missing: 0,
      deferred: 0,
      cancelled: false,
      failed: [],
      unavailable_roots: [],
      import: {
        checked: 0,
        with_findings: 0,
        with_problems: 0,
        failed: [],
        elapsed_ms: 0,
      },
      elapsed_ms: 5,
    }),
    checkPaths: async (
      paths,
      onProgress?: (progress: CheckProgress) => void,
    ): Promise<CheckReport> => {
      if (checkRunning) fail("busy", "a quality check is already running");
      checkRunning = true;
      checkCancel = false;
      checkItems = [];
      try {
        const failures: CheckFailure[] = [];
        const verdicts: QualityVerdict[] = [];
        const rand = seeded(paths.length * 31 + 7);
        onProgress?.({
          phase: "discovering",
          done: 0,
          total: paths.length,
          current: paths[0] ?? null,
          item: null,
        });
        let nextId = 1;
        for (const [index, path] of paths.entries()) {
          if (checkCancel) break;
          await sleep(4);
          const lower = path.toLowerCase();
          if (lower.endsWith(".rar")) {
            failures.push({
              path,
              reason:
                "Extract RAR archives first; Overtone checks audio files, folders, ZIP, and 7z archives.",
            });
            continue;
          }
          const archive = lower.endsWith(".zip") || lower.endsWith(".7z");
          const base = path.split("/").filter(Boolean).at(-1) ?? path;
          const archiveEntry = archive ? "Track 01.flac" : null;
          const displayPath = archiveEntry ? `${base} › ${archiveEntry}` : base;
          const ext = (archiveEntry ?? base).split(".").pop()?.toLowerCase();
          const format: AudioFormat =
            ext === "mp3" ||
            ext === "wav" ||
            ext === "aiff" ||
            ext === "flac" ||
            ext === "alac" ||
            ext === "aac" ||
            ext === "opus"
              ? ext
              : ext === "ogg"
                ? "vorbis"
                : "flac";
          const roll = rand();
          const verdict: QualityVerdict =
            roll < 0.2 ? "suspect" : roll < 0.35 ? "warning" : "pass";
          const cutoff =
            verdict === "suspect"
              ? 16_000
              : verdict === "warning"
                ? 19_000
                : 21_950;
          const item: CheckedFile = {
            id: nextId++,
            display_path: displayPath,
            source_path: path,
            archive_entry: archiveEntry,
            format,
            duration_ms: 210_000,
            sample_rate_hz: 44_100,
            channels: 2,
            bits_per_sample: format === "mp3" ? null : 16,
            bitrate_kbps: format === "mp3" ? 320 : null,
            file_size: format === "mp3" ? 8_400_000 : 32_000_000,
            report: report(verdict, cutoff, rand),
            decoded_with_ffmpeg: false,
          };
          checkItems.push(item);
          verdicts.push(verdict);
          onProgress?.({
            phase: "analyzing",
            done: index + 1,
            total: paths.length,
            current: item.display_path,
            item: clone(item),
          });
        }
        const analyzed = checkItems.length;
        const skipped = Math.max(0, paths.length - analyzed - failures.length);
        return clone({
          items: checkItems,
          failures,
          verdicts: countVerdicts(verdicts),
          analyzed,
          skipped,
          cancelled: checkCancel && skipped > 0,
          analyzer_version: ANALYZER_VERSION,
          elapsed_ms: analyzed * 4,
          decoded_with_ffmpeg: 0,
          ffmpeg_available: true,
        });
      } finally {
        checkRunning = false;
      }
    },
    cancelCheck: async () => {
      checkCancel = true;
    },
    clearCheck: async () => {
      checkItems = [];
      checkCancel = false;
    },
    checkRenderSpectrogram: async (itemId, log): Promise<SpectrogramImage> => {
      const item = findCheckItem(itemId);
      const axis = log ? "log" : "lin";
      return clone({
        path: `mock://spectrogram/check-${item.id}-${axis}?cutoff=${Math.round(item.report.cutoff_hz ?? 22_050)}`,
        report: item.report,
        log_frequency: log,
      });
    },
    checkForensics: async (itemId): Promise<TrackForensics> => {
      const item = findCheckItem(itemId);
      return clone(
        buildForensics(
          item.sample_rate_hz ?? 44_100,
          item.duration_ms,
          item.format,
          item.bitrate_kbps,
          item.report,
        ),
      );
    },
    checkWaveform: async (itemId) => {
      const item = findCheckItem(itemId);
      return clone(waveformFor(item.id + 10_000));
    },
    checkPlay: async (itemId, autoplay) => {
      const item = findCheckItem(itemId);
      mockPlayer = {
        ...mockPlayer,
        playing: autoplay,
        position_sec: 0,
        duration_sec: (item.duration_ms ?? 210_000) / 1000,
        ended: false,
        error: null,
      };
      return { ...mockPlayer };
    },
    checkRevealFile: async (itemId) => {
      findCheckItem(itemId);
    },
    companionStartServer: async () => {
      companion.running = true;
      return clone(companionServer());
    },
    companionStopServer: async () => {
      companion.running = false;
      return clone(companionServer());
    },
    companionServerStatus: async () => clone(companionServer()),
    companionCreatePairing: async () => {
      companion.running = true;
      return {
        protocol_version: 1,
        host_id: companion.host.host_id,
        host_name: companion.host.name,
        urls: companionServer().urls,
        code: "123456",
        expires_at: Date.now() + 300_000,
      };
    },
    companionRevokeDevice: async () => true,
    companionStatus: async () =>
      clone({
        hosts: companion.paired
          ? [
              {
                host: companion.host,
                pending_ops: 2,
                cache_bytes: 734_003_200,
                pinned_vibes: companion.pins,
                rejected_ops: companion.rejected,
              },
            ]
          : [],
      }),
    companionPair: async (baseUrls) => {
      companion.paired = true;
      companion.host.base_url = baseUrls[0];
      return clone(companionSync(state.tracks.length, state.vibes.length));
    },
    companionSync: async () => {
      companion.host.last_synced_at = Date.now();
      return clone(companionSync(state.tracks.length, state.vibes.length));
    },
    mirrorStatus: async () => clone(mirrorStatus()),
    mirrorPair: async (_baseUrls, _code, _deviceName, root) => {
      mirror.paired = true;
      companion.running = false;
      mirror.root = root;
      return clone(mirrorStatus()[0]);
    },
    mirrorSetScope: async (_hostId, root, allTracks, vibeSlugs) => {
      mirror.root = root;
      mirror.all = allTracks;
      mirror.vibes = [...vibeSlugs];
      return clone(mirrorStatus()[0]);
    },
    mirrorPreview: async (): Promise<MirrorPreview> =>
      clone({
        plan: {
          link: [[1, 11, "h"]],
          moved: [[2, 14, "h3"]],
          download: [
            {
              remote_track_id: 12,
              file_name: "New tune.flac",
              file_size: 38_000_000,
              audio_hash: "h2",
            },
          ],
          superseded: [],
          replaced: [],
          gone: [],
          back: [],
          unmatched: [
            {
              remote_track_id: 13,
              file_name: "Twice on this Mac.flac",
              reason:
                "Several tracks on this Mac have this audio, so none was picked. Remove the duplicates, then mirror again.",
            },
          ],
          already: 18,
          missing_vibes: mirror.vibes.filter(
            (slug) => !["dubs", "rollers"].includes(slug),
          ),
        },
        download_bytes: 38_000_000,
        free_bytes: 120_000_000_000,
        fits: true,
        server_vibes: [
          { slug: "dubs", path: "Dubs" },
          { slug: "rollers", path: "Rollers" },
        ],
      }),
    mirrorRun: async (): Promise<ServerMirrorReport> =>
      clone({
        linked: 1,
        moved: 1,
        downloaded: 1,
        superseded: 0,
        gone: 0,
        failed: [],
        out_of_space: false,
        cancelled: false,
        stopped: null,
        missing_vibes: mirror.vibes.filter(
          (slug) => !["dubs", "rollers"].includes(slug),
        ),
        bytes_downloaded: 38_000_000,
        edits_sent: 3,
        edits_rejected: 0,
      }),
    mirrorCancel: async () => undefined,
    mirrorUnlink: async () => {
      mirror.paired = false;
    },
    mirrorReconnect: async (_hostId, baseUrls) => {
      companion.host.base_url = baseUrls[0];
      return clone(mirrorStatus()[0]);
    },
    companionDismissRejectedOp: async (id) => {
      companion.rejected = companion.rejected.filter((op) => op.id !== id);
      return true;
    },
    companionSetSheets: async () =>
      companion.paired ? [mockSetSheets(companion.host.name)] : [],
    companionUnpair: async () => {
      companion.paired = false;
      return true;
    },
    companionSetAddress: async (_hostId, baseUrl) => {
      companion.host.base_url = baseUrl;
      return clone(companion.host);
    },
    companionPrepareTrack: async () => undefined,
    companionSetPrefs: async (_hostId, audioQuality, cacheLimitMb) => {
      companion.host.audio_quality = audioQuality;
      companion.host.cache_limit_mb = cacheLimitMb;
      return clone(companion.host);
    },
    companionPinVibe: async (_hostId, vibeSlug, pinned) => {
      companion.pins = companion.pins.filter((p) => p !== vibeSlug);
      if (pinned) companion.pins.push(vibeSlug);
      return [...companion.pins];
    },
    companionDownloadPinned: async () => ({
      downloaded: 3,
      failed: 1,
      cache_bytes: 734_003_200,
      error: "track 12 not found",
      maps_fetched: 2,
    }),
    companionChangedMusicMaps: async () => [],
    androidUpdateCheck: async () => ({
      current_version_code: 1000,
      current_commit_sha: "abcdef1234567",
      latest: {
        version_code: 10042,
        commit_sha: "9876543210fed",
        built_at: new Date().toISOString(),
        apk_url:
          "https://github.com/JacksonFergusonDev/overtone/releases/download/android-10042/overtone-aarch64-10042.apk",
        apk_sha256: "a".repeat(64),
        apk_size: 42_000_000,
      },
      update_available: true,
    }),
    androidUpdateDownload: async () => ({
      path: "/data/user/0/com.jacksonferguson.overtone/cache/updates/overtone-aarch64.apk",
      manifest: {
        version_code: 10042,
        commit_sha: "9876543210fed",
        built_at: new Date().toISOString(),
        apk_url:
          "https://github.com/JacksonFergusonDev/overtone/releases/download/android-10042/overtone-aarch64-10042.apk",
        apk_sha256: "a".repeat(64),
        apk_size: 42_000_000,
      },
    }),
  } satisfies Backend;

  return mock;
}

export function installMockBackend(): void {
  installMockAssetResolvers();
  setBackend(createMockBackend());
  // Window metadata and plugin IPC, so native dialogs and Finder drops work.
  mockWindows("main");
  mockIPC((cmd) => {
    if (cmd === "plugin:dialog|open") return "/Volumes/USB/Set";
    if (cmd === "plugin:dialog|save") {
      return "/Volumes/USB/Overtone Library.overtone-backup";
    }
    if (cmd === "menu_state") return null;
    return null;
  });
}
