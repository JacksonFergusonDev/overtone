import { describe, expect, it } from "vitest";
import type { HistoryTotals } from "../bindings/HistoryTotals";
import { sortTracks } from "./sort";
import { TRACKS } from "../test/fixtures";
import {
  byLuck,
  calendarWeeks,
  DEFAULT_RULES,
  dayName,
  foldBpms,
  formatPace,
  headline,
  historyQuery,
  percent,
  roughHours,
} from "./playHistory";

const totals = (plays: number, tracks: number, sets: number) =>
  ({ plays, tracks, sets }) as HistoryTotals;

describe("play history wording", () => {
  it("reads right for one play and for thousands", () => {
    expect(headline(totals(0, 0, 0), true)).toBe(
      "Nothing you played counts here.",
    );
    expect(headline(totals(1, 1, 0), true)).toBe(
      "You've played 1 track, but no full set yet.",
    );
    expect(headline(totals(6, 1, 1), true)).toBe(
      "You've played 1 track in 1 set.",
    );
    expect(headline(totals(40, 32, 3), false)).toBe(
      "You've played 32 different tracks in 3 sets in this period.",
    );
    expect(headline(totals(9000, 1200, 300), true)).toBe(
      "You've played 1,200 different tracks in 300 sets.",
    );
  });

  it("rounds an estimate and never claims none or all wrongly", () => {
    const hour = 3_600_000;
    expect(roughHours(0)).toBe("about 5 min");
    expect(roughHours(0.7 * hour)).toBe("about 40 min");
    expect(roughHours(hour)).toBe("about 1 hour");
    expect(roughHours(1.58 * hour)).toBe("about 1.5 hours");
    expect(roughHours(7.4 * hour)).toBe("about 7.5 hours");
    expect(roughHours(9.8 * hour)).toBe("about 10 hours");
    expect(roughHours(31 * hour)).toBe("about 30 hours");
    expect(roughHours(121 * hour)).toBe("about 120 hours");
    expect(percent(1, 1000)).toBe("under 1%");
    expect(percent(999, 1000)).toBe("over 99%");
    expect(percent(0, 10)).toBe("0%");
    expect(percent(0, 0)).toBe("");
    expect(formatPace(159)).toBe("2:39");
    expect(dayName("2024-03-09")).toBe("9 Mar 2024");
  });
});

describe("the query behind every number", () => {
  const filter = {
    period: "all" as const,
    from: "2024-01-01",
    to: "",
    sets: "gig" as const,
    rules: DEFAULT_RULES,
  };
  const now = new Date(2031, 5, 15, 12);

  it("only uses the dates of a custom period", () => {
    expect(historyQuery(filter, now)).toMatchObject({ from: null, to: null });
    expect(historyQuery({ ...filter, period: "custom" }, now)).toMatchObject({
      from: "2024-01-01",
      to: null,
      sets: "gig",
    });
  });

  it("counts periods back from today", () => {
    const from = (period: "year" | "quarter") =>
      historyQuery({ ...filter, period }, now).from;
    expect(from("year")).toBe("2030-06-15");
    expect(from("quarter")).toBe("2031-03-17");
  });
});

it("draws half and double time beside the rest of a set", () => {
  expect(foldBpms([174, 87, null, 172, 120])).toEqual([
    174,
    174,
    null,
    172,
    120,
  ]);
  expect(foldBpms([null])).toEqual([null]);
});

it("lays days out in whole weeks from Monday", () => {
  const weeks = calendarWeeks([
    { date: "2024-02-28", plays: 3 },
    { date: "2024-03-04", plays: 5 },
  ]);
  expect(weeks.map((week) => week[0].date)).toEqual([
    "2024-02-26",
    "2024-03-04",
  ]);
  expect(weeks[0].map((day) => day.plays)).toEqual([0, 0, 3, 0, 0, 0, 0]);
  expect(weeks[0][3].date).toBe("2024-02-29");
  expect(calendarWeeks([])).toEqual([]);
  // A wrong date doesn't make a calendar of centuries, and the latest stays.
  const long = calendarWeeks([
    { date: "0999-01-01", plays: 1 },
    { date: "2024-03-04", plays: 5 },
  ]);
  expect(long.length).toBeLessThanOrEqual(20 * 53);
  expect(long.at(-1)?.[0]).toMatchObject({ date: "2024-03-04", plays: 5 });
});

it("sorts tracks by plays, with those never played as zero", () => {
  const tracks = new Map(TRACKS.map((track) => [track.id, track]));
  const [a, b, c] = TRACKS.map((track) => track.id);
  const played = new Map([
    [a, { plays: 2 }],
    [c, { plays: 9 }],
  ]);
  expect(
    sortTracks([a, b, c], tracks, { key: "plays", dir: "desc" }, played),
  ).toEqual([c, a, b]);
  expect(
    sortTracks([a, b, c], tracks, { key: "plays", dir: "asc" }, played)[0],
  ).toBe(b);
});

it("says what luck gives without claiming a pair it doesn't expect", () => {
  expect(byLuck(0.4)).toBe("fewer than 1");
  expect(byLuck(1.3)).toBe("about 1");
  expect(byLuck(9.7)).toBe("about 10");
});
