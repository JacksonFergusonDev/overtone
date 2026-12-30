import { useJobs } from "../../store/jobs";
import { useUi, type View } from "../../store/ui";
import { useVisualizer } from "../../store/visualizer";

export interface Command {
  run: () => void;
  /** Always available without one. */
  enabled?: () => boolean;
  checked?: () => boolean;
  /** Replaces the title in the menu. */
  title?: () => string | undefined;
}

export interface SubscribableStore {
  subscribe: (listener: () => void) => () => void;
}

export interface FilteredStoreDependency {
  /** Key used for deduplicating filtered subscriptions across domains. */
  store: object;
  subscribeFiltered: (onChange: () => void) => () => void;
}

export type MenuStoreDependency = SubscribableStore | FilteredStoreDependency;

export interface MenuDomain {
  commands: Record<string, Command>;
  stores: readonly MenuStoreDependency[];
}

/** The clock moves several times a second and no menu item depends on it. */
export function ignorePositionTicks<T extends { position: number }>(store: {
  subscribe: (listener: (state: T, before: T) => void) => () => void;
}): FilteredStoreDependency {
  return {
    store,
    subscribeFiltered: (onChange) =>
      store.subscribe((state, before) => {
        const onlyClock = (Object.keys(state) as (keyof T)[]).every(
          (key) => key === "position" || state[key] === before[key],
        );
        if (!onlyClock) onChange();
      }),
  };
}

export const ui = () => useUi.getState();
export const showing = (view: View) => ui().view === view;

/** An audit, lookup, conversion, or other job that uses the files. */
export const busy = () => {
  const { audit, background } = useJobs.getState();
  return audit.running || background.running;
};

export const idle = () => !busy();

/** The sidebar is hidden while the Visualizer fills the screen. */
export const immersive = () =>
  showing("visualizer") && useVisualizer.getState().fullscreen;
