//! Planned sets made of blocks.

use overtone_core::model::{BlockId, SetPlan, SetPlanId};
use tauri::State;

use crate::error::CommandError;
use crate::state::AppState;

#[tauri::command(async)]
pub fn list_set_plans(state: State<'_, AppState>) -> Result<Vec<SetPlan>, CommandError> {
    state.with_library(|library| Ok(library.set_plans()?))
}

#[tauri::command(async)]
pub fn create_set_plan(
    state: State<'_, AppState>,
    name: String,
    block_ids: Vec<BlockId>,
) -> Result<SetPlan, CommandError> {
    state.with_library(|library| Ok(library.create_set_plan(&name, &block_ids)?))
}

#[tauri::command(async)]
pub fn rename_set_plan(
    state: State<'_, AppState>,
    plan_id: SetPlanId,
    name: String,
) -> Result<SetPlan, CommandError> {
    state.with_library(|library| Ok(library.rename_set_plan(plan_id, &name)?))
}

#[tauri::command(async)]
pub fn update_set_plan_notes(
    state: State<'_, AppState>,
    plan_id: SetPlanId,
    notes: String,
) -> Result<SetPlan, CommandError> {
    state.with_library(|library| Ok(library.update_set_plan_notes(plan_id, &notes)?))
}

#[tauri::command(async)]
pub fn update_set_plan_blocks(
    state: State<'_, AppState>,
    plan_id: SetPlanId,
    block_ids: Vec<BlockId>,
) -> Result<SetPlan, CommandError> {
    state.with_library(|library| Ok(library.update_set_plan_blocks(plan_id, &block_ids)?))
}

#[tauri::command(async)]
pub fn delete_set_plan(state: State<'_, AppState>, plan_id: SetPlanId) -> Result<(), CommandError> {
    state.with_library(|library| Ok(library.delete_set_plan(plan_id)?))
}
