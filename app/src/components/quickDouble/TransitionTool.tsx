import { RotateCcw, SlidersHorizontal } from "lucide-react";
import { useState, type KeyboardEvent } from "react";
import type { Snap } from "../../lib/pointGrid";
import {
  anchorOptions,
  barKeyStep,
  clampBassSwap,
  isDropPoint,
  isTransitionCustomized,
  presetBassSwapBar,
  setWindowEnd,
  setWindowLength,
  setWindowStart,
  TRANSITION_PRESET_DESCRIPTIONS,
  TRANSITION_PRESET_LABELS,
  TRANSITION_PRESET_ORDER,
  transitionWindowBars,
} from "../../lib/quickDouble";
import type {
  DoublePlan,
  DoubleTransitionPreset,
  TransitionAnchor,
} from "../../lib/types";
import {
  patchTransition,
  resetTransitionToPreset,
  setSnap,
  setTransitionPreset,
  toggleTune,
  useQuickDouble,
} from "../../store/quickDouble";
import { TransitionLane } from "./TransitionLane";

const barText = (bars: number) => String(Math.round(bars * 100) / 100);

/**
 * A number of bars to type, or step with the arrows as the handles on the lane
 * step.
 */
function BarsField({
  label,
  unit,
  value,
  suffix,
  placeholder,
  from = value ?? 0,
  onChange,
}: {
  label: string;
  /** Said after the label, for those who can't see the caption. */
  unit: string;
  value: number | null;
  /** The unit, written after the box. */
  suffix?: string;
  placeholder?: string;
  /** Where the arrows start while there is no value. */
  from?: number;
  onChange: (bars: number) => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  /** The number being typed, if it is one. */
  const typed = () => {
    const text = draft?.trim().replace("−", "-");
    return text && Number.isFinite(Number(text)) ? Number(text) : null;
  };
  const commit = () => {
    const bars = typed();
    setDraft(null);
    if (bars !== null) onChange(bars);
  };
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter") commit();
    else if (event.key === "Escape") setDraft(null);
    // Left and right move the caret.
    else if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") {
      const step = barKeyStep(event);
      if (step === null) return;
      event.preventDefault();
      const base = typed() ?? from;
      setDraft(null);
      onChange(base + step);
    }
  };
  return (
    <label className="qd-bars-field">
      <span>{label}</span>
      <input
        type="text"
        className="num"
        aria-label={`${label}, ${unit}`}
        value={draft ?? (value === null ? "" : barText(value))}
        placeholder={placeholder}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commit}
        onKeyDown={onKeyDown}
      />
      {suffix && <span className="qd-unit">{suffix}</span>}
    </label>
  );
}

/**
 * The transition as one tool: its kind, where it sits and how long it is, and
 * where the bass swaps, over a lane to drag them on.
 */
export function TransitionTool({ plan }: { plan: DoublePlan }) {
  const transition = useQuickDouble((s) => s.transition);
  const snap = useQuickDouble((s) => s.snap);
  const tuneOpen = useQuickDouble((s) => s.tuneOpen);
  const customized = isTransitionCustomized(transition);
  const [start, end] = transitionWindowBars(transition);
  const length = end - start;
  const bassOwner = useQuickDouble((s) => s.bassOwner);
  const presetSwap = presetBassSwapBar(transition, bassOwner);
  const point =
    isDropPoint(plan.deck_a) && isDropPoint(plan.deck_b)
      ? "the drop"
      : "the mix point";
  const fromPoint = `bars from ${point}`;

  return (
    <div className="qd-tool" role="group" aria-label="Transition">
      <div className="qd-tool-bar">
        <select
          aria-label="Kind of transition"
          className="qd-select qd-kind"
          title={`${TRANSITION_PRESET_DESCRIPTIONS[transition.preset]} (E cycles)`}
          value={transition.preset}
          onChange={(event) =>
            setTransitionPreset(event.target.value as DoubleTransitionPreset)
          }
        >
          {TRANSITION_PRESET_ORDER.map((preset) => (
            <option key={preset} value={preset}>
              {TRANSITION_PRESET_LABELS[preset]}
            </option>
          ))}
        </select>

        <span
          className="qd-tool-group qd-window-fields"
          role="group"
          aria-label={`Window, in ${fromPoint}`}
        >
          <BarsField
            label="From"
            unit={fromPoint}
            value={start}
            onChange={(bar) => patchTransition(setWindowStart(transition, bar))}
          />
          <BarsField
            label="To"
            unit={fromPoint}
            value={end}
            onChange={(bar) => patchTransition(setWindowEnd(transition, bar))}
          />
          <span className="qd-unit qd-from-unit">{fromPoint}</span>
          <BarsField
            label="Length"
            unit="bars"
            suffix="bars"
            value={length}
            onChange={(bars) =>
              patchTransition(setWindowLength(transition, bars))
            }
          />
          <button
            type="button"
            className="chip"
            aria-label="Halve the length"
            onClick={() =>
              patchTransition(
                // Half a beat is a cut.
                setWindowLength(transition, length <= 0.25 ? 0 : length / 2),
              )
            }
          >
            ½
          </button>
          <button
            type="button"
            className="chip"
            aria-label="Double the length"
            onClick={() =>
              patchTransition(
                setWindowLength(transition, length === 0 ? 0.25 : length * 2),
              )
            }
          >
            ×2
          </button>
          <select
            aria-label="Placement"
            className="qd-select"
            title={`Where the window sits on ${point}`}
            value={transition.offset_bars === 0 ? transition.anchor : "moved"}
            onChange={(event) =>
              patchTransition({
                anchor: event.target.value as TransitionAnchor,
                offset_bars: 0,
              })
            }
          >
            {transition.offset_bars !== 0 && (
              <option value="moved" disabled>
                Moved
              </option>
            )}
            {anchorOptions(point).map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
        </span>

        <span className="qd-tool-group">
          <BarsField
            label="Bass swap"
            unit={fromPoint}
            value={transition.bass_swap_bar}
            placeholder={presetSwap === null ? "No swap" : "Auto"}
            from={transition.bass_swap_bar ?? presetSwap ?? 0}
            onChange={(bar) =>
              patchTransition({ bass_swap_bar: clampBassSwap(bar) })
            }
          />
          <button
            type="button"
            className="icon-button small"
            aria-label="Reset the bass swap"
            title="Use the preset's own bass swap"
            disabled={transition.bass_swap_bar === null}
            onClick={() => patchTransition({ bass_swap_bar: null })}
          >
            <RotateCcw size={12} aria-hidden="true" />
          </button>
        </span>

        <span className="qd-tool-group qd-tool-end">
          <select
            aria-label="Snap points to"
            className="qd-select"
            title="Where a click or drag in a track's overview lands"
            value={snap}
            onChange={(event) => setSnap(event.target.value as Snap)}
          >
            <option value="bar">Snap: Bar</option>
            <option value="beat">Snap: Beat</option>
            <option value="off">Snap: Off</option>
          </select>
          <button
            type="button"
            className="chip qd-tune-btn"
            aria-expanded={tuneOpen}
            aria-controls="qd-fine-tune"
            title="Curve, filter, echo, reverb and vocal ducking (T)"
            onClick={toggleTune}
          >
            <SlidersHorizontal size={12} aria-hidden="true" />
            Tune
            {customized && (
              <span
                className="qd-tune-dot"
                aria-label="Customized from preset defaults"
              />
            )}
          </button>
          <button
            type="button"
            className="btn btn-small"
            title="Restore the preset's own length, position, bass swap and effects"
            disabled={!customized}
            onClick={() => resetTransitionToPreset()}
          >
            Reset
          </button>
        </span>
      </div>
      <TransitionLane plan={plan} />
    </div>
  );
}
