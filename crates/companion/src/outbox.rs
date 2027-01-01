//! Outbox recording for edits made on a companion or mirrored library.
//!
//! The user's edits are made through [`crate::edits`], which calls these.
//!
//! Each helper is meant to be called inside the `Library::transaction` that
//! makes the local edit, so that the edit and its place in the queue are one
//! step. Apart, a catalog import that came in between would take the edit for
//! an old value and undo it, and an edit that failed to be queued would never
//! be sent.

use std::collections::{BTreeSet, HashMap};
use std::hash::BuildHasher;

use overtone_library::{Library, LibraryError};
use overtone_model::{HostId, OpId, RemoteTrackId, RemoteVibeId, TrackId, VibeId, VibePath};
use uuid::Uuid;

use crate::CompanionOp;

/// Enqueues a single [`CompanionOp`] for `host_id` in `companion_outbox`.
pub fn enqueue(library: &Library, host_id: &HostId, op: &CompanionOp) -> Result<(), LibraryError> {
    let payload = serde_json::to_string(op).map_err(|err| LibraryError::Corrupt {
        column: "companion_outbox.payload",
        value: err.to_string(),
    })?;
    let op_id = OpId::new(Uuid::new_v4().to_string());
    library.companion_client().enqueue_companion_op(
        &op_id,
        host_id,
        op.kind(),
        op.remote_track_id(),
        &payload,
    )?;
    Ok(())
}

/// Records a global Vibe mutation (`VibeCreate`, `VibeRename`, `VibeDelete`)
/// into the outbox for every paired desktop host.
pub fn record_global_op(library: &Library, op: &CompanionOp) -> Result<(), LibraryError> {
    record_global_vibe_op(library, op, &HashMap::new())
}

/// The ID `host_id` has for the Vibe `vibe`, if it is known to have it.
fn remote_vibe_id(
    library: &Library,
    host_id: &HostId,
    vibe: VibeId,
) -> Result<Option<RemoteVibeId>, LibraryError> {
    Ok(library
        .companion_client()
        .companion_vibe_map(host_id)?
        .into_iter()
        .find_map(|(remote, local)| (local == vibe).then_some(remote)))
}

/// Each paired host's ID for the Vibe `vibe`, for the hosts that know it. Read
/// before the Vibe is deleted, because its mapping goes with it.
pub fn remote_vibe_ids(
    library: &Library,
    vibe: VibeId,
) -> Result<HashMap<HostId, RemoteVibeId>, LibraryError> {
    let mut ids = HashMap::new();
    for host in library.companion_client().list_companion_hosts()? {
        if let Some(remote) = remote_vibe_id(library, &host.host_id, vibe)? {
            ids.insert(host.host_id, remote);
        }
    }
    Ok(ids)
}

/// [`record_global_op`] for an op that names a Vibe, with each host's ID for
/// it (see [`remote_vibe_ids`]). A host without an ID gets the slug alone.
pub fn record_global_vibe_op<S: BuildHasher>(
    library: &Library,
    op: &CompanionOp,
    remote_ids: &HashMap<HostId, RemoteVibeId, S>,
) -> Result<(), LibraryError> {
    // A mirror holds part of the server's library, so deleting a Vibe here says
    // nothing about the tracks in it that were never mirrored.
    let mirrored: BTreeSet<HostId> = match op {
        CompanionOp::VibeDelete { .. } => library
            .mirror_configs()?
            .into_iter()
            .map(|config| config.host_id)
            .collect(),
        _ => BTreeSet::new(),
    };
    for host in library.companion_client().list_companion_hosts()? {
        if mirrored.contains(&host.host_id) {
            continue;
        }
        let op = op
            .clone()
            .with_vibe_id(remote_ids.get(&host.host_id).copied());
        enqueue(library, &host.host_id, &op)?;
    }
    Ok(())
}

/// Records a track-scoped mutation into the companion outbox if `track_id`
/// belongs to a paired desktop host.
pub fn record_track_op<F>(
    library: &Library,
    track_id: TrackId,
    build_op: F,
) -> Result<(), LibraryError>
where
    F: FnOnce(RemoteTrackId) -> CompanionOp,
{
    record_track_vibe_op(library, track_id, None, build_op)
}

/// The host a track belongs to and its ID there: a track on a paired desktop (a
/// phone's placeholder), or a track here that is a mirrored copy of a home
/// server's.
fn track_on_host(
    library: &Library,
    track: TrackId,
) -> Result<Option<(HostId, RemoteTrackId)>, LibraryError> {
    if let Some(ct) = library
        .companion_client()
        .companion_track_by_local_id(track)?
    {
        return Ok(Some((ct.host_id, ct.remote_track_id)));
    }
    Ok(library
        .mirror_link_for_track(track)?
        .map(|(host_id, link)| (host_id, link.remote_track_id)))
}

/// Queues the creation of `vibe` for each host of `tracks` that has not been
/// seen to have it, for example because it was made before pairing. Without
/// this the host would turn the assignment that follows down as "not found".
/// Creating a Vibe that exists changes nothing.
pub fn record_vibe_unknown_to_hosts(
    library: &Library,
    tracks: &[TrackId],
    vibe: VibeId,
    path: &VibePath,
) -> Result<(), LibraryError> {
    let mut hosts = BTreeSet::new();
    for track in tracks {
        hosts.extend(track_on_host(library, *track)?.map(|(host_id, _)| host_id));
    }
    let op = CompanionOp::VibeCreate {
        path: path.to_string(),
    };
    for host_id in hosts {
        if remote_vibe_id(library, &host_id, vibe)?.is_none() {
            enqueue(library, &host_id, &op)?;
        }
    }
    Ok(())
}

/// [`record_track_op`] for an op that names the Vibe `vibe`, which the host is
/// told by its own ID when it has one.
pub fn record_track_vibe_op<F>(
    library: &Library,
    track_id: TrackId,
    vibe: Option<VibeId>,
    build_op: F,
) -> Result<(), LibraryError>
where
    F: FnOnce(RemoteTrackId) -> CompanionOp,
{
    let Some((host_id, remote_track_id)) = track_on_host(library, track_id)? else {
        return Ok(());
    };
    let remote_vibe = match vibe {
        Some(vibe) => remote_vibe_id(library, &host_id, vibe)?,
        None => None,
    };
    let op = build_op(remote_track_id).with_vibe_id(remote_vibe);
    enqueue(library, &host_id, &op)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use overtone_library::{MirrorState, ScannedTrack};
    use overtone_model::{AudioProperties, EmbeddedKeyBpm, ReviewStatus, Secret, TrackTags};

    use super::*;

    fn scanned(path: &str, hash: &str) -> ScannedTrack {
        ScannedTrack {
            path: path.to_owned(),
            file_size: 1,
            modified_at: 1,
            audio_hash: Some(hash.to_owned()),
            properties: AudioProperties::default(),
            tags: TrackTags::default(),
            embedded: EmbeddedKeyBpm::default(),
        }
    }

    #[test]
    fn track_ops_record_remote_track_id_for_mirrored_and_companion_tracks_only() {
        let library = Library::open_in_memory().expect("library");
        library
            .companion_client()
            .upsert_companion_host(
                &HostId::new("pi"),
                "Pi",
                "http://pi:4242",
                &Secret::new("token"),
            )
            .expect("host");
        let (mirrored, _) = library
            .upsert_scanned(&scanned("/m/a.flac", "a"))
            .expect("a");
        let (companion, _) = library
            .upsert_scanned(&scanned("companion://pi/77/b.flac", "b"))
            .expect("b");
        let (local, _) = library
            .upsert_scanned(&scanned("/m/c.flac", "c"))
            .expect("c");
        library
            .link_mirror_track(
                &HostId::new("pi"),
                mirrored,
                RemoteTrackId(42),
                Some("a"),
                MirrorState::Linked,
            )
            .expect("mirror link");
        library
            .companion_client()
            .upsert_companion_track(companion, &HostId::new("pi"), RemoteTrackId(77), Some("b"))
            .expect("companion track");

        let review = |remote_track_id| CompanionOp::SetReview {
            remote_track_id,
            review: ReviewStatus::VerifiedOk,
        };
        record_track_op(&library, mirrored, review).expect("mirrored");
        record_track_op(&library, companion, review).expect("companion");
        record_track_op(&library, local, review).expect("local");

        assert_eq!(
            library
                .companion_client()
                .companion_outbox_count(&HostId::new("pi"))
                .expect("count"),
            2
        );
        assert_eq!(
            library
                .companion_client()
                .companion_pending_track_ids(&HostId::new("pi"))
                .expect("pending"),
            HashSet::from([RemoteTrackId(42), RemoteTrackId(77)])
        );
    }

    #[test]
    fn vibe_delete_skips_mirrored_hosts_but_queues_for_companion_hosts() {
        let library = Library::open_in_memory().expect("library");
        library
            .companion_client()
            .upsert_companion_host(
                &HostId::new("mirror-host"),
                "Home",
                "http://home:4242",
                &Secret::new("t1"),
            )
            .expect("mirror host");
        library
            .companion_client()
            .upsert_companion_host(
                &HostId::new("phone-host"),
                "Desktop",
                "http://mac:4242",
                &Secret::new("t2"),
            )
            .expect("phone host");
        library
            .set_mirror_config(&overtone_library::MirrorConfig {
                host_id: HostId::new("mirror-host"),
                root: "/mirror".to_owned(),
                all_tracks: true,
                vibe_slugs: Vec::new(),
                vibe_ids: std::collections::BTreeMap::new(),
            })
            .expect("mirror config");

        let vibe = library
            .create_vibe(&VibePath::parse("Dubs").expect("path"))
            .expect("vibe");
        library
            .companion_client()
            .replace_companion_vibe_map(
                &HostId::new("phone-host"),
                &HashMap::from([(RemoteVibeId(9), vibe.id)]),
            )
            .expect("map");
        let remote_ids = remote_vibe_ids(&library, vibe.id).expect("ids");

        record_global_vibe_op(
            &library,
            &CompanionOp::VibeDelete {
                slug: vibe.path.slug(),
                vibe_id: None,
            },
            &remote_ids,
        )
        .expect("record delete");

        assert_eq!(
            library
                .companion_client()
                .companion_outbox_count(&HostId::new("mirror-host"))
                .expect("mirror count"),
            0,
            "deleting a vibe on a mirror must not delete it on the server"
        );
        let phone_ops = library
            .companion_client()
            .list_companion_outbox(&HostId::new("phone-host"))
            .expect("phone outbox");
        assert_eq!(phone_ops.len(), 1);
        let decoded: CompanionOp = serde_json::from_str(&phone_ops[0].payload).expect("json");
        assert_eq!(
            decoded,
            CompanionOp::VibeDelete {
                slug: "dubs".to_owned(),
                vibe_id: Some(RemoteVibeId(9)),
            }
        );
    }
}
