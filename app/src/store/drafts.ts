import { create } from "zustand";

/**
 * Text typed into a field that isn't saved yet, by the field it belongs to.
 * Changing the view, the track, or the set takes such a field off the page,
 * and ⌘ shortcuts do that even while you type. Its text waits here until the
 * field is back.
 */
export const useDrafts = create<ReadonlyMap<string, string>>(() => new Map());

export function setDraft(field: string, text: string): void {
  useDrafts.setState(new Map(useDrafts.getState()).set(field, text), true);
}

export function dropDraft(field: string): void {
  const next = new Map(useDrafts.getState());
  if (next.delete(field)) useDrafts.setState(next, true);
}

/** A field's unsaved text, or undefined when nothing is being typed there. */
export function useDraft(field: string): string | undefined {
  return useDrafts((drafts) => drafts.get(field));
}

export function resetDrafts(): void {
  useDrafts.setState(new Map(), true);
}
