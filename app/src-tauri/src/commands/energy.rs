//! Energy levels the DJ gives to tracks, and the sections that shape them.

use overtone_core::model::{EnergyLevel, TrackEnergy, TrackId, TrackSections};
use overtone_core::music_map;
use tauri::State;

use crate::error::CommandError;
use crate::state::AppState;

#[tauri::command(async)]
pub fn list_track_energy(state: State<'_, AppState>) -> Result<Vec<TrackEnergy>, CommandError> {
    state.with_library(|library| Ok(library.track_energy()?))
}

/// Gives the tracks a level, or clears it with `null`.
#[tauri::command(async)]
pub fn set_track_energy(
    state: State<'_, AppState>,
    track_ids: Vec<TrackId>,
    level: Option<EnergyLevel>,
) -> Result<(), CommandError> {
    state.with_library(|library| Ok(library.set_track_energy(&track_ids, level)?))
}

/// Sections from the stored maps. Tracks with no map are left out.
#[tauri::command(async)]
pub fn track_sections(
    state: State<'_, AppState>,
    track_ids: Vec<TrackId>,
) -> Result<Vec<TrackSections>, CommandError> {
    state.with_library(|library| music_map::sections(library, &track_ids))
}
