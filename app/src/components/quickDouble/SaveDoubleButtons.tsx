import { Bookmark, Link2 } from "lucide-react";
import {
  openDoubleBlockMenu,
  saveDouble,
  transitionsBetween,
  useBlocks,
} from "../../store/blocks";
import { useQuickDouble } from "../../store/quickDouble";
import { notify } from "../../store/toasts";

/** Keeps the transition that is set up now, on its own or in a block. */
export function SaveDoubleButtons({ disabled }: { disabled: boolean }) {
  const transitions = useBlocks((s) => s.transitions);
  const plan = useQuickDouble((s) => s.plan);
  const saved =
    plan !== null &&
    transitionsBetween(
      transitions,
      plan.deck_a.track_id,
      plan.deck_b.track_id,
    ).some(
      ({ settings }) =>
        settings?.point_a.anchor_id === plan.deck_a.selected_anchor_id &&
        settings?.point_b.anchor_id === plan.deck_b.selected_anchor_id,
    );
  return (
    <>
      <button
        type="button"
        className="btn btn-small"
        title={
          saved
            ? "Replace the setup you saved for these two drops"
            : "Save this setup, to open it again from a block"
        }
        disabled={disabled}
        onClick={() =>
          void saveDouble().then((done) => {
            if (done) notify(saved ? "Transition updated" : "Transition saved");
          })
        }
      >
        <Bookmark size={13} aria-hidden="true" />{" "}
        {saved ? "Update transition" : "Save transition"}
      </button>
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
