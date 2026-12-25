import { create } from "zustand";
import type { DuplicateProgress } from "../bindings/DuplicateProgress";
import type { DuplicateReport } from "../bindings/DuplicateReport";
import { backend, errorMessage, isCommandError } from "../lib/backend";

interface DuplicatesState {
  /** Null while no search is running. */
  progress: DuplicateProgress | null;
  report: DuplicateReport | null;
  error: string | null;
  exactOnly: boolean;
  cancelling: boolean;
}

const initialState: DuplicatesState = {
  progress: null,
  report: null,
  error: null,
  exactOnly: false,
  cancelling: false,
};

export const useDuplicates = create<DuplicatesState>(() => initialState);

export function resetDuplicates(): void {
  useDuplicates.setState(initialState, true);
}

export function setExactOnly(exactOnly: boolean): void {
  useDuplicates.setState({ exactOnly });
}

export async function findDuplicates(): Promise<void> {
  const { progress, exactOnly } = useDuplicates.getState();
  if (progress) return;
  useDuplicates.setState({
    progress: { done: 0, total: 0 },
    report: null,
    error: null,
    cancelling: false,
  });
  try {
    const report = await backend.findDuplicates(exactOnly, (next) =>
      useDuplicates.setState({ progress: next }),
    );
    useDuplicates.setState({ report });
  } catch (error) {
    useDuplicates.setState({
      error:
        isCommandError(error) && error.code === "busy"
          ? "Another job is running; wait for it or cancel it."
          : errorMessage(error),
    });
  } finally {
    useDuplicates.setState({ progress: null });
  }
}

export async function cancelDuplicates(): Promise<void> {
  useDuplicates.setState({ cancelling: true });
  try {
    await backend.cancelAudit();
  } catch (error) {
    useDuplicates.setState({ cancelling: false, error: errorMessage(error) });
  }
}
