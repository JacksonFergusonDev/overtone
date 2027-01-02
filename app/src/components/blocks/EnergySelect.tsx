import { Zap } from "lucide-react";
import { ENERGY_LEVELS } from "../../lib/energy";
import { trackTitle } from "../../lib/format";
import type { Track } from "../../lib/types";
import { setEnergy, useEnergy } from "../../store/energy";

/** The level the DJ gives a track, which holds wherever the track is used. */
export function EnergySelect({ track }: { track: Track }) {
  const level = useEnergy((s) => s.levels.get(track.id));
  return (
    <label
      className={`energy-select${level === undefined ? " dim" : ""}`}
      title="Energy, from 1 (calm) to 5 (peak)"
    >
      <Zap size={12} aria-hidden="true" />
      <select
        aria-label={`Energy of ${trackTitle(track)}`}
        value={level ?? ""}
        onChange={({ target }) =>
          void setEnergy(
            [track.id],
            target.value === "" ? null : Number(target.value),
          )
        }
      >
        <option value="">–</option>
        {ENERGY_LEVELS.map((value) => (
          <option key={value} value={value}>
            {value}
          </option>
        ))}
      </select>
    </label>
  );
}
