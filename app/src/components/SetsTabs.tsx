import { isAndroid } from "../lib/platform";
import { setView, useUi } from "../store/ui";

/** On a phone, **Sets** holds your recordings and your planned sets. */
export function SetsTabs() {
  const view = useUi((s) => s.view);
  if (!isAndroid()) return null;
  return (
    <div className="sets-tabs" role="group" aria-label="Kinds of sets">
      {(
        [
          ["sets", "Recordings"],
          ["planned", "Planned"],
        ] as const
      ).map(([target, label]) => (
        <button
          key={target}
          type="button"
          aria-pressed={view === target}
          onClick={() => setView(target)}
        >
          {label}
        </button>
      ))}
    </div>
  );
}
