import { RotateCcw } from "lucide-react";
import {
  ANCHOR_OPTIONS,
  CURVE_OPTIONS,
  ECHO_DIVISION_OPTIONS,
  durationOptions,
  EQ_SWAP_OPTIONS,
  eqBlendFitNote,
} from "../../lib/quickDouble";
import type {
  DoubleTransitionConfig,
  DoubleTransitionPreset,
  EchoDivision,
} from "../../lib/types";
import {
  patchTransition,
  resetTransitionToPreset,
} from "../../store/quickDouble";

/** Which of the shape and effect controls change what `preset` does. */
function tuneControls(preset: DoubleTransitionPreset) {
  switch (preset) {
    case "backspin":
    case "brake":
    case "loop_roll":
    case "eq_blend":
      return {
        curve: preset === "eq_blend",
        filter: false,
        echo: false,
        reverb: false,
      };
    case "echo_out":
      return { curve: false, filter: false, echo: true, reverb: false };
    case "reverb_out":
      return { curve: false, filter: false, echo: false, reverb: true };
    default:
      return { curve: true, filter: true, echo: true, reverb: true };
  }
}

export function TransitionFineTune({
  transition,
  customized,
}: {
  transition: DoubleTransitionConfig;
  customized: boolean;
}) {
  const controls = tuneControls(transition.preset);
  const eqOnly = transition.preset === "eq_blend";
  const durations = durationOptions(transition.preset);
  const fitNote = eqBlendFitNote(transition);
  return (
    <div
      id="qd-fine-tune"
      className="qd-fine-tune"
      role="region"
      aria-label="Transition fine-tune"
    >
      <div className="qd-tune-group" role="group" aria-label="Anchor">
        <span className="qd-tune-label">Anchor</span>
        {ANCHOR_OPTIONS.map((opt) => (
          <button
            key={opt.value}
            type="button"
            className="chip qd-tune-chip"
            aria-pressed={transition.anchor === opt.value}
            onClick={() => patchTransition({ anchor: opt.value })}
          >
            {opt.label}
          </button>
        ))}
      </div>

      <div className="qd-tune-group" role="group" aria-label="Duration">
        <span className="qd-tune-label">Duration</span>
        {durations.map((opt) => (
          <button
            key={opt.label}
            type="button"
            className="chip qd-tune-chip num"
            aria-pressed={Math.abs(transition.duration_bars - opt.value) < 0.01}
            onClick={() => patchTransition({ duration_bars: opt.value })}
          >
            {opt.label}
          </button>
        ))}
      </div>

      {eqOnly && (
        <div className="qd-tune-group" role="group" aria-label="EQ swap">
          <span className="qd-tune-label">EQ swap</span>
          {EQ_SWAP_OPTIONS.map((opt) => (
            <button
              key={opt.label}
              type="button"
              className="chip qd-tune-chip num"
              aria-pressed={
                Math.abs(transition.eq_swap_bars - opt.value) < 0.01
              }
              onClick={() => patchTransition({ eq_swap_bars: opt.value })}
            >
              {opt.label}
            </button>
          ))}
        </div>
      )}

      {controls.curve && (
        <div className="qd-tune-group" role="group" aria-label="Curve">
          <span className="qd-tune-label">Curve</span>
          {CURVE_OPTIONS.map((opt) => (
            <button
              key={opt.value}
              type="button"
              className="chip qd-tune-chip"
              aria-pressed={transition.curve === opt.value}
              onClick={() => patchTransition({ curve: opt.value })}
            >
              {opt.label}
            </button>
          ))}
        </div>
      )}

      {controls.filter && (
        <div className="qd-tune-group" role="group" aria-label="Filter">
          <span className="qd-tune-label">Filter</span>
          <label className="qd-slider-field">
            <span>Sweep</span>
            <input
              type="range"
              aria-label="Filter sweep"
              min={0}
              max={1}
              step={0.01}
              value={transition.filter_sweep}
              onChange={(e) =>
                patchTransition({ filter_sweep: Number(e.target.value) })
              }
            />
            <span className="qd-slider-val num">
              {Math.round(transition.filter_sweep * 100)}%
            </span>
          </label>
          <label className="qd-slider-field">
            <span>Res</span>
            <input
              type="range"
              aria-label="Filter resonance"
              min={0}
              max={1}
              step={0.01}
              value={transition.filter_resonance}
              onChange={(e) =>
                patchTransition({
                  filter_resonance: Number(e.target.value),
                })
              }
            />
            <span className="qd-slider-val num">
              {Math.round(transition.filter_resonance * 100)}%
            </span>
          </label>
        </div>
      )}

      {controls.echo && (
        <div className="qd-tune-group" role="group" aria-label="Echo">
          <span className="qd-tune-label">Echo</span>
          <select
            aria-label="Echo division"
            className="qd-select qd-tune-select num"
            value={transition.echo_division}
            onChange={(e) =>
              patchTransition({
                echo_division: e.target.value as EchoDivision,
              })
            }
          >
            {ECHO_DIVISION_OPTIONS.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </select>
          <label className="qd-slider-field">
            <span>Wet</span>
            <input
              type="range"
              aria-label="Echo wet"
              min={0}
              max={1}
              step={0.01}
              value={transition.echo_wet}
              onChange={(e) =>
                patchTransition({ echo_wet: Number(e.target.value) })
              }
            />
            <span className="qd-slider-val num">
              {Math.round(transition.echo_wet * 100)}%
            </span>
          </label>
          <label className="qd-slider-field">
            <span>Fb</span>
            <input
              type="range"
              aria-label="Echo feedback"
              min={0}
              max={0.85}
              step={0.01}
              value={transition.echo_feedback}
              onChange={(e) =>
                patchTransition({ echo_feedback: Number(e.target.value) })
              }
            />
            <span className="qd-slider-val num">
              {Math.round(transition.echo_feedback * 100)}%
            </span>
          </label>
        </div>
      )}

      {controls.reverb && (
        <div className="qd-tune-group" role="group" aria-label="Reverb">
          <span className="qd-tune-label">Reverb</span>
          <label className="qd-slider-field">
            <span>Wet</span>
            <input
              type="range"
              aria-label="Reverb wet"
              min={0}
              max={1}
              step={0.01}
              value={transition.reverb_wet}
              onChange={(e) =>
                patchTransition({ reverb_wet: Number(e.target.value) })
              }
            />
            <span className="qd-slider-val num">
              {Math.round(transition.reverb_wet * 100)}%
            </span>
          </label>
          <label className="qd-slider-field">
            <span>Decay</span>
            <input
              type="range"
              aria-label="Reverb decay"
              min={0.2}
              max={0.92}
              step={0.01}
              value={transition.reverb_decay}
              onChange={(e) =>
                patchTransition({ reverb_decay: Number(e.target.value) })
              }
            />
            <span className="qd-slider-val num">
              {Math.round(transition.reverb_decay * 100)}%
            </span>
          </label>
        </div>
      )}

      <button
        type="button"
        className="btn btn-small qd-tune-reset"
        title="Restore active preset defaults"
        disabled={!customized}
        onClick={() => resetTransitionToPreset()}
      >
        <RotateCcw size={12} aria-hidden="true" /> Reset
      </button>

      {fitNote && (
        <p className="qd-tune-note dim small" role="status">
          {fitNote}
        </p>
      )}
    </div>
  );
}
