/**
 * What the deck view's captions say and when, and where Previous and Next move
 * go. Everything here is a pure function of the moves Rust found
 * (`deck_moves`) and the pair's timing.
 */
import type { DeckMove } from "../bindings/DeckMove";
import type { DeckMoveKind } from "../bindings/DeckMoveKind";
import type { DeckSide } from "../bindings/DeckSide";
import type { SkippedMove } from "../bindings/SkippedMove";

/** The pair's timeline: the seconds of Drop 0, of a bar, and of its end. */
export interface Timing {
  dropSec: number;
  barSec: number;
  durationSec: number;
}

export const secAt = (bar: number, t: Timing) => t.dropSec + bar * t.barSec;

export const moveKey = (move: DeckMove) =>
  `${move.kind}:${move.deck}:${move.nth}`;

export interface CaptionText {
  what: string;
  why: string;
}

const name = (deck: DeckSide) => `Deck ${deck.toUpperCase()}`;
const other = (deck: DeckSide): DeckSide => (deck === "a" ? "b" : "a");

/** A move's deck, and whether it happens on Drop 0. */
const onDrop = (move: DeckMove) => Math.abs(move.start_bar) < 0.1;

/** A loop length in beats, as DJ controllers print it. */
function beats(length: number): string {
  return length >= 1
    ? String(Math.round(length))
    : `1/${Math.round(1 / length)}`;
}

/** When the two Low knobs trade places, as the end of a sentence. */
function swapTiming(move: DeckMove): string {
  if (move.instant && onDrop(move)) {
    return "Only one Low stays on, swapped on the drop.";
  }
  if (move.end_bar <= 0.1) return "So they trade places before the drop.";
  if (move.start_bar >= -0.1) return "So they trade places after the drop.";
  return "So they trade places across the drop.";
}

/** Whether `deck`'s channel fader shuts while `move` is on. */
function fadesOut(move: DeckMove, all: readonly DeckMove[]): boolean {
  return all.some(
    (x) =>
      x.start_bar <= move.end_bar + 0.1 &&
      x.end_bar >= move.start_bar &&
      (x.kind === "cut" || x.kind === "crossfade"
        ? x.deck !== move.deck
        : (x.kind === "fader_cut" || x.kind === "fader_down") &&
          x.deck === move.deck &&
          x.to <= 0.1),
  );
}

/** A send on both decks at once. */
const onBoth = (move: DeckMove) =>
  new Set(move.targets.map((t) => t.deck)).size > 1;

const REVERB =
  "Reverb adds the tail of a big room, which blurs and softens the sound.";

const LOW = "Low is the bass knob.";
const MID = "Mid holds most voices and leads.";
const HIGH = "High is hi-hats and cymbals.";
const MID_HIGH = "Mid is voices and leads, High is hats.";
const LOW_PASS = "Low-pass lets lows through and cuts highs.";
const HIGH_PASS = "High-pass lets highs through and cuts lows.";
const FADER = "The channel fader is that deck's volume.";

/**
 * The words for each kind of move: what happens, and why a DJ does it or what
 * it does to the sound. Deck B is the incoming track. They describe the
 * controls, never the music.
 */
export const CAPTIONS: Record<
  DeckMoveKind,
  (move: DeckMove, all: readonly DeckMove[]) => CaptionText
> = {
  fader_up: (m) => ({
    what: `${name(m.deck)}: volume fader ${m.instant ? "up at once" : "rising"}`,
    why:
      m.to < 0.9
        ? "Only partway up, so you hear it underneath before it takes over."
        : m.instant
          ? `${FADER} It arrives at full level in one stroke.`
          : m.deck === "b"
            ? `${FADER} Raising it brings the new track in.`
            : `${FADER} Raising it makes this track louder.`,
  }),
  fader_down: (m) => ({
    what: `${name(m.deck)}: volume fader falling`,
    why:
      m.to > 0.1
        ? "Only partway down, so this track gets quieter but is still heard."
        : `${FADER} Lowering it fades the track out.`,
  }),
  fader_cut: (m) => ({
    what: `${name(m.deck)}: volume fader cut`,
    why: "The volume fader shuts in one stroke, so this track stops at once.",
  }),
  crossfade: (m) => ({
    what: `Crossfade: ${name(other(m.deck))} to ${name(m.deck)}`,
    why: "One volume falls as the other rises, so one track hands over to the other.",
  }),
  cut: (m) => ({
    what: `Cut from ${name(other(m.deck))} to ${name(m.deck)}`,
    why: onDrop(m)
      ? "Faders swap in an instant on the drop, where the new section hits."
      : "The faders swap in an instant instead of fading across.",
  }),
  low_off: (m) => ({
    what: `${name(m.deck)}: Low turned ${m.to <= -140 ? "off" : "down"}`,
    why: `${LOW} Turning it down takes out the bass and kick, so the mix stays clear.`,
  }),
  low_on: (m) => ({
    what: `${name(m.deck)}: Low turned up`,
    why: `${LOW} Turning it up lets this track's bass and kick drum through.`,
  }),
  bass_swap: (m) => ({
    what: `Bass swap: ${name(m.deck)} takes the bass`,
    why: `Two basslines fight for the same low notes. ${swapTiming(m)}`,
  }),
  mid_cut: (m) => ({
    what: `${name(m.deck)}: Mid turned down`,
    why:
      m.deck === "b"
        ? `${MID} Less of it keeps this track from crowding A.`
        : `${MID} Less of it steps this track back.`,
  }),
  mid_restore: (m) => ({
    what: `${name(m.deck)}: Mid back up`,
    why: `${MID} At noon, straight up, they play at full level.`,
  }),
  high_cut: (m) => ({
    what: `${name(m.deck)}: High turned down`,
    why: `${HIGH} Less of it keeps two sets of hats from piling up.`,
  }),
  high_restore: (m) => ({
    what: `${name(m.deck)}: High back up`,
    why: `${HIGH} At noon, straight up, they are at full level.`,
  }),
  mid_high_cut: (m) => ({
    what: `${name(m.deck)}: Mid and High turned down`,
    why:
      m.deck === "b"
        ? `${MID_HIGH} Less of both leaves room for A.`
        : `${MID_HIGH} Less of both steps this track back.`,
  }),
  mid_high_restore: (m) => ({
    what: `${name(m.deck)}: Mid and High back up`,
    why: "Voices, leads, and hats return to full, so this track sounds clear.",
  }),
  low_pass_opening: (m) => ({
    what: `${name(m.deck)}: low-pass filter opening`,
    why:
      m.deck === "b"
        ? "It starts muffled and out of the way, then comes into focus as the highs return."
        : `${LOW_PASS} Turning to noon brings highs back.`,
  }),
  low_pass_closing: (m) => ({
    what: `${name(m.deck)}: low-pass filter closing`,
    why: `${LOW_PASS} This track turns muffled.`,
  }),
  high_pass_rising: (m) => ({
    what: `${name(m.deck)}: high-pass filter rising`,
    why:
      m.deck === "a"
        ? `${HIGH_PASS} This thins the old track out.`
        : `${HIGH_PASS} This track thins out.`,
  }),
  high_pass_releasing: (m) => ({
    what: `${name(m.deck)}: high-pass filter releasing`,
    why: "High-pass cuts lows. Turning back to noon lets the bass return.",
  }),
  echo_throw: (m, all) => ({
    what: `${onBoth(m) ? "Both decks" : name(m.deck)}: echo on`,
    why: onBoth(m)
      ? "Echo repeats both tracks in time with the beat, and the repeats trail off."
      : fadesOut(m, all)
        ? "Repeats carry on after the fader closes, so the track trails off instead of just stopping."
        : "Echo repeats the sound in time with the beat, and the repeats trail off.",
  }),
  reverb_wash: (m, all) => ({
    what: `${onBoth(m) ? "Both decks" : name(m.deck)}: reverb up`,
    why: onBoth(m)
      ? "A big-room tail on both tracks blurs the join between them."
      : m.deck === "b"
        ? "A big-room tail blurs the edges, so this track blends in softly."
        : fadesOut(m, all)
          ? "A big-room tail blurs the join and hangs on after the fader closes."
          : REVERB,
  }),
  backspin: (m) => ({
    what: `${name(m.deck)}: backspin`,
    why: "The record is spun backwards by hand. It signals the ending and hides the change.",
  }),
  brake: (m) => ({
    what: `${name(m.deck)}: brake`,
    why: "The platter slows to a stop, dropping pitch and tempo: a clear ending before the change.",
  }),
  loop_roll: (m) => ({
    what: `${name(m.deck)}: loop roll, ${beats(m.from)} to ${beats(m.to)} beat`,
    why: "A short slice repeats, halving in length. The speeding-up builds tension into the change.",
  }),
};

/** `all` is the whole list, for what the rest of the deck does meanwhile. */
export const captionText = (
  move: DeckMove,
  all: readonly DeckMove[],
): CaptionText => CAPTIONS[move.kind](move, all);

/** What the captions say while a move is left out. */
export interface WithoutText {
  what: string;
  /** What to listen for, to hear why the move is there. */
  listen: string;
}

const without = (what: string, listen: string): WithoutText => ({
  what: `Without ${what}`,
  listen: `Listen for: ${listen}`,
});

/** A knob that stays where it was: `what` you would have done, and the sound. */
const knob =
  (verb: (deck: string) => string, listen: (deck: string) => string) =>
  (m: DeckMove) =>
    without(verb(name(m.deck)), listen(name(m.deck)));

const filter = (pass: string, listen: (deck: string) => string) =>
  knob((deck) => `${deck}'s ${pass} filter`, listen);

/**
 * The words for each kind of move while it is left out, or `null` for the ones
 * the new track can't arrive without. Rust decides what is held (`held` on the
 * move) and how much you'd hear it (`compare`); these say what that sounds
 * like, and promise nothing about the music.
 */
export const WITHOUT: Record<
  DeckMoveKind,
  ((move: DeckMove, all: readonly DeckMove[]) => WithoutText) | null
> = {
  fader_up: null,
  crossfade: null,
  cut: null,
  fader_down: (m) =>
    without(
      `${name(m.deck)}'s fader coming down`,
      m.to <= 0.1
        ? `${name(m.deck)} carrying on under the new track instead of leaving.`
        : `${name(m.deck)} staying as loud as before instead of dropping back.`,
    ),
  fader_cut: knob(
    (deck) => `${deck}'s fader cut`,
    (deck) => `${deck} carrying on where it would stop short.`,
  ),
  bass_swap: (m) => {
    // With only one bassline there, nothing clashes.
    const listen =
      m.lone_bass === null
        ? `both tracks' bass while they overlap.${m.compare === "subtle" ? "" : " It can sound muddy or uneven."}`
        : m.lone_bass === m.deck
          ? `${name(m.lone_bass)}'s bass arriving early, before the handover.`
          : `${name(m.lone_bass)}'s bass staying on after the handover.`;
    return without("the bass swap", listen);
  },
  low_off: knob(
    (deck) => `turning ${deck}'s Low down`,
    (deck) => `${deck}'s bass and kick staying in the mix.`,
  ),
  low_on: knob(
    (deck) => `turning ${deck}'s Low up`,
    (deck) => `${deck} sounding thin, its bass and kick held back.`,
  ),
  mid_cut: knob(
    (deck) => `turning ${deck}'s Mid down`,
    (deck) => `${deck}'s voices and leads staying up.`,
  ),
  mid_restore: knob(
    (deck) => `bringing ${deck}'s Mid back`,
    (deck) => `${deck}'s voices and leads staying held back.`,
  ),
  high_cut: knob(
    (deck) => `turning ${deck}'s High down`,
    (deck) => `${deck}'s hats and cymbals staying as loud as before.`,
  ),
  high_restore: knob(
    (deck) => `bringing ${deck}'s High back`,
    (deck) => `${deck}'s hats and cymbals staying dull.`,
  ),
  mid_high_cut: knob(
    (deck) => `turning ${deck}'s Mid and High down`,
    (deck) => `${deck}'s mids and highs staying up, not stepping back.`,
  ),
  mid_high_restore: knob(
    (deck) => `bringing ${deck}'s Mid and High back`,
    (deck) => `${deck} staying muted-sounding, its mids and highs low.`,
  ),
  low_pass_opening: filter(
    "low-pass",
    (deck) => `${deck} clear from the start instead of muffled at first.`,
  ),
  low_pass_closing: filter(
    "low-pass",
    (deck) => `${deck} staying clear instead of turning muffled.`,
  ),
  high_pass_rising: filter(
    "high-pass",
    (deck) => `${deck} staying as full as it was instead of thinning out.`,
  ),
  high_pass_releasing: filter(
    "high-pass",
    (deck) => `${deck} full from the start instead of thin at first.`,
  ),
  echo_throw: (m, all) => {
    const deck = name(m.deck);
    if (onBoth(m)) {
      return without("the echo", "no repeats trailing after either track.");
    }
    return without(
      `${deck}'s echo`,
      fadesOut(m, all)
        ? `no repeats to carry ${deck} on after its fader closes.`
        : `no repeats trailing behind ${deck}.`,
    );
  },
  reverb_wash: (m) =>
    onBoth(m)
      ? without("the reverb", "less room sound around both tracks.")
      : without(
          `${name(m.deck)}'s reverb`,
          `${name(m.deck)} staying dry, with no added room tail.`,
        ),
  backspin: knob(
    () => "the backspin",
    (deck) => `${deck} playing straight into the change, with no spin.`,
  ),
  brake: knob(
    () => "the brake",
    (deck) => `${deck} holding its speed into the change, with no slowdown.`,
  ),
  loop_roll: knob(
    () => "the loop roll",
    (deck) => `${deck} playing on, with no stutter building up.`,
  ),
};

/** The words for `move` left out, or `null` if it isn't offered. */
export function withoutText(
  move: DeckMove,
  all: readonly DeckMove[],
): WithoutText | null {
  const words =
    move.held.length > 0 ? WITHOUT[move.kind]?.(move, all) : undefined;
  if (!words) return null;
  return move.compare === "subtle"
    ? { ...words, listen: `${words.listen} It can be subtle.` }
    : words;
}

/** Why none of `moves` can be left out, in a few words and in full. */
export function notOffered(moves: readonly DeckMove[]): {
  label: string;
  title: string;
} {
  if (moves.some((m) => m.compare === "too_quiet")) {
    return {
      label: "Too quiet to hear here",
      title: "Leaving it out would change too little to hear.",
    };
  }
  if (moves.some((m) => m.kind === "fader_down" || m.kind === "fader_cut")) {
    return {
      label: "Always plays",
      title: "This move is on the incoming track, so it always plays.",
    };
  }
  return {
    label: "Needed for Deck B",
    title: "Deck B comes in with this move, so it always plays.",
  };
}

/** Whether `move` is the one `skipped` names. */
export const isSkipped = (move: DeckMove, skipped: SkippedMove | null) =>
  skipped !== null &&
  move.kind === skipped.kind &&
  move.deck === skipped.deck &&
  move.nth === skipped.nth;

/**
 * The move of `stop` to leave out when you ask for the current one: of those
 * you would plainly hear, if any, the one that teaches most. `null` if none is
 * offered.
 */
export function mainSkippable(
  moves: readonly DeckMove[],
  stop: Stop,
): number | null {
  const able = stop.moves.filter((i) => moves[i].held.length > 0);
  const clear = (i: number) => Number(moves[i].compare === "clear");
  able.sort(
    (a, b) =>
      clear(b) - clear(a) ||
      IMPORTANCE[moves[b].kind] - IMPORTANCE[moves[a].kind],
  );
  return able[0] ?? null;
}

/** Which of two moves teaches more, when only two captions fit. */
const IMPORTANCE: Record<DeckMoveKind, number> = {
  cut: 6,
  bass_swap: 6,
  backspin: 5,
  brake: 5,
  loop_roll: 5,
  echo_throw: 4,
  // Under the crossfade it goes with.
  reverb_wash: 2.5,
  low_off: 4,
  low_on: 4,
  fader_cut: 4,
  high_pass_rising: 3,
  high_pass_releasing: 3,
  low_pass_opening: 3,
  low_pass_closing: 3,
  crossfade: 3,
  fader_up: 2,
  fader_down: 2,
  mid_high_cut: 1,
  mid_high_restore: 1,
  mid_cut: 0,
  mid_restore: 0,
  high_cut: 0,
  high_restore: 0,
};

/** A caption appears this many bars before its move starts. */
const LEAD_BARS = 1;
/** And stays this long after it ends, and this long at least. */
const LINGER_SEC = 1;
export const MIN_SEC = 1.5;
/** How long after its start a move still counts as news. */
const NEWS_SEC = 3;
/** A caption that lost its place comes back only for at least this long. */
const COMEBACK_SEC = 3;
export const MOST_CAPTIONS = 2;

interface Window {
  index: number;
  show: number;
  start: number;
  end: number;
  hide: number;
}

function windowOf(move: DeckMove, index: number, t: Timing): Window {
  const start = secAt(move.start_bar, t);
  const end = secAt(move.end_bar, t);
  const show = Math.max(0, start - LEAD_BARS * t.barSec);
  return {
    index,
    show,
    start,
    end,
    hide: Math.max(end + LINGER_SEC, show + MIN_SEC),
  };
}

/** One caption on screen: move `index`, in place `lane`, from and to. */
export interface CaptionSpan {
  index: number;
  lane: 0 | 1;
  from: number;
  to: number;
}

/**
 * Which captions show when, over the whole timeline, so that the answer at a
 * position never depends on how it was reached. At most two at once; each
 * keeps its place while it shows and stays at least [`MIN_SEC`]. When more
 * compete, news and moves under way beat ones that have finished, then the
 * one that teaches more wins. `focus` is the moves you stepped to, which win
 * while their time lasts.
 */
export function scheduleCaptions(
  moves: readonly DeckMove[],
  timing: Timing,
  focus: readonly number[] = [],
): CaptionSpan[] {
  const windows = moves.map((move, i) => windowOf(move, i, timing));
  const times = new Set<number>();
  for (const w of windows) {
    for (const at of [w.show, w.start + NEWS_SEC, w.end, w.hide]) times.add(at);
  }
  const ahead = [...times].sort((a, b) => a - b);

  const spans: CaptionSpan[] = [];
  const seats: (CaptionSpan | null)[] = [null, null];
  /** The place each move last had, which it comes back to. */
  const had = new Map<number, 0 | 1>();
  const rank = (w: Window, at: number) =>
    focus.includes(w.index)
      ? 0
      : at < w.start + NEWS_SEC
        ? 1
        : at < w.end
          ? 2
          : 3;
  const close = (lane: 0 | 1, at: number) => {
    const span = seats[lane];
    if (span === null) return;
    span.to = at;
    seats[lane] = null;
  };

  let at = ahead[0] ?? 0;
  while (at !== Infinity) {
    for (const lane of [0, 1] as const) {
      const span = seats[lane];
      if (span !== null && at >= windows[span.index].hide - 1e-6) {
        close(lane, at);
      }
    }
    const ranked = windows
      .filter((w) => at >= w.show - 1e-6 && at < w.hide - 1e-6)
      .sort(
        (x, y) =>
          rank(x, at) - rank(y, at) ||
          IMPORTANCE[moves[y.index].kind] - IMPORTANCE[moves[x.index].kind] ||
          y.start - x.start ||
          x.index - y.index,
      );
    const wanted = ranked.slice(0, MOST_CAPTIONS);
    for (const w of wanted) {
      if (seats.some((seat) => seat?.index === w.index)) continue;
      const least = had.has(w.index) ? COMEBACK_SEC : MIN_SEC;
      if (w.hide - at < least - 1e-6) continue;
      // One that has been up before only comes back to the same side.
      const before = had.get(w.index);
      const preferred = before ?? (moves[w.index].deck === "a" ? 0 : 1);
      let lane: 0 | 1 | null =
        seats[preferred] === null
          ? preferred
          : before === undefined && seats[1 - preferred] === null
            ? ((1 - preferred) as 0 | 1)
            : null;
      if (lane === null) {
        // Take the place of the least wanted one that has had its time.
        const victim = [...ranked].reverse().find((v) => {
          if (wanted.includes(v)) return false;
          const seat = seats.findIndex((s) => s?.index === v.index);
          if (seat < 0 || (before !== undefined && seat !== before)) {
            return false;
          }
          return at - seats[seat]!.from >= MIN_SEC - 1e-6;
        });
        if (victim === undefined) continue;
        lane = seats[0]?.index === victim.index ? 0 : 1;
        close(lane, at);
      }
      const span: CaptionSpan = { index: w.index, lane, from: at, to: w.hide };
      seats[lane] = span;
      had.set(w.index, lane);
      spans.push(span);
    }
    // The next moment anything can change.
    let next = Infinity;
    for (const time of ahead) {
      if (time > at + 1e-6) {
        next = time;
        break;
      }
    }
    for (const seat of seats) {
      const free = seat === null ? Infinity : seat.from + MIN_SEC;
      if (free > at + 1e-6) next = Math.min(next, free);
    }
    at = next;
  }
  return spans;
}

/** The captions at `sec`, by place. */
export function captionsAt(
  spans: readonly CaptionSpan[],
  sec: number,
): CaptionSpan[] {
  return spans
    .filter((span) => sec >= span.from - 1e-6 && sec < span.to - 1e-6)
    .sort((a, b) => a.lane - b.lane);
}

const plural = (count: number) => `${count} ${count === 1 ? "bar" : "bars"}`;

/** What to say when no caption shows, if anything true and useful. */
export function idleText(
  moves: readonly DeckMove[],
  timing: Timing,
  sec: number,
  solo: DeckSide | null,
  /** Vocal Duck moves Mid knobs that aren't in the list. */
  ducking: boolean,
): string | null {
  if (solo !== null) {
    return `Solo: you hear ${name(solo)} alone, so no controls move.`;
  }
  if (moves.length === 0) {
    return ducking
      ? "The transition itself moves no controls. Vocal Duck may dip a Mid."
      : "This transition moves no controls.";
  }
  const moving = moves.some(
    (m) => sec >= secAt(m.start_bar, timing) && sec < secAt(m.end_bar, timing),
  );
  if (moving) return null;
  const next = moves.find((m) => secAt(m.start_bar, timing) > sec);
  if (next === undefined) {
    return ducking
      ? "No more moves, though Vocal Duck may still dip a Mid."
      : "No more moves in this transition.";
  }
  const bars = plural(
    Math.max(
      1,
      Math.ceil((secAt(next.start_bar, timing) - sec) / timing.barSec - 1e-6),
    ),
  );
  return ducking
    ? `Next move in ${bars}. Until then only Vocal Duck may move a Mid.`
    : `No controls are moving. Next move in ${bars}.`;
}

/** The moves that start together, which stepping treats as one. */
export interface Stop {
  startBar: number;
  endBar: number;
  /** Indices into the moves. */
  moves: number[];
}

/** Moves that start within this many bars of each other are one stop. */
const TOGETHER_BARS = 0.25;

export function stopsOf(moves: readonly DeckMove[]): Stop[] {
  const stops: Stop[] = [];
  moves.forEach((move, i) => {
    const last = stops.at(-1);
    if (last && move.start_bar - last.startBar <= TOGETHER_BARS) {
      last.endBar = Math.max(last.endBar, move.end_bar);
      last.moves.push(i);
    } else {
      stops.push({
        startBar: move.start_bar,
        endBar: move.end_bar,
        moves: [i],
      });
    }
  });
  return stops;
}

/** Where stepping to `stop` lands: a bar before it starts. */
export const stopTargetSec = (stop: Stop, t: Timing) =>
  Math.max(0, secAt(stop.startBar - LEAD_BARS, t));

/**
 * The stop you are at, or -1 before the first. A loop's stop, then the one you
 * stepped to until the next one starts, then the last to have started.
 */
export function currentStop(
  stops: readonly Stop[],
  t: Timing,
  sec: number,
  stepped: number | null,
  loop: number | null = null,
): number {
  if (loop !== null && loop < stops.length) return loop;
  if (stepped !== null && stepped < stops.length) {
    const after = stops[stepped + 1];
    if (
      sec >= stopTargetSec(stops[stepped], t) - 0.05 &&
      (after === undefined || sec < secAt(after.startBar, t) - 0.05)
    ) {
      return stepped;
    }
  }
  let at = -1;
  stops.forEach((stop, i) => {
    if (secAt(stop.startBar, t) <= sec + 0.05) at = i;
  });
  return at;
}

/**
 * The stop Previous or Next move goes to, or `null` at an end. Previous goes
 * back to the start of the current move first, once you are well into it.
 */
export function stepFrom(
  stops: readonly Stop[],
  t: Timing,
  sec: number,
  stepped: number | null,
  direction: 1 | -1,
  loop: number | null = null,
): number | null {
  const at = currentStop(stops, t, sec, stepped, loop);
  if (direction > 0) return at + 1 < stops.length ? at + 1 : null;
  if (at < 0) return null;
  const into = sec - stopTargetSec(stops[at], t);
  if (into > t.barSec / 2) return at;
  return at > 0 ? at - 1 : null;
}

/** What Loop move repeats: the move with a bar either side. */
export function loopRange(
  stop: Stop,
  t: Timing,
): { start: number; end: number } {
  return {
    start: stopTargetSec(stop, t),
    // Short of the end, where playback would stop.
    end: Math.min(
      secAt(stop.endBar + LEAD_BARS, t),
      Math.max(0, t.durationSec - 0.1),
    ),
  };
}

/** How much further than the time that passed still counts as playing. */
const SLACK_SEC = 0.3;

/**
 * The stop that playing from `before` to `now`, over `elapsed` seconds, has
 * just reached, for Pause at each move. `held` is the one it last paused at,
 * which doesn't pause again. Moves in the lead of the one you stepped to are
 * part of hearing it arrive.
 */
export function stopReached(
  stops: readonly Stop[],
  t: Timing,
  before: number,
  now: number,
  elapsed: number,
  held: number | null,
  stepped: number | null,
): number | null {
  // Only continuous playing reaches a move; a seek jumps further than time has.
  if (now <= before || now - before > elapsed + SLACK_SEC) return null;
  const ahead =
    stepped !== null &&
    stepped < stops.length &&
    now < secAt(stops[stepped].startBar, t)
      ? stepped
      : 0;
  const found = stops.findIndex((stop, i) => {
    const start = secAt(stop.startBar, t);
    return i >= ahead && before < start && now >= start;
  });
  return found < 0 || found === held ? null : found;
}
