//! Catalog export (desktop), catalog import (mobile), and idempotent outbox
//! mutation application (desktop).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use overtone_library::{Library, ScannedTrack};
use overtone_model::{EmbeddedKeyBpm, FieldSource, TrackId, VibeId, VibePath};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CompanionError;
use crate::protocol::{
    CatalogFieldOverride, CatalogResponse, CatalogTrack, CatalogVibe, CompanionOp,
    CompanionOpEnvelope, OpsBatchResponse, PROTOCOL_VERSION, SkippedOp,
};

/// Summary returned after importing a desktop catalog snapshot into mobile.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SyncImportStats {
    pub server_rev: u64,
    pub unchanged: bool,
    pub tracks_imported: usize,
    pub tracks_removed: usize,
    pub vibes_synced: usize,
}

/// Builds the synthetic `tracks.path` used for companion tracks on mobile.
/// Including the file name as the final segment ensures filename-based UI
/// fallbacks display the track's real file name.
pub fn companion_track_path(host_id: &str, remote_track_id: i64, file_name: &str) -> String {
    let clean_name = file_name.replace(['/', '\\'], "_");
    format!("companion://{host_id}/{remote_track_id}/{clean_name}")
}

/// Exports the desktop library catalog for companion clients.
///
/// If `since_rev` matches the current `server_rev` (and is non-zero), returns
/// an `unchanged: true` response with empty lists.
pub fn export_catalog(
    lib: &Library,
    host_id: &str,
    since_rev: u64,
) -> Result<CatalogResponse, CompanionError> {
    let server_rev = lib.companion_server_rev()?;
    if since_rev > 0 && since_rev == server_rev {
        return Ok(CatalogResponse {
            protocol_version: PROTOCOL_VERSION,
            host_id: host_id.to_string(),
            server_rev,
            unchanged: true,
            vibes: Vec::new(),
            tracks: Vec::new(),
        });
    }

    let vibes = lib.vibes()?;
    let vibe_slug_by_id: HashMap<VibeId, String> =
        vibes.iter().map(|v| (v.id, v.path.slug())).collect();

    let catalog_vibes = vibes
        .into_iter()
        .map(|v| CatalogVibe {
            slug: v.path.slug(),
            path: v.path.to_string(),
            created_at: v.created_at,
        })
        .collect();

    let tracks = lib.tracks()?;
    let mut catalog_tracks = Vec::with_capacity(tracks.len());
    for track in tracks {
        let file_name = Path::new(&track.path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("track")
            .to_string();

        let vibe_slugs = track
            .vibes
            .iter()
            .filter_map(|id| vibe_slug_by_id.get(id).cloned())
            .collect();

        let loudness = lib.loudness(track.id)?;
        let has_waveform = lib.waveform(track.id)?.is_some();

        let field_overrides = lib
            .field_values(track.id)?
            .into_iter()
            .filter(|fv| !matches!(fv.source, FieldSource::File))
            .map(|fv| CatalogFieldOverride {
                field: fv.field,
                value: fv.value,
            })
            .collect();

        catalog_tracks.push(CatalogTrack {
            remote_track_id: track.id.0,
            file_name,
            file_size: track.file_size,
            modified_at: track.modified_at,
            audio_hash: track.audio_hash,
            properties: track.properties,
            tags: track.tags,
            embedded: EmbeddedKeyBpm::default(),
            vibe_slugs,
            quality: track.quality,
            loudness,
            field_overrides,
            has_waveform,
            added_at: track.added_at,
            missing_since: track.missing_since,
        });
    }

    Ok(CatalogResponse {
        protocol_version: PROTOCOL_VERSION,
        host_id: host_id.to_string(),
        server_rev,
        unchanged: false,
        vibes: catalog_vibes,
        tracks: catalog_tracks,
    })
}

/// Imports a desktop [`CatalogResponse`] into the mobile SQLite library.
pub fn import_catalog(
    lib: &mut Library,
    host_id: &str,
    catalog: &CatalogResponse,
) -> Result<SyncImportStats, CompanionError> {
    if catalog.unchanged {
        return Ok(SyncImportStats {
            server_rev: catalog.server_rev,
            unchanged: true,
            ..SyncImportStats::default()
        });
    }

    // 1. Ensure every desktop Vibe exists locally and map slug -> local VibeId.
    let mut vibe_id_by_slug: HashMap<String, VibeId> = HashMap::new();
    for cv in &catalog.vibes {
        if let Ok(path) = VibePath::parse(&cv.path) {
            let vibe = lib.create_vibe(&path)?;
            vibe_id_by_slug.insert(vibe.path.slug(), vibe.id);
        }
    }
    let vibes_synced = vibe_id_by_slug.len();

    // Also include any pre-existing local vibes so we can reconcile assignments.
    for existing in lib.vibes()? {
        vibe_id_by_slug
            .entry(existing.path.slug())
            .or_insert(existing.id);
    }

    // 2. Upsert each desktop track and reconcile its metadata/vibes/reports.
    let mut seen_remote_ids: HashSet<i64> = HashSet::with_capacity(catalog.tracks.len());
    let mut tracks_imported = 0usize;

    for ct in &catalog.tracks {
        seen_remote_ids.insert(ct.remote_track_id);
        let synthetic_path = companion_track_path(host_id, ct.remote_track_id, &ct.file_name);
        let scanned = ScannedTrack {
            path: synthetic_path,
            file_size: ct.file_size,
            modified_at: ct.modified_at,
            audio_hash: ct.audio_hash.clone(),
            properties: ct.properties.clone(),
            tags: ct.tags.clone(),
            embedded: ct.embedded.clone(),
        };
        let (local_id, _) = lib.upsert_scanned(&scanned)?;
        lib.upsert_companion_track(
            local_id,
            host_id,
            ct.remote_track_id,
            ct.audio_hash.as_deref(),
        )?;

        // Reconcile quality report (preserving reviewed state from desktop).
        if let Some(report) = &ct.quality {
            lib.save_quality_report(local_id, report)?;
            lib.set_review(local_id, report.review)?;
        }

        // Reconcile loudness report.
        if let Some(loudness) = &ct.loudness {
            lib.save_loudness(local_id, loudness)?;
        }

        // Reconcile vibe assignments for this companion track.
        let desired_vibes: HashSet<VibeId> = ct
            .vibe_slugs
            .iter()
            .filter_map(|slug| vibe_id_by_slug.get(slug).copied())
            .collect();
        let current_track = lib.track(local_id)?;
        let current_vibes: HashSet<VibeId> = current_track.vibes.into_iter().collect();

        for &vibe_id in desired_vibes.difference(&current_vibes) {
            lib.assign_vibe(&[local_id], vibe_id)?;
        }
        for &vibe_id in current_vibes.difference(&desired_vibes) {
            lib.unassign_vibe(&[local_id], vibe_id)?;
        }

        // Reconcile field overrides: apply desktop overrides and clear stale ones.
        let desired_override_fields: HashSet<_> =
            ct.field_overrides.iter().map(|o| o.field).collect();
        for existing_fv in lib.field_values(local_id)? {
            if !matches!(existing_fv.source, FieldSource::File)
                && !desired_override_fields.contains(&existing_fv.field)
            {
                let _ = lib.clear_field_override(local_id, existing_fv.field);
            }
        }
        for ov in &ct.field_overrides {
            if ov.field != overtone_model::MetadataField::Comment {
                let _ = lib.set_user_field(local_id, ov.field, ov.value.as_deref());
            }
        }

        tracks_imported += 1;
    }

    // 3. Remove companion tracks that were deleted on desktop.
    let mut tracks_removed = 0usize;
    let existing_tracks = lib.tracks()?;
    let prefix = format!("companion://{host_id}/");
    for track in existing_tracks {
        if track.path.starts_with(&prefix)
            && let Some(ct) = lib.companion_track_by_local_id(track.id)?
            && !seen_remote_ids.contains(&ct.remote_track_id)
        {
            if let Some(cache_path) = ct.cache_path {
                let _ = std::fs::remove_file(cache_path);
            }
            lib.forget_track(track.id)?;
            tracks_removed += 1;
        }
    }

    lib.update_companion_host_sync(host_id, catalog.server_rev)?;

    Ok(SyncImportStats {
        server_rev: catalog.server_rev,
        unchanged: false,
        tracks_imported,
        tracks_removed,
        vibes_synced,
    })
}

/// Applies a batch of mobile outbox operations to the desktop library
/// idempotently (deduplicated via `companion_applied_ops`).
pub fn apply_ops(
    lib: &mut Library,
    device_id: &str,
    ops: &[CompanionOpEnvelope],
) -> Result<OpsBatchResponse, CompanionError> {
    let mut applied = Vec::new();
    let mut skipped = Vec::new();
    let mut changed = false;

    for env in ops {
        if lib.has_applied_companion_op(&env.op_id)? {
            applied.push(env.op_id.clone());
            continue;
        }

        match apply_single_op(lib, &env.op) {
            Ok(()) => {
                lib.record_applied_companion_op(&env.op_id, device_id)?;
                applied.push(env.op_id.clone());
                changed = true;
            }
            Err(reason) => {
                skipped.push(SkippedOp {
                    op_id: env.op_id.clone(),
                    reason,
                });
            }
        }
    }

    let server_rev = if changed {
        lib.bump_companion_server_rev()?
    } else {
        lib.companion_server_rev()?
    };

    Ok(OpsBatchResponse {
        applied,
        skipped,
        server_rev,
    })
}

fn find_vibe_by_slug(lib: &Library, slug: &str) -> Result<Option<VibeId>, String> {
    let vibes = lib.vibes().map_err(|e| e.to_string())?;
    Ok(vibes
        .into_iter()
        .find(|v| v.path.slug() == slug)
        .map(|v| v.id))
}

fn apply_single_op(lib: &Library, op: &CompanionOp) -> Result<(), String> {
    match op {
        CompanionOp::VibeCreate { path } => {
            let parsed = VibePath::parse(path).map_err(|e| e.to_string())?;
            lib.create_vibe(&parsed).map_err(|e| e.to_string())?;
            Ok(())
        }
        CompanionOp::VibeRename { old_slug, new_path } => {
            let Some(id) = find_vibe_by_slug(lib, old_slug)? else {
                return Err(format!("vibe '{old_slug}' not found"));
            };
            let parsed = VibePath::parse(new_path).map_err(|e| e.to_string())?;
            lib.rename_vibe(id, &parsed).map_err(|e| e.to_string())?;
            Ok(())
        }
        CompanionOp::VibeDelete { slug } => {
            if let Some(id) = find_vibe_by_slug(lib, slug)? {
                lib.delete_vibe(id).map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        CompanionOp::VibeAssign {
            remote_track_id,
            vibe_slug,
        } => {
            let Some(vibe_id) = find_vibe_by_slug(lib, vibe_slug)? else {
                return Err(format!("vibe '{vibe_slug}' not found"));
            };
            lib.assign_vibe(&[TrackId(*remote_track_id)], vibe_id)
                .map_err(|e| e.to_string())?;
            Ok(())
        }
        CompanionOp::VibeUnassign {
            remote_track_id,
            vibe_slug,
        } => {
            if let Some(vibe_id) = find_vibe_by_slug(lib, vibe_slug)? {
                lib.unassign_vibe(&[TrackId(*remote_track_id)], vibe_id)
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        CompanionOp::SetReview {
            remote_track_id,
            review,
        } => {
            lib.set_review(TrackId(*remote_track_id), *review)
                .map_err(|e| e.to_string())?;
            Ok(())
        }
        CompanionOp::SetFieldOverride {
            remote_track_id,
            field,
            value,
        } => {
            lib.set_user_field(TrackId(*remote_track_id), *field, value.as_deref())
                .map_err(|e| e.to_string())?;
            Ok(())
        }
        CompanionOp::ClearFieldOverride {
            remote_track_id,
            field,
        } => {
            let _ = lib
                .clear_field_override(TrackId(*remote_track_id), *field)
                .map_err(|e| e.to_string())?;
            Ok(())
        }
    }
}
