import { describe, expect, it } from "vitest";
import { quality, track, vibe } from "../test/fixtures";
import { EMPTY_FILTER, filterTracks, isPadded, needsReview } from "./filter";
import { mockKeyBpm } from "../dev/keyBpm";
import {
  formatAudio,
  formatBpm,
  formatDuration,
  formatKey,
  gridSourceTitle,
  keyBpmTitle,
} from "./format";
import { frequencyFraction, frequencyTicks } from "./frequency";
import {
  clockLabel,
  levelColour,
  levelTicks,
  soxColour,
  timeTicks,
} from "./spectrogramAxes";
import { fuzzyRank, fuzzyScore } from "./fuzzy";
import {
  EMPTY_SELECTION,
  selectedInOrder,
  selectionReducer,
} from "./selection";
import { keyRank, nextSort, sortTracks } from "./sort";
import type { Track } from "./types";
import {
  parseVibePath,
  vibeCounts,
  vibeSlug,
  vibeTree,
  vibeWithDescendants,
} from "./vibes";
import {
  canvasSize,
  clampTime,
  digitFraction,
  resamplePeaks,
  timeToX,
  xToTime,
} from "./waveform";

const mapOf = (tracks: Track[]) => new Map(tracks.map((t) => [t.id, t]));

describe("sortTracks", () => {
  const tracks = [
    track(1, { title: "beta", artist: "B", bpm: 128 }),
    track(2, { title: "Alpha", artist: null, bpm: null }),
    track(3, { title: "alpha 10", artist: "a", bpm: 90 }),
    track(4, { title: "Alpha 9", artist: "C", bpm: 174 }),
  ];
  const map = mapOf(tracks);
  const ids = tracks.map((t) => t.id);

  it("sorts text naturally and case-insensitively", () => {
    expect(sortTracks(ids, map, { key: "title", dir: "asc" })).toEqual([
      2, 4, 3, 1,
    ]);
    expect(sortTracks(ids, map, { key: "title", dir: "desc" })).toEqual([
      1, 3, 4, 2,
    ]);
  });

  it("keeps empty values last in both directions", () => {
    expect(sortTracks(ids, map, { key: "bpm", dir: "asc" })).toEqual([
      3, 1, 4, 2,
    ]);
    expect(sortTracks(ids, map, { key: "bpm", dir: "desc" })).toEqual([
      4, 1, 3, 2,
    ]);
    expect(sortTracks(ids, map, { key: "artist", dir: "desc" }).at(-1)).toBe(2);
  });

  it("puts the worst verdicts first for quality", () => {
    const q = [
      track(1, { quality: quality({ verdict: "pass" }) }),
      track(2, { quality: quality({ verdict: "suspect" }) }),
      track(3, { quality: null }),
      track(4, { quality: quality({ verdict: "warning" }) }),
    ];
    expect(
      sortTracks([1, 2, 3, 4], mapOf(q), { key: "quality", dir: "asc" }),
    ).toEqual([2, 4, 3, 1]);
  });

  it("orders Camelot keys around the wheel", () => {
    expect(keyRank("8A")).toBeLessThan(keyRank("8B") as number);
    expect(keyRank("2A")).toBeLessThan(keyRank("11A") as number);
    expect(keyRank(null)).toBeNull();
  });

  it("sorts by the resolved key and BPM, whichever source they came from", () => {
    const fromSerato = {
      ...track(1, { bpm: null, key: null }),
      key_bpm: mockKeyBpm(174, "1A", "serato"),
    };
    const q = [
      fromSerato,
      track(2, { bpm: 128, key: "12B" }),
      track(3, { bpm: null, key: null }),
    ];
    expect(sortTracks([1, 2, 3], mapOf(q), { key: "key", dir: "asc" })).toEqual(
      [1, 2, 3],
    );
    expect(
      sortTracks([1, 2, 3], mapOf(q), { key: "bpm", dir: "desc" }),
    ).toEqual([1, 2, 3]);
  });

  it("flips direction when the same header is clicked", () => {
    expect(nextSort({ key: "title", dir: "asc" }, "title")).toEqual({
      key: "title",
      dir: "desc",
    });
    expect(nextSort({ key: "title", dir: "desc" }, "bpm")).toEqual({
      key: "bpm",
      dir: "asc",
    });
  });
});

describe("filterTracks", () => {
  const vibes = [
    vibe(1, "Dubs"),
    vibe(2, "Dubs/Deep"),
    vibe(3, "Dubstep"),
    vibe(4, "Warmup"),
  ];
  const tracks = [
    track(1, { title: "Rain", artist: "Kode", vibes: [1] }),
    track(2, { title: "Fog", comment: "late night roller", vibes: [2] }),
    track(3, { title: "Wobble", vibes: [3] }),
    track(4, { title: "Dawn", album: "Sunrise", missing: true, vibes: [4] }),
    track(5, { title: "Grit", quality: quality({ verdict: "suspect" }) }),
    track(6, {
      title: "Hiss",
      quality: quality({
        verdict: "warning",
        review: "verified_ok",
        bit_depth_padded: true,
      }),
    }),
  ];
  const map = mapOf(tracks);
  const ids = tracks.map((t) => t.id);
  const run = (patch: Partial<typeof EMPTY_FILTER>) =>
    filterTracks(ids, map, { ...EMPTY_FILTER, ...patch });

  it("matches every word across title, artist, album, and comment", () => {
    expect(run({ query: "kode" })).toEqual([1]);
    expect(run({ query: "night ROLLER" })).toEqual([2]);
    expect(run({ query: "sunrise" })).toEqual([4]);
    expect(run({ query: "rain fog" })).toEqual([]);
  });

  it("includes descendant vibes but not slug look-alikes", () => {
    const ids1 = vibeWithDescendants(vibes, 1);
    expect([...ids1].sort()).toEqual([1, 2]);
    expect(run({ vibeIds: ids1 })).toEqual([1, 2]);
  });

  it("counts overlapping tracks once per branch and can browse direct tracks", () => {
    const counts = vibeCounts([...tracks, track(7, { vibes: [1, 2] })], vibes);
    expect(counts.direct.get(1)).toBe(2);
    expect(counts.branch.get(1)).toBe(3);
    expect(run({ vibeIds: vibeWithDescendants(vibes, 1, false) })).toEqual([1]);
  });

  it("filters by verdict, missing, and needs review", () => {
    expect(run({ verdicts: ["suspect", "warning"] })).toEqual([5, 6]);
    expect(run({ verdicts: ["unchecked"] })).toEqual([1, 2, 3, 4]);
    expect(run({ missing: "missing" })).toEqual([4]);
    expect(run({ needsReview: true })).toEqual([5]);
    expect(run({ damagedIds: new Set([2, 6]) })).toEqual([2, 6]);
    expect(run({ padded: true })).toEqual([6]);
    expect(isPadded(tracks[5])).toBe(true);
    expect(isPadded(tracks[4])).toBe(false);
    expect(isPadded(tracks[0])).toBe(false);
    expect(needsReview(tracks[5])).toBe(false);
  });
});

describe("selectionReducer", () => {
  const order = [10, 20, 30, 40, 50];

  it("selects, toggles, and selects ranges from the anchor", () => {
    let s = selectionReducer(EMPTY_SELECTION, { type: "select", id: 20 });
    s = selectionReducer(s, { type: "range", id: 40, order });
    expect([...s.selected]).toEqual([20, 30, 40]);
    expect(s.cursor).toBe(40);
    s = selectionReducer(s, { type: "range", id: 10, order });
    expect([...s.selected]).toEqual([10, 20]);
    s = selectionReducer(s, { type: "toggle", id: 50 });
    expect(selectedInOrder(s, order)).toEqual([10, 20, 50]);
    s = selectionReducer(s, { type: "toggle", id: 10 });
    expect(selectedInOrder(s, order)).toEqual([20, 50]);
  });

  it("moves the cursor and extends with shift", () => {
    let s = selectionReducer(EMPTY_SELECTION, {
      type: "move",
      delta: 1,
      order,
      extend: false,
    });
    expect(s.cursor).toBe(10);
    s = selectionReducer(s, { type: "move", delta: 1, order, extend: true });
    s = selectionReducer(s, { type: "move", delta: 1, order, extend: true });
    expect(selectedInOrder(s, order)).toEqual([10, 20, 30]);
    s = selectionReducer(s, { type: "move", delta: -1, order, extend: true });
    expect(selectedInOrder(s, order)).toEqual([10, 20]);
    s = selectionReducer(s, { type: "move", delta: 100, order, extend: false });
    expect(s.cursor).toBe(50);
    expect([...s.selected]).toEqual([50]);
  });

  it("starts from the end when moving up with no cursor", () => {
    const s = selectionReducer(EMPTY_SELECTION, {
      type: "move",
      delta: -1,
      order,
      extend: false,
    });
    expect(s.cursor).toBe(50);
  });

  it("selects all and clears", () => {
    let s = selectionReducer(EMPTY_SELECTION, { type: "all", order });
    expect(s.selected.size).toBe(5);
    s = selectionReducer(s, { type: "clear" });
    expect(s).toBe(EMPTY_SELECTION);
  });
});

describe("waveform math", () => {
  it("converts between time and x and clamps", () => {
    expect(timeToX(30, 120, 600)).toBe(150);
    expect(xToTime(150, 600, 120)).toBe(30);
    expect(timeToX(500, 120, 600)).toBe(600);
    expect(xToTime(-10, 600, 120)).toBe(0);
    expect(timeToX(10, 0, 600)).toBe(0);
    expect(xToTime(10, 0, 120)).toBe(0);
    expect(clampTime(-5, 100)).toBe(0);
    expect(clampTime(105, 100)).toBe(100);
  });

  it("sizes the backing store for HiDPI", () => {
    expect(canvasSize(300, 40, 2)).toEqual({ width: 600, height: 80 });
    expect(canvasSize(300.4, 40, 0)).toEqual({ width: 300, height: 40 });
  });

  it("resamples peaks keeping the extremes", () => {
    const buckets: [number, number][] = [
      [-0.1, 0.2],
      [-0.5, 0.1],
      [-0.2, 0.9],
      [-0.3, 0.3],
    ];
    expect(resamplePeaks(buckets, 2)).toEqual([
      [-0.5, 0.2],
      [-0.3, 0.9],
    ]);
    expect(resamplePeaks(buckets, 8)).toHaveLength(8);
    expect(resamplePeaks(buckets, 8)[7]).toEqual([-0.3, 0.3]);
    expect(resamplePeaks([], 8)).toEqual([]);
  });

  it("maps number keys to fractions", () => {
    expect(digitFraction("1")).toBe(0.1);
    expect(digitFraction("9")).toBe(0.9);
    expect(digitFraction("0")).toBeNull();
  });
});

describe("fuzzy matching", () => {
  it("needs the query as a subsequence", () => {
    expect(fuzzyScore("ddp", "Dubs/Deep")).not.toBeNull();
    expect(fuzzyScore("xyz", "Dubs/Deep")).toBeNull();
  });

  it("ranks prefixes and level starts first", () => {
    const paths = ["Peak Time/Deep", "Deep", "Dubs/Deep", "Ambient"];
    expect(fuzzyRank("deep", paths, (p) => p)).toEqual([
      "Deep",
      "Dubs/Deep",
      "Peak Time/Deep",
    ]);
    expect(fuzzyRank("pt", paths, (p) => p)[0]).toBe("Peak Time/Deep");
    expect(fuzzyRank("", paths, (p) => p)).toEqual(paths);
  });
});

describe("vibe paths", () => {
  it("normalizes whitespace like the backend", () => {
    expect(parseVibePath("  Dubs /  Deep   Cuts ")).toEqual({
      ok: true,
      path: "Dubs/Deep Cuts",
      segments: ["Dubs", "Deep Cuts"],
    });
  });

  it("rejects text that would break sync targets", () => {
    for (const bad of [
      "",
      "  ",
      "Dubs//Deep",
      "/Dubs",
      "a%%b",
      "#tag",
      "a:b",
      "a\\b",
      "a\u0007b",
    ]) {
      expect(parseVibePath(bad).ok, bad).toBe(false);
    }
    expect(parseVibePath("x".repeat(201)).ok).toBe(false);
    expect(parseVibePath("Drum & Bass/90s").ok).toBe(true);
  });

  it("compares by slug", () => {
    expect(vibeSlug("Dubs/Deep  Cuts")).toBe("dubs/deep-cuts");
  });

  it("builds a tree with children after parents", () => {
    const tree = vibeTree([
      vibe(3, "Dubs/Deep"),
      vibe(1, "Dubs-x"),
      vibe(2, "Dubs"),
      vibe(4, "Ambient"),
    ]);
    expect(tree.map((n) => [n.vibe.path, n.depth, n.hasChildren])).toEqual([
      ["Ambient", 0, false],
      ["Dubs", 0, true],
      ["Dubs/Deep", 1, false],
      ["Dubs-x", 0, false],
    ]);
  });
});

describe("frequency axis", () => {
  it("labels 0 and Nyquist and steps by whole kHz like Spek", () => {
    const labels = (rate: number, height: number) =>
      frequencyTicks(rate, false, height).map((t) => t.label);
    // 5 kHz steps when 2 kHz would leave under 30px between labels.
    expect(labels(44_100, 200)).toEqual(["0", "5", "10", "15", "20", "22.05"]);
    // 2 kHz steps in a tall image.
    expect(labels(44_100, 400)).toEqual([
      "0",
      "2",
      "4",
      "6",
      "8",
      "10",
      "12",
      "14",
      "16",
      "18",
      "20",
      "22.05",
    ]);
    expect(labels(96_000, 200)).toEqual(["0", "10", "20", "30", "40", "48"]);
    const ticks = frequencyTicks(44_100, false, 200);
    expect(ticks[0]).toEqual({ hz: 0, label: "0", fraction: 0 });
    expect(ticks.at(-1)?.fraction).toBe(1);
  });

  it("drops a step tick that would crowd the top label", () => {
    // 20 kHz is under 12px from 22.05 kHz in a 100px image.
    const labels = frequencyTicks(44_100, false, 100).map((t) => t.label);
    expect(labels).toEqual(["0", "10", "22.05"]);
  });

  it("spans 20 Hz to Nyquist on a log scale", () => {
    const ticks = frequencyTicks(44_100, true);
    expect(ticks.map((t) => t.label)).toEqual([
      "0.05",
      "0.1",
      "0.2",
      "0.5",
      "1",
      "2",
      "5",
      "10",
      "20",
    ]);
    expect(frequencyFraction(20, 44_100, true)).toBe(0);
    expect(frequencyFraction(22_050, 44_100, true)).toBeCloseTo(1);
    expect(frequencyFraction(16_000, 44_100, false)).toBeCloseTo(
      16_000 / 22_050,
    );
  });
});

describe("spectrogram time axis", () => {
  it("labels both ends and picks a step that leaves room", () => {
    const labels = (seconds: number, width: number) =>
      timeTicks(seconds, width).map((t) => t.label);
    // 250px for 3:07: 20 s steps are 27px apart, too tight; 30 s fit.
    expect(labels(187, 250)).toEqual([
      "0:00",
      "0:30",
      "1:00",
      "1:30",
      "2:00",
      "2:30",
      "3:07",
    ]);
    expect(labels(30, 250)).toEqual([
      "0:00",
      "0:05",
      "0:10",
      "0:15",
      "0:20",
      "0:25",
      "0:30",
    ]);
    const ticks = timeTicks(187, 250);
    expect(ticks[0].fraction).toBe(0);
    expect(ticks.at(-1)?.fraction).toBe(1);
    expect(ticks[1].fraction).toBeCloseTo(30 / 187);
  });

  it("has no ticks without a duration", () => {
    expect(timeTicks(0, 250)).toEqual([]);
    expect(timeTicks(Number.NaN, 250)).toEqual([]);
  });

  it("formats minutes without wrapping at an hour", () => {
    expect(clockLabel(5)).toBe("0:05");
    expect(clockLabel(3725)).toBe("62:05");
  });
});

describe("spectrogram level scale and palette", () => {
  it("labels 0 dB at the top down to -120 dB", () => {
    const ticks = levelTicks(200);
    expect(ticks[0]).toEqual({ fraction: 0, label: "0 dB" });
    expect(ticks.at(-1)).toEqual({ fraction: 1, label: "-120 dB" });
    expect(ticks.map((t) => t.label)).toEqual([
      "0 dB",
      "-20 dB",
      "-40 dB",
      "-60 dB",
      "-80 dB",
      "-100 dB",
      "-120 dB",
    ]);
  });

  it("matches Spek's SoX palette", () => {
    expect(soxColour(0)).toEqual([0, 0, 0]);
    expect(soxColour(0.1)).toEqual([0, 0, 64]);
    expect(soxColour(0.3)).toEqual([110, 0, 128]);
    expect(soxColour(0.5)).toEqual([210, 0, 64]);
    expect(soxColour(0.7)).toEqual([254, 124, 0]);
    expect(soxColour(0.85)).toEqual([255, 243, 81]);
    expect(soxColour(1)).toEqual([255, 255, 255]);
    expect(levelColour(-120)).toEqual([0, 0, 0]);
    expect(levelColour(0)).toEqual([255, 255, 255]);
    expect(levelColour(-300)).toEqual([0, 0, 0]);
  });
});

describe("formatting", () => {
  it("shows keys in Camelot and explains where they came from", () => {
    const keyBpm = mockKeyBpm(128, "8A", "file", [
      { source: "rekordbox", bpm: 64, key: "4A" },
    ]);
    expect(formatKey(keyBpm)).toBe("8A");
    expect(keyBpmTitle(keyBpm, "key")).toBe(
      "Am · 1m\nFrom file tags\nRekordbox says 4A",
    );
    expect(keyBpmTitle(keyBpm, "bpm")).toBe(
      "From file tags\nRekordbox says 64",
    );
    const unreadable = mockKeyBpm(null, "Energy 6");
    expect(formatKey(unreadable)).toBe("Energy 6");
    expect(formatKey(mockKeyBpm(null, null))).toBe("");
  });

  it("names the analysis behind a beat grid and the reason to check it", () => {
    expect(gridSourceTitle("beat_this_small_coreml")).toBe(
      "Beat This! analysis",
    );
    expect(
      gridSourceTitle("beat_this_small_coreml+apple_music_understanding"),
    ).toContain("Music Understanding beats and bars");
    expect(gridSourceTitle("apple_music_understanding")).toBe(
      "Music Understanding beat analysis",
    );
    expect(gridSourceTitle("dsp_fallback")).toBe("DSP beat analysis");
    const flagged = {
      ...mockKeyBpm(128, "8A"),
      bpm_review: "beats_disagree" as const,
    };
    expect(keyBpmTitle(flagged, "bpm")).toContain("Check the beat grid by ear");
  });

  it("formats durations, BPM, and audio detail", () => {
    expect(formatDuration(187_000)).toBe("3:07");
    expect(formatDuration(3_723_000)).toBe("1:02:03");
    expect(formatDuration(null)).toBe("");
    expect(formatBpm(128)).toBe("128");
    expect(formatBpm(127.96)).toBe("128.0");
    expect(formatBpm(null)).toBe("");
    expect(
      formatAudio({
        format: "mp3",
        bitrate_kbps: 320,
        sample_rate_hz: 44_100,
        bit_depth: null,
        channels: 2,
        duration_ms: 1,
      }),
    ).toEqual({ label: "MP3", detail: "320k" });
    expect(
      formatAudio({
        format: "flac",
        bitrate_kbps: null,
        sample_rate_hz: 44_100,
        bit_depth: 24,
        channels: 2,
        duration_ms: 1,
      }),
    ).toEqual({ label: "FLAC", detail: "44.1/24" });
  });
});
