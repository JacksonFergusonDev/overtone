import { ArrowLeft, Bookmark, Link2 } from "lucide-react";
import {
  editedTransition,
  openDoubleBlockMenu,
  saveDouble,
  selectBlock,
  transitionsBetween,
  useBlocks,
} from "../../store/blocks";
import { hasUnsavedChanges, useQuickDouble } from "../../store/quickDouble";
import { selectSetPlan } from "../../store/setPlans";
import { setView } from "../../store/ui";
import { notify } from "../../store/toasts";

/** Goes back to where the editor was opened from. */
function BackButton() {
  const origin = useQuickDouble((s) => s.work?.origin ?? null);
  const name = useBlocks((s) =>
    origin?.kind === "block"
      ? s.blocks.find(({ id }) => id === origin.id)?.name
      : s.plans.find(({ id }) => id === origin?.id)?.name,
  );
  if (!origin || name === undefined) return null;
  return (
    <button
      type="button"
      className="btn btn-small"
      onClick={() => {
        if (origin.kind === "block") selectBlock(origin.id);
        else selectSetPlan(origin.id);
        setView("blocks");
        if (hasUnsavedChanges(useQuickDouble.getState())) {
          notify("Your changes to the transition aren't saved yet.", {
            label: "Save",
            onSelect: () => void saveDouble(),
          });
        }
      }}
    >
      <ArrowLeft size={13} aria-hidden="true" /> Back to {name}
    </button>
  );
}

/** Keeps the transition that is set up now, on its own or in a block. */
export function SaveDoubleButtons({ disabled }: { disabled: boolean }) {
  const transitions = useBlocks((s) => s.transitions);
  const plan = useQuickDouble((s) => s.plan);
  const work = useQuickDouble((s) => s.work);
  const unsaved = useQuickDouble(hasUnsavedChanges);
  const saved =
    plan !== null &&
    (editedTransition(
      transitions,
      work,
      plan.deck_a.track_id,
      plan.deck_b.track_id,
    ) !== null ||
      transitionsBetween(
        transitions,
        plan.deck_a.track_id,
        plan.deck_b.track_id,
      ).some(
        ({ settings }) =>
          settings?.point_a.anchor_id === plan.deck_a.selected_anchor_id &&
          settings?.point_b.anchor_id === plan.deck_b.selected_anchor_id,
      ));
  const save = (asNew: boolean) =>
    void saveDouble(asNew).then((done) => {
      if (!done) return;
      notify(saved && !asNew ? "Transition updated" : "Transition saved");
    });
  return (
    <>
      <BackButton />
      {unsaved && <span className="qd-badge warn">Unsaved changes</span>}
      <button
        type="button"
        className="btn btn-small"
        title={
          saved
            ? "Replace the setup you saved"
            : "Save this setup, to open it again from a block"
        }
        disabled={disabled}
        onClick={() => save(false)}
      >
        <Bookmark size={13} aria-hidden="true" />{" "}
        {saved ? "Update transition" : "Save transition"}
      </button>
      {saved && (
        <button
          type="button"
          className="btn btn-small"
          title="Keep the saved one and save this as a second transition"
          disabled={disabled}
          onClick={() => save(true)}
        >
          Save as new
        </button>
      )}
      <button
        type="button"
        className="btn btn-small"
        aria-haspopup="menu"
        title="Save this transition and add it to a block"
        disabled={disabled}
        onClick={(event) => {
          const { left, bottom } = event.currentTarget.getBoundingClientRect();
          openDoubleBlockMenu(left, bottom + 4);
        }}
      >
        <Link2 size={13} aria-hidden="true" /> Add to block…
      </button>
    </>
  );
}
