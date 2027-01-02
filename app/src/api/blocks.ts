import { invoke } from "@tauri-apps/api/core";
import type { Block } from "../bindings/Block";
import type { BlockId } from "../bindings/BlockId";
import type { BlockTrack } from "../bindings/BlockTrack";
import type { SavedTransition } from "../bindings/SavedTransition";
import type { SaveTarget } from "../bindings/SaveTarget";
import type { SetPlan } from "../bindings/SetPlan";
import type { SetPlanId } from "../bindings/SetPlanId";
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
  saveTransition: (
    trackA: TrackId,
    trackB: TrackId,
    settings: TransitionSettings,
    target: SaveTarget,
  ) =>
    invoke<SavedTransition>("save_transition", {
      trackA,
      trackB,
      settings,
      target,
    }),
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
  /** Keeps notes on two tracks that have no saved transition yet. */
  noteTransition: (
    trackA: TrackId,
    trackB: TrackId,
    notes: string,
    practiced: boolean,
  ) =>
    invoke<SavedTransition>("note_transition", {
      trackA,
      trackB,
      notes,
      practiced,
    }),
  listSetPlans: () => invoke<SetPlan[]>("list_set_plans"),
  createSetPlan: (name: string, blockIds: BlockId[]) =>
    invoke<SetPlan>("create_set_plan", { name, blockIds }),
  renameSetPlan: (planId: SetPlanId, name: string) =>
    invoke<SetPlan>("rename_set_plan", { planId, name }),
  updateSetPlanNotes: (planId: SetPlanId, notes: string) =>
    invoke<SetPlan>("update_set_plan_notes", { planId, notes }),
  /** Replaces the set's blocks, to add, remove or reorder them. */
  updateSetPlanBlocks: (planId: SetPlanId, blockIds: BlockId[]) =>
    invoke<SetPlan>("update_set_plan_blocks", { planId, blockIds }),
  deleteSetPlan: (planId: SetPlanId) =>
    invoke<null>("delete_set_plan", { planId }),
};
