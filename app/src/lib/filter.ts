import { fileName } from "./format";
import type {
  MusicSummary,
  QualityVerdict,
  Track,
  TrackId,
  VibeId,
} from "./types";

export type MissingFilter = "any" | "missing" | "present";

/** Filters from Music Understanding's track maps. */
export type MusicFilter = "any" | "instrumental" | "long_intro" | "tempo_moves";

/** Bars without vocals at the start that count as a long intro to mix in over. */
export const LONG_INTRO_BARS = 16;

export function musicMatches(
  summary: MusicSummary | undefined,
  filter: MusicFilter,
): boolean {
  if (filter === "any") return true;
  if (!summary) return false;
  switch (filter) {
    case "instrumental":
      return summary.instrumental;
    case "long_intro":
      return (
        summary.instrumental || summary.vocal_free_intro_bars >= LONG_INTRO_BARS
      );
    case "tempo_moves":
      return summary.variable_tempo;
  }
}

export interface TrackFilter {
  /** Words that must all appear in title, artist, album, comment, or file name. */
  query: string;
  /** Verdicts to show; empty shows every verdict. */
  verdicts: readonly QualityVerdict[];
  missing: MissingFilter;
  /** A vibe and its descendants, already expanded; null shows every track. */
  vibeIds: ReadonlySet<VibeId> | null;
  /** Only Warning or Suspect tracks nobody has reviewed yet. */
  needsReview: boolean;
  /** Only these tracks (with decode errors in the music); null shows all. */
  damagedIds: ReadonlySet<TrackId> | null;
  /** Only these tracks (DJ apps may refuse to import them); null shows all. */
  importIds: ReadonlySet<TrackId> | null;
  /** Only tracks whose beat analyses disagree, to check by ear. */
  gridReview: boolean;
  /** Only >16-bit files whose audio is zero-padded (whole file or passages). */
  padded: boolean;
  /** Only tracks whose music summary matches; null shows all. */
  music: {
    summaries: ReadonlyMap<TrackId, MusicSummary>;
    filter: MusicFilter;
  } | null;
}

export const EMPTY_FILTER: TrackFilter = {
  query: "",
  verdicts: [],
  missing: "any",
  vibeIds: null,
  needsReview: false,
  damagedIds: null,
  importIds: null,
  gridReview: false,
  padded: false,
  music: null,
};

export function verdictOf(track: Track): QualityVerdict {
  return track.quality?.verdict ?? "unchecked";
}

/** Whether the analyzer flagged a file for you to check by ear. */
export function isFlaggedVerdict(
  verdict: QualityVerdict | null | undefined,
): boolean {
  return verdict === "warning" || verdict === "suspect";
}

/** Flagged by the analyzer and not yet decided on by the DJ. */
export function needsReview(track: Track): boolean {
  const quality = track.quality;
  return (
    quality !== null &&
    isFlaggedVerdict(quality.verdict) &&
    quality.review === "unreviewed"
  );
}

/** A >16-bit file whose audio is zero-padded (whole file or passages). */
export function isPadded(track: Track): boolean {
  return track.quality?.bit_depth_padded === true;
}

const haystacks = new WeakMap<Track, string>();

function haystack(track: Track): string {
  let text = haystacks.get(track);
  if (text === undefined) {
    const { title, artist, album, comment } = track.tags;
    text = [title, artist, album, comment, fileName(track.path)]
      .filter(Boolean)
      .join("\n")
      .toLowerCase();
    haystacks.set(track, text);
  }
  return text;
}

export function queryTerms(query: string): string[] {
  return query.toLowerCase().split(/\s+/).filter(Boolean);
}

export function matchesTrack(
  track: Track,
  filter: TrackFilter,
  terms: readonly string[] = queryTerms(filter.query),
): boolean {
  if (filter.needsReview && !needsReview(track)) return false;
  if (filter.damagedIds && !filter.damagedIds.has(track.id)) return false;
  if (filter.importIds && !filter.importIds.has(track.id)) return false;
  if (filter.gridReview && !track.key_bpm.bpm_review) return false;
  if (filter.padded && !isPadded(track)) return false;
  if (
    filter.music &&
    !musicMatches(filter.music.summaries.get(track.id), filter.music.filter)
  ) {
    return false;
  }
  if (filter.missing === "missing" && track.missing_since === null)
    return false;
  if (filter.missing === "present" && track.missing_since !== null)
    return false;
  if (
    filter.verdicts.length > 0 &&
    !filter.verdicts.includes(verdictOf(track))
  ) {
    return false;
  }
  if (filter.vibeIds && !track.vibes.some((id) => filter.vibeIds?.has(id))) {
    return false;
  }
  if (terms.length > 0) {
    const text = haystack(track);
    if (!terms.every((term) => text.includes(term))) return false;
  }
  return true;
}

/** The ids in `order` whose tracks pass `filter`, keeping their order. */
export function filterTracks(
  order: readonly TrackId[],
  tracks: ReadonlyMap<TrackId, Track>,
  filter: TrackFilter,
): TrackId[] {
  const terms = queryTerms(filter.query);
  const result: TrackId[] = [];
  for (const id of order) {
    const track = tracks.get(id);
    if (track && matchesTrack(track, filter, terms)) result.push(id);
  }
  return result;
}
