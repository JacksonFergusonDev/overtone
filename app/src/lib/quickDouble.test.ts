import { describe, expect, it } from "vitest";
import { track as fixtureTrack, vibe } from "../test/fixtures";
import {
  TRANSITION_PRESET_ORDER,
  checkCamelotCompatibility,
  defaultTransitionConfig,
  echoDivisionBarFraction,
  evaluateTransition,
  foldTempo,
  formatTransitionDuration,
  holdControls,
  isTransitionCustomized,
  rankDeckBCandidates,
  timelineToTrackSec,
  transitionWindowBars,
  bassStripAlpha,
  eqAngleFromGain,
  eqBlendFitNote,
  eqGainFromAngle,
} from "./quickDouble";
import type { MusicSummary, Track, TransitionCurve } from "./types";

function makeTrack(
  id: number,
  title: string,
  bpm: number | null,
  camelot: string | null,
  missing = false,
): Track {
  return fixtureTrack(id, {
    title,
    bpm,
    key: camelot,
    missing,
  });
}

describe("quickDouble helpers", () => {
  it("checks Camelot wheel adjacency across fifths and relative modes", () => {
    expect(checkCamelotCompatibility("8A", "8A")).toEqual({
      harmonic: true,
      sameKey: true,
      label: "Same key",
    });
    expect(checkCamelotCompatibility("12A", "1A").harmonic).toBe(true);
    expect(checkCamelotCompatibility("1A", "12A").harmonic).toBe(true);
    expect(checkCamelotCompatibility("8A", "8B")).toEqual({
      harmonic: true,
      sameKey: false,
      label: "Relative",
    });
    expect(checkCamelotCompatibility("8A", "3A").harmonic).toBe(false);
    expect(checkCamelotCompatibility("8A", null).harmonic).toBeNull();
  });

  it("folds half-time and double-time BPMs cleanly", () => {
    const half = foldTempo(174, 87);
    expect(half.octaveFactor).toBe(2);
    expect(half.foldedBpm).toBe(174);
    expect(half.stretchPct).toBeCloseTo(0, 4);

    const dbl = foldTempo(86, 174);
    expect(dbl.octaveFactor).toBe(0.5);
    expect(dbl.foldedBpm).toBe(87);
    expect(dbl.stretchPct).toBeCloseTo((86 / 87 - 1) * 100, 3);
  });

  it("ranks harmonic close-tempo candidates first and filters missing tracks", () => {
    const a = makeTrack(1, "Anchor", 174, "8A");
    const best = makeTrack(2, "Half-time Match", 87, "8A");
    const adjacent = makeTrack(3, "Fifth Roller", 172, "9A");
    const clash = makeTrack(4, "Far Clash", 128, "2B");
    const missing = makeTrack(5, "Missing Dub", 174, "8A", true);

    const map = new Map<number, Track>([
      [a.id, a],
      [best.id, best],
      [adjacent.id, adjacent],
      [clash.id, clash],
      [missing.id, missing],
    ]);
    const music = new Map<number, MusicSummary>();

    const all = rankDeckBCandidates(a, map, [1, 2, 3, 4, 5], music, {
      harmonicOnly: false,
      withinSixPct: false,
      query: "",
    });
    expect(all.map((c) => c.track.id)).toEqual([2, 3, 4]);

    const strict = rankDeckBCandidates(a, map, [1, 2, 3, 4, 5], music, {
      harmonicOnly: true,
      withinSixPct: true,
      query: "",
    });
    expect(strict.map((c) => c.track.id)).toEqual([2, 3]);
  });

  it("maps shared timeline timestamps to original Deck B track time with tempo scale and bar shift", () => {
    // Deck A: 120 BPM (2.0 s/bar), drop at timeline 32.0 s.
    // Deck B: 100 BPM (2.4 s/bar, sped up 1.2x), anchor at 48.0 s.
    expect(timelineToTrackSec(32, 32, 48, 2.0, 2.4, 0, 0)).toBeCloseTo(48, 5);
    // +1 timeline bar (+2.0 s) advances +1 Deck B bar (+2.4 s -> 50.4 s).
    expect(timelineToTrackSec(34, 32, 48, 2.0, 2.4, 0, 0)).toBeCloseTo(50.4, 5);
    // Shifting Deck B +1 bar later means Deck B's drop hits at timeline 34.0 s.
    expect(timelineToTrackSec(34, 32, 48, 2.0, 2.4, 1, 0)).toBeCloseTo(48, 5);
  });

  it("moves Deck A's platter and loop as the audio engine does", () => {
    const at = (preset: "backspin" | "brake" | "loop_roll", bar: number) =>
      evaluateTransition(defaultTransitionConfig(preset), bar, 2, "a", null).a;

    // Halfway through a 1-bar brake the platter runs at half speed.
    expect(at("brake", -0.5).platterSpeed).toBeCloseTo(0.5, 10);
    expect(at("brake", -0.5).sourceOffsetBars).toBeCloseTo(-0.125, 10);
    // The throw ends in 4x reverse.
    expect(at("backspin", -0.5 + 0.15 * 0.5).platterSpeed).toBeCloseTo(-4, 10);
    // A loop jumps back with the platter still turning.
    expect(at("loop_roll", -0.4)).toMatchObject({
      loopBars: 0.125,
      platterSpeed: 1,
      sourceOffsetBars: -0.5,
    });
    // Both go back to normal once the cut has shut the fader.
    expect(at("brake", 0.5)).toMatchObject({
      fader: 0,
      platterSpeed: 1,
      sourceOffsetBars: 0,
    });
  });

  it("matches Rust DoubleTransitionConfig::for_preset defaults", () => {
    // `E` cycles the presets in the order the controls group them.
    expect(TRANSITION_PRESET_ORDER).toEqual([
      "breakdown_blend",
      "extended_phrase",
      "eq_blend",
      "filter_sweep",
      "drop_switchup",
      "double_drop",
      "echo_out_wash",
      "echo_out",
      "reverb_out",
      "backspin",
      "brake",
      "loop_roll",
    ]);

    expect(defaultTransitionConfig("breakdown_blend")).toEqual({
      preset: "breakdown_blend",
      anchor: "pre_drop",
      duration_bars: 16,
      curve: "equal_power",
      filter_sweep: 0.35,
      filter_resonance: 0.15,
      echo_division: "half",
      echo_wet: 0,
      echo_feedback: 0.4,
      reverb_wet: 0.18,
      reverb_decay: 0.55,
      vocal_ducking: false,
      eq_swap_bars: 0,
    });
    expect(defaultTransitionConfig("drop_switchup")).toMatchObject({
      anchor: "pre_drop",
      duration_bars: 4,
      curve: "step_cut",
      filter_sweep: 0.25,
      echo_wet: 0.18,
    });
    expect(defaultTransitionConfig("double_drop")).toMatchObject({
      anchor: "pre_drop",
      duration_bars: 8,
      curve: "linear",
      filter_sweep: 0,
      echo_wet: 0,
      reverb_wet: 0,
    });
    expect(defaultTransitionConfig("extended_phrase")).toMatchObject({
      anchor: "straddle_drop",
      duration_bars: 16,
      curve: "s_curve",
      filter_sweep: 0.45,
    });
    expect(defaultTransitionConfig("filter_sweep")).toMatchObject({
      anchor: "pre_drop",
      duration_bars: 8,
      curve: "exponential",
      filter_sweep: 0.78,
      filter_resonance: 0.42,
    });
    expect(defaultTransitionConfig("echo_out_wash")).toMatchObject({
      anchor: "pre_drop",
      duration_bars: 4,
      curve: "exponential",
      echo_division: "three_quarter",
      echo_wet: 0.65,
      echo_feedback: 0.58,
      reverb_wet: 0.48,
      reverb_decay: 0.72,
    });

    expect(defaultTransitionConfig("eq_blend")).toMatchObject({
      anchor: "pre_drop",
      duration_bars: 8,
      curve: "linear",
      filter_sweep: 0,
      echo_wet: 0,
      reverb_wet: 0,
      eq_swap_bars: 0,
    });

    for (const preset of TRANSITION_PRESET_ORDER) {
      expect(isTransitionCustomized(defaultTransitionConfig(preset))).toBe(
        false,
      );
    }
    expect(
      isTransitionCustomized({
        ...defaultTransitionConfig("double_drop"),
        vocal_ducking: true,
      }),
    ).toBe(false);
    expect(
      isTransitionCustomized({
        ...defaultTransitionConfig("double_drop"),
        duration_bars: 16,
      }),
    ).toBe(true);
  });

  it("maps EQ knob angles to band gains and back", () => {
    expect(eqGainFromAngle(0)).toBe(1);
    expect(eqGainFromAngle(-150)).toBe(0);
    expect(eqGainFromAngle(-30)).toBeCloseTo(0.64, 10);
    expect(eqGainFromAngle(90)).toBe(1);
    for (let angle = -150; angle <= 0; angle += 5) {
      expect(eqAngleFromGain(eqGainFromAngle(angle))).toBeCloseTo(angle, 8);
    }
  });

  it("covers all three moves of an EQ blend and keeps them in the timeline", () => {
    const blend = defaultTransitionConfig("eq_blend");
    expect(transitionWindowBars(blend)).toEqual([-8, 8]);
    expect(transitionWindowBars({ ...blend, eq_swap_bars: 8 })).toEqual([
      -8, 16,
    ]);
    const longest = { ...blend, duration_bars: 16, eq_swap_bars: 16 };
    for (const anchor of ["pre_drop", "straddle_drop", "post_drop"] as const) {
      expect(transitionWindowBars({ ...longest, anchor })).toEqual([-16, 32]);
    }
    expect(isTransitionCustomized({ ...blend, eq_swap_bars: 4 })).toBe(true);
  });

  it("says where a moved EQ swap now starts", () => {
    const blend = defaultTransitionConfig("eq_blend");
    const note = (
      anchor: "pre_drop" | "straddle_drop" | "post_drop",
      duration_bars: number,
      eq_swap_bars: number,
    ) => eqBlendFitNote({ ...blend, anchor, duration_bars, eq_swap_bars });

    expect(note("pre_drop", 16, 16)).toBeNull();
    expect(note("straddle_drop", 8, 16)).toBeNull();
    expect(note("post_drop", 8, 16)).toBeNull();
    expect(note("straddle_drop", 16, 0)).toBeNull();
    expect(note("post_drop", 16, 0)).toBeNull();
    expect(note("straddle_drop", 16, 8)).toBe(
      "Moved to fit: EQ swap starts on the drop",
    );
    expect(note("post_drop", 16, 4)).toBe(
      "Moved to fit: EQ swap starts 12 bars after the drop",
    );
    expect(note("post_drop", 16, 16)).toBe(
      "Moved to fit: EQ swap starts on the drop",
    );
    expect(
      eqBlendFitNote(defaultTransitionConfig("extended_phrase")),
    ).toBeNull();
  });

  it("fades the bass strip with an EQ blend's Low knob only", () => {
    expect(bassStripAlpha("double_drop", 0.5)).toBe(0);
    expect(bassStripAlpha("double_drop", 0.51)).toBe(0.9);
    expect(bassStripAlpha("eq_blend", 0)).toBe(0);
    expect(bassStripAlpha("eq_blend", 0.25)).toBeCloseTo(0.45, 10);
    expect(bassStripAlpha("eq_blend", 1)).toBe(0.9);
  });

  it("computes transitionWindowBars for all anchors and formats durations/echo divisions", () => {
    expect(
      transitionWindowBars({
        ...defaultTransitionConfig("double_drop"),
        anchor: "pre_drop",
        duration_bars: 8,
      }),
    ).toEqual([-8, 0]);
    expect(
      transitionWindowBars({
        ...defaultTransitionConfig("extended_phrase"),
        anchor: "straddle_drop",
        duration_bars: 16,
      }),
    ).toEqual([-8, 8]);
    expect(
      transitionWindowBars({
        ...defaultTransitionConfig("double_drop"),
        anchor: "post_drop",
        duration_bars: 4,
      }),
    ).toEqual([0, 4]);

    expect(formatTransitionDuration(0)).toBe("Cut");
    expect(formatTransitionDuration(0.25)).toBe("1 beat");
    expect(formatTransitionDuration(0.5)).toBe("2 beats");
    expect(formatTransitionDuration(16)).toBe("16b");

    expect(echoDivisionBarFraction("quarter")).toBeCloseTo(1 / 16, 6);
    expect(echoDivisionBarFraction("dotted_eighth")).toBeCloseTo(3 / 32, 6);
    expect(echoDivisionBarFraction("half")).toBeCloseTo(1 / 8, 6);
    expect(echoDivisionBarFraction("three_quarter")).toBeCloseTo(3 / 16, 6);
    expect(echoDivisionBarFraction("one_bar")).toBe(1);
  });

  it("evaluates all 6 transition presets, curves, bass ownership, and solo cleanly", () => {
    const barSec = 1.38; // ~174 BPM

    // Breakdown Blend: equal-power midpoint + middle reverb glue + final 25% HPF on A.
    const bb = defaultTransitionConfig("breakdown_blend");
    const bbMid = evaluateTransition(bb, -8, barSec, "a", null);
    expect(bbMid.a.fader).toBeCloseTo(Math.SQRT1_2, 4);
    expect(bbMid.b.fader).toBeCloseTo(Math.SQRT1_2, 4);
    expect(bbMid.a.reverbSend).toBeCloseTo(0.18, 4);
    expect(bbMid.a.filter).toBeCloseTo(0, 4);
    const bbLate = evaluateTransition(bb, -1, barSec, "a", null);
    expect(bbLate.a.filter).toBeGreaterThan(0.2);
    expect(bbLate.b.low).toBeCloseTo(1, 4);

    // Drop Switchup: A full + HPF buildup + late echo kiss, B teases 0..0.55, cuts at Drop 0.
    const sw = defaultTransitionConfig("drop_switchup");
    const swPre = evaluateTransition(sw, -0.5, barSec, "a", null);
    expect(swPre.a.fader).toBeCloseTo(1, 4);
    expect(swPre.a.filter).toBeGreaterThan(0.1);
    expect(swPre.a.echoSend).toBeGreaterThan(0.05);
    expect(swPre.b.fader).toBeGreaterThan(0.4);
    expect(swPre.b.fader).toBeLessThan(0.56);
    expect(swPre.b.low).toBe(0);
    const swDrop = evaluateTransition(sw, 0.1, barSec, "a", null);
    expect(swDrop.a.fader).toBe(0);
    expect(swDrop.b.fader).toBe(1);
    expect(swDrop.b.low).toBe(1);

    // Double Drop: B rises with Low killed pre-drop; post-drop both full and bassOwner owns Low.
    const dd = defaultTransitionConfig("double_drop");
    const ddMid = evaluateTransition(dd, -4, barSec, "a", null);
    expect(ddMid.a.fader).toBe(1);
    expect(ddMid.b.fader).toBeCloseTo(0.5, 4);
    expect(ddMid.b.low).toBe(0);
    const ddDropA = evaluateTransition(dd, 2, barSec, "a", null);
    expect(ddDropA.a.fader).toBe(1);
    expect(ddDropA.b.fader).toBe(1);
    expect(ddDropA.a.low).toBe(1);
    expect(ddDropA.b.low).toBe(0);
    const ddDropB = evaluateTransition(dd, 2, barSec, "b", null);
    expect(ddDropB.a.low).toBe(0);
    expect(ddDropB.b.low).toBe(1);

    // Extended Phrase: B enters pre-drop with LPF opening, Low swaps at Drop 0, A eases out post-drop.
    const ep = defaultTransitionConfig("extended_phrase");
    const epPre = evaluateTransition(ep, -4, barSec, "a", null);
    expect(epPre.a.low).toBe(1);
    expect(epPre.b.low).toBe(0);
    expect(epPre.b.filter).toBeLessThan(-0.1);
    const epPost = evaluateTransition(ep, 4, barSec, "a", null);
    expect(epPost.a.low).toBe(0);
    expect(epPost.b.low).toBe(1);
    expect(epPost.a.fader).toBeCloseTo(0.5, 4);
    expect(epPost.b.fader).toBe(1);

    // Filter Sweep: A HPF positive, B LPF negative inside window.
    const fs = defaultTransitionConfig("filter_sweep");
    const fsMid = evaluateTransition(fs, -4, barSec, "a", null);
    expect(fsMid.a.filter).toBeGreaterThan(0.1);
    expect(fsMid.b.filter).toBeLessThan(-0.1);

    // Echo Out Wash: A echo/reverb sends ramp up before Drop 0, then dry + sends cut at Drop 0.
    const ew = defaultTransitionConfig("echo_out_wash");
    const ewPre = evaluateTransition(ew, -0.5, barSec, "a", null);
    expect(ewPre.a.echoSend).toBeGreaterThan(0.4);
    expect(ewPre.a.reverbSend).toBeGreaterThan(0.3);
    expect(ewPre.a.filter).toBeGreaterThan(0.1);
    const ewPost = evaluateTransition(ew, 0.1, barSec, "a", null);
    expect(ewPost.a.fader).toBe(0);
    expect(ewPost.a.echoSend).toBe(0);
    expect(ewPost.a.reverbSend).toBe(0);
    expect(ewPost.b.fader).toBe(1);

    // Solo overrides transition evaluation.
    const soloA = evaluateTransition(ew, 2, barSec, "b", "a");
    expect(soloA.a.fader).toBe(1);
    expect(soloA.b.fader).toBe(0);

    // All curves produce monotonic values in [0, 1].
    const curves: TransitionCurve[] = [
      "linear",
      "equal_power",
      "s_curve",
      "exponential",
      "step_cut",
    ];
    for (const curve of curves) {
      const cfg = { ...dd, curve };
      const early = evaluateTransition(cfg, -6, barSec, "a", null).b.fader;
      const late = evaluateTransition(cfg, -2, barSec, "a", null).b.fader;
      expect(early).toBeGreaterThanOrEqual(0);
      expect(late).toBeLessThanOrEqual(1);
      expect(late).toBeGreaterThanOrEqual(early);
    }
  });

  it("does not fold unrelated tempos into double-time and falls back to resolvedBpmA", () => {
    // 175 BPM DnB vs 128 BPM house should stay 1.0x rather than doubling 128 -> 256 (-31.6%).
    const unrelated = foldTempo(175, 128);
    expect(unrelated.octaveFactor).toBe(1);
    expect(unrelated.stretchPct).toBeGreaterThan(30);

    // Real half-time pairing (174 vs 87) still folds cleanly.
    const halftime = foldTempo(174, 87);
    expect(halftime.octaveFactor).toBe(2);
    expect(Math.abs(halftime.stretchPct)).toBeLessThan(0.1);

    // When Deck A lacks a tag BPM in SQLite, resolvedBpmA still enables ±6% filtering.
    const deckA = makeTrack(10, "Untagged DnB", null, "8A");
    const matching = makeTrack(11, "174 Match", 174, "8A");
    const house = makeTrack(12, "128 House", 128, "8A");
    const map = new Map([
      [10, deckA],
      [11, matching],
      [12, house],
    ]);
    const filtered = rankDeckBCandidates(
      deckA,
      map,
      [10, 11, 12],
      new Map(),
      { harmonicOnly: false, withinSixPct: true, query: "" },
      175,
    );
    expect(filtered.map((c) => c.track.id)).toEqual([11]);
  });
});

it("scopes Deck B to direct shared membership or a selected subtree", () => {
  const deckA = { ...makeTrack(1, "A", 174, "8A"), vibes: [2, 4] };
  const sameLeaf = { ...makeTrack(2, "Same leaf", 174, "8A"), vibes: [2] };
  const sibling = { ...makeTrack(3, "Sibling", 174, "8A"), vibes: [3] };
  const direct = { ...makeTrack(4, "Parent only", 174, "8A"), vibes: [1] };
  const otherShared = {
    ...makeTrack(5, "Other shared vibe", 174, "8A"),
    vibes: [4],
  };
  const library = [deckA, sameLeaf, sibling, direct, otherShared];
  const tracks = new Map(library.map((track) => [track.id, track]));
  const order = library.map((track) => track.id);
  const vibes = [
    vibe(1, "DnB"),
    vibe(2, "DnB/Rollers"),
    vibe(3, "DnB/Liquid"),
    vibe(4, "Warmup"),
  ];
  const filters = { query: "", withinSixPct: false, harmonicOnly: false };
  const rank = (
    scope: Parameters<typeof rankDeckBCandidates>[4]["vibeScope"],
    a = deckA,
  ) =>
    rankDeckBCandidates(
      a,
      tracks,
      order,
      new Map(),
      { ...filters, vibeScope: scope },
      null,
      vibes,
    )
      .map(({ track }) => track.id)
      .sort();

  expect(rank({ kind: "shared" })).toEqual([2, 5]);
  expect(rank({ kind: "shared" }, { ...deckA, vibes: [] })).toEqual([]);
  expect(rank({ kind: "branch", vibeId: 1, includeDescendants: true })).toEqual(
    [2, 3, 4],
  );
  expect(
    rank({ kind: "branch", vibeId: 1, includeDescendants: false }),
  ).toEqual([4]);
  vibes[1] = vibe(2, "Warmup/Rollers");
  expect(rank({ kind: "branch", vibeId: 1, includeDescendants: true })).toEqual(
    [3, 4],
  );
  expect(rank({ kind: "branch", vibeId: 2, includeDescendants: true })).toEqual(
    [2],
  );
  expect(
    rank({ kind: "branch", vibeId: 99, includeDescendants: true }),
  ).toEqual([]);
});

describe("drawing a transition with a move left out", () => {
  const played = evaluateTransition(
    defaultTransitionConfig("eq_blend"),
    0,
    1.9,
    "b",
    null,
  ).a;

  it("changes only the held control, on its deck, for its bars", () => {
    const held = [
      { deck: "a", control: "low", from_bar: -1, to_bar: 2, value: 1 },
    ] as const;
    expect(holdControls(played, "a", 0, held)).toEqual({ ...played, low: 1 });
    expect(holdControls(played, "a", -1.5, held)).toEqual(played);
    expect(holdControls(played, "a", 2, held)).toEqual(played);
    expect(holdControls(played, "b", 0, held)).toEqual(played);
  });

  it("holds a send under its drawn name", () => {
    const held = [
      { deck: "a", control: "echo", from_bar: -1, to_bar: 1, value: 0 },
    ] as const;
    expect(holdControls({ ...played, echoSend: 0.8 }, "a", 0, held)).toEqual({
      ...played,
      echoSend: 0,
    });
  });
});
