import { create } from "zustand";

export type ContextMenuItem =
  | { type: "separator" }
  | {
      type?: "action";
      label: string;
      shortcut?: string;
      disabled?: boolean;
      danger?: boolean;
      onSelect: () => void;
    };

export interface ContextMenuState {
  open: boolean;
  x: number;
  y: number;
  items: ContextMenuItem[];
}

export const useContextMenu = create<ContextMenuState>(() => ({
  open: false,
  x: 0,
  y: 0,
  items: [],
}));

export function openContextMenu(
  x: number,
  y: number,
  items: ContextMenuItem[],
): void {
  if (items.length === 0) return;
  useContextMenu.setState({ open: true, x, y, items });
}

export function closeContextMenu(): void {
  if (!useContextMenu.getState().open) return;
  useContextMenu.setState({ open: false, items: [] });
}
