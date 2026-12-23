import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";

const FOCUSABLE =
  'button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), a[href], [tabindex]:not([tabindex="-1"])';

/**
 * Focus and keys for a modal dialog: moves focus to `initial` when the dialog
 * opens, keeps Tab inside `dialog`, calls `onClose` for Escape, and gives focus
 * back to what had it when the dialog closes.
 */
export function useDialogFocus(
  dialog: RefObject<HTMLElement | null>,
  initial: RefObject<HTMLElement | null>,
  onClose: () => void,
  {
    open = true,
    closeKey,
  }: {
    /** False while a dialog component is mounted with nothing to show. */
    open?: boolean;
    /** Another key that closes it, beside Escape. */
    closeKey?: string;
  } = {},
): void {
  const close = useRef(onClose);
  useLayoutEffect(() => {
    close.current = onClose;
  });

  useEffect(() => {
    if (!open) return;
    const previous = document.activeElement as HTMLElement | null;
    initial.current?.focus();
    // On the document, since a click on the dialog's text moves focus out of it.
    const onKeyDown = (event: KeyboardEvent) => {
      // Escape and Tab belong to an input method while it composes text.
      if (event.isComposing) return;
      if (event.key === "Escape" || event.key === closeKey) {
        event.preventDefault();
        // The same key must not also reach the app behind the dialog.
        event.stopPropagation();
        close.current();
        return;
      }
      if (event.key !== "Tab" || !dialog.current) return;
      const items = [
        ...dialog.current.querySelectorAll<HTMLElement>(FOCUSABLE),
      ];
      if (items.length === 0) return;
      const at = items.indexOf(document.activeElement as HTMLElement);
      const edge = event.shiftKey ? 0 : items.length - 1;
      // Also brings focus back if it is somehow outside the dialog.
      if (at !== -1 && at !== edge) return;
      event.preventDefault();
      items[event.shiftKey ? items.length - 1 : 0].focus();
    };
    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("keydown", onKeyDown, true);
      previous?.focus?.();
    };
  }, [dialog, initial, open, closeKey]);
}
