import type { HistoryBin } from "../bindings/HistoryBin";
import type { HistoryLogRow } from "../bindings/HistoryLogRow";
import type { HistoryQuery } from "../bindings/HistoryQuery";
import type { HistoryTotals } from "../bindings/HistoryTotals";
import type { MatchMethod } from "../bindings/MatchMethod";
import type { NotCounted } from "../bindings/NotCounted";
import type { OwnedField } from "../bindings/OwnedField";
import type { PlayedSong } from "../bindings/PlayedSong";
import type { PlayRules } from "../bindings/PlayRules";
import type { SetFilter } from "../bindings/SetFilter";
import type { SetLabel } from "../bindings/SetLabel";
import { plural } from "./format";

/** Below these a statistic is shown as a count. Same as `minimum` in Rust. */
export const MINIMUM = {
  changes: 30,
  matrixChanges: 100,
  vibeTracks: 10,
  clockSets: 20,
  freshSets: 5,
  followedTracks: 30,
} as const;

export const DEFAULT_RULES: PlayRules = {
  min_seconds: 60,
  max_gap_minutes: 30,
  min_set_plays: 5,
};

export type Period = "all" | "year" | "quarter" | "custom";

export const PERIOD_NAMES: Record<Period, string> = {
  all: "All time",
  year: "Last 12 months",
  quarter: "Last 90 days",
  custom: "Dates…",
};

export const SET_FILTER_NAMES: Record<SetFilter, string> = {
  all: "Everything",
  gig: "Gigs",
  practice: "Practice",
  mixed: "Mixed on two decks",
};

export const LABEL_NAMES: Record<SetLabel, string> = {
  gig: "Gig",
  practice: "Practice",
  ignored: "Ignored",
};

export const NOT_COUNTED: Record<NotCounted, string> = {
  not_marked: "Serato didn't mark it played",
  no_release: "No end recorded",
  too_short: "Too short",
  repeat: "Same track again",
  ignored: "In an ignored set",
};

export const MATCH_NAMES: Record<MatchMethod, string> = {
  path: "Same path",
  relocated: "Same folders on a different path",
  file_name: "Same file name",
  stem: "Same name, other format",
  artist_title: "Same artist and title",
  normalized: "Normalized names or tags",
  manual: "Manually linked",
  ambiguous: "Several tracks fit",
  insufficient_evidence: "Possible match to review",
  rejected: "Match rejected",
  none: "No candidate found",
  streaming: "Streamed",
};

export const FIELD_NAMES: Record<OwnedField, string> = {
  bpm: "BPM",
  key: "Key",
  decade: "Release decade",
  artist: "Artist",
  label: "Record label",
  genre: "Genre",
};

function isoDate(date: Date): string {
  const two = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
}

/** The first day of a period that ends today, or null for all time. */
export function periodStart(period: Period, now: Date): string | null {
  const start = new Date(now);
  if (period === "year") start.setFullYear(start.getFullYear() - 1);
  else if (period === "quarter") start.setDate(start.getDate() - 90);
  else return null;
  return isoDate(start);
}

export function historyQuery(
  filter: {
    period: Period;
    from: string;
    to: string;
    sets: SetFilter;
    rules: PlayRules;
  },
  now = new Date(),
): HistoryQuery {
  const custom = filter.period === "custom";
  return {
    rules: filter.rules,
    sets: filter.sets,
    from: custom ? filter.from || null : periodStart(filter.period, now),
    to: custom ? filter.to || null : null,
    set: null,
  };
}

const MONTHS = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split(" ");
export const WEEKDAYS = "Mon Tue Wed Thu Fri Sat Sun".split(" ");

/** `2024-03` as `Mar 2024`. */
export function monthName(month: string): string {
  const [year, number] = month.split("-");
  return `${MONTHS[Number(number) - 1]} ${year}`;
}

/** `2024-03-09` as `9 Mar 2024`. */
export function dayName(date: string): string {
  return `${Number(date.slice(8))} ${monthName(date.slice(0, 7))}`;
}

export function songName(song: PlayedSong): string {
  return song.artist ? `${song.artist} – ${song.title}` : song.title;
}

/** Seconds between loads as `2:39`. */
export function formatPace(seconds: number | null): string {
  if (seconds === null) return "";
  const whole = Math.round(seconds);
  return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, "0")}`;
}

/** Rounded, because it's an estimate: `about 1.5 hours`, `about 120 hours`. */
export function roughHours(ms: number): string {
  const minutes = ms / 60_000;
  if (minutes < 55)
    return `about ${Math.max(5, Math.round(minutes / 5) * 5)} min`;
  const hours = minutes / 60;
  const step = hours < 10 ? 0.5 : hours < 50 ? 5 : 10;
  return `about ${plural(Math.max(1, Math.round(hours / step) * step), "hour")}`;
}

/** How many luck alone gives: `about 3`, `fewer than 1`. */
export function byLuck(expected: number): string {
  return expected < 0.95 ? "fewer than 1" : `about ${Math.round(expected)}`;
}

/** `12 of 48`. */
export function countOf(part: number, whole: number): string {
  return `${part.toLocaleString()} of ${whole.toLocaleString()}`;
}

/** `25%`, never rounding a few to none or most to all. */
export function percent(part: number, whole: number): string {
  if (whole === 0) return "";
  const share = (part / whole) * 100;
  if (share > 0 && share < 1) return "under 1%";
  if (share > 99 && share < 100) return "over 99%";
  return `${Math.round(share)}%`;
}

/** The one sentence on the Overview. Right for one play or ten thousand. */
export function headline(totals: HistoryTotals, whole: boolean): string {
  const { plays, tracks, sets } = totals;
  const when = whole ? "" : " in this period";
  if (plays === 0) return "Nothing you played counts here.";
  if (sets === 0) {
    return `You've played ${plural(tracks, "track")}${when}, but no full set yet.`;
  }
  const different = tracks === 1 ? "track" : "different tracks";
  return `You've played ${tracks.toLocaleString()} ${different} in ${plural(sets, "set")}${when}.`;
}

/**
 * A set's BPMs with half and double time drawn beside the rest, so 87 among
 * tracks at 174 isn't a drop. Only a BPM that lands near the set's middle one moves.
 */
export function foldBpms(bpms: readonly (number | null)[]): (number | null)[] {
  const known = bpms.filter((bpm) => bpm !== null).sort((a, b) => a - b);
  if (known.length === 0) return [...bpms];
  const middle = known[Math.floor(known.length / 2)];
  return bpms.map((bpm) => {
    if (bpm === null) return null;
    const folded = bpm * 2 ** Math.round(Math.log2(middle / bpm));
    return Math.abs(folded / middle - 1) < 0.2 ? folded : bpm;
  });
}

/** Rows for the table under a chart of bins. */
export function binRows(bins: readonly HistoryBin[]): [string, number][] {
  return bins.map((bin) => [bin.label, bin.count]);
}

/** Past this the calendar drops its oldest weeks: one wrong date can't make it endless. */
const MOST_WEEKS = 20 * 53;

/** Every day from the first Monday to the last Sunday around the days. */
export function calendarWeeks(
  days: readonly { date: string; plays: number }[],
): { date: string; plays: number }[][] {
  if (days.length === 0) return [];
  const plays = new Map(days.map((day) => [day.date, day.plays]));
  // At noon, so a clock change can't skip or repeat a date.
  const cursor = new Date(`${days[0].date}T12:00:00`);
  const last = days[days.length - 1].date;
  const oldest = new Date(`${last}T12:00:00`);
  oldest.setDate(oldest.getDate() - (MOST_WEEKS - 1) * 7);
  if (cursor < oldest) cursor.setTime(oldest.getTime());
  cursor.setDate(cursor.getDate() - ((cursor.getDay() + 6) % 7));
  const weeks = [];
  while (isoDate(cursor) <= last) {
    const week = [];
    for (let day = 0; day < 7; day++) {
      const date = isoDate(cursor);
      week.push({ date, plays: plays.get(date) ?? 0 });
      cursor.setDate(cursor.getDate() + 1);
    }
    weeks.push(week);
  }
  return weeks;
}

/** The part of a log row a search looks through. */
export function logText(row: HistoryLogRow): string {
  return [row.title, row.artist, row.album, row.genre, row.path, row.date]
    .filter(Boolean)
    .join(" ")
    .toLowerCase();
}
