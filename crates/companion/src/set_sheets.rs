//! Planned sets for paired phones, which show them but don't change them.
//!
//! A phone takes all of them at every sync, apart from the catalog. Changing a
//! note would otherwise raise the catalog's revision, and make every phone
//! take the whole catalog again.

use std::collections::HashMap;
use std::path::Path;

use overtone_library::{Library, LibraryError};
use overtone_model::{
    BlockId, MusicMap, SavedTransition, SetSheet, SheetBlock, SheetMix, SheetSetup, SheetTrack,
    Track, TrackId, TrackSection, TransitionId,
};

use crate::CompanionError;

/// Every planned set, with what its blocks, tracks, and transitions say now.
pub fn export_set_sheets(lib: &Library) -> Result<Vec<SetSheet>, CompanionError> {
    lib.read_snapshot(|lib| {
        let blocks: HashMap<BlockId, _> = lib.blocks()?.into_iter().map(|b| (b.id, b)).collect();
        let transitions = lib.transitions()?;
        let levels: HashMap<TrackId, _> = lib
            .track_energy()?
            .into_iter()
            .map(|energy| (energy.track_id, energy.level))
            .collect();
        let mut known: HashMap<TrackId, SheetTrack> = HashMap::new();

        let mut sheets = Vec::new();
        for plan in lib.set_plans()? {
            let blocks: Vec<_> = plan.blocks.iter().filter_map(|id| blocks.get(id)).collect();
            // The next track can be in the next block.
            let mut following = blocks
                .iter()
                .flat_map(|block| &block.tracks)
                .map(|entry| entry.track_id)
                .skip(1);
            let mut sheet_blocks = Vec::with_capacity(blocks.len());
            for block in &blocks {
                let mut tracks = Vec::with_capacity(block.tracks.len());
                for entry in &block.tracks {
                    let id = entry.track_id;
                    let track = if let Some(track) = known.get(&id) {
                        track.clone()
                    } else {
                        let mut track = sheet_track(lib, &lib.track(id)?)?;
                        track.energy = levels.get(&id).copied();
                        known.insert(id, track.clone());
                        track
                    };
                    let mix = following
                        .next()
                        .and_then(|next| {
                            transition_for(&transitions, id, next, entry.transition_id)
                        })
                        .map(sheet_mix)
                        .transpose()?;
                    tracks.push(SheetTrack { mix, ..track });
                }
                sheet_blocks.push(SheetBlock {
                    name: block.name.clone(),
                    notes: block.notes.clone(),
                    tracks,
                });
            }
            sheets.push(SetSheet {
                id: plan.id,
                name: plan.name,
                notes: plan.notes,
                blocks: sheet_blocks,
            });
        }
        Ok(sheets)
    })
}

/// The transition that counts from `a` into `b`: the one picked, or else the
/// newest. `transitions` is newest first. The desktop app follows the same
/// rule (`transitionFor` in `app/src/store/blocks.ts`).
fn transition_for(
    transitions: &[SavedTransition],
    a: TrackId,
    b: TrackId,
    chosen: Option<TransitionId>,
) -> Option<&SavedTransition> {
    let between = || {
        transitions
            .iter()
            .filter(|saved| saved.track_a == a && saved.track_b == b)
    };
    between()
        .find(|saved| Some(saved.id) == chosen)
        .or_else(|| between().next())
}

fn sheet_mix(saved: &SavedTransition) -> Result<SheetMix, CompanionError> {
    let setup = saved
        .settings
        .as_ref()
        .map(|settings| {
            Ok::<_, CompanionError>(SheetSetup {
                preset: serde_json::from_value(serde_json::to_value(settings.transition.preset)?)?,
                point_a: settings.point_a.clone(),
                point_b: settings.point_b.clone(),
            })
        })
        .transpose()?;
    Ok(SheetMix {
        setup,
        notes: saved.notes.clone(),
        practiced: saved.practiced,
    })
}

/// A track without its energy level and its mix into the next one.
fn sheet_track(lib: &Library, track: &Track) -> Result<SheetTrack, LibraryError> {
    let text = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    Ok(SheetTrack {
        title: text(&track.tags.title).unwrap_or_else(|| {
            Path::new(&track.path)
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
        }),
        artist: text(&track.tags.artist),
        duration_ms: track.properties.duration_ms,
        bpm: track.key_bpm.bpm,
        camelot: track
            .key_bpm
            .key
            .as_ref()
            .and_then(|key| key.camelot.clone()),
        energy: None,
        sections: sections(lib, track)?,
        mix: None,
    })
}

/// The sections of the track's stored map, unless it is from other audio. A map
/// of an older version is good enough here, as it is for the maps a phone asks
/// for: it only shapes the drawing, and the phone can't map the track again.
fn sections(lib: &Library, track: &Track) -> Result<Vec<TrackSection>, LibraryError> {
    let map = lib
        .music_map(track.id)?
        .filter(|stored| stored.audio_hash.is_none() || stored.audio_hash == track.audio_hash)
        .and_then(|stored| serde_json::from_slice::<MusicMap>(&stored.data).ok());
    Ok(map.map_or_else(Vec::new, |map| map.sections))
}
