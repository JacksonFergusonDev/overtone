import { ChevronLeft, ChevronRight, List, Repeat } from "lucide-react";
import { useEffect, useMemo, useRef } from "react";
import {
  captionText,
  currentStop,
  isSkipped,
  loopRange,
  mainSkippable,
  moveKey,
  notOffered,
  secAt,
  stepFrom,
  stopReached,
  stopsOf,
  withoutText,
} from "../../lib/deckCaptions";
import {
  doublePlaybackClock,
  doubleTiming,
  goToStop,
  pauseDoubleAt,
  restoreFullTransition,
  seekWithin,
  setMovesOpen,
  stepMove,
  toggleCaptions,
  toggleCaptionsWhy,
  toggleHoldAtMoves,
  toggleLoopMove,
  toggleWithout,
  toggleWithoutCurrent,
  useQuickDouble,
} from "../../store/quickDouble";
import { useUi } from "../../store/ui";
import { useClockView } from "./useClockView";

/** How often Loop move and Pause at each move look at the clock. */
const WATCH_MS = 20;

/** Runs Loop move and Pause at each move while the double plays. */
function useMoveWatch() {
  const playing = useQuickDouble((s) => s.playing);
  const wanted = useQuickDouble((s) => s.holdAtMoves || s.loopStop !== null);
  /** The stop last paused at, which doesn't pause again straight away. */
  const held = useRef<number | null>(null);
  useEffect(() => {
    if (!playing || !wanted) return;
    let before = doublePlaybackClock().position;
    let then = performance.now();
    const timer = setInterval(() => {
      const s = useQuickDouble.getState();
      if (!s.plan || !s.playing) return;
      const timing = doubleTiming(s.plan);
      const stops = stopsOf(s.deckMoves);
      const now = doublePlaybackClock().position;
      // A hidden window's timers can be a second apart.
      const elapsed = (performance.now() - then) / 1000;
      then = performance.now();
      const last = held.current === null ? undefined : stops[held.current];
      if (last) {
        const at = secAt(last.startBar, timing);
        if (now < at - 0.25 || now > at + 0.5) held.current = null;
      }
      // Never pause music you're hearing from another view.
      const holding = s.holdAtMoves && useUi.getState().view === "double";
      const reached = holding
        ? stopReached(
            stops,
            timing,
            before,
            now,
            elapsed,
            held.current,
            s.steppedStop,
          )
        : null;
      before = now;
      if (reached !== null) {
        held.current = reached;
        void pauseDoubleAt(secAt(stops[reached].startBar, timing));
        return;
      }
      const loop = s.loopStop === null ? undefined : stops[s.loopStop];
      if (loop) {
        const { start, end } = loopRange(loop, timing);
        if (now >= end) {
          before = start;
          seekWithin(start);
        }
      }
    }, WATCH_MS);
    return () => clearInterval(timer);
  }, [playing, wanted]);
}

const ordinalBars = (bar: number) => {
  const bars = Math.round(Math.abs(bar) * 4) / 4;
  if (bars === 0) return "On the drop";
  const unit = bars === 1 ? "bar" : "bars";
  return `${bars} ${unit} ${bar < 0 ? "before" : "after"}`;
};

/** Every move as text, in order: what the captions say, at your own pace. */
function MoveList() {
  const moves = useQuickDouble((s) => s.deckMoves);
  const solo = useQuickDouble((s) => s.solo);
  const loaded = useQuickDouble((s) => s.deckMovesLoaded);
  const failed = useQuickDouble((s) => s.deckMovesError);
  const ducking = useQuickDouble((s) => s.transition.vocal_ducking);
  const skipped = useQuickDouble((s) => s.without);
  const stops = useMemo(() => stopsOf(moves), [moves]);
  return (
    <div
      id="qd-moves"
      className="qd-moves"
      role="region"
      aria-label="Moves in this transition"
    >
      <ol>
        {stops.flatMap((stop, at) =>
          stop.moves.map((i) => {
            const text = captionText(moves[i], moves);
            const without = withoutText(moves[i], moves);
            return (
              <li key={moveKey(moves[i])}>
                <button type="button" onClick={() => goToStop(at)}>
                  <span className="dim num">
                    {ordinalBars(moves[i].start_bar)}
                  </span>
                  <strong>{text.what}</strong>
                  <span className="dim">{text.why}</span>
                </button>
                {/* One element either way, so focus stays on it. */}
                <button
                  type="button"
                  className="chip qd-without"
                  aria-disabled={!without}
                  aria-pressed={
                    without ? isSkipped(moves[i], skipped) : undefined
                  }
                  aria-label={without?.what}
                  title={
                    without
                      ? `Hear it ${without.what.replace("Without", "without")}`
                      : notOffered([moves[i]]).title
                  }
                  onClick={() => toggleWithout(i)}
                >
                  {without ? "Without" : notOffered([moves[i]]).label}
                </button>
              </li>
            );
          }),
        )}
      </ol>
      {moves.length === 0 && (
        <p className="dim">
          {failed !== null
            ? `Couldn't list the moves: ${failed}`
            : solo !== null
              ? `Solo: you hear Deck ${solo.toUpperCase()} alone, so no controls move. Turn Solo off to list the transition's moves.`
              : loaded
                ? "This transition moves no controls."
                : "Listing the moves\u2026"}
        </p>
      )}
      {ducking && solo === null && (
        <p className="dim">
          Vocal Duck also dips a Mid knob while only one track sings. That
          depends on the audio, so it isn't listed.
        </p>
      )}
    </div>
  );
}

/** Stepping through the moves, and what the captions show. */
export function DeckStepper() {
  useMoveWatch();
  // Nothing else would show that a move is still missing.
  useEffect(() => restoreFullTransition, []);
  const skipped = useQuickDouble((s) => s.without);
  const plan = useQuickDouble((s) => s.plan);
  const moves = useQuickDouble((s) => s.deckMoves);
  const stepped = useQuickDouble((s) => s.steppedStop);
  const looping = useQuickDouble((s) => s.loopStop !== null);
  const hold = useQuickDouble((s) => s.holdAtMoves);
  const captions = useQuickDouble((s) => s.captionsOn);
  const why = useQuickDouble((s) => s.captionsWhy);
  const open = useQuickDouble((s) => s.movesOpen);
  const loop = useQuickDouble((s) => s.loopStop);
  const solo = useQuickDouble((s) => s.solo);
  const failed = useQuickDouble((s) => s.deckMovesError);
  const list = useRef<HTMLButtonElement>(null);
  const stops = useMemo(() => stopsOf(moves), [moves]);
  const timing = useMemo(() => plan && doubleTiming(plan), [plan]);

  const view = (sec: number) => {
    if (!timing) return { at: -1, previous: null, next: null };
    return {
      at: currentStop(stops, timing, sec, stepped, loop),
      previous: stepFrom(stops, timing, sec, stepped, -1, loop),
      next: stepFrom(stops, timing, sec, stepped, 1, loop),
    };
  };
  const sec = useClockView((at) => JSON.stringify(view(at)));
  const { at, previous, next } = view(sec);
  const count = stops.length;
  // The move Without this move acts on: the one left out, or the one that
  // teaches most where you are.
  const stop = stops[Math.max(0, at)];
  const out = moves.findIndex((m) => isSkipped(m, skipped));
  const chosen = out >= 0 ? out : stop ? mainSkippable(moves, stop) : null;
  const without = chosen === null ? null : withoutText(moves[chosen], moves);
  const missing =
    stop && chosen === null
      ? notOffered(stop.moves.map((i) => moves[i]))
      : null;

  return (
    <div
      className="qd-stepper"
      role="toolbar"
      aria-label="Moves"
      onKeyDown={(event) => {
        if (event.key !== "Escape" || !open) return;
        event.stopPropagation();
        setMovesOpen(false);
        list.current?.focus();
      }}
    >
      <button
        type="button"
        className="chip qd-step"
        aria-label="Previous move"
        title="Previous move (P)"
        disabled={previous === null}
        onClick={() => stepMove(-1)}
      >
        <ChevronLeft size={14} aria-hidden="true" />
      </button>
      <span className="qd-step-count num">
        {failed !== null ? (
          <span role="alert" title={failed}>
            Moves failed
          </span>
        ) : solo !== null ? (
          "Solo"
        ) : at >= 0 ? (
          `Move ${at + 1} of ${count}`
        ) : (
          `${count} ${count === 1 ? "move" : "moves"}`
        )}
      </span>
      <button
        type="button"
        className="chip qd-step"
        aria-label="Next move"
        title="Next move (N)"
        disabled={next === null}
        onClick={() => stepMove(1)}
      >
        <ChevronRight size={14} aria-hidden="true" />
      </button>
      <button
        type="button"
        className="chip"
        aria-pressed={looping}
        title="Repeat this move with a bar either side (L)"
        disabled={count === 0}
        onClick={toggleLoopMove}
      >
        <Repeat size={12} aria-hidden="true" /> Loop move
      </button>
      {without && (
        <span id="qd-without-which" hidden>
          {without.what}
        </span>
      )}
      {/* One element whether or not it is offered, so focus stays on it. */}
      <button
        type="button"
        className="chip qd-without"
        aria-disabled={without === null}
        aria-pressed={without ? skipped !== null : undefined}
        // The words say which move, without the visible name changing.
        aria-describedby={without ? "qd-without-which" : undefined}
        title={without ? `${without.what} (W)` : missing?.title}
        onClick={toggleWithoutCurrent}
      >
        {missing ? missing.label : "Without this move"}
      </button>
      <button
        type="button"
        className="chip"
        aria-pressed={hold}
        title="Pause as each move begins; Space carries on (H)"
        onClick={toggleHoldAtMoves}
      >
        Pause at each
      </button>
      <span className="qd-stepper-end">
        <button
          type="button"
          className="chip"
          aria-pressed={captions}
          title="Show or hide the captions (C)"
          onClick={toggleCaptions}
        >
          Captions
        </button>
        <button
          type="button"
          className="chip"
          aria-pressed={why}
          title="Show or hide why each move is made"
          disabled={!captions}
          onClick={toggleCaptionsWhy}
        >
          Why
        </button>
        <button
          ref={list}
          type="button"
          className="chip"
          aria-expanded={open}
          aria-controls="qd-moves"
          title="List every move as text"
          onClick={() => setMovesOpen(!open)}
        >
          <List size={12} aria-hidden="true" /> List
        </button>
      </span>
      {open && <MoveList />}
    </div>
  );
}
