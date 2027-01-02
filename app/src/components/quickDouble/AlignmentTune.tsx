import { RotateCcw } from "lucide-react";
import type { DoublePlan } from "../../lib/types";
import {
  nudgeDeckB,
  resetDeckBBars,
  resetDeckBNudge,
  setDoublePostDropBars,
  setDoubleStretchMode,
  shiftDeckBBars,
  useQuickDouble,
} from "../../store/quickDouble";

/** Tempo mode, the audition window, and Deck B's fine alignment. */
export function AlignmentTune({ plan }: { plan: DoublePlan }) {
  const stretchMode = useQuickDouble((s) => s.stretchMode);
  const postDropBars = useQuickDouble((s) => s.postDropBars);
  const barOffsetB = useQuickDouble((s) => s.barOffsetB);
  const nudgeMs = useQuickDouble((s) => s.nudgeMs);
  return (
    <>
      <div className="qd-tune-group" role="group" aria-label="Playback">
        <button
          type="button"
          className="chip"
          aria-pressed={stretchMode === "master_tempo"}
          title="Toggle pitch-preserving Master Tempo vs. turntable Repitch (M)"
          onClick={() =>
            setDoubleStretchMode(
              stretchMode === "master_tempo" ? "repitch" : "master_tempo",
            )
          }
        >
          {stretchMode === "master_tempo" ? "Master Tempo" : "Repitch"}
        </button>
        <button
          type="button"
          className="chip"
          aria-pressed={postDropBars === 48}
          title="Listen for 32 or 48 bars after the lined-up point"
          onClick={() => setDoublePostDropBars(postDropBars === 32 ? 48 : 32)}
        >
          {postDropBars}b window
        </button>
      </div>

      <div
        className="qd-tune-group num"
        role="group"
        aria-label="Phrase and kick alignment"
      >
        <span className="qd-tune-label">Deck B</span>
        <span className="qd-nudge-cluster">
          <button
            type="button"
            className="chip"
            title="Shift Deck B earlier by 4 bars (Shift+[)"
            onClick={() => shiftDeckBBars(-4)}
          >
            -4b
          </button>
          <button
            type="button"
            className="chip"
            title="Shift Deck B earlier by 1 bar ([)"
            onClick={() => shiftDeckBBars(-1)}
          >
            -1b
          </button>
          <button
            type="button"
            className="chip qd-readout"
            title="Reset Deck B bar phrase offset to 0"
            onClick={() => resetDeckBBars()}
          >
            {barOffsetB > 0 ? `+${barOffsetB}` : barOffsetB}b
          </button>
          <button
            type="button"
            className="chip"
            title="Shift Deck B later by 1 bar (])"
            onClick={() => shiftDeckBBars(1)}
          >
            +1b
          </button>
          <button
            type="button"
            className="chip"
            title="Shift Deck B later by 4 bars (Shift+])"
            onClick={() => shiftDeckBBars(4)}
          >
            +4b
          </button>
        </span>

        <span className="qd-nudge-cluster">
          <button
            type="button"
            className="chip"
            title="Nudge Deck B 5 ms earlier (, · Shift+, for 1 ms)"
            onClick={() => nudgeDeckB(-5)}
          >
            -5ms
          </button>
          <button
            type="button"
            className="chip qd-readout"
            title={`Auto kick-transient offset: ${plan.auto_micro_offset_ms >= 0 ? "+" : ""}${plan.auto_micro_offset_ms.toFixed(1)} ms. Click to reset.`}
            onClick={() => resetDeckBNudge()}
          >
            {nudgeMs >= 0 ? "+" : ""}
            {nudgeMs.toFixed(1)}ms
            {Math.abs(nudgeMs - plan.auto_micro_offset_ms) > 0.15 && (
              <RotateCcw size={10} aria-hidden="true" />
            )}
          </button>
          <button
            type="button"
            className="chip"
            title="Nudge Deck B 5 ms later (. · Shift+. for 1 ms)"
            onClick={() => nudgeDeckB(5)}
          >
            +5ms
          </button>
        </span>
      </div>
    </>
  );
}
