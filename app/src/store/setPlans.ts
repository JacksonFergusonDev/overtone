/** Planned sets, kept in the same store as the blocks they are made of. */
import { backend, errorMessage } from "../lib/backend";
import type { BlockId, SetPlan, SetPlanId } from "../lib/types";
import { byName, edit, freeName, useBlocks } from "./blocks";
import { confirmAction } from "./confirm";
import { notify, notifyError } from "./toasts";

const planOf = (id: SetPlanId): SetPlan | undefined =>
  useBlocks.getState().plans.find((plan) => plan.id === id);

function putPlan(plan: SetPlan): void {
  useBlocks.setState(({ plans }) => ({
    plans: [...plans.filter(({ id }) => id !== plan.id), plan].sort(byName),
  }));
}

export function selectSetPlan(id: SetPlanId | null): void {
  useBlocks.setState({ selectedPlan: id, selected: null });
}

/** Makes a planned set and shows it, ready to be named. */
export async function newSetPlan(): Promise<void> {
  try {
    const plan = await edit(() =>
      backend.createSetPlan(freeName("Set", useBlocks.getState().plans), []),
    );
    putPlan(plan);
    useBlocks.setState({ namingPlan: plan.id });
    selectSetPlan(plan.id);
  } catch (error) {
    notifyError(`Couldn't create the set: ${errorMessage(error)}`);
  }
}

export function doneNamingSetPlan(): void {
  useBlocks.setState({ namingPlan: null });
}

/** Resolves the name as saved. Rejects with what is wrong with it. */
export async function renameSetPlan(
  id: SetPlanId,
  name: string,
): Promise<string> {
  const renamed = await edit(() => backend.renameSetPlan(id, name));
  const current = planOf(id);
  if (current) putPlan({ ...current, name: renamed.name });
  return renamed.name;
}

export async function saveSetPlanNotes(
  id: SetPlanId,
  notes: string,
): Promise<boolean> {
  try {
    const saved = await edit(() => backend.updateSetPlanNotes(id, notes));
    const current = planOf(id);
    if (current) putPlan({ ...current, notes: saved.notes });
    return true;
  } catch (error) {
    notifyError(`Couldn't save the notes: ${errorMessage(error)}`);
    return false;
  }
}

/** Shows the new order at once, and the saved one again if that fails. */
async function setBlocks(id: SetPlanId, blocks: BlockId[]): Promise<void> {
  const plan = planOf(id);
  if (!plan) return;
  putPlan({ ...plan, blocks });
  try {
    await edit(() => backend.updateSetPlanBlocks(id, blocks));
  } catch (error) {
    notifyError(`Couldn't change the set: ${errorMessage(error)}`);
    try {
      useBlocks.setState({ plans: await edit(() => backend.listSetPlans()) });
    } catch {
      // The message above already says that something is wrong.
    }
  }
}

export function addToSetPlan(id: SetPlanId, block: BlockId): void {
  const plan = planOf(id);
  if (plan) void setBlocks(id, [...plan.blocks, block]);
}

export function moveSetPlanBlock(
  id: SetPlanId,
  from: number,
  to: number,
): void {
  const plan = planOf(id);
  if (!plan || to < 0 || to >= plan.blocks.length || from === to) return;
  const blocks = [...plan.blocks];
  blocks.splice(to, 0, ...blocks.splice(from, 1));
  void setBlocks(id, blocks);
}

export function removeSetPlanBlock(id: SetPlanId, index: number): void {
  const plan = planOf(id);
  const block = plan?.blocks.at(index);
  if (!plan || block === undefined) return;
  void setBlocks(
    id,
    plan.blocks.filter((_, at) => at !== index),
  );
  const name = useBlocks
    .getState()
    .blocks.find((other) => other.id === block)?.name;
  notify(`Removed “${name ?? "a block"}” from “${plan.name}”`, {
    label: "Undo",
    onSelect: () => {
      const now = planOf(id);
      // The block itself may have been deleted since.
      const exists = useBlocks.getState().blocks.some((b) => b.id === block);
      if (!now || !exists) return;
      void setBlocks(id, [
        ...now.blocks.slice(0, index),
        block,
        ...now.blocks.slice(index),
      ]);
    },
  });
}

export async function deleteSetPlanWithConfirm(id: SetPlanId): Promise<void> {
  const plan = planOf(id);
  if (!plan) return;
  const ok = await confirmAction({
    title: `Delete “${plan.name}”?`,
    body: "Its blocks stay. The next sync removes its crate or playlist from your DJ software.",
    confirmLabel: "Delete set",
    danger: true,
  });
  if (!ok) return;
  try {
    await edit(() => backend.deleteSetPlan(id));
    useBlocks.setState(({ plans, selectedPlan }) => ({
      plans: plans.filter((other) => other.id !== id),
      selectedPlan: selectedPlan === id ? null : selectedPlan,
    }));
  } catch (error) {
    notifyError(`Couldn't delete the set: ${errorMessage(error)}`);
  }
}
