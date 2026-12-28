/**
 * A made-up play history for `pnpm dev` in a browser: 64 sets over two and a
 * half years, drawn from the mock library with favorites that change and a
 * habit of staying in key. It answers the same filters as the real backend,
 * with simpler arithmetic: the numbers are for looking at, not for checking.
 */
import type { ComparedSide } from "../bindings/ComparedSide";
import type { Definition } from "../bindings/Definition";
import type { HistoryCandidate } from "../bindings/HistoryCandidate";
import type { HistoryDecision } from "../bindings/HistoryDecision";
import type { ReconciliationPage } from "../bindings/ReconciliationPage";
import type { ReconciliationQuery } from "../bindings/ReconciliationQuery";
import type { HistoryBin } from "../bindings/HistoryBin";
import type { HistoryComparison } from "../bindings/HistoryComparison";
import type { HistoryImportReport } from "../bindings/HistoryImportReport";
import type { HistoryLogRow } from "../bindings/HistoryLogRow";
import type { HistoryMonth } from "../bindings/HistoryMonth";
import type { HistoryQuery } from "../bindings/HistoryQuery";
import type { OwnedField } from "../bindings/OwnedField";
import type { PlayedSet } from "../bindings/PlayedSet";
import type { PlayedSong } from "../bindings/PlayedSong";
import type { PlayedTrack } from "../bindings/PlayedTrack";
import type { PlayHistoryReport } from "../bindings/PlayHistoryReport";
import type { SetHistory } from "../bindings/SetHistory";
import type { SetLabel } from "../bindings/SetLabel";
import type { TrackHistory } from "../bindings/TrackHistory";
import type { Track, Vibe } from "../lib/types";

const DAY = 86_400_000;
const PATH =
  "/Users/dj/Library/Application Support/Serato/Library/master.sqlite";

interface Load {
  id: number;
  at: number;
  track: Track | null;
  source: Track;
  title: string;
  artist: string;
  seconds: number;
  deck: number;
  marked: boolean;
  set: number;
}

const day = (at: number) => new Date(at).toISOString().slice(0, 10);
const time = (at: number) => new Date(at).toISOString().slice(11, 16);
const rank = (track: Track | null) => track?.key_bpm.key?.rank ?? null;
const camelot = (track: Track | null) => track?.key_bpm.key?.camelot ?? null;

function near(a: number | null, b: number | null): boolean | null {
  if (a === null || b === null) return null;
  const [x, y] = [Math.floor(a / 2), Math.floor(b / 2)];
  if (a % 2 !== b % 2) return x === y;
  return [0, 1, 11].includes((x - y + 12) % 12);
}

function count<T>(items: Iterable<T>): Map<T, number> {
  const out = new Map<T, number>();
  for (const item of items) out.set(item, (out.get(item) ?? 0) + 1);
  return out;
}

/** The bar for no change, between slower and faster. */
const withSame = (all: HistoryBin[], count: number): HistoryBin[] => [
  ...all.slice(0, all.length / 2),
  { label: "Same", count },
  ...all.slice(all.length / 2),
];

const HALF_MINUTES = Array.from({ length: 20 }, (_, at) => (at + 1) * 30);

const median = (values: number[]) =>
  values.length
    ? [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)]
    : null;

function bins(
  edges: number[],
  show: (edge: number) => string,
  values: number[],
): HistoryBin[] {
  const names = [
    `under ${show(edges[0])}`,
    ...edges.slice(1).map((edge, at) => `${show(edges[at])} to ${show(edge)}`),
    `${show(edges[edges.length - 1])} or more`,
  ];
  return names.map((label, at) => ({
    label,
    count: values.filter(
      (v) => v >= (edges[at - 1] ?? -Infinity) && v < (edges[at] ?? Infinity),
    ).length,
  }));
}

const clock = (s: number) =>
  s < 60
    ? `${s} s`
    : s % 60
      ? `${Math.floor(s / 60)}:${s % 60} min`
      : `${s / 60} min`;

function makeLoads(
  tracks: readonly Track[],
  random: () => number,
  now: number,
): Load[] {
  const loads: Load[] = [];
  if (tracks.length === 0) return loads;
  const favorites = tracks.filter((_, at) => at % 6 === 0);
  let at = now - 900 * DAY;
  let id = 1;
  for (let set = 0; set < 64; set++) {
    // Busy spells and quiet ones.
    at += (random() < 0.12 ? 50 : 3 + random() * 16) * DAY;
    if (at > now - 2 * DAY) break;
    const evening =
      Math.floor(at / DAY) * DAY + (18 + random() * 4) * 3_600_000;
    let when = Math.round(evening / 60_000) * 60_000;
    let previous: Track | null = null;
    const used = new Set<number>();
    const size = 8 + Math.floor(random() * 24);
    // What there is to play from grows, and old favorites fade.
    const pool = tracks.slice(0, 60 + set * 2);
    const era = favorites.slice(Math.floor(set / 8), Math.floor(set / 8) + 14);
    for (let place = 0; place < size; place++) {
      let best: Track | null = null;
      for (let tries = 0; tries < 9; tries++) {
        const from = random() < 0.45 ? era : pool;
        const candidate = from[Math.floor(random() * from.length)];
        if (!candidate || used.has(candidate.id)) continue;
        best ??= candidate;
        if (near(rank(previous), rank(candidate)) && random() < 0.7) {
          best = candidate;
          break;
        }
      }
      if (previous && previous.id === favorites[3]?.id && random() < 0.8) {
        best = favorites[4] ?? best;
      }
      if (!best || used.has(best.id)) continue;
      used.add(best.id);
      const gap = 90 + Math.round(random() * 200);
      const unknown = random() < 0.05;
      loads.push({
        id: id++,
        at: when,
        track: unknown ? null : best,
        source: best,
        title: unknown
          ? `White label ${best.id}`
          : (best.tags.title ?? "Untitled"),
        artist: best.tags.artist ?? "",
        seconds: gap + 60 + Math.round(random() * 200),
        deck: (place % 2) + 1,
        marked: true,
        set: set + 1,
      });
      if (random() < 0.3) {
        // Tried in the headphones, and taken off again.
        const tried = pool[Math.floor(random() * pool.length)];
        loads.push({
          id: id++,
          at: when + 20_000,
          track: tried,
          source: tried,
          title: tried.tags.title ?? "Untitled",
          artist: tried.tags.artist ?? "",
          seconds: 4 + Math.round(random() * 40),
          deck: ((place + 1) % 2) + 1,
          marked: random() < 0.6,
          set: set + 1,
        });
      }
      previous = best;
      when += gap * 1000;
    }
  }
  return loads;
}

export function createPlayHistoryMock(
  library: () => { tracks: readonly Track[]; vibes: readonly Vibe[] },
  random: () => number,
  now: number,
) {
  const all = makeLoads(library().tracks, random, now);
  const original = new Map(all.map((load) => [load.id, load.track]));
  const sourcePath = (load: Load) =>
    original.get(load.id)?.path ?? `/Users/dj/Old/${load.title}.mp3`;
  const decisions = new Map<string, Map<number, HistoryDecision>>();
  const method = (load: Load): HistoryLogRow["method"] => {
    const saved = decisions.get(sourcePath(load));
    if (load.track)
      return saved?.get(load.track.id) === "associate"
        ? "manual"
        : load.id % 2
          ? "path"
          : "file_name";
    if (saved?.has(load.source.id)) return "rejected";
    return load.source.id % 3 === 0 ? "none" : "ambiguous";
  };
  const labels = new Map<number, SetLabel>();
  for (const [at, set] of [...new Set(all.map((l) => l.set))].entries()) {
    if (at % 5 === 0) labels.set(set, "gig");
    if (at % 7 === 3) labels.set(set, "practice");
  }
  let imported = !new URLSearchParams(
    typeof location === "undefined" ? "" : location.search,
  ).has("no-history");

  const verdict = (load: Load, query: HistoryQuery) =>
    !load.marked
      ? ("not_marked" as const)
      : load.seconds < query.rules.min_seconds
        ? ("too_short" as const)
        : labels.get(load.set) === "ignored"
          ? ("ignored" as const)
          : null;
  const song = (load: Load): PlayedSong => ({
    key: load.track ? `track:${load.track.id}` : `entry:${load.title}`,
    track_id: load.track?.id ?? null,
    title: load.title,
    artist: load.artist || null,
  });
  const key = (load: Load) => song(load).key;

  function sets(query: HistoryQuery, ignored = false): [number, Load[]][] {
    const groups = new Map<number, Load[]>();
    for (const load of all) {
      if (load.marked && load.seconds >= query.rules.min_seconds) {
        groups.set(load.set, [...(groups.get(load.set) ?? []), load]);
      }
    }
    return [...groups].filter(([id, loads]) => {
      const label = labels.get(id);
      if (query.set !== null) return id === query.set;
      if ((label === "ignored") !== ignored) return false;
      if (loads.length < query.rules.min_set_plays) return false;
      const date = day(loads[0].at);
      return (
        (!query.from || date >= query.from) &&
        (!query.to || date <= query.to) &&
        (query.sets === "all" || query.sets === "mixed" || query.sets === label)
      );
    });
  }

  const playing = (loads: Load[]) =>
    loads.reduce(
      (sum, load, at) =>
        sum +
        (at + 1 < loads.length
          ? Math.min(loads[at + 1].at - load.at, 600_000)
          : Math.min(load.seconds, 240) * 1000),
      0,
    );
  const gaps = (loads: Load[]) =>
    loads.slice(1).map((load, at) => (load.at - loads[at].at) / 1000);

  function setRow(id: number, loads: Load[], query: HistoryQuery): PlayedSet {
    const record = sets({
      ...query,
      from: null,
      to: null,
      set: null,
      sets: "all",
    });
    const at = record.findIndex(([other]) => other === id);
    const before = new Set(
      record.slice(0, Math.max(at, 0)).flatMap(([, l]) => l.map(key)),
    );
    const previous = new Set((record[at - 1]?.[1] ?? []).map(key));
    const keys = new Set(loads.map(key));
    const bpms = loads.flatMap((l) => l.track?.key_bpm.bpm ?? []);
    const moves = loads
      .slice(1)
      .map((l, i) => near(rank(loads[i].track), rank(l.track)));
    return {
      id,
      date: day(loads[0].at),
      start: time(loads[0].at),
      device: "Demo Controller",
      label: labels.get(id) ?? null,
      plays: loads.length,
      tracks: keys.size,
      playing_ms: playing(loads),
      pace_seconds: median(gaps(loads)),
      mixed: true,
      bpm_low: bpms.length ? Math.min(...bpms) : null,
      bpm_high: bpms.length ? Math.max(...bpms) : null,
      key_changes: moves.filter((m) => m !== null).length,
      key_changes_near: moves.filter(Boolean).length,
      new_tracks: [...keys].filter((k) => !before.has(k)).length,
      early: at < 10,
      shared_with_previous:
        at > 0 ? [...keys].filter((k) => previous.has(k)).length : null,
      first_track: song(loads[0]),
      last_track: song(loads[loads.length - 1]),
    };
  }

  function trackRows(found: [number, Load[]][]): PlayedTrack[] {
    const groups = new Map<string, Load[]>();
    for (const load of found.flatMap(([, loads]) => loads)) {
      groups.set(key(load), [...(groups.get(key(load)) ?? []), load]);
    }
    return [...groups.values()]
      .map((loads) => {
        const quality = loads[0].track?.quality;
        const flagged =
          quality?.review === "unreviewed" &&
          (quality.verdict === "suspect" || quality.verdict === "warning");
        const months = count(loads.map((l) => day(l.at).slice(0, 7)));
        return {
          song: song(loads[0]),
          plays: loads.length,
          sets: new Set(loads.map((l) => l.set)).size,
          first_date: day(loads[0].at),
          last_date: day(loads[loads.length - 1].at),
          busiest_month:
            loads.length >= 5
              ? [...months].sort((a, b) => b[1] - a[1])[0][0]
              : null,
          bpm: loads[0].track?.key_bpm.bpm ?? null,
          musical_key: camelot(loads[0].track),
          flagged: flagged ? quality.verdict : null,
        };
      })
      .sort((a, b) => b.plays - a.plays || (a.song.key < b.song.key ? -1 : 1));
  }

  function monthRows(found: [number, Load[]][]): HistoryMonth[] {
    if (!found.length) return [];
    const out: HistoryMonth[] = [];
    const last = day(found[found.length - 1][1][0].at).slice(0, 7);
    const cursor = new Date(`${day(found[0][1][0].at).slice(0, 7)}-15`);
    for (;;) {
      const month = cursor.toISOString().slice(0, 7);
      const here = found.filter(([, l]) => day(l[0].at).startsWith(month));
      out.push({
        month,
        plays: here.reduce((sum, [, l]) => sum + l.length, 0),
        sets: here.length,
        playing_ms: here.reduce((sum, [, l]) => sum + playing(l), 0),
      });
      if (month >= last) return out;
      cursor.setUTCMonth(cursor.getUTCMonth() + 1);
    }
  }

  function owned(field: OwnedField, plays: Load[]) {
    const value = (track: Track): string | null => {
      const { tags, key_bpm: kb } = track;
      switch (field) {
        case "bpm": {
          if (!kb.bpm) return null;
          const low = Math.floor(kb.bpm / 5) * 5;
          return `${low} to ${low + 5}`;
        }
        case "key":
          return kb.key?.camelot ?? null;
        case "decade":
          return tags.year ? `${Math.floor(tags.year / 10) * 10}s` : null;
        case "artist":
          return tags.artist;
        case "label":
          return tags.label;
        case "genre":
          return tags.genre;
      }
    };
    const mine = library().tracks.filter((t) => t.missing_since === null);
    const matched = plays.flatMap((l) => (l.track ? [l.track] : []));
    const have = count(mine.map(value).filter((v) => v !== null));
    const got = count(matched.map(value).filter((v) => v !== null));
    const sum = (m: Map<string, number>) =>
      [...m.values()].reduce((a, b) => a + b, 0);
    const long = ["artist", "label", "genre"].includes(field);
    const order = (text: string) =>
      field === "key"
        ? parseInt(text) * 2 + (text.endsWith("B") ? 1 : 0)
        : parseInt(text);
    const rows = [...have].map(([label, n]) => ({
      label,
      owned: n,
      plays: got.get(label) ?? 0,
    }));
    rows.sort((a, b) =>
      long ? b.plays - a.plays : order(a.label) - order(b.label),
    );
    return {
      field,
      plays: matched.length,
      plays_with: sum(got),
      owned: mine.length,
      owned_with: sum(have),
      sparse:
        sum(have) < mine.length / 2 ||
        sum(got) < Math.max(matched.length / 2, 1),
      bins: long ? rows.slice(0, 15) : rows,
    };
  }

  function report(query: HistoryQuery): PlayHistoryReport {
    const found = imported ? sets(query) : [];
    const plays = found.flatMap(([, loads]) => loads);
    const rows = found.map(([id, loads]) => setRow(id, loads, query));
    const tracks = trackRows(found);
    const { vibes } = library();
    const present = library().tracks.filter((t) => t.missing_since === null);
    const played = new Map(
      tracks.flatMap((t) =>
        t.song.track_id === null ? [] : [[t.song.track_id, t.plays] as const],
      ),
    );
    const counted = all.filter((l) => verdict(l, query) === null).length;
    const pairs = new Map<string, { a: Load; b: Load; sets: Set<number> }>();
    const both = new Map<string, number>();
    const matrix = new Map<number, number>();
    const steps: number[] = [];
    let same = 0;
    let step = 0;
    let relative = 0;
    for (const [id, loads] of found) {
      const keys = new Set(loads.map(key));
      for (const a of keys)
        for (const b of keys)
          both.set(`${a}>${b}`, (both.get(`${a}>${b}`) ?? 0) + 1);
      loads.slice(1).forEach((b, i) => {
        const a = loads[i];
        const name = `${key(a)}>${key(b)}`;
        const pair = pairs.get(name) ?? { a, b, sets: new Set() };
        pairs.set(name, { ...pair, sets: pair.sets.add(id) });
        const [x, y] = [rank(a.track), rank(b.track)];
        if (x !== null && y !== null) {
          matrix.set(x * 24 + y, (matrix.get(x * 24 + y) ?? 0) + 1);
          if (x === y) same++;
          else if (near(x, y)) {
            if (x % 2 === y % 2) step++;
            else relative++;
          }
        }
        const [p, q] = [a.track?.key_bpm.bpm, b.track?.key_bpm.bpm];
        if (p && q) {
          const move = Math.log2(q / p);
          steps.push((2 ** (move - Math.round(move)) - 1) * 100);
        }
      });
    }
    const latest = found.slice(-40);
    const known = latest.map(([, loads]) => new Set(loads.map(key)));
    const curve = Array.from({ length: 21 }, (_, at) => {
      const share = at / 20;
      const taken = tracks.slice(0, Math.round(tracks.length * share));
      return {
        tracks: share,
        plays:
          taken.reduce((sum, t) => sum + t.plays, 0) /
          Math.max(plays.length, 1),
        by_chance: 1 - (1 - share) ** 1.9,
      };
    });
    const squares = tracks.reduce((sum, t) => sum + t.plays ** 2, 0);
    // Whether a track is gone goes by the whole record, whatever the filter.
    const whole = sets({ ...query, sets: "all", from: null, to: null });
    const lastSet = new Map<string, number>();
    whole.forEach(([, loads], at) =>
      loads.forEach((l) => lastSet.set(key(l), at)),
    );
    const artists = count(plays.map((l) => l.artist));
    const signed = (v: number) => (v > 0 ? `+${v}%` : `${v}%`);
    const later = rows.filter((r) => !r.early);
    return {
      query,
      record: {
        sources:
          imported && all.length
            ? [{ path: PATH, imported_at: now - 3_600_000, problem: null }]
            : [],
        sessions: imported ? new Set(all.map((l) => l.set)).size : 0,
        entries: imported ? all.length : 0,
        first_date: all.length ? day(all[0].at) : null,
        last_date: all.length ? day(all[all.length - 1].at) : null,
        counted,
        not_counted: (["not_marked", "too_short", "ignored"] as const)
          .map((reason) => ({
            reason,
            entries: all.filter((l) => verdict(l, query) === reason).length,
          }))
          .filter((row) => row.entries > 0),
        matching: (
          [
            "path",
            "file_name",
            "manual",
            "ambiguous",
            "rejected",
            "none",
          ] as const
        ).map((kind) => {
          const of = (loads: Load[]) =>
            loads.filter((load) => method(load) === kind).length;
          return { method: kind, entries: of(all), plays: of(plays) };
        }),
        on_deck: bins(
          HALF_MINUTES,
          clock,
          all.filter((l) => l.marked).map((l) => l.seconds),
        ),
      },
      totals: {
        plays: plays.length,
        tracks: tracks.length,
        artists: artists.size,
        sets: found.length,
        mixed_sets: found.length,
        plays_in_sets: plays.length,
        playing_ms: found.reduce((sum, [, l]) => sum + playing(l), 0),
        played_once: tracks.filter((t) => t.plays === 1).length,
        matched_plays: plays.filter((l) => l.track).length,
        streamed_plays: 0,
        first_date: rows[0]?.date ?? null,
        last_date: rows[rows.length - 1]?.date ?? null,
        pace_seconds: median(found.flatMap(([, l]) => gaps(l))),
      },
      months: monthRows(found),
      days: rows.map((r) => ({ date: r.date, plays: r.plays })),
      tracks,
      artists: [...artists]
        .map(([artist, n]) => {
          const mine = plays.filter((l) => l.artist === artist);
          return {
            artist,
            plays: n,
            tracks: new Set(mine.map(key)).size,
            sets: new Set(mine.map((l) => l.set)).size,
            first_date: day(mine[0].at),
            last_date: day(mine[mine.length - 1].at),
          };
        })
        .sort((a, b) => b.plays - a.plays),
      sets: [...rows].reverse(),
      ignored_sets: imported
        ? sets({ ...query, sets: "all", from: null, to: null }, true)
            .map(([id, loads]) => setRow(id, loads, query))
            .reverse()
        : [],
      not_lately: tracks
        .map((t) => ({
          song: t.song,
          sets: t.sets,
          last_date: day(whole[lastSet.get(t.song.key) ?? 0][1][0].at),
          sets_since: whole.length - 1 - (lastSet.get(t.song.key) ?? 0),
        }))
        .filter((t) => t.sets >= 5 && t.sets_since >= 15),
      never_played: present.filter((t) => !played.has(t.id)).map((t) => t.id),
      quality: {
        library_tracks: played.size,
        checked_tracks: played.size,
        flagged_tracks: tracks.filter((t) => t.flagged).length,
        flagged_plays: tracks
          .filter((t) => t.flagged)
          .reduce((sum, t) => sum + t.plays, 0),
      },
      vibes: {
        library_tracks: present.length,
        library_played: present.filter((t) => played.has(t.id)).length,
        vibes: [...vibes]
          .sort((a, b) => a.path.localeCompare(b.path))
          .map((vibe) => {
            const branch = new Set(
              vibes
                .filter(
                  (v) =>
                    v.path === vibe.path || v.path.startsWith(`${vibe.path}/`),
                )
                .map((v) => v.id),
            );
            const mine = present.filter((t) =>
              t.vibes.some((v) => branch.has(v)),
            );
            return {
              id: vibe.id,
              name: vibe.path,
              tracks: mine.length,
              played: mine.filter((t) => played.has(t.id)).length,
              plays: mine.reduce((sum, t) => sum + (played.get(t.id) ?? 0), 0),
            };
          }),
      },
      transitions: {
        changes: plays.length - found.length,
        pairs: [...pairs.values()]
          .filter((p) => p.sets.size >= 3)
          .map((p) => ({
            from: song(p.a),
            to: song(p.b),
            sets: p.sets.size,
            sets_with_both: both.get(`${key(p.a)}>${key(p.b)}`) ?? 0,
          }))
          .sort((a, b) => b.sets - a.sets),
        pairs_by_chance: 2.4,
        keys: {
          changes: [...matrix.values()].reduce((a, b) => a + b, 0),
          same,
          step,
          relative,
          near_by_chance: 0.21,
          matrix: [...matrix].map(([at, changes]) => ({
            from: Math.floor(at / 24),
            to: at % 24,
            changes,
          })),
        },
        bpm: {
          changes: steps.length,
          faster: steps.filter((s) => s > 0).length,
          slower: steps.filter((s) => s < 0).length,
          same: steps.filter((s) => s === 0).length,
          within_six: steps.filter((s) => Math.abs(s) <= 6).length,
          within_six_by_chance: 0.24,
          bins: withSame(
            bins(
              [-10, -8, -6, -4, -2, 0, 2, 4, 6, 8, 10],
              signed,
              steps.filter((s) => s !== 0),
            ),
            steps.filter((s) => s === 0).length,
          ),
        },
      },
      together: {
        tested: 1830,
        by_luck: 0.8,
        pairs: tracks.slice(0, 6).flatMap((a, at) =>
          at % 2 === 0 && tracks[at + 1]
            ? [
                {
                  a: a.song,
                  b: tracks[at + 1].song,
                  sets: Math.max(3, 9 - at),
                  expected: 1.4 + at / 5,
                },
              ]
            : [],
        ),
      },
      concentration:
        plays.length < 50
          ? null
          : {
              curve,
              top_tenth: curve[2].plays,
              top_tenth_by_chance: curve[2].by_chance,
              gini: 0.42,
              gini_by_chance: 0.24,
              effective_tracks: plays.length ** 2 / squares,
              effective_tracks_by_chance:
                plays.length / (1 + plays.length / tracks.length),
            },
      freshness: {
        sets: later.length,
        tracks: later.reduce((sum, r) => sum + r.tracks, 0),
        new_tracks: later.reduce((sum, r) => sum + r.new_tracks, 0),
        followed: Math.round(tracks.length * 0.8),
        played_again: Math.round(tracks.length * 0.45),
      },
      similarity: {
        sets: latest.map(([id]) => id),
        dates: latest.map(([, l]) => day(l[0].at)),
        shared: known.map((a) =>
          known.map((b) => [...a].filter((k) => b.has(k)).length),
        ),
      },
      owned: (
        ["bpm", "key", "decade", "artist", "label", "genre"] as OwnedField[]
      ).map((field) => owned(field, plays)),
      clock: {
        hours: Array.from(
          { length: 24 },
          (_, h) =>
            rows.filter((r) => Number(r.start.slice(0, 2)) === h).length,
        ),
        weekdays: Array.from(
          { length: 7 },
          (_, d) =>
            rows.filter((r) => (new Date(r.date).getUTCDay() + 6) % 7 === d)
              .length,
        ),
      },
      decks: [1, 2].map((deck) => ({
        label: `Deck ${deck}`,
        count: plays.filter((l) => l.deck === deck).length,
      })),
      pace: bins(
        HALF_MINUTES,
        clock,
        found.flatMap(([, l]) => gaps(l)),
      ),
    };
  }

  function trackHistory(query: HistoryQuery, id: string): TrackHistory | null {
    const found = sets(query);
    const track = trackRows(found).find((t) => t.song.key === id);
    if (!track) return null;
    const mine = found.flatMap(([set, loads]) =>
      loads.flatMap((load, at) =>
        key(load) === id ? [{ set, loads, load, at }] : [],
      ),
    );
    const beside = (offset: number) => {
      const songs = new Map<string, { song: PlayedSong; sets: number }>();
      for (const { loads, at } of mine) {
        const other = loads[at + offset];
        if (!other) continue;
        const row = songs.get(key(other)) ?? { song: song(other), sets: 0 };
        songs.set(key(other), { ...row, sets: row.sets + 1 });
      }
      return [...songs.values()]
        .filter((row) => row.sets >= 2)
        .sort((a, b) => b.sets - a.sets);
    };
    return {
      track,
      months: monthRows(found).map((m) => {
        const plays = mine.filter(({ load }) =>
          day(load.at).startsWith(m.month),
        );
        return { ...m, plays: plays.length, sets: plays.length, playing_ms: 0 };
      }),
      plays: mine.reverse().map(({ set, loads, load, at }) => ({
        date: day(load.at),
        time: time(load.at),
        set,
        place: at + 1,
        of: loads.length,
      })),
      before: beside(-1),
      after: beside(1),
    };
  }

  function setHistory(query: HistoryQuery, id: number): SetHistory | null {
    const [found] = sets({ ...query, set: id });
    if (!found) return null;
    const [, loads] = found;
    const keys = new Set(loads.map(key));
    const base = {
      ...query,
      set: null,
      sets: "all" as const,
      from: null,
      to: null,
    };
    const fresh = new Set(
      sets(base)
        .filter(([other]) => other < id)
        .flatMap(([, l]) => l.map(key)),
    );
    return {
      set: setRow(id, loads, query),
      plays: loads.map((load, at) => ({
        song: song(load),
        time: time(load.at),
        deck: load.deck,
        bpm: load.track?.key_bpm.bpm ?? null,
        musical_key: camelot(load.track),
        near_key: at ? near(rank(loads[at - 1].track), rank(load.track)) : null,
        new: !fresh.has(key(load)),
        gap_seconds: gaps(loads)[at] ?? null,
      })),
      similar: sets(base)
        .filter(([other]) => other !== id)
        .map(([other, l]) => {
          const theirs = new Set(l.map(key));
          return {
            id: other,
            date: day(l[0].at),
            shared: [...theirs].filter((k) => keys.has(k)).length,
            tracks: theirs.size,
          };
        })
        .filter((s) => s.shared >= 2)
        .sort((a, b) => b.shared - a.shared)
        .slice(0, 5),
    };
  }

  function log(query: HistoryQuery): HistoryLogRow[] {
    const counted = new Set(sets(query).flatMap(([, l]) => l.map((x) => x.id)));
    return all
      .filter((l) => {
        if (verdict(l, query) === null) return counted.has(l.id);
        const date = day(l.at);
        return (
          query.sets === "all" &&
          query.set === null &&
          (!query.from || date >= query.from) &&
          (!query.to || date <= query.to)
        );
      })
      .map((l) => ({
        id: l.id,
        date: day(l.at),
        time: new Date(l.at).toISOString().slice(11, 19),
        loaded_at: l.at,
        on_deck_seconds: l.seconds,
        deck: l.deck,
        device: "Demo Controller",
        title: l.title,
        artist: l.artist,
        album: l.track?.tags.album ?? null,
        genre: l.track?.tags.genre ?? null,
        bpm: l.track?.key_bpm.bpm ?? null,
        musical_key: camelot(l.track),
        path: sourcePath(l),
        marked_played: l.marked,
        not_counted: verdict(l, query),
        set: verdict(l, query) === null ? l.set : null,
        method: method(l),
        track_id: l.track?.id ?? null,
      }))
      .reverse();
  }

  function compare(a: HistoryQuery, b: HistoryQuery): HistoryComparison {
    const [x, y] = [report(a), report(b)];
    const side = (r: PlayHistoryReport): ComparedSide => ({
      totals: r.totals,
      freshness: r.freshness,
      key_changes: r.transitions.keys.changes,
      key_changes_near:
        r.transitions.keys.same +
        r.transitions.keys.step +
        r.transitions.keys.relative,
      bpm_median: median(r.tracks.flatMap((t) => t.bpm ?? [])),
      top_tracks: r.tracks.slice(0, 5),
    });
    const theirs = new Map(y.tracks.map((t) => [t.song.key, t.plays]));
    const shared = x.tracks.flatMap((t) => {
      const plays_b = theirs.get(t.song.key);
      return plays_b === undefined
        ? []
        : [{ song: t.song, plays_a: t.plays, plays_b }];
    });
    return {
      a: side(x),
      b: side(y),
      shared_tracks: shared.length,
      shared: shared.slice(0, 20),
    };
  }

  function reconciliation(query: ReconciliationQuery): ReconciliationPage {
    const byPath = new Map<string, Load[]>();
    for (const load of all) {
      const path = sourcePath(load);
      const group = byPath.get(path) ?? [];
      group.push(load);
      byPath.set(path, group);
    }
    const groups = [...byPath].reverse().filter(([path, group]) => {
      const load = group[group.length - 1];
      return (
        (query.include_matched || !load.track || decisions.has(path)) &&
        [load.artist, load.title, path].some((text) =>
          text.toLowerCase().includes(query.search.toLowerCase()),
        )
      );
    });
    return {
      total: groups.length,
      rows: groups
        .slice(query.offset, query.offset + (query.limit || 25))
        .map(([path, group]) => {
          const load = group[group.length - 1];
          const saved = decisions.get(path);
          const suggestions = method(load) === "none" ? [] : [load.source.id];
          if (!original.get(load.id) && method(load) === "ambiguous") {
            const alternate = library().tracks.find(
              (track) =>
                track.id !== load.source.id &&
                track.tags.artist === load.source.tags.artist,
            );
            if (alternate) suggestions.push(alternate.id);
          }
          const candidates: HistoryCandidate[] = library()
            .tracks.filter(
              (track) => suggestions.includes(track.id) || saved?.has(track.id),
            )
            .map((track) => ({
              track_id: track.id,
              title: track.tags.title,
              artist: track.tags.artist,
              path: track.path,
              missing: track.missing_since !== null,
              method: suggestions.includes(track.id) ? "artist_title" : null,
              confidence: suggestions.includes(track.id) ? "strong" : null,
              evidence: suggestions.includes(track.id)
                ? ["artist", "title"]
                : [],
              decision: saved?.get(track.id) ?? null,
            }));
          return {
            entry_id: load.id,
            artist: load.artist,
            title: load.title,
            file_name: path.split("/").at(-1) ?? null,
            path,
            file_size: null,
            duration_ms: null,
            loads: group.length,
            method: method(load),
            track_id: load.track?.id ?? null,
            candidates,
          };
        }),
    };
  }

  function decide(entryId: number, trackId: number, decision: HistoryDecision) {
    const load = all.find((item) => item.id === entryId);
    if (!load) return;
    const path = sourcePath(load);
    const saved = decisions.get(path) ?? new Map();
    if (decision === "associate") {
      for (const [id, value] of saved)
        if (value === "associate") saved.delete(id);
    }
    if (decision === "clear") saved.delete(trackId);
    else saved.set(trackId, decision);
    if (saved.size > 0) decisions.set(path, saved);
    else decisions.delete(path);
    const linked = [...saved].find(([, value]) => value === "associate")?.[0];
    for (const item of all) {
      if (sourcePath(item) !== path) continue;
      const before = original.get(item.id);
      item.track = linked
        ? (library().tracks.find((track) => track.id === linked) ?? null)
        : before && saved.get(before.id) !== "reject"
          ? before
          : null;
    }
  }

  const definitions: Definition[] = [
    {
      name: "Play",
      meaning:
        "A track Serato marked played that stayed on deck for at least 60 seconds.",
      minimum: "None",
    },
    {
      name: "Set",
      meaning:
        "Plays in one Serato session with no more than 30 minutes between loads.",
      minimum: "5 plays",
    },
  ];

  return {
    report,
    reconciliation,
    decide,
    track: trackHistory,
    set: setHistory,
    log,
    compare,
    definitions: () => definitions,
    label(id: number, label: SetLabel | null) {
      if (label) labels.set(id, label);
      else labels.delete(id);
    },
    import(refresh: boolean): HistoryImportReport {
      const first = !imported && !refresh;
      if (first) imported = true;
      return {
        sources: [
          {
            path: PATH,
            status: refresh ? "unchanged" : "imported",
            sessions: 64,
            message: null,
          },
        ],
        sessions_added: first ? 64 : 0,
        entries_added: first ? all.length : 0,
        entries_updated: 0,
      };
    },
  };
}
