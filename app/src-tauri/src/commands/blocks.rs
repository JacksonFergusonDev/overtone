//! Blocks and the saved transitions between their tracks.

use overtone_core::model::{
    Block, BlockId, BlockTrack, SaveTarget, SavedTransition, TrackId, TransitionId,
    TransitionSettings,
};
use tauri::State;

use crate::error::CommandError;
use crate::state::AppState;

#[tauri::command(async)]
pub fn list_blocks(state: State<'_, AppState>) -> Result<Vec<Block>, CommandError> {
    state.with_library(|library| Ok(library.blocks()?))
}

#[tauri::command(async)]
pub fn create_block(
    state: State<'_, AppState>,
    name: String,
    track_ids: Vec<TrackId>,
) -> Result<Block, CommandError> {
    state.with_library(|library| Ok(library.create_block(&name, &track_ids)?))
}

#[tauri::command(async)]
pub fn rename_block(
    state: State<'_, AppState>,
    block_id: BlockId,
    name: String,
) -> Result<Block, CommandError> {
    state.with_library(|library| Ok(library.rename_block(block_id, &name)?))
}

#[tauri::command(async)]
pub fn set_block_notes(
    state: State<'_, AppState>,
    block_id: BlockId,
    notes: String,
) -> Result<Block, CommandError> {
    state.with_library(|library| Ok(library.set_block_notes(block_id, &notes)?))
}

#[tauri::command(async)]
pub fn set_block_tracks(
    state: State<'_, AppState>,
    block_id: BlockId,
    tracks: Vec<BlockTrack>,
) -> Result<Block, CommandError> {
    state.with_library(|library| Ok(library.set_block_tracks(block_id, &tracks)?))
}

#[tauri::command(async)]
pub fn delete_block(state: State<'_, AppState>, block_id: BlockId) -> Result<(), CommandError> {
    state.with_library(|library| Ok(library.delete_block(block_id)?))
}

#[tauri::command(async)]
pub fn list_transitions(state: State<'_, AppState>) -> Result<Vec<SavedTransition>, CommandError> {
    state.with_library(|library| Ok(library.transitions()?))
}

#[tauri::command(async)]
pub fn save_transition(
    state: State<'_, AppState>,
    track_a: TrackId,
    track_b: TrackId,
    settings: TransitionSettings,
    target: SaveTarget,
) -> Result<SavedTransition, CommandError> {
    state.with_library(|library| Ok(library.save_transition(track_a, track_b, &settings, target)?))
}

#[tauri::command(async)]
pub fn annotate_transition(
    state: State<'_, AppState>,
    transition_id: TransitionId,
    notes: String,
    practiced: bool,
) -> Result<SavedTransition, CommandError> {
    state.with_library(|library| {
        Ok(library.annotate_transition(transition_id, &notes, practiced)?)
    })
}

#[tauri::command(async)]
pub fn note_transition(
    state: State<'_, AppState>,
    track_a: TrackId,
    track_b: TrackId,
    notes: String,
    practiced: bool,
) -> Result<SavedTransition, CommandError> {
    state.with_library(|library| Ok(library.note_transition(track_a, track_b, &notes, practiced)?))
}

#[tauri::command(async)]
pub fn delete_transition(
    state: State<'_, AppState>,
    transition_id: TransitionId,
) -> Result<(), CommandError> {
    state.with_library(|library| Ok(library.delete_transition(transition_id)?))
}
