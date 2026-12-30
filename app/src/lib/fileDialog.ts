import * as dialog from "@tauri-apps/plugin-dialog";
import { create } from "zustand";

export type {
  OpenDialogOptions,
  SaveDialogOptions,
} from "@tauri-apps/plugin-dialog";

/** How many system file dialogs are open. The menu bar waits for them. */
export const useFileDialog = create<{ open: number }>(() => ({ open: 0 }));

async function whileOpen<T>(show: () => Promise<T>): Promise<T> {
  useFileDialog.setState((s) => ({ open: s.open + 1 }));
  try {
    return await show();
  } finally {
    useFileDialog.setState((s) => ({ open: s.open - 1 }));
  }
}

/** The system's open dialog. Use this rather than the plugin's own. */
export function open<T extends dialog.OpenDialogOptions>(
  options?: T,
): Promise<dialog.OpenDialogReturn<T>> {
  return whileOpen(() => dialog.open(options));
}

/** The system's save dialog. Use this rather than the plugin's own. */
export function save(
  options?: dialog.SaveDialogOptions,
): Promise<string | null> {
  return whileOpen(() => dialog.save(options));
}
