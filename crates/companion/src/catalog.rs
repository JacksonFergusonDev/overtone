//! Catalog export (desktop), catalog import (mobile), and idempotent outbox
//! mutation application (desktop).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use overtone_library::{CompanionTrack, Library, LibraryError, ScannedTrack};
use overtone_model::{
    DeviceId, EmbeddedKeyBpm, FieldSource, HostId, MetadataField, RemoteTrackId, RemoteVibeId,
    TrackId, UnixMillis, VibeId, VibePath,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CompanionError;
use crate::protocol::{
    CatalogFieldOverride, CatalogResponse, CatalogTrack, CatalogVibe, CompanionOp, OpsBatchRequest,
    OpsBatchResponse, PROTOCOL_VERSION, SkippedOp,
};
use crate::token::now_millis;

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
pub fn companion_track_path(
    host_id: &HostId,
    remote_track_id: RemoteTrackId,
    file_name: &str,
) -> String {
    let clean_name = file_name.replace(['/', '\\'], "_");
    format!("companion://{host_id}/{remote_track_id}/{clean_name}")
}

/// The ID this host gives other devices for its own track `id`.
///
/// Only valid on the host itself: the same number means nothing on a phone or
/// mirror, which keeps its own [`TrackId`] for the track.
pub(crate) const fn issued_track_id(id: TrackId) -> RemoteTrackId {
    RemoteTrackId(id.0)
}

/// The track of this library that `id` names, for an ID another device sent
/// back. Undoes [`issued_track_id`], so it is only valid on the host that
/// issued the ID.
pub(crate) const fn own_track_id(id: RemoteTrackId) -> TrackId {
    TrackId(id.0)
}

/// [`issued_track_id`] for a Vibe, and only valid on the host in the same way.
const fn issued_vibe_id(id: VibeId) -> RemoteVibeId {
    RemoteVibeId(id.0)
}

/// [`own_track_id`] for a Vibe: only valid on the host that issued the ID.
const fn own_vibe_id(id: RemoteVibeId) -> VibeId {
    VibeId(id.0)
}

/// Exports the desktop library catalog for companion clients.
///
/// If `since_rev` matches the current `server_rev` (and is non-zero), returns
/// an `unchanged: true` response with empty lists.
pub fn export_catalog(
    lib: &Library,
    host_id: &HostId,
    since_rev: u64,
) -> Result<CatalogResponse, CompanionError> {
    // Created before the snapshot: the first call writes a setting, which a
    // read snapshot can't.
    lib.companion_server().companion_catalog_epoch()?;
    // One snapshot, so a scan or an edit landing meanwhile can't leave the
    // revision describing different data than the tracks and Vibes. The epoch
    // is read in it too: a new epoch starting meanwhile (see `epoch`) must not
    // leave the old one on data that has IDs from the new.
    lib.read_snapshot(|lib| export_catalog_snapshot(lib, host_id, since_rev))
}

fn export_catalog_snapshot(
    lib: &Library,
    host_id: &HostId,
    since_rev: u64,
) -> Result<CatalogResponse, CompanionError> {
    let server = lib.companion_server();
    let catalog_epoch = server.companion_catalog_epoch()?;
    let server_rev = server.companion_server_rev()?;
    if since_rev > 0 && since_rev == server_rev {
        return Ok(CatalogResponse {
            protocol_version: PROTOCOL_VERSION,
            host_id: host_id.clone(),
            server_rev,
            catalog_epoch,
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
            remote_vibe_id: issued_vibe_id(v.id),
            slug: v.path.slug(),
            path: v.path.to_string(),
            created_at: v.created_at,
        })
        .collect();

    let tracks = lib.tracks()?;
    let mut overrides = lib.all_field_overrides()?;
    let mut loudness = lib.all_loudness()?;
    let waveform_times = lib.waveform_times()?;
    let music_map_times = lib.music_map_times()?;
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

        let field_overrides = overrides
            .remove(&track.id)
            .unwrap_or_default()
            .into_iter()
            .map(|(field, value)| CatalogFieldOverride { field, value })
            .collect();

        catalog_tracks.push(CatalogTrack {
            remote_track_id: issued_track_id(track.id),
            file_name,
            file_size: track.file_size,
            modified_at: track.modified_at,
            audio_hash: track.audio_hash,
            properties: track.properties,
            tags: track.tags,
            key_bpm: track.key_bpm.readings,
            grid_review: track.key_bpm.bpm_review,
            vibe_slugs,
            quality: track.quality,
            loudness: loudness.remove(&track.id),
            field_overrides,
            waveform_at: waveform_times.get(&track.id).copied(),
            music_map_at: music_map_times.get(&track.id).copied(),
            added_at: track.added_at,
            missing_since: track.missing_since,
        });
    }

    Ok(CatalogResponse {
        protocol_version: PROTOCOL_VERSION,
        host_id: host_id.clone(),
        server_rev,
        catalog_epoch,
        unchanged: false,
        vibes: catalog_vibes,
        tracks: catalog_tracks,
    })
}

/// Imports a desktop [`CatalogResponse`] into the mobile SQLite library.
pub fn import_catalog(
    lib: &mut Library,
    host_id: &HostId,
    catalog: &CatalogResponse,
) -> Result<SyncImportStats, CompanionError> {
    if catalog.unchanged {
        if !catalog.catalog_epoch.is_empty() {
            lib.companion_client()
                .set_companion_host_epoch(host_id, &catalog.catalog_epoch)?;
        }
        return Ok(SyncImportStats {
            server_rev: catalog.server_rev,
            unchanged: true,
            ..SyncImportStats::default()
        });
    }

    // Reconcile Vibes and remove obsolete tracks under one writer lock.
    // They share one pre-edit snapshot. Remove cached files after the
    // database changes commit, so a failure leaves audio playable.
    let present = catalog
        .tracks
        .iter()
        .map(|track| track.remote_track_id)
        .collect();
    let (mut vibe_id_by_slug, tracks_removed, released_cache) = lib.transaction(|lib| {
        let vibes = reconcile_vibes(lib, host_id, &catalog.vibes)?;
        let (count, cached) = lib
            .companion_client()
            .forget_absent_companion_tracks(host_id, &present)?;
        Ok::<_, CompanionError>((vibes, count, cached))
    })?;
    for path in released_cache {
        let _ = std::fs::remove_file(path);
    }
    let vibes_synced = vibe_id_by_slug.len();

    // Also include any pre-existing local vibes so we can reconcile assignments.
    for existing in lib.vibes()? {
        vibe_id_by_slug
            .entry(existing.path.slug())
            .or_insert(existing.id);
    }

    // A track with an edit still queued keeps its Vibes, overrides, and review
    // as the user left them. The edit is on its way, and the sync after it
    // settles brings this device in line either way. Reverting it here would
    // flip the screen back and forth.
    let mut outbox_head = lib.companion_client().companion_outbox_head(host_id)?;
    let mut pending = lib
        .companion_client()
        .companion_pending_track_ids(host_id)?;

    // Upsert each desktop track and reconcile its metadata, Vibes and reports.
    let mut tracks_imported = 0usize;
    // Whether any track was left as the user has it because of a queued edit.
    let mut skipped_any = false;

    // What each track's file looked like at the last sync.
    let files: HashMap<TrackId, (u64, UnixMillis)> = lib
        .file_states_under(&format!("companion://{host_id}"))?
        .into_iter()
        .map(|file| (file.id, (file.file_size, file.modified_at)))
        .collect();

    for ct in &catalog.tracks {
        let synthetic_path = companion_track_path(host_id, ct.remote_track_id, &ct.file_name);
        let scanned = ScannedTrack {
            path: synthetic_path,
            file_size: ct.file_size,
            modified_at: ct.modified_at,
            audio_hash: ct.audio_hash.clone(),
            properties: ct.properties.clone(),
            tags: ct.tags.clone(),
            // Sent as readings below, where each source is kept.
            embedded: EmbeddedKeyBpm::default(),
        };
        // One step, so that a download that finishes meanwhile is either
        // dropped here or sees the new hash. Remove any invalidated cache file
        // only after the transaction commits so a rollback leaves audio intact.
        let (local_id, previous, stale_cache) = lib.transaction(|lib| {
            let client = lib.companion_client();
            let previous = client.companion_track_by_remote_id(host_id, ct.remote_track_id)?;
            if let Some(previous) = &previous {
                // The path holds the file name, which the desktop may have
                // changed (for example by converting a WAV to FLAC).
                client.set_companion_track_path(previous.track_id, &scanned.path)?;
            }
            // Always rewritten: a newer desktop reads more from a file that
            // hasn't changed.
            let stored = lib.upsert_read_batch(std::slice::from_ref(&scanned), true, 0)?;
            let Some(&(local_id, _)) = stored.first() else {
                return Err(CompanionError::TrackNotFound(ct.remote_track_id));
            };
            let mut stale_cache = None;
            if let Some(previous) = &previous {
                let same_file = files.get(&local_id) == Some(&(ct.file_size, ct.modified_at));
                if audio_changed(previous, ct.audio_hash.as_deref(), same_file) {
                    stale_cache = forget_cached_audio(lib, previous)?;
                }
            }
            client.upsert_companion_track(
                local_id,
                host_id,
                ct.remote_track_id,
                ct.audio_hash.as_deref(),
            )?;
            Ok::<_, CompanionError>((local_id, previous, stale_cache))
        })?;
        if let Some(path) = stale_cache {
            let _ = std::fs::remove_file(path);
        }
        if previous.as_ref().and_then(|p| p.remote_waveform_at) != ct.waveform_at {
            lib.delete_waveform(local_id)?;
            lib.companion_client()
                .set_companion_waveform_time(local_id, ct.waveform_at)?;
        }
        // The phone's own map stays until the desktop's is fetched, when a
        // view needs it or with a pinned Vibe's downloads.
        if previous.as_ref().and_then(|p| p.remote_music_map_at) != ct.music_map_at {
            lib.companion_client()
                .set_companion_music_map_time(local_id, ct.music_map_at)?;
        }
        // A track whose file is missing on the desktop can't be fetched, but a
        // copy already on the phone still plays.
        let playable_here = lib
            .companion_client()
            .companion_track_by_local_id(local_id)?
            .and_then(|t| t.cache_path)
            .is_some_and(|path| path.is_file());
        if ct.missing_since.is_some() && !playable_here {
            lib.set_missing(&[local_id], ct.missing_since)?;
        }
        lib.replace_track_key_bpm(local_id, &ct.key_bpm)?;
        lib.save_grid_review(local_id, ct.grid_review)?;

        if let Some(loudness) = &ct.loudness {
            lib.save_loudness(local_id, loudness)?;
        }

        // A large catalog takes a while, and the user can go on editing. An
        // edit and its place in the queue are written as one step, and so is
        // this, so an edit lands either before it, and is seen in the queue, or
        // after it, and stays.
        lib.transaction(|lib| {
            let client = lib.companion_client();
            let head = client.companion_outbox_head(host_id)?;
            if head != outbox_head {
                outbox_head = head;
                pending = client.companion_pending_track_ids(host_id)?;
            }
            let edits_pending = pending.contains(&ct.remote_track_id);
            skipped_any |= edits_pending;
            if let Some(report) = &ct.quality {
                lib.save_quality_report(local_id, report)?;
            }
            if edits_pending {
                Ok(())
            } else {
                take_host_edits(lib, local_id, ct, &vibe_id_by_slug)
            }
        })?;
        tracks_imported += 1;
    }

    // A track that was skipped may now differ from the host in ways this
    // revision describes. Its queued edit settles that only if it changes
    // something on the host: one that changes nothing (unassigning a Vibe that
    // is already off, clearing an override that isn't there) leaves the
    // revision where it is, the next sync would hear "unchanged", and the
    // host's other changes to the track would never arrive. Revision 0 makes
    // the next sync take the full catalog.
    let stored_rev = if skipped_any { 0 } else { catalog.server_rev };
    // The revision goes first, then its epoch: a failure in between leaves a
    // revision with the epoch before it, which the host never matches wrongly.
    // The other order could pair a revision from one epoch with the next
    // epoch's name.
    let client = lib.companion_client();
    client.update_companion_host_sync(host_id, stored_rev)?;
    if !catalog.catalog_epoch.is_empty() {
        client.set_companion_host_epoch(host_id, &catalog.catalog_epoch)?;
    }

    Ok(SyncImportStats {
        server_rev: catalog.server_rev,
        unchanged: false,
        tracks_imported,
        tracks_removed,
        vibes_synced,
    })
}

/// Makes what a user can edit on a track (its review, Vibes, and field
/// overrides) match the host's.
fn take_host_edits(
    lib: &Library,
    local_id: TrackId,
    ct: &CatalogTrack,
    vibe_id_by_slug: &HashMap<String, VibeId>,
) -> Result<(), CompanionError> {
    if let Some(report) = &ct.quality {
        lib.set_review(local_id, report.review)?;
    }

    let desired_vibes: HashSet<VibeId> = ct
        .vibe_slugs
        .iter()
        .filter_map(|slug| vibe_id_by_slug.get(slug).copied())
        .collect();
    let current_vibes: HashSet<VibeId> = lib.track(local_id)?.vibes.into_iter().collect();
    for &vibe_id in desired_vibes.difference(&current_vibes) {
        lib.assign_vibe(&[local_id], vibe_id)?;
    }
    for &vibe_id in current_vibes.difference(&desired_vibes) {
        lib.unassign_vibe(&[local_id], vibe_id)?;
    }

    // Apply the host's overrides and clear the ones it doesn't have.
    let desired_override_fields: HashSet<_> = ct.field_overrides.iter().map(|o| o.field).collect();
    for existing_fv in lib.field_values(local_id)? {
        if !matches!(existing_fv.source, FieldSource::File)
            && !desired_override_fields.contains(&existing_fv.field)
        {
            let _ = lib.clear_field_override(local_id, existing_fv.field);
        }
    }
    for ov in &ct.field_overrides {
        if ov.field != MetadataField::Comment {
            let _ = lib.set_user_field(local_id, ov.field, ov.value.as_deref());
        }
    }
    Ok(())
}

/// Makes the local Vibes match the desktop's and returns each desktop Vibe's
/// slug with its local ID. Vibes renamed on the desktop are renamed in place,
/// so their offline pins stay. Vibes deleted there are deleted here unless a
/// track from somewhere else, such as a folder on the phone, still uses them.
///
/// A Vibe that is also another paired host's is neither renamed nor deleted for
/// this one, or the two would undo each other at every sync. This host gets a
/// Vibe of its own instead.
fn reconcile_vibes(
    lib: &Library,
    host_id: &HostId,
    remote: &[CatalogVibe],
) -> Result<HashMap<String, VibeId>, CompanionError> {
    let client = lib.companion_client();
    let known = client.companion_vibe_map(host_id)?;
    let remote: Vec<(RemoteVibeId, VibePath)> = remote
        .iter()
        .filter_map(|v| Some((v.remote_vibe_id, VibePath::parse(&v.path).ok()?)))
        .collect();
    let remote_slugs: HashSet<String> = remote.iter().map(|(_, path)| path.slug()).collect();

    // Parents come first, so renaming one carries its nested Vibes along.
    // A name still taken by another Vibe is settled after the deletes.
    let mut name_taken = Vec::new();
    for (remote_id, path) in &remote {
        if let Some(&id) = known.get(remote_id)
            && !rename_for_host(lib, id, path, host_id)?
        {
            name_taken.push((id, path));
        }
    }

    let remote_ids: HashSet<RemoteVibeId> = remote.iter().map(|(id, _)| *id).collect();
    for (remote_id, &id) in &known {
        if remote_ids.contains(remote_id) {
            continue;
        }
        let Some(vibe) = find_vibe(lib, id)? else {
            continue; // Went with its parent.
        };
        if !remote_slugs.contains(&vibe.path.slug()) && only_this_hosts(lib, id, host_id)? {
            lib.delete_vibe(id)?;
        }
    }

    for (id, path) in name_taken {
        if rename_for_host(lib, id, path, host_id)? {
            continue;
        }
        // The name belongs to a Vibe that stays. Track assignments follow the
        // catalog either way; only the pin has to move over.
        let Some(old) = find_vibe(lib, id)? else {
            continue;
        };
        let old_slug = old.path.slug();
        let pinned = client
            .list_pinned_companion_vibes(host_id)?
            .iter()
            .any(|pin| pin.vibe_slug == old_slug);
        if pinned {
            client.pin_companion_vibe(host_id, &path.slug())?;
        }
        if !remote_slugs.contains(&old_slug) {
            if only_this_hosts(lib, id, host_id)? {
                lib.delete_vibe(id)?;
            } else if pinned {
                client.unpin_companion_vibe(host_id, &old_slug)?;
            }
        }
    }

    let mut by_slug = HashMap::with_capacity(remote.len());
    let mut map = HashMap::with_capacity(remote.len());
    for (remote_id, path) in &remote {
        let vibe = lib.create_vibe(path)?;
        by_slug.insert(vibe.path.slug(), vibe.id);
        map.insert(*remote_id, vibe.id);
    }
    client.replace_companion_vibe_map(host_id, &map)?;
    Ok(by_slug)
}

fn find_vibe(lib: &Library, id: VibeId) -> Result<Option<overtone_model::Vibe>, LibraryError> {
    match lib.vibe(id) {
        Ok(vibe) => Ok(Some(vibe)),
        Err(LibraryError::NotFound { .. }) => Ok(None),
        Err(err) => Err(err),
    }
}

/// Whether nothing but `host_id` uses the Vibe, so it can go when that host no
/// longer has it.
fn only_this_hosts(lib: &Library, id: VibeId, host_id: &HostId) -> Result<bool, LibraryError> {
    let client = lib.companion_client();
    Ok(!client.vibe_is_on_another_host(id, host_id)?
        && !client.vibe_has_tracks_outside_host(id, host_id)?)
}

/// [`rename_if_free`], but a Vibe that is another host's too keeps its name.
fn rename_for_host(
    lib: &Library,
    id: VibeId,
    path: &VibePath,
    host_id: &HostId,
) -> Result<bool, LibraryError> {
    let shared = lib
        .companion_client()
        .vibe_is_on_another_host(id, host_id)?
        && find_vibe(lib, id)?.is_some_and(|vibe| vibe.path.slug() != path.slug());
    if shared {
        return Ok(false);
    }
    rename_if_free(lib, id, path)
}

/// Renames the Vibe to `path` if it isn't already. Returns `false` when another
/// Vibe has that name.
fn rename_if_free(lib: &Library, id: VibeId, path: &VibePath) -> Result<bool, LibraryError> {
    let Some(vibe) = find_vibe(lib, id)? else {
        return Ok(true);
    };
    if vibe.path.to_string() == path.to_string() {
        return Ok(true);
    }
    match lib.rename_vibe(id, path) {
        Ok(_) => Ok(true),
        Err(LibraryError::VibeExists(_)) => Ok(false),
        Err(err) => Err(err),
    }
}

/// Whether the desktop's audio for a track differs from what this phone last
/// saw. A tag edit changes the file but not the audio hash. Without both
/// hashes, `same_file` (size and modification time) decides.
fn audio_changed(previous: &CompanionTrack, audio_hash: Option<&str>, same_file: bool) -> bool {
    match (previous.remote_audio_hash.as_deref(), audio_hash) {
        (Some(before), Some(now)) => before != now,
        _ => !same_file,
    }
}

/// Forgets a track's cached audio in the database and returns the file path to
/// delete once any enclosing transaction has committed.
pub(crate) fn forget_cached_audio(
    lib: &Library,
    track: &CompanionTrack,
) -> Result<Option<std::path::PathBuf>, LibraryError> {
    if let Some(path) = &track.cache_path {
        lib.companion_client()
            .update_companion_track_cache(track.track_id, None, None, 0)?;
        return Ok(Some(path.clone()));
    }
    Ok(None)
}

/// Forgets and deletes a track's cached audio, so it is downloaded again.
/// Call only outside an open database transaction.
pub(crate) fn drop_cached_audio(lib: &Library, track: &CompanionTrack) -> Result<(), LibraryError> {
    if let Some(path) = forget_cached_audio(lib, track)? {
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}

/// Applies a batch of mobile outbox operations to the desktop library
/// idempotently (deduplicated via `companion_applied_ops`).
///
/// An op that can never apply is reported as skipped. A problem that may pass,
/// such as a locked database, fails the batch instead, so the phone keeps its
/// queue and tries again.
pub fn apply_ops(
    lib: &mut Library,
    device_id: &DeviceId,
    batch: &OpsBatchRequest,
) -> Result<OpsBatchResponse, CompanionError> {
    let received_at = now_millis();
    let mut applied = Vec::new();
    let mut skipped = Vec::new();

    for env in &batch.ops {
        // The edit's age by the phone's clock, placed on the desktop's.
        let age = batch.sent_at.saturating_sub(env.created_at).max(0);
        let edited_at = received_at.saturating_sub(age);

        // One step per op: another device's edit, or this one sent twice,
        // can't get in between the check and the change.
        let outcome = lib.transaction(|lib| {
            // A sender from another epoch holds Vibe IDs from a history this
            // host no longer has, and the same ID may name another Vibe now.
            // Asked inside the op's transaction, so a new epoch that starts
            // meanwhile counts. (Track IDs can't be told apart this way; see
            // `epoch`.)
            let server = lib.companion_server();
            let trust_ids = match &batch.catalog_epoch {
                Some(sent) => *sent == server.companion_catalog_epoch()?,
                None => true,
            };
            if !server.has_applied_companion_op(&env.op_id)? {
                apply_single_op(lib, device_id, &env.op, edited_at, trust_ids)?;
                server.record_applied_companion_op(&env.op_id, device_id)?;
            }
            Ok(())
        });
        match outcome {
            Ok(()) => applied.push(env.op_id.clone()),
            Err(OpError::Rejected(reason)) => skipped.push(SkippedOp {
                op_id: env.op_id.clone(),
                reason,
            }),
            Err(OpError::Failed(err)) => return Err(err.into()),
        }
    }

    Ok(OpsBatchResponse {
        applied,
        skipped,
        server_rev: lib.companion_server().companion_server_rev()?,
    })
}

/// Why an op wasn't applied.
enum OpError {
    /// It can never apply here; the phone should drop it.
    Rejected(String),
    /// It may apply later; the phone should keep it.
    Failed(LibraryError),
}

impl From<LibraryError> for OpError {
    fn from(err: LibraryError) -> Self {
        if err.is_transient() {
            Self::Failed(err)
        } else {
            Self::Rejected(err.to_string())
        }
    }
}

impl From<overtone_model::VibePathError> for OpError {
    fn from(err: overtone_model::VibePathError) -> Self {
        Self::Rejected(err.to_string())
    }
}

fn find_vibe_by_slug(lib: &Library, slug: &str) -> Result<Option<VibeId>, LibraryError> {
    Ok(lib
        .vibes()?
        .into_iter()
        .find(|v| v.path.slug() == slug)
        .map(|v| v.id))
}

/// The Vibe an op names: by the host's ID when the op has one, which survives a
/// rename, and by slug when it does not. An ID that no longer exists means the
/// Vibe was deleted, even if another Vibe has taken its name.
fn find_vibe_for_op(
    lib: &Library,
    vibe_id: Option<RemoteVibeId>,
    slug: &str,
) -> Result<Option<VibeId>, LibraryError> {
    match vibe_id {
        Some(id) => Ok(find_vibe(lib, own_vibe_id(id))?.map(|v| v.id)),
        None => find_vibe_by_slug(lib, slug),
    }
}

fn require_vibe(
    lib: &Library,
    vibe_id: Option<RemoteVibeId>,
    slug: &str,
) -> Result<VibeId, OpError> {
    find_vibe_for_op(lib, vibe_id, slug)?.ok_or_else(|| {
        OpError::Rejected(if vibe_id.is_some() {
            format!("vibe '{slug}' was deleted")
        } else {
            format!("vibe '{slug}' not found")
        })
    })
}

/// Applies an edit to `what` on `track` if it is the last one: refuses one made
/// before the latest change to the same thing. `latest` is when that thing
/// last changed here, as a time on this machine's clock, and includes removals
/// (see `edit_times` in the library). `apply` gets the time to store.
///
/// A device's own edits count in the order it made them. Its earlier edit can
/// carry a later time if the request was slow to arrive, because the host
/// places an edit by its age on arrival.
///
/// An older edit that asks for what is there already is taken as done, with the
/// newer time left in place. Turning it down would tell the user that an edit
/// they can see was lost.
fn apply_if_last(
    lib: &Library,
    device_id: &DeviceId,
    (track, what): (TrackId, &str),
    edited_at: UnixMillis,
    latest: Option<UnixMillis>,
    is_so_already: impl FnOnce() -> Result<bool, LibraryError>,
    apply: impl FnOnce(UnixMillis) -> Result<(), LibraryError>,
) -> Result<(), OpError> {
    let at = match latest {
        Some(latest) if latest > edited_at => {
            let author = lib.companion_edit_author(track, what)?;
            if author != Some((device_id.clone(), latest)) {
                if is_so_already()? {
                    return Ok(());
                }
                return Err(OpError::Rejected(
                    "a newer edit to this was already applied".to_string(),
                ));
            }
            latest
        }
        _ => edited_at,
    };
    apply(at)?;
    lib.set_companion_edit_author(track, what, device_id, at)?;
    Ok(())
}

fn apply_single_op(
    lib: &Library,
    device_id: &DeviceId,
    op: &CompanionOp,
    edited_at: UnixMillis,
    trust_ids: bool,
) -> Result<(), OpError> {
    // Without trust, a Vibe is found by its slug, as for a sender that sent no
    // ID.
    let trusted_id = |sent: &Option<RemoteVibeId>| sent.filter(|_| trust_ids);
    let apply_if_last =
        |track,
         what: &str,
         latest,
         is_so_already: &dyn Fn() -> Result<bool, LibraryError>,
         apply: &dyn Fn(UnixMillis) -> Result<(), LibraryError>| {
            let target = (track, what);
            apply_if_last(
                lib,
                device_id,
                target,
                edited_at,
                latest,
                is_so_already,
                apply,
            )
        };
    let in_vibe = |track: TrackId, vibe: VibeId| Ok(lib.track(track)?.vibes.contains(&vibe));
    // `None` without an override, `Some(None)` for one that empties the field.
    let override_of = |track: TrackId, field: MetadataField| {
        let value = lib.field_value(track, field)?;
        Ok::<_, LibraryError>((value.source != FieldSource::File).then_some(value.value))
    };
    match op {
        CompanionOp::VibeCreate { path } => {
            lib.create_vibe(&VibePath::parse(path)?)?;
        }
        CompanionOp::VibeRename {
            old_slug,
            new_path,
            vibe_id,
        } => {
            let path = VibePath::parse(new_path)?;
            // Without an ID the sender has not seen this host have the Vibe, so
            // one that isn't here is the sender's own, from before pairing.
            // There is nothing to rename, and nothing the user should be told.
            if vibe_id.is_some() || find_vibe_by_slug(lib, old_slug)?.is_some() {
                let id = require_vibe(lib, trusted_id(vibe_id), old_slug)?;
                lib.rename_vibe(id, &path)?;
            }
        }
        CompanionOp::VibeDelete { slug, vibe_id } => {
            // A delete beats edits to the Vibe's assignments, whenever they
            // were made: afterwards they are refused as "deleted".
            if let Some(id) = find_vibe_for_op(lib, trusted_id(vibe_id), slug)? {
                // Other ops fall back to the name. A delete can't be undone, and
                // after a restore the name may belong to a Vibe made since.
                if !trust_ids {
                    return Err(OpError::Rejected(format!(
                        "the library was restored from a backup since, so '{slug}' was kept. \
                         Delete it again if you still want to"
                    )));
                }
                lib.delete_vibe(id)?;
            }
        }
        CompanionOp::VibeAssign {
            remote_track_id,
            vibe_slug,
            vibe_id,
        } => {
            let vibe = require_vibe(lib, trusted_id(vibe_id), vibe_slug)?;
            let track = own_track_id(*remote_track_id);
            let latest = lib.vibe_pair_changed_at(track, vibe)?;
            apply_if_last(
                track,
                &format!("vibe:{}", vibe.0),
                latest,
                &|| in_vibe(track, vibe),
                &|at| lib.assign_vibe_at(&[track], vibe, at),
            )?;
        }
        CompanionOp::VibeUnassign {
            remote_track_id,
            vibe_slug,
            vibe_id,
        } => {
            // Nothing to remove from a Vibe that is gone.
            if let Some(vibe) = find_vibe_for_op(lib, trusted_id(vibe_id), vibe_slug)? {
                let track = own_track_id(*remote_track_id);
                let latest = lib.vibe_pair_changed_at(track, vibe)?;
                apply_if_last(
                    track,
                    &format!("vibe:{}", vibe.0),
                    latest,
                    &|| in_vibe(track, vibe).map(|is| !is),
                    &|at| lib.unassign_vibe_at(&[track], vibe, at),
                )?;
            }
        }
        CompanionOp::SetReview {
            remote_track_id,
            review,
        } => {
            let track = own_track_id(*remote_track_id);
            let latest = lib.review_changed_at(track)?;
            apply_if_last(
                track,
                "review",
                latest,
                &|| {
                    Ok(lib
                        .track(track)?
                        .quality
                        .is_some_and(|q| q.review == *review))
                },
                &|at| lib.set_review_at(track, *review, at),
            )?;
        }
        CompanionOp::SetFieldOverride {
            remote_track_id,
            field,
            value,
        } => {
            let track = own_track_id(*remote_track_id);
            let latest = lib.field_override_changed_at(track, *field)?;
            apply_if_last(
                track,
                &format!("field:{}", field.as_str()),
                latest,
                &|| {
                    // As it would be stored.
                    let wanted = value.as_deref().map(str::trim).filter(|v| !v.is_empty());
                    Ok(override_of(track, *field)?.is_some_and(|now| now.as_deref() == wanted))
                },
                &|at| {
                    lib.set_user_field_at(track, *field, value.as_deref(), at)
                        .map(drop)
                },
            )?;
        }
        CompanionOp::ClearFieldOverride {
            remote_track_id,
            field,
        } => {
            let track = own_track_id(*remote_track_id);
            let latest = lib.field_override_changed_at(track, *field)?;
            apply_if_last(
                track,
                &format!("field:{}", field.as_str()),
                latest,
                &|| Ok(override_of(track, *field)?.is_none()),
                &|at| lib.clear_field_override_at(track, *field, at).map(drop),
            )?;
        }
    }
    Ok(())
}
