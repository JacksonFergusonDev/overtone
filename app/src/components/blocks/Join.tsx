import { Check, Trash2 } from "lucide-react";
import { useMemo } from "react";
import { trackTitle } from "../../lib/format";
import {
  checkCamelotCompatibility,
  DURATION_OPTIONS,
  foldTempo,
  formatStretchPct,
  formatTransitionDuration,
  STRETCH_WARNING_PCT,
  TRANSITION_PRESET_LABELS,
  TRANSITION_PRESET_ORDER,
  setWindowLength,
  withPreset,
} from "../../lib/quickDouble";
import type {
  DoubleTransitionPreset,
  SavedTransition,
  Track,
  TransitionId,
} from "../../lib/types";
import {
  annotatePair,
  deleteTransitionWithConfirm,
  editTransition,
  reshapeTransition,
  transitionFor,
  transitionsBetween,
  useBlocks,
} from "../../store/blocks";
import type { Origin } from "../../store/quickDouble";
import { notify } from "../../store/toasts";
import { QuickDoubleIcon } from "../icons";
import { NotesField } from "./Fields";

/** How the tempo and key of two tracks go together, as far as is known. */
function PairFacts({ a, b }: { a: Track; b: Track }) {
  const bpmA = a.key_bpm.bpm;
  const bpmB = b.key_bpm.bpm;
  const stretch = bpmA && bpmB ? foldTempo(bpmA, bpmB).stretchPct : null;
  const key = checkCamelotCompatibility(
    a.key_bpm.key?.camelot,
    b.key_bpm.key?.camelot,
  );
  return (
    <>
      <span
        className={`qd-badge num ${
          stretch !== null && Math.abs(stretch) > STRETCH_WARNING_PCT
            ? "warn"
            : "neutral"
        }`}
        title="How far the second track's tempo has to move to match the first"
      >
        {stretch === null ? "Tempo unknown" : formatStretchPct(stretch)}
      </span>
      <span
        className={`qd-badge ${
          key.harmonic === null ? "neutral" : key.harmonic ? "ok" : "danger"
        }`}
      >
        {key.label}
      </span>
    </>
  );
}

const places = ({ settings }: SavedTransition) =>
  settings ? `${settings.point_a.label} → ${settings.point_b.label}` : "";

const describe = (saved: SavedTransition) =>
  saved.settings
    ? `${TRANSITION_PRESET_LABELS[saved.settings.transition.preset]} · ${places(saved)}`
    : "Notes only";

/** The kind and length of a saved transition, changed without opening it. */
function Shape({ saved, pair }: { saved: SavedTransition; pair: string }) {
  const config = saved.settings!.transition;
  const length = config.duration_bars;
  const lengths = DURATION_OPTIONS.some(({ value }) => value === length)
    ? DURATION_OPTIONS
    : [
        ...DURATION_OPTIONS,
        { value: length, label: formatTransitionDuration(length) },
      ].sort((x, y) => x.value - y.value);
  return (
    <>
      <select
        aria-label={`Kind of transition from ${pair}`}
        className="qd-select"
        value={config.preset}
        onChange={(event) => {
          const preset = event.target.value as DoubleTransitionPreset;
          // A kind brings its own effects, so the tuned ones can be had back.
          void reshapeTransition(saved.id, (old) =>
            withPreset(old, preset),
          ).then((undo) => {
            if (!undo) return;
            const label = TRANSITION_PRESET_LABELS[preset];
            notify(`Changed the transition to ${label}`, {
              label: "Undo",
              onSelect: undo,
            });
          });
        }}
      >
        {TRANSITION_PRESET_ORDER.map((preset) => (
          <option key={preset} value={preset}>
            {TRANSITION_PRESET_LABELS[preset]}
          </option>
        ))}
      </select>
      <select
        aria-label={`Length of the transition from ${pair}`}
        className="qd-select"
        value={length}
        onChange={(event) => {
          const bars = Number(event.target.value);
          void reshapeTransition(saved.id, (old) => setWindowLength(old, bars));
        }}
      >
        {lengths.map(({ value, label }) => (
          <option key={value} value={value}>
            {label}
          </option>
        ))}
      </select>
    </>
  );
}

/**
 * The mix from one track into the next. Notes and **Practiced** work before
 * there is a Quick Double setup.
 */
export function Join({
  a,
  b,
  chosenId = null,
  onChoose,
  origin,
}: {
  a: Track;
  b: Track;
  /** The transition picked among several. Otherwise the newest one counts. */
  chosenId?: TransitionId | null;
  onChoose?: (id: TransitionId) => void;
  /** Where the editor goes back to. */
  origin: Origin;
}) {
  const transitions = useBlocks((s) => s.transitions);
  const saved = useMemo(
    () => transitionsBetween(transitions, a.id, b.id),
    [transitions, a.id, b.id],
  );
  const chosen = transitionFor(saved, a.id, b.id, chosenId);
  const setup = chosen?.settings ? chosen : undefined;
  const practiced = chosen?.practiced ?? false;
  const pair = `${trackTitle(a)} into ${trackTitle(b)}`;
  return (
    <div className="block-join" role="group" aria-label={`Mix ${pair}`}>
      <div className="block-join-row">
        <PairFacts a={a} b={b} />
        {chosen && onChoose && saved.length > 1 ? (
          <select
            aria-label={`Transition from ${pair}`}
            value={chosen.id}
            onChange={(event) => onChoose(Number(event.target.value))}
          >
            {saved.map((option) => (
              <option key={option.id} value={option.id}>
                {describe(option)}
              </option>
            ))}
          </select>
        ) : (
          setup && <span className="truncate">{places(setup)}</span>
        )}
        {setup && <Shape saved={setup} pair={pair} />}
        <span className="block-join-actions">
          <button
            type="button"
            className="chip"
            aria-pressed={practiced}
            title="Mark that you have practiced this transition"
            onClick={() =>
              void annotatePair(a.id, b.id, chosen?.id, {
                practiced: !practiced,
              })
            }
          >
            {practiced && <Check size={12} aria-hidden="true" />}
            Practiced
          </button>
          <button
            type="button"
            className="btn btn-small"
            disabled={
              a.id === b.id ||
              a.missing_since !== null ||
              b.missing_since !== null
            }
            title={
              setup
                ? "Open this transition in Quick Double as you saved it"
                : "Work out this transition in Quick Double"
            }
            onClick={() => void editTransition(a.id, b.id, setup, origin)}
          >
            <QuickDoubleIcon size={13} aria-hidden="true" /> Edit transition
          </button>
          {setup && (
            <button
              type="button"
              className="icon-button small"
              aria-label={`Delete the saved transition from ${pair}`}
              title="Delete this saved transition"
              onClick={() => void deleteTransitionWithConfirm(setup)}
            >
              <Trash2 size={13} aria-hidden="true" />
            </button>
          )}
        </span>
      </div>
      <NotesField
        // The pair's own field until there are several transitions, so that
        // text being typed stays when the first one is made.
        field={
          chosen && saved.length > 1
            ? `transition:${chosen.id}`
            : `pair:${a.id}:${b.id}`
        }
        label={`Notes on ${pair}`}
        placeholder="Notes, such as when to swap the bass"
        value={chosen?.notes ?? ""}
        onSave={(notes) => annotatePair(a.id, b.id, chosen?.id, { notes })}
      />
    </div>
  );
}
