import type {
  Conversion,
  ConvertProgress,
  ConvertReport,
  ErrorCode,
  ExportProgress,
  ExportReport,
  ExportSettings,
  FieldSource,
  FieldValue,
  ImportCheck,
  IntegrityCheck,
  IntegrityProgress,
  IntegrityRunReport,
  LookupProgress,
  LookupReport,
  LookupSettings,
  LoudnessReport,
  MetadataField,
  MirrorReport,
  MetadataSuggestion,
  PlannedTrack,
  Player,
  PlayerExportPlan,
  PlayerProfile,
  Provider,
  RepairReport,
  TagWritePlan,
  TagWriteProgress,
  Track,
  TrackDetails,
  TrackId,
  UsbPlan,
  UsbProfile,
  UsbReport,
  UsbSelection,
} from "../api";
import type { Backend } from "../lib/backend";
import type { Vibe } from "../lib/types";

/**
 * The mock backend's metadata, lookup, integrity, export, and conversion
 * commands. Split from `mockBackend.ts`, which wires these in.
 */

export const METADATA_FIELDS: MetadataField[] = [
  "title",
  "artist",
  "album",
  "album_artist",
  "remixer",
  "label",
  "genre",
  "year",
  "bpm",
  "key",
  "comment",
  "grouping",
  "catalog_number",
  "isrc",
  "release_date",
  "track_number",
  "disc_number",
  "store_genre",
];

/** Fields the real backend can write into files. */
const WRITABLE: MetadataField[] = [
  "title",
  "artist",
  "album",
  "album_artist",
  "remixer",
  "label",
  "genre",
  "year",
  "bpm",
  "key",
  "grouping",
];

function setFileValue(
  track: Track,
  field: MetadataField,
  value: string | null,
) {
  const t = track.tags;
  switch (field) {
    case "year":
      t.year = value === null ? null : Number.parseInt(value, 10);
      break;
    case "bpm":
      t.bpm = value === null ? null : Number.parseFloat(value);
      break;
    case "title":
    case "artist":
    case "album":
    case "album_artist":
    case "remixer":
    case "label":
    case "genre":
    case "key":
    case "grouping":
      t[field] = value;
      break;
    default:
      break;
  }
}

interface Override {
  value: string | null;
  source: FieldSource;
  provider: string | null;
  set_at: number;
}

export interface MockJobs {
  running: () => boolean;
  start: () => void;
  stop: () => void;
  cancelled: () => boolean;
}

export interface MockContext {
  tracks: () => Track[];
  vibes: () => Vibe[];
  find: (id: TrackId) => Track;
  fail: (code: ErrorCode, message: string) => never;
  sleep: (ms: number) => Promise<void>;
  jobs: MockJobs;
  now: () => number;
}

export type MetadataMockCommands = Pick<
  Backend,
  | "trackDetails"
  | "importProblemTracks"
  | "syncPreflight"
  | "showInfoFrameCaution"
  | "setShowInfoFrameCaution"
  | "planRepair"
  | "damagedTracks"
  | "planTagWrites"
  | "setTrackField"
  | "resetTrackField"
  | "listSuggestions"
  | "acceptSuggestion"
  | "rejectSuggestion"
  | "lookupSettings"
  | "setLookupSettings"
  | "planConversion"
  | "discardConversion"
  | "writeTags"
  | "restoreOriginalTags"
  | "lookupTracks"
  | "checkIntegrity"
  | "usbProfiles"
  | "saveUsbProfile"
  | "deleteUsbProfile"
  | "previewUsbExport"
  | "runUsbExport"
  | "playerProfiles"
  | "planPlayerExport"
  | "exportForPlayers"
  | "exportTracks"
  | "repairTracks"
  | "convertTracks"
>;

/** A copy of the Rust profiles for the browser mock (see `players.rs`). */
const PLAYER_PROFILES: PlayerProfile[] = (
  [
    ["cdj-3000", "CDJ-3000", true, true, true],
    ["cdj-2000nxs2", "CDJ-2000NXS2", true, true, true],
    ["cdj-2000nxs", "CDJ-2000NXS", false, false, true],
    ["cdj-2000", "CDJ-2000", false, false, true],
    ["cdj-900nxs", "CDJ-900NXS", false, false, true],
    ["xdj-1000mk2", "XDJ-1000MK2", true, false, true],
    ["xdj-rx", "XDJ-RX", false, false, false],
  ] as const
).map(([id, name, flac_alac, hi_res, hfs_plus]) => ({
  player: id,
  id,
  name,
  flac_alac,
  hi_res,
  hfs_plus,
  manual: "https://www.manualslib.com/",
}));

/** A simplified player check: enough to drive the USB card in the mock. */
function mockPlayerPlan(
  tracks: Track[],
  players: Player[],
  folder: string,
): PlayerExportPlan {
  const chosen = PLAYER_PROFILES.filter((p) => players.includes(p.player));
  const flac = chosen.every((p) => p.flac_alac);
  const hiRes = chosen.every((p) => p.hi_res);
  const planned: PlannedTrack[] = tracks.map((t) => {
    const reasons: string[] = [];
    const format = t.properties.format;
    const rate = t.properties.sample_rate_hz ?? 44_100;
    if ((format === "flac" || format === "alac") && !flac)
      reasons.push(`These players don't read ${format.toUpperCase()}.`);
    if (rate > 48_000 && !hiRes)
      reasons.push(`${rate / 1000} kHz: these players read 44.1 or 48 kHz.`);
    return {
      track_id: t.id,
      path: t.path,
      action: reasons.length
        ? {
            kind: "convert",
            settings: {
              format: "aiff",
              bitrate_kbps: null,
              sample_rate_hz: rate % 48_000 === 0 ? 48_000 : 44_100,
              bit_depth: (t.properties.bit_depth ?? 16) > 16 ? 24 : 16,
            },
          }
        : { kind: "copy" },
      reasons,
      warnings: [],
      estimated_bytes: t.file_size,
    };
  });
  const external = folder.startsWith("/Volumes/");
  return {
    players,
    folder,
    volume: {
      mount_point: external ? "/Volumes/USB" : "/",
      file_system: external ? "fat" : "apfs",
      available_bytes: 16e9,
      external,
      depth: 1,
      existing_files: 0,
    },
    problems: players.length ? [] : ["Choose at least one player."],
    notes: external
      ? []
      : ["This folder is on your Mac's own disk. Copy it to a FAT32 stick."],
    tracks: planned,
    copy_count: planned.filter((t) => t.action.kind === "copy").length,
    convert_count: planned.filter((t) => t.action.kind === "convert").length,
    skip_count: 0,
    estimated_bytes: planned.reduce((sum, t) => sum + t.estimated_bytes, 0),
  };
}

function fileValue(track: Track, field: MetadataField): string | null {
  const t = track.tags;
  switch (field) {
    case "title":
      return t.title;
    case "artist":
      return t.artist;
    case "album":
      return t.album;
    case "album_artist":
      return t.album_artist;
    case "remixer":
      return t.remixer;
    case "label":
      return t.label;
    case "genre":
      return t.genre;
    case "year":
      return t.year === null ? null : String(t.year);
    case "bpm":
      return t.bpm === null ? null : String(Number(t.bpm.toFixed(2)));
    case "key":
      return t.key;
    case "comment":
      return t.comment;
    case "grouping":
      return t.grouping;
    default:
      return null;
  }
}

export function createMetadataMock(ctx: MockContext): MetadataMockCommands {
  const clone = <T>(value: T): T => structuredClone(value);
  const usbProfiles = new Map<string, UsbProfile>();
  const usbCopies = new Map<string, string>();
  const previewUsb = (
    profile: UsbProfile,
    selection: UsbSelection,
  ): UsbPlan => {
    const root = ctx.vibes().find((vibe) => vibe.id === selection.vibe_id);
    const selected = ctx
      .vibes()
      .filter(
        (vibe) =>
          root &&
          (vibe.id === root.id ||
            (profile.recursive && vibe.path.startsWith(`${root.path}/`))),
      );
    const tracks = ctx
      .tracks()
      .filter(
        (track) =>
          selection.track_ids.includes(track.id) ||
          selected.some((vibe) => track.vibes.includes(vibe.id)),
      );
    const compatibility = mockPlayerPlan(
      tracks,
      profile.players,
      profile.folder,
    );
    const entries = compatibility.tracks.flatMap(
      (entry): UsbPlan["entries"] => {
        const track = ctx.find(entry.track_id);
        if (track.missing_since !== null) {
          return [
            {
              track_id: track.id,
              source: track.path,
              path: null,
              action: "missing",
              message: "The source file is missing.",
            },
          ];
        }
        const sourceName = track.path.split("/").pop() ?? "track";
        const name =
          entry.action.kind === "convert"
            ? sourceName.replace(/\.[^.]+$/, ".aiff")
            : sourceName;
        const folders =
          profile.layout === "vibe_folders" && root
            ? selected
                .filter((vibe) => track.vibes.includes(vibe.id))
                .map((vibe) => vibe.path.slice(root.path.lastIndexOf("/") + 1))
            : [""];
        return (folders.length ? folders : [""]).map((folder) => {
          const path = folder ? `${folder}/${name}` : name;
          const previous = usbCopies.get(`${profile.folder}/${path}`);
          return {
            track_id: track.id,
            source: track.path,
            path,
            action:
              previous === undefined
                ? "add"
                : previous === (track.tags.title ?? "")
                  ? "unchanged"
                  : "update",
            message: entry.reasons.join(" "),
          };
        });
      },
    );
    const playlistPath = `${root?.path.split("/").pop() ?? profile.name}.m3u8`;
    const playlist: UsbPlan["playlist"] = profile.playlist
      ? {
          track_id: null,
          source: root?.path ?? profile.name,
          path: playlistPath,
          action: usbCopies.has(`${profile.folder}/${playlistPath}`)
            ? "unchanged"
            : "add",
          message: "",
        }
      : null;
    const pdbKey = `${profile.folder}/PIONEER/rekordbox/export.pdb`;
    const playableCount = entries.filter(
      (entry) =>
        entry.action === "add" ||
        entry.action === "update" ||
        entry.action === "unchanged",
    ).length;
    const device_library: UsbPlan["device_library"] = profile.device_library
      ? {
          track_id: null,
          source: "Rekordbox Device Library",
          path: "PIONEER/rekordbox/export.pdb",
          action: usbCopies.has(pdbKey) ? "unchanged" : "add",
          message: `Rekordbox Device Library for ${playableCount} tracks (${playableCount * 2} analysis files to write).`,
        }
      : null;
    const anlz_count =
      profile.device_library && device_library?.action !== "unchanged"
        ? playableCount * 2
        : 0;
    const writes = entries.filter(
      (entry) => entry.action === "add" || entry.action === "update",
    );
    return {
      folder: profile.folder,
      volume: compatibility.volume,
      entries,
      playlist,
      device_library,
      anlz_count,
      problems: compatibility.problems,
      notes: compatibility.notes,
      retained: 0,
      estimated_bytes:
        writes.length * 8_000_000 +
        (profile.device_library ? playableCount * 120_000 + 100_000 : 0),
      estimated_seconds: writes.length * 2,
      token: JSON.stringify([
        profile,
        selection,
        entries,
        playlist,
        device_library,
      ]),
    };
  };
  const overrides = new Map<number, Map<MetadataField, Override>>();
  const suggestions: MetadataSuggestion[] = [];
  const integrity = new Map<number, IntegrityCheck>();
  const conversions = new Map<number, Conversion>();
  const looked = new Set<number>();
  const settings = {
    acoustid: false,
    discogs: false,
    contact: null as string | null,
  };
  /** A few deterministic import findings, so the UI has something to show. */
  const importCheck = (track: Track): ImportCheck => {
    const findings: ImportCheck["findings"] = [];
    const ext = track.path.split(".").pop() ?? "";
    if (track.id % 29 === 0 && ext === "mp3") {
      findings.push({
        issue: "wrong_extension",
        detail:
          "the contents are MP4 (AAC or ALAC), not what .mp3 promises; the file should end in .m4a",
        repairable: true,
      });
    } else if (track.id % 31 === 0) {
      findings.push({
        issue: "truncated",
        detail: "the header says 6:12, but the frames stop at 4:48",
        repairable: false,
      });
    }
    if (track.id % 9 === 0 && ext === "mp3") {
      findings.push({
        issue: "ape_tag",
        detail: "a 0.0 MB APE tag at the end of the file",
        repairable: true,
      });
    }
    if (showInfoFrame && track.id % 4 === 0 && ext === "mp3") {
      findings.push({
        issue: "ambiguous_first_frame",
        detail:
          "the first frame is an Info frame written by Lavf, which Traktor plays as audio and Rekordbox skips, so cues may sit 26 ms apart between them; DJ apps still import the file",
        repairable: false,
      });
    }
    return {
      track_id: track.id,
      findings: repaired.has(track.id) ? [] : findings,
      file_modified_at: track.modified_at,
      checker_version: 1,
      checked_at: 0,
    };
  };
  const repaired = new Set<number>();
  let showInfoFrame = false;
  const PROBLEMS = new Set(["wrong_extension", "truncated"]);
  const planRepair = (ids: TrackId[] | null): RepairReport => {
    const report: RepairReport = {
      planned: [],
      repaired: [],
      skipped: [],
      failures: [],
      written: false,
    };
    const tracks = ids ? ids.map((id) => ctx.find(id)) : ctx.tracks();
    for (const track of tracks) {
      const check = importCheck(track);
      const fixes = check.findings.filter((f) => f.repairable);
      if (fixes.length === 0) {
        if (ids)
          report.skipped.push({
            track_id: track.id,
            reason: "nothing repairable was found",
          });
        continue;
      }
      const wrong = fixes.some((f) => f.issue === "wrong_extension");
      report.planned.push({
        track_id: track.id,
        source: track.path,
        output: wrong
          ? track.path.replace(/\.[^.]+$/, ".m4a")
          : track.path.replace(/(\.[^.]+)$/, " (repaired)$1"),
        fixes: fixes.map((f) => f.issue),
        dropped: fixes.some((f) => f.issue === "ape_tag") ? ["APE tag"] : [],
      });
    }
    return report;
  };
  let nextSuggestion = 1;
  let nextConversion = 1;

  const fieldValue = (track: Track, field: MetadataField): FieldValue => {
    const found = overrides.get(track.id)?.get(field);
    if (found) {
      return {
        field,
        value: found.value,
        source: found.source,
        provider: found.provider,
        provider_ref: null,
        set_at: found.set_at,
        file_value: fileValue(track, field),
      };
    }
    return {
      field,
      value: fileValue(track, field),
      source: "file",
      provider: null,
      provider_ref: null,
      set_at: null,
      file_value: null,
    };
  };

  const originals = new Map<number, Map<MetadataField, string | null>>();

  const tagPlan = (track: Track): TagWritePlan | null => {
    const changes = WRITABLE.flatMap((field) => {
      const found = overrides.get(track.id)?.get(field);
      const before = fileValue(track, field);
      if (!found || found.value === before) return [];
      // As Overtone rounds a decimal BPM into an M4A's `tmpo`.
      const tempo = Number(found.value);
      const note =
        field === "bpm" &&
        track.path.endsWith(".m4a") &&
        !Number.isInteger(tempo)
          ? `tmpo, the whole-number BPM item, gets ${Math.round(tempo)}; the exact value goes in the BPM item`
          : null;
      return [{ field, before, after: found.value, note }];
    });
    return changes.length
      ? { track_id: track.id, path: track.path, changes }
      : null;
  };

  const tagPlans = (ids: TrackId[] | null): TagWritePlan[] =>
    (ids ?? [...overrides.keys()])
      .map((id) => ctx.find(id))
      .filter((t) => t.missing_since === null)
      .map(tagPlan)
      .filter((p): p is TagWritePlan => p !== null);

  const suggest = (
    track: Track,
    field: MetadataField,
    value: string,
    provider: string,
  ) => {
    const current = fieldValue(track, field);
    if (current.value === value) return 0;
    if (
      suggestions.some(
        (s) =>
          s.track_id === track.id &&
          s.field === field &&
          s.provider === provider &&
          s.value === value,
      )
    )
      return 0;
    suggestions.push({
      id: nextSuggestion++,
      track_id: track.id,
      field,
      value,
      provider,
      provider_ref: `${provider}/${track.id}`,
      confidence: 0.92,
      fetched_at: ctx.now(),
      status: "pending",
      decided_at: null,
      current,
    });
    return 1;
  };

  // A few tracks start with suggestions so the inspector has some to show.
  for (const track of ctx.tracks()) {
    if (track.id % 9 === 0) {
      suggest(track, "label", "Hospital Records", "musicbrainz");
      suggest(track, "catalog_number", `NHS${track.id}`, "discogs");
      suggest(track, "store_genre", "Drum & Bass, Liquid Funk", "discogs");
    }
  }

  const loudness = (track: Track): LoudnessReport | null => {
    if (!track.quality || track.quality.verdict === "unchecked") return null;
    const r = (track.id * 7919) % 100;
    return {
      integrated_lufs: -6 - (r % 9) - (r % 10) / 10,
      loudness_range_lu: 3 + (r % 5),
      true_peak_dbtp: 1.2 - (r % 20) / 10,
      sample_peak_dbfs: -(r % 10) / 10,
      clipped_runs: r % 3 === 0 ? r : 0,
      leading_silence_ms: r % 11 === 0 ? 1500 : 20,
    };
  };

  const pending = (trackId: number) =>
    suggestions
      .map((s) => ({
        ...s,
        current: fieldValue(ctx.find(s.track_id), s.field),
      }))
      .filter(
        (s) =>
          s.status === "pending" && (trackId < 0 || s.track_id === trackId),
      );

  const lookupSettings = (): LookupSettings => {
    const providers: Provider[] = [];
    if (settings.acoustid) providers.push("acoustid");
    providers.push("musicbrainz");
    if (settings.discogs) providers.push("discogs");
    return {
      acoustid_key_set: settings.acoustid,
      discogs_token_set: settings.discogs,
      contact: settings.contact,
      providers,
    };
  };

  const convertible = (track: Track) =>
    track.missing_since === null &&
    (track.properties.format === "wav" || track.properties.format === "aiff");

  const planConversion = (ids: TrackId[] | null): ConvertReport => {
    const chosen = (
      ids ??
      ctx
        .tracks()
        .filter(convertible)
        .map((t) => t.id)
    ).map(ctx.find);
    const report: ConvertReport = {
      planned: [],
      converted: [],
      skipped: [],
      failures: [],
      written: false,
      cancelled: false,
    };
    for (const track of chosen) {
      if (!convertible(track)) {
        report.skipped.push({
          track_id: track.id,
          reason: "only WAV and AIFF files are converted to FLAC",
        });
      } else if (conversions.has(track.id)) {
        report.skipped.push({
          track_id: track.id,
          reason: "already converted; waiting for relocation",
        });
      } else {
        report.planned.push({
          track_id: track.id,
          source: track.path,
          output: track.path.replace(/\.[^.]+$/, ".flac"),
          serato: ["Serato Markers2", "Serato BeatGrid", "Serato Overview"],
          dropped: track.id % 3 === 0 ? ["RVAD"] : [],
        });
      }
    }
    return report;
  };

  const job = async <T>(work: () => Promise<T>): Promise<T> => {
    if (ctx.jobs.running())
      ctx.fail("busy", "another background job is running");
    ctx.jobs.start();
    try {
      return clone(await work());
    } finally {
      ctx.jobs.stop();
    }
  };

  return {
    trackDetails: async (trackId): Promise<TrackDetails> => {
      const track = ctx.find(trackId);
      return clone({
        track_id: track.id,
        fields: METADATA_FIELDS.map((f) => fieldValue(track, f)),
        suggestions: pending(track.id),
        loudness: loudness(track),
        integrity: integrity.get(track.id) ?? null,
        import_check: importCheck(track),
        conversion: conversions.get(track.id) ?? null,
        unwritten: tagPlan(track)?.changes.map((c) => c.field) ?? [],
        restorable: originals.has(track.id),
      });
    },
    importProblemTracks: async () =>
      clone(
        ctx
          .tracks()
          .filter((t) =>
            importCheck(t).findings.some((f) => PROBLEMS.has(f.issue)),
          )
          .map((t) => t.id),
      ),
    syncPreflight: async () =>
      clone(
        ctx
          .tracks()
          .filter((t) => t.vibes.length > 0)
          .map(importCheck)
          .filter((c) => c.findings.length > 0),
      ),
    showInfoFrameCaution: async () => showInfoFrame,
    setShowInfoFrameCaution: async (show) => {
      showInfoFrame = Boolean(show);
      return showInfoFrame;
    },
    planRepair: async (trackIds) => clone(planRepair(trackIds)),
    damagedTracks: async () =>
      clone(
        [...integrity.values()]
          .filter((check) => !check.clean && !check.edge_only)
          .map((check) => check.track_id),
      ),
    planTagWrites: async (trackIds) => clone(tagPlans(trackIds)),
    setTrackField: async (trackId, field, value) => {
      const track = ctx.find(trackId);
      if (field === "comment")
        ctx.fail(
          "field_not_allowed",
          "comment changes only through vibe mirroring",
        );
      const raw = typeof value === "string" ? value.trim() : "";
      const map = overrides.get(track.id) ?? new Map<MetadataField, Override>();
      map.set(field, {
        value: raw === "" ? null : raw,
        source: "user",
        provider: null,
        set_at: ctx.now(),
      });
      overrides.set(track.id, map);
      return clone(fieldValue(track, field));
    },
    resetTrackField: async (trackId, field) => {
      const track = ctx.find(trackId);
      overrides.get(track.id)?.delete(field);
      return clone(fieldValue(track, field));
    },
    listSuggestions: async () => clone(pending(-1)),
    acceptSuggestion: async (suggestionId, replace) => {
      const s =
        suggestions.find((x) => x.id === suggestionId) ??
        ctx.fail("not_found", `no suggestion ${String(suggestionId)}`);
      if (s.status !== "pending")
        ctx.fail(
          "already_decided",
          `suggestion ${s.id} was already ${s.status}`,
        );
      const track = ctx.find(s.track_id);
      const current = fieldValue(track, s.field);
      if (current.value && current.value !== s.value && !replace)
        ctx.fail(
          "would_replace",
          `accepting would replace the current ${s.field} "${current.value}"; choose to replace it explicitly`,
        );
      const map = overrides.get(track.id) ?? new Map<MetadataField, Override>();
      map.set(s.field, {
        value: s.value,
        source: "lookup",
        provider: s.provider,
        set_at: ctx.now(),
      });
      overrides.set(track.id, map);
      for (const other of suggestions) {
        if (
          other.track_id === s.track_id &&
          other.field === s.field &&
          other.status === "pending"
        )
          other.status = "rejected";
      }
      s.status = "accepted";
      return clone(fieldValue(track, s.field));
    },
    rejectSuggestion: async (suggestionId) => {
      const s =
        suggestions.find((x) => x.id === suggestionId) ??
        ctx.fail("not_found", `no suggestion ${String(suggestionId)}`);
      s.status = "rejected";
      return null;
    },
    lookupSettings: async () => clone(lookupSettings()),
    setLookupSettings: async (acoustidKey, discogsToken, contact) => {
      if (typeof acoustidKey === "string")
        settings.acoustid = acoustidKey.trim() !== "";
      if (typeof discogsToken === "string")
        settings.discogs = discogsToken.trim() !== "";
      if (typeof contact === "string")
        settings.contact = contact.trim() === "" ? null : contact.trim();
      return clone(lookupSettings());
    },
    planConversion: async (trackIds) => clone(planConversion(trackIds)),
    discardConversion: async (trackId) =>
      conversions.delete(ctx.find(trackId).id),
    writeTags: (trackIds, onProgress?: (progress: TagWriteProgress) => void) =>
      job(async (): Promise<MirrorReport> => {
        const plans = tagPlans(trackIds);
        const report: MirrorReport = { written: [], unchanged: [], failed: [] };
        for (const [index, plan] of plans.entries()) {
          if (ctx.jobs.cancelled()) break;
          await ctx.sleep(5);
          const track = ctx.find(plan.track_id);
          const saved = originals.get(track.id) ?? new Map();
          for (const change of plan.changes) {
            if (!saved.has(change.field))
              saved.set(change.field, change.before);
            setFileValue(track, change.field, change.after);
          }
          originals.set(track.id, saved);
          report.written.push(track.id);
          onProgress?.({
            done: index + 1,
            total: plans.length,
            track_id: track.id,
          });
        }
        return report;
      }),
    restoreOriginalTags: (trackIds) =>
      job(async (): Promise<MirrorReport> => {
        const ids = trackIds ?? [...originals.keys()];
        const report: MirrorReport = { written: [], unchanged: [], failed: [] };
        for (const id of ids) {
          const saved = originals.get(id);
          if (!saved) {
            report.unchanged.push(id);
            continue;
          }
          const track = ctx.find(id);
          for (const [field, value] of saved) setFileValue(track, field, value);
          originals.delete(id);
          report.written.push(id);
        }
        return report;
      }),
    lookupTracks: (trackIds, onProgress?: (progress: LookupProgress) => void) =>
      job(async (): Promise<LookupReport> => {
        const ids =
          trackIds ??
          ctx
            .tracks()
            .filter((t) => !looked.has(t.id))
            .map((t) => t.id);
        const report: LookupReport = {
          looked_up: 0,
          matched: 0,
          suggestions_added: 0,
          providers: lookupSettings().providers,
          disabled: [],
          failures: [],
          cancelled: false,
        };
        for (const id of ids) {
          if (ctx.jobs.cancelled()) {
            report.cancelled = true;
            break;
          }
          await ctx.sleep(4);
          const track = ctx.find(id);
          looked.add(id);
          report.looked_up += 1;
          if (id % 2 === 0) {
            report.matched += 1;
            report.suggestions_added +=
              suggest(track, "release_date", "2021-06-04", "musicbrainz") +
              suggest(track, "label", "Critical Music", "musicbrainz");
          }
          onProgress?.({
            done: report.looked_up,
            total: ids.length,
            track_id: id,
            suggestions: 0,
          });
        }
        return report;
      }),
    checkIntegrity: (
      trackIds,
      onProgress?: (progress: IntegrityProgress) => void,
    ) =>
      job(async (): Promise<IntegrityRunReport> => {
        const ids =
          trackIds ??
          ctx
            .tracks()
            .filter((t) => t.missing_since === null && !integrity.has(t.id))
            .map((t) => t.id);
        const report: IntegrityRunReport = {
          checked: 0,
          skipped: 0,
          cancelled: false,
          damaged: [],
          edge_only: 0,
          unsupported: 0,
          ffmpeg_version: "9.1-mock",
          elapsed_ms: ids.length * 5,
        };
        for (const id of ids) {
          if (ctx.jobs.cancelled()) {
            report.cancelled = true;
            break;
          }
          await ctx.sleep(2);
          const damaged = id % 25 === 0;
          const edge = !damaged && id % 13 === 0;
          integrity.set(id, {
            track_id: id,
            clean: !damaged && !edge,
            edge_only: edge,
            errors: damaged || edge ? ["[mp3float] Header missing"] : [],
            error_count: damaged ? 42 : edge ? 4 : 0,
            file_modified_at: 0,
            ffmpeg_version: "9.1-mock",
            checked_at: ctx.now(),
          });
          report.checked += 1;
          if (damaged) report.damaged.push(id);
          if (edge) report.edge_only += 1;
          onProgress?.({
            done: report.checked,
            total: ids.length,
            track_id: id,
            clean: !damaged,
          });
        }
        report.skipped = ids.length - report.checked;
        return report;
      }),
    usbProfiles: async () => clone([...usbProfiles.values()]),
    saveUsbProfile: async (profile) => {
      usbProfiles.set(profile.name.toLowerCase(), clone(profile));
      return clone(profile);
    },
    deleteUsbProfile: async (name) => {
      usbProfiles.delete(name.toLowerCase());
    },
    previewUsbExport: async (profile, selection) =>
      clone(previewUsb(profile, selection)),
    runUsbExport: (
      profile,
      selection,
      token,
      onProgress?: (progress: ExportProgress) => void,
    ) =>
      job(async (): Promise<UsbReport> => {
        const plan = previewUsb(profile, selection);
        if (plan.token !== token)
          ctx.fail("export_refused", "The export changed since the preview.");
        const changes = plan.entries.filter(
          (entry) => entry.action === "add" || entry.action === "update",
        );
        const tracks: ExportReport = {
          exported: [],
          failures: [],
          skipped: [],
          cancelled: false,
        };
        for (const entry of changes) {
          if (ctx.jobs.cancelled()) {
            tracks.cancelled = true;
            break;
          }
          if (!entry.path || entry.track_id === null) continue;
          await ctx.sleep(4);
          const path = `${profile.folder}/${entry.path}`;
          usbCopies.set(path, ctx.find(entry.track_id).tags.title ?? "");
          tracks.exported.push({ track_id: entry.track_id, path });
          onProgress?.({
            done: tracks.exported.length,
            total: changes.length,
            track_id: entry.track_id,
          });
        }
        const playlist = plan.playlist;
        const playlistWritten =
          !tracks.cancelled &&
          playlist?.action === "add" &&
          playlist.path !== null;
        if (playlistWritten)
          usbCopies.set(`${profile.folder}/${playlist.path}`, "");
        const dl = plan.device_library;
        const deviceLibraryWritten =
          !tracks.cancelled &&
          (dl?.action === "add" || dl?.action === "update") &&
          dl.path !== null;
        if (deviceLibraryWritten && dl?.path)
          usbCopies.set(`${profile.folder}/${dl.path}`, "");
        return {
          tracks,
          unchanged: plan.entries.filter(
            (entry) => entry.action === "unchanged",
          ).length,
          playlist_written: playlistWritten,
          playlist_error: null,
          device_library_written: deviceLibraryWritten,
          anlz_written: deviceLibraryWritten ? plan.anlz_count : 0,
          device_library_error: null,
        };
      }),
    playerProfiles: async () => clone(PLAYER_PROFILES),
    planPlayerExport: async (trackIds, folder, players) =>
      clone(
        mockPlayerPlan(
          trackIds.map((id) => ctx.find(id)),
          players,
          folder,
        ),
      ),
    exportForPlayers: (
      trackIds,
      folder,
      players,
      onProgress?: (progress: ExportProgress) => void,
    ) =>
      job(async (): Promise<ExportReport> => {
        const plan = mockPlayerPlan(
          trackIds.map((id) => ctx.find(id)),
          players,
          folder,
        );
        const report: ExportReport = {
          exported: [],
          failures: [],
          skipped: [],
          cancelled: false,
        };
        for (const [index, t] of plan.tracks.entries()) {
          await ctx.sleep(4);
          const name = t.path.split("/").pop() ?? "track";
          const out =
            t.action.kind === "convert"
              ? name.replace(/\.[^.]+$/, ".aiff")
              : name;
          report.exported.push({
            track_id: t.track_id,
            path: `${plan.folder}/${out}`,
          });
          onProgress?.({
            done: index + 1,
            total: plan.tracks.length,
            track_id: t.track_id,
          });
        }
        return report;
      }),
    exportTracks: (
      trackIds,
      folder,
      settings: ExportSettings,
      onProgress?: (progress: ExportProgress) => void,
    ) =>
      job(async (): Promise<ExportReport> => {
        const ext = {
          aac: "m4a",
          mp3: "mp3",
          flac: "flac",
          aiff: "aiff",
          wav: "wav",
        }[settings.format];
        const report: ExportReport = {
          exported: [],
          failures: [],
          skipped: [],
          cancelled: false,
        };
        for (const [index, id] of trackIds.entries()) {
          await ctx.sleep(4);
          const track = ctx.find(id);
          const name =
            track.path
              .split("/")
              .pop()
              ?.replace(/\.[^.]+$/, "") ?? "track";
          report.exported.push({
            track_id: id,
            path: `${folder}/${name}.${ext}`,
          });
          onProgress?.({
            done: index + 1,
            total: trackIds.length,
            track_id: id,
          });
        }
        return report;
      }),
    repairTracks: (trackIds) =>
      job(async (): Promise<RepairReport> => {
        const report = planRepair(trackIds);
        report.written = true;
        for (const plan of report.planned) {
          await ctx.sleep(6);
          repaired.add(plan.track_id);
          conversions.set(plan.track_id, {
            id: nextConversion++,
            track_id: plan.track_id,
            output_path: plan.output,
            format: plan.output.split(".").pop() ?? "mp3",
            status: "pending_relocation",
            dropped: plan.dropped,
            serato: [],
            frames: 0,
            created_at: ctx.now(),
          });
          report.repaired.push(plan.track_id);
        }
        return report;
      }),
    convertTracks: (
      trackIds,
      onProgress?: (progress: ConvertProgress) => void,
    ) =>
      job(async (): Promise<ConvertReport> => {
        const report = planConversion(trackIds);
        report.written = true;
        for (const [index, plan] of report.planned.entries()) {
          if (ctx.jobs.cancelled()) {
            report.cancelled = true;
            break;
          }
          await ctx.sleep(6);
          conversions.set(plan.track_id, {
            id: nextConversion++,
            track_id: plan.track_id,
            output_path: plan.output,
            format: "flac",
            status: "pending_relocation",
            dropped: plan.dropped,
            serato: plan.serato,
            frames: 13_230_000,
            created_at: ctx.now(),
          });
          report.converted.push(plan.track_id);
          onProgress?.({
            done: index + 1,
            total: report.planned.length,
            track_id: plan.track_id,
          });
        }
        return report;
      }),
  };
}
