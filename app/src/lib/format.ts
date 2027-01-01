import type {
  AudioProperties,
  GridReview,
  KeyBpm,
  KeyBpmSource,
  MaybeKnown,
  ModelOpinion,
  Provider,
  QualityVerdict,
  ReviewStatus,
  SourceCodec,
  Track,
} from "./types";

/** `3:07` or `1:02:03`. Empty for unknown durations. */
export function formatDuration(ms: number | null | undefined): string {
  if (ms == null || !Number.isFinite(ms) || ms < 0) return "";
  const total = Math.floor(ms / 1000);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const ss = String(s).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

/** A total length to the minute, such as `48 min` or `3 h 5 min`. */
export function formatHours(ms: number): string {
  const minutes = Math.round(ms / 60_000);
  const h = Math.floor(minutes / 60);
  const m = minutes % 60;
  if (h === 0) return `${m} min`;
  return m === 0 ? `${h} h` : `${h} h ${m} min`;
}

/** Seconds as a clock for the player, such as `2:05`. */
export function formatClock(seconds: number): string {
  return formatDuration(Math.max(0, seconds) * 1000) || "0:00";
}

/** A count and its noun, such as `1 track` or `1,204 copies`. */
export function plural(
  count: number,
  noun: string,
  nouns = `${noun}s`,
): string {
  return `${count.toLocaleString()} ${count === 1 ? noun : nouns}`;
}

/** A length in bars, such as `1 bar` or `16 bars`. */
export function bars(count: number): string {
  return `${count} ${count === 1 ? "bar" : "bars"}`;
}

export function formatBpm(bpm: number | null | undefined): string {
  if (bpm == null || !Number.isFinite(bpm) || bpm <= 0) return "";
  return Number.isInteger(bpm) ? String(bpm) : bpm.toFixed(1);
}

const SOURCE_NAMES: Record<KeyBpmSource, string> = {
  file: "file tags",
  mixed_in_key: "Mixed In Key",
  serato: "Serato",
  traktor: "Traktor",
  rekordbox: "Rekordbox",
  analysis: "Overtone analysis",
};

export function sourceName(source: KeyBpmSource): string {
  return SOURCE_NAMES[source];
}

/** The key in Camelot notation, or as written when it isn't one Overtone reads. */
export function formatKey(keyBpm: KeyBpm): string {
  const key = keyBpm.key;
  if (!key) return "";
  return key.camelot ?? key.raw;
}

/** Why a track's beat grid needs a person's check. */
export function gridReviewText(review: GridReview): string {
  switch (review) {
    case "tempo_disagrees":
      return "Beat This! and Music Understanding found different tempos. Check the beat grid by ear.";
    case "octave_disagrees":
      return "Music Understanding counts twice as fast as Beat This!. Check the tempo octave.";
    case "beats_disagree":
      return "Beat This! and Music Understanding place beats in different spots. Check the beat grid by ear.";
    case "tempo_varies":
      return "The tempo varies, so one beat grid may drift. Check the grid by ear.";
  }
}

/**
 * Hover text for the key or BPM cell: the value's other spellings, where
 * it came from, and what the other sources say when they differ.
 */
export function keyBpmTitle(keyBpm: KeyBpm, field: "key" | "bpm"): string {
  const lines: string[] = [];
  const source = field === "key" ? keyBpm.key_source : keyBpm.bpm_source;
  if (field === "key" && keyBpm.key) {
    const { name, open_key: openKey, raw } = keyBpm.key;
    const spellings = [name, openKey].filter((s): s is string => !!s);
    lines.push(spellings.length > 0 ? spellings.join(" · ") : raw);
  }
  if (source) lines.push(`From ${sourceName(source)}`);
  // Let the DJ check half or double tempo when the BPM came from analysis.
  if (field === "bpm" && source === "analysis" && keyBpm.bpm) {
    lines.push(
      `Or half (${formatBpm(keyBpm.bpm / 2)}) or double (${formatBpm(keyBpm.bpm * 2)})`,
    );
  }
  if (field === "bpm" && keyBpm.bpm_review) {
    lines.push(gridReviewText(keyBpm.bpm_review));
  }
  const disagrees =
    field === "key" ? keyBpm.key_disagrees : keyBpm.bpm_disagrees;
  if (disagrees) {
    for (const reading of keyBpm.readings) {
      if (reading.source === source) continue;
      const value = field === "key" ? reading.key : formatBpm(reading.bpm);
      if (value) lines.push(`${sourceName(reading.source)} says ${value}`);
    }
  }
  return lines.join("\n");
}

const LOSSY = new Set(["mp3", "aac", "opus", "vorbis"]);

/** Codec label plus the detail a DJ cares about: bitrate for lossy, rate and depth for lossless. */
export function formatAudio(props: AudioProperties): {
  label: string;
  detail: string;
} {
  const label = props.format ? props.format.toUpperCase() : "?";
  if (props.format && LOSSY.has(props.format)) {
    return {
      label,
      detail: props.bitrate_kbps ? `${props.bitrate_kbps}k` : "",
    };
  }
  const rate = props.sample_rate_hz
    ? `${trimZero((props.sample_rate_hz / 1000).toFixed(1))}`
    : "";
  const depth = props.bit_depth ? String(props.bit_depth) : "";
  return { label, detail: [rate, depth].filter(Boolean).join("/") };
}

function trimZero(text: string): string {
  return text.endsWith(".0") ? text.slice(0, -2) : text;
}

export function formatHz(hz: number | null | undefined): string {
  if (hz == null) return "";
  return hz >= 1000 ? `${trimZero((hz / 1000).toFixed(1))} kHz` : `${hz} Hz`;
}

export function fileName(path: string): string {
  const index = path.lastIndexOf("/");
  return index >= 0 ? path.slice(index + 1) : path;
}

/** The title tag, or the file name when the file has none. */
export function trackTitle(track: Track): string {
  return track.tags.title?.trim() || fileName(track.path);
}

export const VERDICT_LABEL: Record<QualityVerdict, string> = {
  unchecked: "Unchecked",
  pass: "Pass",
  warning: "Warning",
  suspect: "Suspect",
  inconclusive: "Inconclusive",
};

const PROVIDER_NAMES: Record<Provider, string> = {
  acoustid: "AcoustID",
  musicbrainz: "MusicBrainz",
  discogs: "Discogs",
};

/** The label for `name`, or `name` itself if a newer version stored it. */
function labelOf<K extends string>(
  labels: Record<K, string>,
  name: MaybeKnown<K>,
): string {
  return name in labels ? labels[name as K] : name;
}

/** A lookup service, as it writes its own name. */
export function providerName(provider: MaybeKnown<Provider>): string {
  return labelOf(PROVIDER_NAMES, provider);
}

export function providerNames(providers: readonly Provider[]): string {
  return providers.map(providerName).join(", ");
}

export const REVIEW_LABEL: Record<ReviewStatus, string> = {
  unreviewed: "Unreviewed",
  verified_ok: "Verified OK",
  replace_wanted: "Replace wanted",
};

export function formatDateTime(ms: number | null | undefined): string {
  if (ms == null) return "";
  return new Date(ms).toLocaleString(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  });
}

export function formatPercent(fraction: number | null | undefined): string {
  if (fraction == null) return "";
  return `${Math.round(fraction * 100)}%`;
}

const CODEC_LABEL: Record<SourceCodec, string> = {
  mp3: "MP3",
  aac: "AAC",
  opus: "Opus",
  vorbis: "Vorbis",
  wma: "WMA",
  mp2: "MP2",
  musepack: "Musepack",
};

/** The model's transcode probability at and above which it calls a file lossy. */
export const MODEL_TRANSCODE_THRESHOLD = 0.5;

/**
 * The trained model's opinion, such as "99.7% lossy · MP3, about 283 kbps".
 * Near-certain and near-zero values keep a decimal so 99.6% doesn't read
 * as a flat 100%.
 */
export function formatModelOpinion(opinion: ModelOpinion): string {
  const p = opinion.transcode_probability * 100;
  const near = (p > 99 && p < 100) || (p > 0 && p < 1);
  // Clamped so 99.97% doesn't round to "100.0%" or 0.03% to "0.0%".
  const shown = near
    ? Math.min(Math.max(p, 0.1), 99.9).toFixed(1)
    : p.toFixed(0);
  const lossy = `${shown}% lossy`;
  if (opinion.encoder == null) return lossy;
  const codec = labelOf(CODEC_LABEL, opinion.encoder);
  const rate =
    opinion.bitrate_kbps == null
      ? ""
      : `, about ${Math.round(opinion.bitrate_kbps)} kbps`;
  return `${lossy} · ${codec}${rate}`;
}

/** Which analysis made a beat grid, for the Visualizer's BPM chip. */
export function gridSourceTitle(modelUsed: string): string {
  const [beatThis, other] = modelUsed.split("+");
  if (other?.startsWith("apple_music_understanding")) {
    return "Beat This! tempo octave, Music Understanding beats and bars";
  }
  if (modelUsed.startsWith("apple_music_understanding")) {
    return "Music Understanding beat analysis";
  }
  return beatThis.startsWith("beat_this")
    ? "Beat This! analysis"
    : "DSP beat analysis";
}

/**
 * A size in bytes, such as `12 KB`, `38.0 MB` or `1.2 GB`. Units are decimal
 * (1 MB is 1,000,000 bytes), as in Finder and on drive labels. Pass
 * `Math.ceil` for space needed and `Math.floor` for space free, so a drive
 * that is slightly too small never looks big enough.
 */
export function formatBytes(
  bytes: number,
  round: (value: number) => number = Math.round,
): string {
  // Rounding comes first, so 999,999,999 bytes is 1.0 GB, not 1000.0 MB.
  const kb = round(bytes / 1e3);
  const mb = round(bytes / 1e5) / 10;
  if (mb >= 1000) return `${(round(bytes / 1e8) / 10).toFixed(1)} GB`;
  if (kb >= 100) return `${mb.toFixed(1)} MB`;
  return `${kb} KB`;
}
