import { ChevronLeft, ChevronRight, List, Repeat } from "lucide-react";
import { useEffect, useMemo, useRef } from "react";
import {
  captionText,
  currentStop,
  loopRange,
  moveKey,
  secAt,
  stepFrom,
  stopReached,
  stopsOf,
} from "../../lib/deckCaptions";
import {
  doublePlaybackClock,
  doubleTiming,
  goToStop,
  seekWithin,
  setMovesOpen,
  stepMove,
  toggleCaptions,
  toggleCaptionsWhy,
  toggleDoublePlay,
  toggleHoldAtMoves,
  toggleLoopMove,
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
    const timer = setInterval(() => {
      const s = useQuickDouble.getState();
      if (!s.plan || !s.playing) return;
      const timing = doubleTiming(s.plan);
      const stops = stopsOf(s.deckMoves);
      const now = doublePlaybackClock().position;
      const last = held.current === null ? undefined : stops[held.current];
      if (last) {
        const at = secAt(last.startBar, timing);
        if (now < at - 0.25 || now > at + 0.5) held.current = null;
      }
      // Never pause music you're hearing from another view.
      const holding = s.holdAtMoves && useUi.getState().view === "double";
      const reached = holding
        ? stopReached(stops, timing, before, now, held.current)
        : null;
      before = now;
      if (reached !== null) {
        held.current = reached;
        toggleDoublePlay();
        useQuickDouble.setState({ steppedStop: reached });
        seekWithin(secAt(stops[reached].startBar, timing));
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
  const ducking = useQuickDouble((s) => s.transition.vocal_ducking);
  const stops = useMemo(() => stopsOf(moves), [moves]);
  return (
    <div
      id="qd-moves"
      className="qd-moves"
      role="region"
      aria-label="Moves in this transition"
      onKeyDown={(event) => {
        if (event.key === "Escape") setMovesOpen(false);
      }}
    >
      <ol>
        {stops.flatMap((stop, at) =>
          stop.moves.map((i) => {
            const text = captionText(moves[i]);
            return (
              <li key={moveKey(moves[i])}>
                <button type="button" onClick={() => goToStop(at)}>
                  <span className="dim num">
                    {ordinalBars(moves[i].start_bar)}
                  </span>
                  <strong>{text.what}</strong>
                  <span className="dim">{text.why}</span>
                </button>
              </li>
            );
          }),
        )}
      </ol>
      {moves.length === 0 && (
        <p className="dim">This transition moves no controls.</p>
      )}
      {ducking && (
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
  const plan = useQuickDouble((s) => s.plan);
  const moves = useQuickDouble((s) => s.deckMoves);
  const stepped = useQuickDouble((s) => s.steppedStop);
  const looping = useQuickDouble((s) => s.loopStop !== null);
  const hold = useQuickDouble((s) => s.holdAtMoves);
  const captions = useQuickDouble((s) => s.captionsOn);
  const why = useQuickDouble((s) => s.captionsWhy);
  const open = useQuickDouble((s) => s.movesOpen);
  const stops = useMemo(() => stopsOf(moves), [moves]);
  const timing = useMemo(() => plan && doubleTiming(plan), [plan]);

  const view = (sec: number) => {
    if (!timing) return { at: -1, previous: null, next: null };
    return {
      at: currentStop(stops, timing, sec, stepped),
      previous: stepFrom(stops, timing, sec, stepped, -1),
      next: stepFrom(stops, timing, sec, stepped, 1),
    };
  };
  const sec = useClockView((at) => JSON.stringify(view(at)));
  const { at, previous, next } = view(sec);
  const count = stops.length;

  return (
    <div className="qd-stepper" role="toolbar" aria-label="Moves">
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
        {at >= 0
          ? `Move ${at + 1} of ${count}`
          : `${count} ${count === 1 ? "move" : "moves"}`}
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
