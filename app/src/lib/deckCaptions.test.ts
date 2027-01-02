import { describe, expect, it } from "vitest";
import type { DeckMove } from "../bindings/DeckMove";
import movesByPreset from "../dev/deckMoves.json";
import {
  CAPTIONS,
  captionsAt,
  captionText,
  currentStop,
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
  mainSkippable,
  WITHOUT,
  withoutText,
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
  held: [],
  compare: "needed",
  lone_bass: null,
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
      "echo_out_wash: fader_down a",
      "echo_out_wash: reverb_wash a",
      "eq_blend: mid_high_cut a",
      "eq_blend: mid_high_restore b",
    ]);
  });

  it("never moves a caption to the other side", () => {
    for (const [preset, moves] of cases) {
      const focuses = [[], ...stopsOf(moves).map((stop) => stop.moves)];
      for (const focus of focuses) {
        const lanes = new Map<number, number>();
        for (const span of scheduleCaptions(moves, timing, focus)) {
          expect(lanes.get(span.index) ?? span.lane, preset).toBe(span.lane);
          lanes.set(span.index, span.lane);
        }
      }
    }
  });

  it("captions a breakdown's crossfade and bass swap, not its reverb", () => {
    const moves = presets.breakdown_blend;
    const spans = scheduleCaptions(moves, timing);
    const at = (bar: number) =>
      captionsAt(spans, secAt(bar, timing)).map((s) => moves[s.index].kind);
    expect(at(-14)).toContain("crossfade");
    expect(at(-10).sort()).toEqual(["bass_swap", "crossfade"]);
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
      idleText(moves, timing, secAt(bar, timing), null, false);
    expect(at(-9)).toBe("No controls are moving. Next move in 5 bars.");
    expect(at(-4.5)).toBe("No controls are moving. Next move in 1 bar.");
    expect(at(-3)).toBeNull();
    expect(at(0)).toBe("No more moves in this transition.");
    expect(idleText([], timing, 0, null, false)).toMatch(/moves no controls/);
    expect(idleText([], timing, 0, "b", false)).toMatch(/Deck B alone/);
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
        const { what, why } = captionText(example, all);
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
        [],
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
    const step = (sec: number, direction: 1 | -1, stepped: number | null) =>
      stepFrom(stops, timing, sec, stepped, direction);
    expect(step(0, -1, null)).toBeNull();
    expect(step(0, 1, null)).toBe(0);
    expect(step(target(0), 1, 0)).toBe(1);
    expect(step(target(0), -1, 0)).toBeNull();
    expect(step(target(2), 1, 2)).toBeNull();
    expect(step(target(2), -1, 2)).toBe(1);
    // Well into a move, Previous goes back to its start first.
    expect(step(target(2) + timing.barSec, -1, 2)).toBe(2);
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
    const reach = (
      before: number,
      now: number,
      elapsed = 0.02,
      held: number | null = null,
    ) => stopReached(stops, timing, before, now, elapsed, held, null);
    expect(reach(drop - 0.02, drop + 0.001)).toBe(1);
    expect(reach(drop + 0.001, drop + 0.02)).toBeNull();
    // A hidden window polls about once a second, which is not a seek.
    expect(reach(drop - 0.5, drop + 0.5, 1)).toBe(1);
    expect(reach(drop - 10, drop + 10, 1)).toBeNull();
    expect(reach(drop - 0.5, drop + 0.5, 0.02)).toBeNull();
    expect(reach(drop + 0.02, drop - 0.02)).toBeNull();
    expect(reach(drop - 0.02, drop + 0.001, 0.02, 1)).toBeNull();
  });

  it("keeps the move you stepped to while you hear it arrive", () => {
    // The roll is the whole lead of the cut that follows it.
    const rolled = stopsOf(presets.loop_roll);
    expect(rolled).toHaveLength(2);
    const roll = secAt(-1, timing);
    const drop = timing.dropSec;
    const lead = (roll + drop) / 2;
    expect(currentStop(rolled, timing, lead, 1)).toBe(1);
    expect(currentStop(rolled, timing, lead, null)).toBe(0);
    expect(currentStop(rolled, timing, drop + 0.1, 0)).toBe(1);
    expect(stepFrom(rolled, timing, roll, 1, -1)).toBe(0);
    expect(stepFrom(rolled, timing, roll, 1, 1)).toBeNull();
    expect(currentStop(rolled, timing, drop + 1, null, 0)).toBe(0);
    const reach = (stepped: number | null) =>
      stopReached(
        rolled,
        timing,
        roll - 0.01,
        roll + 0.01,
        0.02,
        null,
        stepped,
      );
    expect(reach(null)).toBe(0);
    expect(reach(1)).toBeNull();
    expect(
      stopReached(rolled, timing, drop - 0.01, drop + 0.01, 0.02, null, 1),
    ).toBe(1);
  });
});

describe("what the words claim", () => {
  const why = (m: DeckMove, all: DeckMove[] = [m]) => captionText(m, all).why;
  const send = (kind: "echo_throw" | "reverb_wash") =>
    move({
      kind,
      start_bar: -2,
      end_bar: 0,
      targets: [{ deck: "a", control: "echo" }],
    });

  it("speaks of a closing fader only when it closes", () => {
    const cut = move({ kind: "cut", deck: "b" });
    for (const kind of ["echo_throw", "reverb_wash"] as const) {
      expect(why(send(kind), [send(kind), cut])).toMatch(/fader closes/);
      expect(why(send(kind))).not.toMatch(/fader/);
    }
  });

  it("names both decks for a send on both", () => {
    const joint = presets.breakdown_blend.find(
      (m) => m.kind === "reverb_wash",
    )!;
    const text = captionText(joint, presets.breakdown_blend);
    expect(text.what).toBe("Both decks: reverb up");
    expect(text.why).toMatch(/both tracks/);
  });

  it("allows for Vocal Duck before saying nothing moves", () => {
    const moves = [move({ start_bar: 4, end_bar: 4 })];
    expect(idleText(moves, timing, 0, null, true)).toMatch(/Vocal Duck/);
    expect(idleText(moves, timing, 0, null, true)).not.toMatch(/No controls/);
    expect(idleText([], timing, 0, null, true)).toMatch(/Vocal Duck/);
  });
});

describe("the words for a move left out", () => {
  const all = Object.values(presets).flat();

  it("has them for exactly the moves Rust can leave out", () => {
    for (const moves of Object.values(presets)) {
      for (const m of moves) {
        expect(withoutText(m, moves) !== null).toBe(m.held.length > 0);
        expect(m.held.length > 0).toBe(
          m.compare === "subtle" || m.compare === "clear",
        );
        // A fader is only left up on the outgoing deck, and never for the
        // moves that bring the new track in.
        if (["fader_up", "crossfade", "cut"].includes(m.kind)) {
          expect(m.compare).toBe("needed");
        } else {
          expect(WITHOUT[m.kind]).not.toBeNull();
        }
      }
    }
    expect(all.filter((m) => m.held.length > 0).length).toBeGreaterThan(20);
  });

  it("keeps each line short, plain, and about listening", () => {
    const kinds = Object.keys(WITHOUT) as DeckMove["kind"][];
    for (const kind of kinds) {
      const words = WITHOUT[kind];
      if (words === null) continue;
      for (const deck of ["a", "b"] as const) {
        const joint = [
          { deck: "a", control: "echo" },
          { deck: "b", control: "echo" },
        ] as const;
        for (const targets of [[{ deck, control: "low" } as const], joint]) {
          for (const to of [0, 0.45]) {
            const m = move({
              kind,
              deck,
              to,
              targets: [...targets],
              held: presets.eq_blend[1].held,
              compare: "subtle",
            });
            const { what, listen } = withoutText(m, [m])!;
            expect(listen).toMatch(/ It can be subtle\.$/);
            expect(what).toMatch(/^Without /);
            expect(listen).toMatch(/^Listen for: .*\.$/);
            expect(listen.length, listen).toBeLessThanOrEqual(100);
            expect(what + listen).not.toContain("\u2014");
          }
        }
      }
    }
  });
});

describe("leaving out what you would hear", () => {
  const holds = presets.eq_blend.find((m) => m.held.length > 0)!.held;
  const able = (kind: DeckMove["kind"], compare: DeckMove["compare"]) =>
    move({ kind, compare, held: holds });

  it("picks a plain difference over a subtle one that teaches more", () => {
    const moves = [able("bass_swap", "subtle"), able("mid_cut", "clear")];
    const stop = { startBar: 0, endBar: 0, moves: [0, 1] };
    expect(mainSkippable(moves, stop)).toBe(1);
  });

  it("says which deck's bass is there when only one is", () => {
    const line = (lone_bass: "a" | "b" | null) =>
      withoutText(
        move({ ...able("bass_swap", "clear"), deck: "b", lone_bass }),
        [],
      )!.listen;
    expect(line(null)).toMatch(/both tracks' bass/);
    expect(line("b")).toBe(
      "Listen for: Deck B's bass arriving early, before the handover.",
    );
    expect(line("a")).toBe(
      "Listen for: Deck A's bass staying on after the handover.",
    );
  });
});
