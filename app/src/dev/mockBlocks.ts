import type { Backend } from "../lib/backend";
import type {
  Block,
  BlockId,
  BlockTrack,
  SavedTransition,
  SectionKind,
  SetPlan,
  SetPlanId,
  TrackId,
  TrackSection,
  TransitionId,
} from "../lib/types";

type BlockCommands = Pick<
  Backend,
  | "listBlocks"
  | "createBlock"
  | "renameBlock"
  | "setBlockNotes"
  | "setBlockTracks"
  | "deleteBlock"
  | "listTransitions"
  | "saveTransition"
  | "annotateTransition"
  | "deleteTransition"
  | "noteTransition"
  | "listSetPlans"
  | "createSetPlan"
  | "renameSetPlan"
  | "updateSetPlanNotes"
  | "updateSetPlanBlocks"
  | "deleteSetPlan"
  | "listTrackEnergy"
  | "setTrackEnergy"
>;

/** A track with two drops, `length` seconds long. */
export function mockSections(length: number): TrackSection[] {
  const shape: [SectionKind, number, number][] = [
    ["intro", 0.14, 0.35],
    ["buildup", 0.07, 0.6],
    ["drop", 0.22, 1],
    ["breakdown", 0.16, 0.4],
    ["buildup", 0.07, 0.65],
    ["drop", 0.22, 0.95],
    ["outro", 0.12, 0.3],
  ];
  let at = 0;
  return shape.map(([kind, share, energy]) => {
    const start_sec = at;
    at += share * length;
    return { start_sec, end_sec: at, kind, energy };
  });
}

/** Blocks and saved transitions kept in memory, by the library's rules. */
export function mockBlocks(): BlockCommands {
  let blocks: Block[] = [];
  let transitions: SavedTransition[] = [];
  let plans: SetPlan[] = [];
  const energy = new Map<TrackId, number>();
  let nextId = 1;

  const blockOf = (id: BlockId): Block => {
    const block = blocks.find((other) => other.id === id);
    if (!block) throw { code: "not_found", message: "No such block." };
    return block;
  };
  const checkName = (
    name: string,
    id?: number,
    taken: readonly { id: number; name: string }[] = blocks,
  ): string => {
    const text = name.trim();
    if (!text || text.includes("/"))
      throw {
        code: "invalid_block",
        message: text ? `names can't contain "/"` : "the name is empty",
      };
    if (
      taken.some(
        (other) =>
          other.id !== id && other.name.toLowerCase() === text.toLowerCase(),
      )
    )
      throw {
        code: "block_exists",
        message: `“${text}” already exists`,
      };
    return text;
  };
  /** A chosen transition has to lead into the track that comes next. */
  const fitting = (tracks: readonly BlockTrack[]): BlockTrack[] =>
    tracks.map((entry, index) => {
      const next = tracks.at(index + 1);
      const fits =
        next !== undefined &&
        transitions.some(
          (saved) =>
            saved.id === entry.transition_id &&
            saved.track_a === entry.track_id &&
            saved.track_b === next.track_id,
        );
      return fits ? { ...entry } : { ...entry, transition_id: null };
    });
  const change = (id: BlockId, patch: Partial<Block>): Block => {
    const block = { ...blockOf(id), ...patch, updated_at: Date.now() };
    blocks = blocks.map((other) => (other.id === id ? block : other));
    return structuredClone(block);
  };
  const changePlan = (id: SetPlanId, patch: Partial<SetPlan>): SetPlan => {
    const old = plans.find((plan) => plan.id === id);
    if (!old) throw { code: "not_found", message: "No such set." };
    const plan = { ...old, ...patch, updated_at: Date.now() };
    plans = plans.map((other) => (other.id === id ? plan : other));
    return structuredClone(plan);
  };

  return {
    listBlocks: async () => structuredClone(blocks),
    createBlock: async (name, trackIds) => {
      const block: Block = {
        id: nextId++,
        name: checkName(name),
        notes: "",
        tracks: trackIds.map((track_id) => ({ track_id, transition_id: null })),
        created_at: Date.now(),
        updated_at: Date.now(),
      };
      blocks = [...blocks, block];
      return structuredClone(block);
    },
    renameBlock: async (id, name) => change(id, { name: checkName(name, id) }),
    setBlockNotes: async (id, notes) => change(id, { notes: notes.trim() }),
    setBlockTracks: async (id, tracks) =>
      change(id, { tracks: fitting(tracks) }),
    deleteBlock: async (id) => {
      blockOf(id);
      blocks = blocks.filter((block) => block.id !== id);
      plans = plans.map((plan) => ({
        ...plan,
        blocks: plan.blocks.filter((other) => other !== id),
      }));
      return null;
    },
    listTransitions: async () => structuredClone(transitions),
    saveTransition: async (track_a, track_b, settings, target) => {
      const old = transitions.find((saved) =>
        typeof target === "object"
          ? saved.id === target.transition
          : target === "same_places" &&
            saved.track_a === track_a &&
            saved.track_b === track_b &&
            (!saved.settings ||
              (saved.settings.point_a.anchor_id ===
                settings.point_a.anchor_id &&
                saved.settings.point_b.anchor_id ===
                  settings.point_b.anchor_id)),
      );
      const saved: SavedTransition = {
        id: old?.id ?? nextId++,
        track_a,
        track_b,
        settings: structuredClone(settings),
        notes: old?.notes ?? "",
        practiced: old?.practiced ?? false,
        created_at: old?.created_at ?? Date.now(),
        updated_at: Date.now(),
      };
      transitions = [saved, ...transitions.filter(({ id }) => id !== saved.id)];
      return structuredClone(saved);
    },
    annotateTransition: async (id: TransitionId, notes, practiced) => {
      const old = transitions.find((saved) => saved.id === id);
      if (!old) throw { code: "not_found", message: "No such transition." };
      const saved = { ...old, notes: notes.trim(), practiced };
      transitions = transitions.map((t) => (t.id === id ? saved : t));
      return structuredClone(saved);
    },
    noteTransition: async (track_a, track_b, notes, practiced) => {
      const saved: SavedTransition = {
        id: nextId++,
        track_a,
        track_b,
        settings: null,
        notes: notes.trim(),
        practiced,
        created_at: Date.now(),
        updated_at: Date.now(),
      };
      transitions = [saved, ...transitions];
      return structuredClone(saved);
    },
    listTrackEnergy: async () =>
      [...energy].map(([track_id, level]) => ({ track_id, level })),
    setTrackEnergy: async (ids, level) => {
      for (const id of ids)
        if (level === null) energy.delete(id);
        else energy.set(id, level);
      return null;
    },
    listSetPlans: async () => structuredClone(plans),
    createSetPlan: async (name, blockIds) => {
      const plan: SetPlan = {
        id: nextId++,
        name: checkName(name, undefined, plans),
        notes: "",
        blocks: [...blockIds],
        created_at: Date.now(),
        updated_at: Date.now(),
      };
      plans = [...plans, plan];
      return structuredClone(plan);
    },
    renameSetPlan: async (id, name) =>
      changePlan(id, { name: checkName(name, id, plans) }),
    updateSetPlanNotes: async (id, notes) =>
      changePlan(id, { notes: notes.trim() }),
    updateSetPlanBlocks: async (id, blockIds) => {
      blockIds.forEach(blockOf);
      return changePlan(id, { blocks: [...blockIds] });
    },
    deleteSetPlan: async (id) => {
      plans = plans.filter((plan) => plan.id !== id);
      return null;
    },
    deleteTransition: async (id) => {
      transitions = transitions.filter((saved) => saved.id !== id);
      blocks = blocks.map((block) => ({
        ...block,
        tracks: fitting(block.tracks),
      }));
      return null;
    },
  };
}
