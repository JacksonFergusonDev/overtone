import { invoke } from "@tauri-apps/api/core";
import type { Block } from "../bindings/Block";
import type { BlockId } from "../bindings/BlockId";
import type { BlockTrack } from "../bindings/BlockTrack";
import type { SavedTransition } from "../bindings/SavedTransition";
import type { TrackId } from "../bindings/TrackId";
import type { TransitionId } from "../bindings/TransitionId";
import type { TransitionSettings } from "../bindings/TransitionSettings";

export const blockCommands = {
  listBlocks: () => invoke<Block[]>("list_blocks"),
  createBlock: (name: string, trackIds: TrackId[]) =>
    invoke<Block>("create_block", { name, trackIds }),
  renameBlock: (blockId: BlockId, name: string) =>
    invoke<Block>("rename_block", { blockId, name }),
  setBlockNotes: (blockId: BlockId, notes: string) =>
    invoke<Block>("set_block_notes", { blockId, notes }),
  /** Replaces the block's tracks, to add, remove or reorder them. */
  setBlockTracks: (blockId: BlockId, tracks: BlockTrack[]) =>
    invoke<Block>("set_block_tracks", { blockId, tracks }),
  deleteBlock: (blockId: BlockId) => invoke<null>("delete_block", { blockId }),
  /** Newest first. */
  listTransitions: () => invoke<SavedTransition[]>("list_transitions"),
  /** Updates the one saved before for the same two drops or cues, if any. */
  saveTransition: (
    trackA: TrackId,
    trackB: TrackId,
    settings: TransitionSettings,
  ) => invoke<SavedTransition>("save_transition", { trackA, trackB, settings }),
  annotateTransition: (
    transitionId: TransitionId,
    notes: string,
    practiced: boolean,
  ) =>
    invoke<SavedTransition>("annotate_transition", {
      transitionId,
      notes,
      practiced,
    }),
  deleteTransition: (transitionId: TransitionId) =>
    invoke<null>("delete_transition", { transitionId }),
};
