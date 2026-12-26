import {
  createContext,
  memo,
  useContext,
  useState,
  type ReactNode,
} from "react";

/** Whether what is around a component is on screen. */
export const ShownContext = createContext(true);

/** False inside a panel that is kept but hidden, which needn't load anything. */
export const useShown = () => useContext(ShownContext);

const Kept = memo(
  function Kept({
    label,
    shown,
    children,
  }: {
    label: string;
    shown: boolean;
    children: ReactNode;
  }) {
    const around = useShown();
    return (
      <div
        className="history-kept"
        role="tabpanel"
        aria-label={label}
        hidden={!shown}
      >
        <ShownContext value={around && shown}>{children}</ShownContext>
      </div>
    );
  },
  // A hidden panel catches up when it's shown, so a filter only redraws what
  // is on screen.
  (before, after) => !before.shown && !after.shown,
);

/**
 * What a row of tabs switches between. A panel stays mounted once shown, so
 * its search, choices and scroll position are still there on the way back.
 */
export function KeptPanels<T extends string>({
  names,
  current,
  panels,
}: {
  names: Record<T, string>;
  current: T;
  panels: Record<T, () => ReactNode>;
}) {
  const [visited, setVisited] = useState<ReadonlySet<T>>(new Set([current]));
  if (!visited.has(current)) setVisited(new Set([...visited, current]));
  return (Object.keys(names) as T[])
    .filter((id) => visited.has(id))
    .map((id) => (
      <Kept key={id} label={names[id]} shown={id === current}>
        {panels[id]()}
      </Kept>
    ));
}
