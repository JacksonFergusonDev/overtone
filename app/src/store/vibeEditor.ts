import { create } from "zustand";
import { errorMessage } from "../lib/backend";
import type { VibeId } from "../lib/types";
import { vibeSlug, vibeWithDescendants } from "../lib/vibes";
import { confirmAction } from "./confirm";
import { deleteVibe, useLibrary } from "./library";
import { notifyError } from "./toasts";
import { showVibe, useUi } from "./ui";

/** What the sidebar's vibe list is being asked to change. */
interface VibeEditorState {
  /** The start of the new vibe's path, or null while none is being made. */
  creating: string | null;
  renaming: VibeId | null;
  moving: VibeId | null;
  /** Vibes whose children are hidden. */
  collapsed: ReadonlySet<VibeId>;
}

const initialState: VibeEditorState = {
  creating: null,
  renaming: null,
  moving: null,
  collapsed: new Set(),
};

export const useVibeEditor = create<VibeEditorState>(() => initialState);

export function resetVibeEditor(): void {
  useVibeEditor.setState(initialState, true);
}

function pathOf(id: VibeId): string | undefined {
  return useLibrary.getState().vibes.find((vibe) => vibe.id === id)?.path;
}

/**
 * Shows the field for a new vibe's name, below `parent` if there is one. A
 * field that's already there keeps its text.
 */
export function startNewVibe(parent: VibeId | null = null): void {
  if (parent === null && useVibeEditor.getState().creating !== null) return;
  const path = parent === null ? undefined : pathOf(parent);
  useVibeEditor.setState({ creating: path === undefined ? "" : `${path}/` });
}

export function stopNewVibe(): void {
  useVibeEditor.setState({ creating: null });
}

/** Turns a vibe's row into a name field, opening the vibes it's inside. */
export function startRenamingVibe(id: VibeId): void {
  const slug = vibeSlug(pathOf(id) ?? "");
  const parents = useLibrary
    .getState()
    .vibes.filter((vibe) => slug.startsWith(`${vibeSlug(vibe.path)}/`))
    .map((vibe) => vibe.id);
  useVibeEditor.setState(({ collapsed }) => ({
    renaming: id,
    collapsed: new Set([...collapsed].filter((c) => !parents.includes(c))),
  }));
}

export function stopRenamingVibe(): void {
  useVibeEditor.setState({ renaming: null });
}

export function startMovingVibe(id: VibeId): void {
  useVibeEditor.setState({ moving: id });
}

export function stopMovingVibe(): void {
  useVibeEditor.setState({ moving: null });
}

export function toggleVibeCollapsed(id: VibeId): void {
  useVibeEditor.setState(({ collapsed }) => {
    const next = new Set(collapsed);
    if (!next.delete(id)) next.add(id);
    return { collapsed: next };
  });
}

export async function deleteVibeWithConfirm(id: VibeId): Promise<void> {
  const removed = vibeWithDescendants(useLibrary.getState().vibes, id);
  const nested = removed.size - 1;
  const ok = await confirmAction({
    title: `Delete “${pathOf(id) ?? "vibe"}”?`,
    body:
      (nested > 0
        ? `This also deletes ${nested} nested ${nested === 1 ? "vibe" : "vibes"}. `
        : "") +
      "Tracks stay in your library; only this grouping is removed. Crates synced from it are removed on the next sync.",
    confirmLabel: "Delete vibe",
    danger: true,
  });
  if (!ok) return;
  try {
    await deleteVibe(id);
    const selectedId = useUi.getState().vibeFilter;
    if (selectedId !== null && removed.has(selectedId)) showVibe(null);
  } catch (error) {
    notifyError(`Couldn't delete the vibe: ${errorMessage(error)}`);
  }
}
