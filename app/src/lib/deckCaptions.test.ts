import { describe, expect, it } from "vitest";
import type { DeckMove } from "../bindings/DeckMove";
import movesByPreset from "../dev/deckMoves.json";
import {
  CAPTIONS,
  captionsAt,
  captionText,
  idleText,
  loopRange,
  MIN_SEC,
  MOST_CAPTIONS,
  scheduleCaptions,
  secAt,
  stepFrom,
  stopReached,
  stopsOf,
  stopTargetSec,
  type CaptionSpan,
  type Timing,
} from "./deckCaptions";

const presets = movesByPreset as unknown as Record<string, DeckMove[]>;

/** 174 BPM, with the mock's 16 bars before the drop and 32 after. */
const timing: Timing = {
  dropSec: 16 * (240 / 174),
  barSec: 240 / 174,
  durationSec: 48 * (240 / 174),
};

const move = (over: Partial<DeckMove>): DeckMove => ({
  kind: "low_off",
  deck: "a",
  nth: 0,
  targets: [{ deck: "a", control: "low" }],
  start_bar: 0,
  end_bar: 0,
  from: 0,
  to: -150,
  instant: true,
  ...over,
});

/** What shows, sampled every 10 ms, as `index@lane`. */
function sampled(spans: CaptionSpan[]) {
  const out: string[][] = [];
  for (let sec = 0; sec < timing.durationSec; sec += 0.01) {
    out.push(captionsAt(spans, sec).map((s) => `${s.index}@${s.lane}`));
  }
  return out;
}

describe("choosing captions over time", () => {
  const cases = Object.entries(presets);

  it.each(cases)(
    "%s shows at most two, each once, long enough to read",
    (_, moves) => {
      const spans = scheduleCaptions(moves, timing);
      for (const at of sampled(spans)) {
        expect(at.length).toBeLessThanOrEqual(MOST_CAPTIONS);
        expect(new Set(at.map((k) => k.split("@")[1])).size).toBe(at.length);
      }
      for (const span of spans) {
        expect(span.to - span.from).toBeGreaterThanOrEqual(MIN_SEC - 0.01);
      }
      // No flicker: a caption that leaves doesn't blink straight back.
      for (const span of spans) {
        const again = spans.filter(
          (other) => other.index === span.index && other.from > span.from,
        );
        for (const other of again) {
          expect(other.from - span.to).toBeGreaterThan(0.5);
        }
      }
    },
  );

  it("captions every move but those crowded out by two others", () => {
    const left = cases.flatMap(([preset, moves]) => {
      const spans = scheduleCaptions(moves, timing);
      const shown = new Set(spans.map((span) => span.index));
      return moves
        .filter((_, i) => !shown.has(i))
        .map((m) => `${preset}: ${m.kind} ${m.deck}`);
    });
    // The list of moves still has these.
    expect(left.sort()).toEqual([
      "breakdown_blend: crossfade b",
      "echo_out_wash: fader_down a",
      "echo_out_wash: high_pass_rising a",
      "eq_blend: mid_high_cut a",
      "eq_blend: mid_high_restore b",
    ]);
  });

  it("shows a cut of 30 ms a bar ahead and for long enough to read", () => {
    const cut = move({ kind: "cut", deck: "b" });
    const [span] = scheduleCaptions([cut], timing);
    expect(span.from).toBeCloseTo(timing.dropSec - timing.barSec);
    expect(span.to).toBeGreaterThan(timing.dropSec + 0.9);
    // A move at the very start still gets its time.
    const early = move({ start_bar: -16, end_bar: -16 });
    const [first] = scheduleCaptions([early], timing);
    expect(first.to - first.from).toBeGreaterThanOrEqual(MIN_SEC);
  });

  it("keeps a caption in its place while it shows", () => {
    const moves = [
      move({ deck: "a", start_bar: -2, end_bar: 2 }),
      move({ deck: "a", kind: "high_cut", start_bar: -2, end_bar: 2 }),
      move({ deck: "b", kind: "cut", start_bar: 0, end_bar: 0 }),
    ];
    const spans = scheduleCaptions(moves, timing);
    // The cut takes the place of the less useful High, not the Low's.
    const during = captionsAt(spans, timing.dropSec - 0.1);
    expect(during.map((s) => moves[s.index].kind)).toEqual(["low_off", "cut"]);
    for (const span of spans.filter((s) => s.index === 0)) {
      expect(span.lane).toBe(0);
    }
  });

  it("prefers the moves you stepped to", () => {
    const moves = [
      move({ kind: "cut", start_bar: 0, end_bar: 0 }),
      move({ kind: "bass_swap", deck: "b", start_bar: 0, end_bar: 0 }),
      move({ kind: "mid_cut", start_bar: 0, end_bar: 0 }),
    ];
    const at = timing.dropSec - 0.5;
    const plain = captionsAt(scheduleCaptions(moves, timing), at);
    expect(plain.map((s) => s.index).sort()).toEqual([0, 1]);
    const focused = captionsAt(scheduleCaptions(moves, timing, [2]), at);
    expect(focused.map((s) => s.index)).toContain(2);
  });

  it("says when the next move is, only while nothing moves", () => {
    const moves = [move({ start_bar: -4, end_bar: -2 })];
    const at = (bar: number) =>
      idleText(moves, timing, secAt(bar, timing), null);
    expect(at(-9)).toBe("No controls are moving. Next move in 5 bars.");
    expect(at(-4.5)).toBe("No controls are moving. Next move in 1 bar.");
    expect(at(-3)).toBeNull();
    expect(at(0)).toBe("No more moves in this transition.");
    expect(idleText([], timing, 0, null)).toMatch(/moves no controls/);
    expect(idleText([], timing, 0, "b")).toMatch(/Deck B alone/);
  });
});

describe("the words", () => {
  it("has short words for every kind of move in every preset", () => {
    const all = Object.values(presets).flat();
    for (const kind of Object.keys(CAPTIONS) as DeckMove["kind"][]) {
      const examples = all.filter((m) => m.kind === kind);
      for (const deck of ["a", "b"] as const) {
        for (const bar of [-4, 0, 4]) {
          examples.push(move({ kind, deck, start_bar: bar, end_bar: bar }));
        }
      }
      for (const example of examples) {
        const { what, why } = captionText(example);
        // Two rows each at the narrowest caption.
        expect(what.length, what).toBeLessThanOrEqual(46);
        expect(why.length, why).toBeLessThanOrEqual(96);
        expect(why).not.toMatch(/\u2014/);
      }
    }
  });

  it("says a bass swap is on the drop only when it is", () => {
    const swap = (start_bar: number, end_bar: number, instant = true) =>
      captionText(
        move({ kind: "bass_swap", deck: "b", start_bar, end_bar, instant }),
      ).why;
    expect(swap(0, 0)).toMatch(/on the drop/);
    expect(swap(-2, -2)).toMatch(/before the drop/);
    expect(swap(2, 2)).toMatch(/after the drop/);
    expect(swap(-4, 4, false)).toMatch(/across the drop/);
  });
});

describe("stepping between moves", () => {
  const moves = [
    move({ start_bar: -8, end_bar: -4 }),
    move({ start_bar: -7.9, end_bar: -2, kind: "high_cut" }),
    move({ start_bar: 0, end_bar: 0 }),
    move({ start_bar: 8, end_bar: 32, kind: "fader_down" }),
  ];
  const stops = stopsOf(moves);
  const target = (i: number) => stopTargetSec(stops[i], timing);

  it("treats moves that start together as one stop", () => {
    expect(stops.map((s) => s.moves)).toEqual([[0, 1], [2], [3]]);
    expect(stops[0].endBar).toBe(-2);
    expect(target(1)).toBeCloseTo(secAt(-1, timing));
  });

  it("goes forward and back, and stops at both ends", () => {
    const step = (sec: number, direction: 1 | -1) =>
      stepFrom(stops, timing, sec, null, direction);
    expect(step(0, -1)).toBeNull();
    expect(step(0, 1)).toBe(0);
    expect(step(target(0), 1)).toBe(1);
    expect(step(target(0), -1)).toBeNull();
    expect(step(target(2), 1)).toBeNull();
    expect(step(target(2), -1)).toBe(1);
    // Well into a move, Previous goes back to its start first.
    expect(step(target(2) + timing.barSec, -1)).toBe(2);
  });

  it("can step past moves that share the timeline's start", () => {
    const early = stopsOf([
      move({ start_bar: -16, end_bar: -16 }),
      move({ start_bar: -15.5, end_bar: -15 }),
    ]);
    expect(stepFrom(early, timing, 0, 0, 1)).toBe(1);
    expect(stepFrom(early, timing, 0, 1, -1)).toBe(0);
  });

  it("loops a bar either side, within the timeline", () => {
    const first = loopRange(stops[0], timing);
    expect(first.start).toBeCloseTo(secAt(-9, timing));
    expect(first.end).toBeCloseTo(secAt(-1, timing));
    const last = loopRange(stops[2], timing);
    expect(last.end).toBeCloseTo(timing.durationSec - 0.1);
    const cut = loopRange(stops[1], timing);
    expect(cut.end - cut.start).toBeCloseTo(2 * timing.barSec);
  });

  it("reaches a move once while playing, never by seeking", () => {
    const drop = timing.dropSec;
    const reach = (before: number, now: number, held: number | null = null) =>
      stopReached(stops, timing, before, now, held);
    expect(reach(drop - 0.02, drop + 0.001)).toBe(1);
    expect(reach(drop + 0.001, drop + 0.02)).toBeNull();
    expect(reach(drop - 10, drop + 10)).toBeNull();
    expect(reach(drop + 0.02, drop - 0.02)).toBeNull();
    expect(reach(drop - 0.02, drop + 0.001, 1)).toBeNull();
  });
});
