import { Check, Trash2 } from "lucide-react";
import { useMemo } from "react";
import { trackTitle } from "../../lib/format";
import {
  checkCamelotCompatibility,
  foldTempo,
  formatStretchPct,
  STRETCH_WARNING_PCT,
  TRANSITION_PRESET_LABELS,
} from "../../lib/quickDouble";
import type { SavedTransition, Track, TransitionId } from "../../lib/types";
import { openTracksInQuickDouble } from "../../store/actions";
import {
  annotatePair,
  deleteTransitionWithConfirm,
  openTransition,
  transitionFor,
  transitionsBetween,
  useBlocks,
} from "../../store/blocks";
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

const describe = ({ settings }: SavedTransition) =>
  settings
    ? `${TRANSITION_PRESET_LABELS[settings.transition.preset]} · ${settings.point_a.label} → ${settings.point_b.label}`
    : "Notes only";

/**
 * The mix from one track into the next. Notes and **Practiced** work before
 * there is a Quick Double setup.
 */
export function Join({
  a,
  b,
  chosenId = null,
  onChoose,
}: {
  a: Track;
  b: Track;
  /** The transition picked among several. Otherwise the newest one counts. */
  chosenId?: TransitionId | null;
  onChoose?: (id: TransitionId) => void;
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
          setup && <span className="truncate">{describe(setup)}</span>
        )}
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
            onClick={() =>
              setup
                ? void openTransition(setup)
                : openTracksInQuickDouble([a.id, b.id], false)
            }
          >
            <QuickDoubleIcon size={13} aria-hidden="true" /> Quick Double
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
