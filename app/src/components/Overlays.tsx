import { X } from "lucide-react";
import { useMemo, useRef } from "react";
import { useDialogFocus } from "../hooks/useDialogFocus";
import { keyLabel } from "../lib/platform";
import { SHORTCUT_GROUPS } from "../lib/shortcuts";
import { backgroundLabel, cancelBackground } from "../store/details";
import { cancelAudit, scanFraction, scanLabel, useJobs } from "../store/jobs";
import { settleChoice, settleConfirm, useConfirm } from "../store/confirm";
import { useLibrary } from "../store/library";
import {
  dismissToast,
  pauseToasts,
  resumeToasts,
  runToastAction,
  useToasts,
} from "../store/toasts";
import { closeModal } from "../store/ui";
import { ProgressBar } from "./SettingsView";

/** Errors are announced as alerts; other messages politely. */
export function Toasts() {
  const toasts = useToasts((s) => s.toasts);
  return (
    <div
      className="toasts"
      onMouseEnter={pauseToasts}
      onMouseLeave={resumeToasts}
      onFocus={pauseToasts}
      onBlur={resumeToasts}
    >
      {toasts.map((toast) => (
        <div
          key={toast.id}
          className={`toast toast-${toast.kind}`}
          role={toast.kind === "error" ? "alert" : "status"}
        >
          <span>{toast.message}</span>
          {toast.action && (
            <button
              type="button"
              className="link-button"
              onClick={() => runToastAction(toast)}
            >
              {toast.action.label}
            </button>
          )}
          <button
            type="button"
            className="icon-button small"
            aria-label="Dismiss"
            onClick={() => dismissToast(toast.id)}
          >
            <X size={12} aria-hidden="true" />
          </button>
        </div>
      ))}
    </div>
  );
}

/** Library counts, plus progress for a running scan or audit. */
export function StatusBar() {
  const total = useLibrary((s) => s.order.length);
  const tracks = useLibrary((s) => s.tracks);
  const missing = useMemo(() => {
    let count = 0;
    for (const track of tracks.values())
      if (track.missing_since !== null) count += 1;
    return count;
  }, [tracks]);
  const scan = useJobs((s) => s.scan);
  const audit = useJobs((s) => s.audit);
  const background = useJobs((s) => s.background);
  const cancelling = audit.cancelling || background.cancelling;
  return (
    <div className="status-bar">
      <span className="num">
        {total.toLocaleString()} tracks
        {missing > 0 && ` · ${missing.toLocaleString()} missing`}
      </span>
      <div className="status-jobs" role="group" aria-label="Background jobs">
        {scan.running && (
          <ProgressBar
            value={scanFraction(scan.progress)}
            label={scanLabel(scan.progress)}
          />
        )}
        {audit.running && (
          <ProgressBar
            value={
              audit.progress && audit.progress.total > 0
                ? audit.progress.done / audit.progress.total
                : null
            }
            label={
              audit.progress
                ? `Auditing ${audit.progress.done.toLocaleString()} of ${audit.progress.total.toLocaleString()}`
                : "Starting audit…"
            }
          />
        )}
        {background.running && (
          <ProgressBar
            value={
              background.total > 0 ? background.done / background.total : null
            }
            label={backgroundLabel(background) ?? "Working…"}
          />
        )}
        {(audit.running || background.running) && (
          <button
            type="button"
            className="link-button"
            aria-label="Cancel the background job"
            disabled={cancelling}
            onClick={() =>
              void (audit.running ? cancelAudit() : cancelBackground())
            }
          >
            {cancelling ? "Cancelling…" : "Cancel"}
          </button>
        )}
      </div>
      <span className="dim">Press ? for shortcuts</span>
    </div>
  );
}

function ChoiceDialog() {
  const request = useConfirm((s) => s.choiceRequest);
  const dialogRef = useRef<HTMLDivElement | null>(null);
  const firstRef = useRef<HTMLButtonElement | null>(null);
  useDialogFocus(dialogRef, firstRef, request !== null);
  if (!request) return null;
  return (
    <div
      className="overlay"
      onMouseDown={(event) =>
        event.target === event.currentTarget && settleChoice(null)
      }
    >
      <div
        ref={dialogRef}
        className="dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="choice-title"
        aria-describedby="choice-body"
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            settleChoice(null);
          }
        }}
      >
        <h2 id="choice-title">{request.title}</h2>
        <p id="choice-body" className="pre-line">
          {request.body}
        </p>
        <div className="dialog-actions dialog-choices">
          {request.choices.map((choice, index) => (
            <button
              key={choice.value}
              ref={index === 0 ? firstRef : undefined}
              type="button"
              className={`btn ${choice.primary ? "btn-primary" : ""}`}
              onClick={() => settleChoice(choice.value)}
            >
              {choice.label}
            </button>
          ))}
          <button
            type="button"
            className="btn"
            onClick={() => settleChoice(null)}
          >
            {request.dismissLabel}
          </button>
        </div>
      </div>
    </div>
  );
}

export function ConfirmDialog() {
  const request = useConfirm((s) => s.request);
  const choiceRequest = useConfirm((s) => s.choiceRequest);
  const dialogRef = useRef<HTMLDivElement | null>(null);
  // Enter shouldn't delete anything by reflex, so Cancel has focus for that.
  const defaultRef = useRef<HTMLButtonElement | null>(null);
  useDialogFocus(dialogRef, defaultRef, request !== null);
  if (choiceRequest) return <ChoiceDialog />;
  if (!request) return null;
  return (
    <div
      className="overlay"
      onMouseDown={(event) =>
        event.target === event.currentTarget && settleConfirm(false)
      }
    >
      <div
        ref={dialogRef}
        className="dialog"
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="confirm-title"
        aria-describedby="confirm-body"
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            settleConfirm(false);
          }
        }}
      >
        <h2 id="confirm-title">{request.title}</h2>
        <p id="confirm-body" className="pre-line">
          {request.body}
        </p>
        <div className="dialog-actions">
          <button
            ref={request.danger ? defaultRef : undefined}
            type="button"
            className="btn"
            onClick={() => settleConfirm(false)}
          >
            Cancel
          </button>
          <button
            ref={request.danger ? undefined : defaultRef}
            type="button"
            className={`btn ${request.danger ? "btn-danger" : "btn-primary"}`}
            onClick={() => settleConfirm(true)}
          >
            {request.confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}

export function ShortcutsOverlay() {
  const dialogRef = useRef<HTMLDivElement | null>(null);
  // The list has focus, so the arrow keys and Page Down scroll it.
  const listRef = useRef<HTMLDivElement | null>(null);
  useDialogFocus(dialogRef, listRef);
  return (
    <div
      className="overlay"
      onMouseDown={(event) =>
        event.target === event.currentTarget && closeModal()
      }
    >
      <div
        ref={dialogRef}
        className="dialog shortcuts"
        role="dialog"
        aria-modal="true"
        aria-labelledby="shortcuts-title"
        onKeyDown={(event) => {
          if (event.key === "Escape" || event.key === "?") {
            event.preventDefault();
            closeModal();
          }
        }}
      >
        <header className="card-header">
          <h2 id="shortcuts-title">Keyboard shortcuts</h2>
          <button
            type="button"
            className="icon-button"
            aria-label="Close"
            onClick={closeModal}
          >
            <X size={16} aria-hidden="true" />
          </button>
        </header>
        <div
          ref={listRef}
          className="shortcut-groups"
          tabIndex={0}
          role="group"
          aria-label="Shortcuts"
        >
          {SHORTCUT_GROUPS.map((group) => (
            <section key={group.title}>
              <h3>{group.title}</h3>
              <dl>
                {group.shortcuts.map((shortcut) => (
                  <div key={shortcut.action} className="shortcut">
                    <dt>
                      {shortcut.keys.map((key) => (
                        <kbd key={key}>{keyLabel(key)}</kbd>
                      ))}
                    </dt>
                    <dd>{shortcut.action}</dd>
                  </div>
                ))}
              </dl>
            </section>
          ))}
        </div>
      </div>
    </div>
  );
}
