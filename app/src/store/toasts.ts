import { create } from "zustand";

export type ToastKind = "info" | "error";

/** A button in a toast, such as **Undo**. Choosing it dismisses the toast. */
export interface ToastAction {
  label: string;
  onSelect: () => void;
}

export interface Toast {
  id: number;
  kind: ToastKind;
  message: string;
  action?: ToastAction;
}

interface ToastState {
  toasts: Toast[];
}

export const useToasts = create<ToastState>(() => ({ toasts: [] }));

let nextId = 1;
const timers = new Map<number, ReturnType<typeof setTimeout>>();

/** Time to read a message, and to reach for its button if it has one. */
function lifetime({ kind, action }: Toast): number {
  if (kind === "error") return 10_000;
  return action ? 8_000 : 4_000;
}

function startTimer(toast: Toast): void {
  timers.set(
    toast.id,
    setTimeout(() => dismissToast(toast.id), lifetime(toast)),
  );
}

export function dismissToast(id: number): void {
  const timer = timers.get(id);
  if (timer) clearTimeout(timer);
  timers.delete(id);
  useToasts.setState((state) => ({
    toasts: state.toasts.filter((toast) => toast.id !== id),
  }));
  // Closing the toast that had the pointer or focus doesn't report a blur.
  resumeToasts();
}

export function resetToasts(): void {
  for (const timer of timers.values()) clearTimeout(timer);
  timers.clear();
  useToasts.setState({ toasts: [] });
}

/** Does what a toast's button says, and closes it. */
export function runToastAction(toast: Toast): void {
  dismissToast(toast.id);
  toast.action?.onSelect();
}

const undoable = (): Toast | undefined =>
  useToasts
    .getState()
    .toasts.filter(({ action }) => action?.label === "Undo")
    .at(-1);

export const canUndo = (): boolean => undoable() !== undefined;

/** Undoes the latest thing that still offers it (`⌘ Z`). */
export function undoLatest(): void {
  const toast = undoable();
  if (toast) runToastAction(toast);
}

/** Keeps every toast up while the pointer or focus is on one of them. */
export function pauseToasts(): void {
  for (const timer of timers.values()) clearTimeout(timer);
  timers.clear();
}

/** Starts each toast's time again once the pointer and focus have left. */
export function resumeToasts(): void {
  for (const toast of useToasts.getState().toasts) {
    if (!timers.has(toast.id)) startTimer(toast);
  }
}

/** Shows a message; info clears after 4 s (8 s with a button), errors after 10 s. */
export function showToast(
  kind: ToastKind,
  message: string,
  action?: ToastAction,
): number {
  const toast: Toast = { id: nextId, kind, message, action };
  nextId += 1;
  useToasts.setState((state) => ({
    toasts: [...state.toasts.slice(-4), toast],
  }));
  startTimer(toast);
  return toast.id;
}

export const notifyError = (message: string): number =>
  showToast("error", message);
export const notify = (message: string, action?: ToastAction): number =>
  showToast("info", message, action);
