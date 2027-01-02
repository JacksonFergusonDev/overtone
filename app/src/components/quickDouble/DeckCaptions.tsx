import { useCallback, useMemo } from "react";
import type { DeckLayout } from "../../bindings/DeckLayout";
import { placeCaptions, type Point } from "../../lib/captionLayout";
import {
  captionsAt,
  captionText,
  idleText,
  isSkipped,
  moveKey,
  scheduleCaptions,
  secAt,
  stopsOf,
  withoutText,
  type CaptionSpan,
  type Timing,
} from "../../lib/deckCaptions";
import { useQuickDouble } from "../../store/quickDouble";
import { useClockView } from "./useClockView";

const path = (points: Point[]) =>
  points.map(([x, y], i) => `${i === 0 ? "M" : "L"}${x} ${y}`).join(" ");

/**
 * What the transition is doing and why, beside or under the picture, with lines
 * to the controls. Nothing here is announced as it changes: the list of moves
 * says the same at your own pace.
 */
export function DeckCaptions({
  layout,
  timing,
}: {
  layout: DeckLayout;
  timing: Timing;
}) {
  const moves = useQuickDouble((s) => s.deckMoves);
  const why = useQuickDouble((s) => s.captionsWhy);
  const solo = useQuickDouble((s) => s.solo);
  const stepped = useQuickDouble((s) => s.focusStop);
  const loaded = useQuickDouble((s) => s.deckMovesLoaded);
  const failed = useQuickDouble((s) => s.deckMovesError);
  const ducking = useQuickDouble((s) => s.transition.vocal_ducking);
  const skipped = useQuickDouble((s) => s.without);
  /** The move left out, whose caption stays up while it is. */
  const out = moves.findIndex((m) => isSkipped(m, skipped));

  const focus = useMemo(
    () => (stepped === null ? [] : (stopsOf(moves)[stepped]?.moves ?? [])),
    [moves, stepped],
  );
  const spans = useMemo(
    () => scheduleCaptions(moves, timing, focus),
    [moves, timing, focus],
  );

  const view = useCallback(
    (sec: number) => {
      let showing: CaptionSpan[] = captionsAt(spans, sec);
      if (out >= 0) {
        // Its own place, and whatever else fits in the other.
        const lane = moves[out].deck === "a" ? 0 : 1;
        showing = [
          { index: out, lane, from: 0, to: Number.MAX_VALUE },
          ...showing.filter((s) => s.lane !== lane && s.index !== out),
        ];
        showing.sort((a, b) => a.lane - b.lane);
      }
      const shown = showing.map((span) => ({
        ...span,
        next:
          span.index !== out &&
          sec < secAt(moves[span.index].start_bar, timing) - 0.02,
      }));
      const idle = () => {
        if (failed !== null) return `Couldn't list the moves: ${failed}`;
        return loaded ? idleText(moves, timing, sec, solo, ducking) : null;
      };
      return { shown, idle: shown.length === 0 ? idle() : null };
    },
    [spans, moves, timing, solo, ducking, loaded, failed, out],
  );
  const sec = useClockView((at) => JSON.stringify(view(at)));
  const { shown, idle } = view(sec);

  // Oldest first, which keeps its line when two would cross.
  const ordered = [...shown].sort((a, b) => a.from - b.from || a.lane - b.lane);
  const placed = placeCaptions(
    layout,
    ordered.map((span) => ({
      lane: span.lane,
      targets: moves[span.index].targets,
    })),
  );
  const numbered = placed.length > 1;
  const [first, second] = layout.margins;

  return (
    <div className="qd-captions" role="group" aria-label="Captions">
      <svg className="qd-caption-lines" aria-hidden="true">
        {placed.map((caption, i) => {
          const move = moves[ordered[i].index];
          const badge = caption.rings[0]?.rect;
          return (
            <g key={moveKey(move)} className={`deck-${move.deck}`}>
              {caption.line && <path d={path(caption.line)} />}
              {caption.rings.map(({ rect, round, deck }) => (
                <rect
                  key={`${deck}-${rect.x}-${rect.y}`}
                  className={`ring deck-${deck}`}
                  x={rect.x}
                  y={rect.y}
                  width={rect.width}
                  height={rect.height}
                  rx={round ? Math.min(rect.width, rect.height) / 2 : 5}
                />
              ))}
              {numbered && badge && (
                <>
                  <circle cx={badge.x + badge.width} cy={badge.y + 5} r={7} />
                  <text x={badge.x + badge.width} y={badge.y + 8.5}>
                    {caption.lane + 1}
                  </text>
                </>
              )}
            </g>
          );
        })}
      </svg>
      {placed.map(({ box, lane }, i) => {
        const { index, next } = ordered[i];
        const move = moves[index];
        const missing = index === out ? withoutText(move, moves) : null;
        const text = captionText(move, moves);
        const line = missing ? missing.listen : why ? text.why : null;
        return (
          <div
            key={moveKey(move)}
            className={`qd-caption deck-${move.deck}${missing ? " without" : ""}`}
            style={{
              left: box.x,
              top: box.y,
              width: box.width,
              // A box is as tall as its words, within its place.
              maxHeight: box.height,
              // Lane order, whichever came first.
              order: lane,
            }}
          >
            <p className="qd-caption-what">
              {numbered && (
                <span className="qd-caption-num" aria-hidden="true">
                  {lane + 1}
                </span>
              )}
              {next && <span className="qd-caption-next">Next</span>}
              {(missing ?? text).what}
            </p>
            {line && <p className="qd-caption-why">{line}</p>}
          </div>
        );
      })}
      {idle && first && (
        <p
          className="qd-caption-idle"
          style={
            second
              ? {
                  left: first.x + 6,
                  top: first.height * 0.4,
                  width: Math.max(0, first.width - 12),
                }
              : { left: first.x, top: first.y + 6, width: first.width }
          }
        >
          {idle}
        </p>
      )}
    </div>
  );
}
