import { useState } from "react";
import { backend, errorMessage } from "../lib/backend";
import { describeEdit } from "../lib/companion";
import { formatDateTime } from "../lib/format";
import type { CompanionRejectedOp } from "../lib/types";
import { notifyError } from "../store/toasts";

/** Edits made on this device that the other side turned down. */
export function RejectedEdits({
  title,
  hint,
  edits,
  disabled,
  onDismissed,
}: {
  title: string;
  hint: string;
  edits: CompanionRejectedOp[];
  disabled: boolean;
  onDismissed: () => void;
}) {
  const [busy, setBusy] = useState(false);
  if (edits.length === 0) return null;

  const dismiss = async (id: number) => {
    setBusy(true);
    try {
      await backend.companionDismissRejectedOp(id);
      onDismissed();
    } catch (error) {
      notifyError(`Couldn't dismiss the edit: ${errorMessage(error)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="companion-rejected" aria-label={title}>
      <h4>{title}</h4>
      <p className="hint">{hint}</p>
      <ul>
        {edits.map((op) => (
          <li key={op.id}>
            <span>
              {describeEdit(op.kind, op.payload)}
              <small> {formatDateTime(op.created_at)}</small>
            </span>
            <button
              type="button"
              className="btn"
              disabled={disabled || busy}
              onClick={() => void dismiss(op.id)}
            >
              Dismiss
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
