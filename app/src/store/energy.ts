/** Energy levels the DJ gives to tracks, and the sections that shape them. */
import { create } from "zustand";
import { backend, errorMessage } from "../lib/backend";
import { ENERGY_LEVELS } from "../lib/energy";
import { plural } from "../lib/format";
import { isAndroid } from "../lib/platform";
import type { TrackId, TrackSection } from "../lib/types";
import { openContextMenu } from "./contextMenu";
import { notify, notifyError } from "./toasts";

interface EnergyState {
  levels: ReadonlyMap<TrackId, number>;
  /** Tracks that were looked up. Empty for one without a map. */
  sections: ReadonlyMap<TrackId, readonly TrackSection[]>;
}

const initialState: EnergyState = { levels: new Map(), sections: new Map() };

export const useEnergy = create<EnergyState>(() => initialState);

/** Edits run one at a time, so the last one made is the one that stays. */
let queue: Promise<unknown> = Promise.resolve();
let edits = 0;

export function resetEnergy(): void {
  queue = Promise.resolve();
  edits = 0;
  useEnergy.setState(initialState, true);
}

async function readLevels(): Promise<void> {
  const before = edits;
  const levels = await backend.listTrackEnergy();
  if (edits !== before) return;
  useEnergy.setState({
    levels: new Map(levels.map(({ track_id, level }) => [track_id, level])),
  });
}

export async function loadEnergy(): Promise<void> {
  if (isAndroid()) return;
  try {
    await readLevels();
  } catch (error) {
    notifyError(`Couldn't read your energy levels: ${errorMessage(error)}`);
  }
}

/** Shows the level at once, and the saved ones again if that fails. */
export async function setEnergy(
  ids: readonly TrackId[],
  level: number | null,
): Promise<boolean> {
  edits += 1;
  useEnergy.setState((state) => {
    const levels = new Map(state.levels);
    for (const id of ids) {
      if (level === null) levels.delete(id);
      else levels.set(id, level);
    }
    return { levels };
  });
  const saving = queue.then(() => backend.setTrackEnergy([...ids], level));
  queue = saving.catch(() => {});
  try {
    await saving;
    return true;
  } catch (error) {
    notifyError(`Couldn't save the energy level: ${errorMessage(error)}`);
    await loadEnergy();
    return false;
  }
}

/** Changes tracks picked in a list, where their levels may be out of view. */
async function setEnergyFromList(
  ids: readonly TrackId[],
  level: number | null,
): Promise<void> {
  const { levels } = useEnergy.getState();
  const before = new Map<number | null, TrackId[]>();
  for (const id of ids) {
    const old = levels.get(id) ?? null;
    before.set(old, [...(before.get(old) ?? []), id]);
  }
  if (!(await setEnergy(ids, level))) return;
  const what = plural(ids.length, "track");
  notify(
    level === null
      ? `Cleared the energy of ${what}`
      : `Energy ${level} for ${what}`,
    {
      label: "Undo",
      onSelect: () => {
        for (const [old, tracks] of before) void setEnergy(tracks, old);
      },
    },
  );
}

/** Offers the levels to give to tracks, in a menu at a point. */
export function openEnergyMenu(
  ids: readonly TrackId[],
  x: number,
  y: number,
): void {
  const names: Record<number, string> = { 1: "1 (calm)", 5: "5 (peak)" };
  openContextMenu(x, y, [
    ...ENERGY_LEVELS.map((level) => ({
      label: `Energy ${names[level] ?? level}`,
      onSelect: () => void setEnergyFromList(ids, level),
    })),
    { type: "separator" },
    {
      label: "No Energy Level",
      onSelect: () => void setEnergyFromList(ids, null),
    },
  ]);
}

/** Reads the sections of these tracks from their stored maps. */
export async function loadSections(ids: readonly TrackId[]): Promise<void> {
  if (ids.length === 0) return;
  try {
    const found = await backend.trackSections([...ids]);
    useEnergy.setState((state) => {
      const sections = new Map(state.sections);
      for (const id of ids) sections.set(id, []);
      for (const { track_id, sections: own } of found)
        sections.set(track_id, own);
      return { sections };
    });
  } catch (error) {
    notifyError(`Couldn't read the tracks' sections: ${errorMessage(error)}`);
  }
}
