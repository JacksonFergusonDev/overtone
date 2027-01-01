import type { Backend } from "../lib/backend";
import type {
  Block,
  BlockId,
  BlockTrack,
  SavedTransition,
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
>;

/** Blocks and saved transitions kept in memory, by the library's rules. */
export function mockBlocks(): BlockCommands {
  let blocks: Block[] = [];
  let transitions: SavedTransition[] = [];
  let nextId = 1;

  const blockOf = (id: BlockId): Block => {
    const block = blocks.find((other) => other.id === id);
    if (!block) throw { code: "not_found", message: "No such block." };
    return block;
  };
  const checkName = (name: string, id?: BlockId): string => {
    const text = name.trim();
    if (!text || text.includes("/"))
      throw {
        code: "invalid_block",
        message: text ? `block names can't contain "/"` : "block name is empty",
      };
    if (
      blocks.some(
        (other) =>
          other.id !== id && other.name.toLowerCase() === text.toLowerCase(),
      )
    )
      throw {
        code: "block_exists",
        message: `there is already a block named “${text}”`,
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
      return null;
    },
    listTransitions: async () => structuredClone(transitions),
    saveTransition: async (track_a, track_b, settings) => {
      const old = transitions.find(
        (saved) =>
          saved.track_a === track_a &&
          saved.track_b === track_b &&
          saved.settings.point_a.anchor_id === settings.point_a.anchor_id &&
          saved.settings.point_b.anchor_id === settings.point_b.anchor_id,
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
