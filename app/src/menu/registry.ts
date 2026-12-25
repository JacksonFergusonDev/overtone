/**
 * Menu commands that belong to one view and act on state it keeps to itself,
 * such as a spectrogram's zoom. The view offers them while it's showing, and
 * the menu bar runs what the view's own button runs.
 */
import { useEffect, useState } from "react";

export const VIEW_COMMAND_IDS = [
  "spectrogram.zoomIn",
  "spectrogram.zoomOut",
  "spectrogram.reset",
  "spectrogram.log",
  "spectrogram.cutoff",
  "spectrogram.evidence",
  "spectrogram.profile",
  "spectrogram.guides",
  "layer.sections",
  "layer.beats",
  "layer.instruments",
  "layer.loudness",
  "visualizer.next",
  "visualizer.previous",
  "visualizer.shuffle",
  "visualizer.fullscreen",
] as const;

export type ViewCommandId = (typeof VIEW_COMMAND_IDS)[number];

export interface ViewCommand {
  run: () => void;
  /** Available unless this is false. */
  enabled?: boolean;
  checked?: boolean;
}

type ViewCommands = Partial<Record<ViewCommandId, ViewCommand>>;

const offered = new Map<object, ViewCommands>();
const listeners = new Set<() => void>();

function changed(): void {
  for (const listener of listeners) listener();
}

/** The showing view's command, if it offers it. */
export function viewCommand(id: ViewCommandId): ViewCommand | undefined {
  for (const commands of offered.values()) {
    if (commands[id]) return commands[id];
  }
  return undefined;
}

export function subscribeViewCommands(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Offers a view's commands while `active`. */
export function useViewCommands(active: boolean, commands: ViewCommands): void {
  const [owner] = useState<object>(() => ({}));
  // After every render, so the commands act on what the view shows now.
  useEffect(() => {
    if (!active) return;
    offered.set(owner, commands);
    changed();
  });
  useEffect(() => {
    if (!active) return;
    return () => {
      offered.delete(owner);
      changed();
    };
  }, [active, owner]);
}
