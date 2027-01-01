use overtone_model::{HostId, RemoteTrackId, Secret};

use super::*;
use tempfile::TempDir;

fn fixture() -> (TempDir, Library) {
    let dir = TempDir::new().unwrap();
    let library = Library::open(&dir.path().join("library.sqlite")).unwrap();
    library
        .conn
        .execute_batch(
            "INSERT INTO tracks (id, path, file_size, modified_at, added_at, updated_at) VALUES
           (1, '/fixture/one.flac', 20, 10, 1, 1), (2, '/fixture/two.flac', 40, 10, 1, 1);
         INSERT INTO quality_reports (track_id, verdict, analyzer_version, analyzed_at)
           VALUES (1, 'warning', 1, 20);",
        )
        .unwrap();
    (dir, library)
}

#[test]
fn selectively_recovers_deleted_and_changed_organization_data() {
    let (_dir, library) = fixture();
    let track = TrackId(1);
    let vibe = library
        .create_vibe(&"Warmup/Deep".parse().unwrap())
        .unwrap();
    library.assign_vibe(&[track], vibe.id).unwrap();
    library.set_review(track, ReviewStatus::VerifiedOk).unwrap();
    library
        .set_user_field(track, MetadataField::Title, Some("Original"))
        .unwrap();
    let backup = library.create_backup().unwrap();

    let root = library
        .vibe_by_path(&"Warmup".parse().unwrap())
        .unwrap()
        .unwrap();
    library.delete_vibe(root.id).unwrap();
    library
        .set_review(track, ReviewStatus::ReplaceWanted)
        .unwrap();
    library
        .set_user_field(track, MetadataField::Title, Some("Wrong edit"))
        .unwrap();
    let new_vibe = library.create_vibe(&"Recent".parse().unwrap()).unwrap();
    library.assign_vibe(&[TrackId(2)], new_vibe.id).unwrap();
    library
        .set_user_field(TrackId(2), MetadataField::Artist, Some("Other edit"))
        .unwrap();
    library
        .conn
        .execute(
            "UPDATE quality_reports SET analyzer_version = 5 WHERE track_id = 1",
            [],
        )
        .unwrap();
    let diff = library.preview_recovery(&backup.id).unwrap();
    let selected = diff
        .iter()
        .filter(|change| {
            change.unavailable.is_none()
                && change.track_path.as_deref() != Some("/fixture/two.flac")
        })
        .map(|change| change.id.clone())
        .collect::<Vec<_>>();
    let result = library.recover_organization(&backup.id, &selected).unwrap();
    assert_eq!(result.applied, 5);
    assert_eq!(result.backup.reason, BackupReason::BeforeRecovery);
    assert_eq!(library.tracks_in_vibe(vibe.id).unwrap(), vec![track]);
    assert_eq!(
        library.tracks_in_vibe(new_vibe.id).unwrap(),
        vec![TrackId(2)]
    );
    assert_eq!(
        library.track(track).unwrap().quality.unwrap().review,
        ReviewStatus::VerifiedOk
    );
    let version: i64 = library
        .conn
        .query_row(
            "SELECT analyzer_version FROM quality_reports WHERE track_id = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, 5);
    assert_eq!(
        library.all_field_overrides().unwrap()[&track][0]
            .1
            .as_deref(),
        Some("Original")
    );
    assert_eq!(
        library.all_field_overrides().unwrap()[&TrackId(2)][0]
            .1
            .as_deref(),
        Some("Other edit")
    );

    for kind in [
        OrganizationKind::Vibe,
        OrganizationKind::Membership,
        OrganizationKind::Review,
        OrganizationKind::Override,
    ] {
        let history = library.organization_history(None, 2, Some(kind)).unwrap();
        assert_eq!(history.len(), 2);
        assert!(history[0].id > history[1].id);
        let older = library
            .organization_history(Some(history[0].id), 1, Some(kind))
            .unwrap();
        assert_eq!(older[0].id, history[1].id);
    }
}

#[test]
fn stale_and_incomplete_selections_do_not_apply_partial_recovery() {
    let (_dir, library) = fixture();
    let parent = library.create_vibe(&"Warmup".parse().unwrap()).unwrap();
    let child = library
        .create_vibe(&"Warmup/Deep".parse().unwrap())
        .unwrap();
    library.assign_vibe(&[TrackId(1)], child.id).unwrap();
    library
        .set_user_field(TrackId(1), MetadataField::Title, Some("Original"))
        .unwrap();
    let saved = library.create_backup().unwrap();
    library
        .rename_vibe(parent.id, &"New".parse().unwrap())
        .unwrap();
    library
        .set_user_field(TrackId(1), MetadataField::Title, Some("Wrong edit"))
        .unwrap();
    let diff = library.preview_recovery(&saved.id).unwrap();
    let title = diff
        .iter()
        .find(|change| change.kind == OrganizationKind::Override)
        .unwrap();
    let child_only = diff
        .iter()
        .find(|change| change.label == "Warmup/Deep")
        .unwrap();
    assert!(
        library
            .recover_organization(&saved.id, &[child_only.id.clone(), title.id.clone()])
            .is_err()
    );
    assert_eq!(library.vibe(child.id).unwrap().path.to_string(), "New/Deep");

    library
        .set_user_field(TrackId(1), MetadataField::Title, Some("Newer edit"))
        .unwrap();
    let selection = diff.into_iter().map(|change| change.id).collect::<Vec<_>>();
    assert!(library.recover_organization(&saved.id, &selection).is_err());
    assert_eq!(library.vibe(parent.id).unwrap().path.to_string(), "New");
    assert_eq!(
        library.all_field_overrides().unwrap()[&TrackId(1)][0]
            .1
            .as_deref(),
        Some("Newer edit")
    );
}

#[test]
fn wrong_lineage_and_unavailable_tracks_are_refused() {
    let (dir, library) = fixture();
    let vibe = library.create_vibe(&"Deep".parse().unwrap()).unwrap();
    library.assign_vibe(&[TrackId(1)], vibe.id).unwrap();
    let saved = library.create_backup().unwrap();
    library
        .conn
        .execute("DELETE FROM tracks WHERE id = 1", [])
        .unwrap();
    let difference = library.preview_recovery(&saved.id).unwrap().pop().unwrap();
    assert!(difference.unavailable.is_some());
    assert!(
        library
            .recover_organization(&saved.id, &[difference.id])
            .is_err()
    );
    let other = Library::open(&dir.path().join("other.sqlite")).unwrap();
    let store = other.backup_store().unwrap();
    std::fs::copy(
        library.backup_path(&saved.id).unwrap(),
        store.dir.join(format!("{}.sqlite", saved.id)),
    )
    .unwrap();
    drop(store);
    assert!(other.preview_recovery(&saved.id).is_err());
}

#[test]
fn failed_recovery_rolls_back_earlier_changes_and_their_events() {
    let (_dir, library) = fixture();
    let vibe = library.create_vibe(&"Before".parse().unwrap()).unwrap();
    library
        .set_user_field(TrackId(1), MetadataField::Title, Some("Original"))
        .unwrap();
    library
        .update_backup_policy(crate::BackupPolicy {
            max_snapshots: 1,
            ..Default::default()
        })
        .unwrap();
    let backup = library.create_backup().unwrap();
    library
        .conn
        .execute(
            "UPDATE vibes SET path = 'After', slug = 'after' WHERE id = ?1",
            [vibe.id.0],
        )
        .unwrap();
    library
        .set_user_field(TrackId(1), MetadataField::Title, Some("Wrong"))
        .unwrap();
    library
        .conn
        .execute_batch(
            "CREATE TRIGGER fail_recovery BEFORE UPDATE ON track_field_overrides
         WHEN NEW.value = 'Original' BEGIN SELECT RAISE(ABORT, 'fail recovery'); END;",
        )
        .unwrap();
    let events = library.organization_history(None, 100, None).unwrap().len();
    let selected = library
        .preview_recovery(&backup.id)
        .unwrap()
        .into_iter()
        .map(|change| change.id)
        .collect::<Vec<_>>();
    assert!(library.recover_organization(&backup.id, &selected).is_err());
    assert_eq!(library.backup_status().unwrap().snapshots, [backup]);
    assert_eq!(library.vibe(vibe.id).unwrap().path.to_string(), "After");
    assert_eq!(
        library.organization_history(None, 100, None).unwrap().len(),
        events
    );
}

#[test]
fn cascade_history_keeps_the_original_vibe_and_track_labels() {
    let (_dir, library) = fixture();
    let vibe = library.create_vibe(&"Warmup".parse().unwrap()).unwrap();
    library.assign_vibe(&[TrackId(1)], vibe.id).unwrap();
    library.delete_vibe(vibe.id).unwrap();
    let events = library
        .organization_history(None, 1, Some(OrganizationKind::Membership))
        .unwrap();
    assert_eq!(events[0].label, "Warmup");
    assert_eq!(events[0].track_path.as_deref(), Some("/fixture/one.flac"));

    library
        .set_user_field(TrackId(1), MetadataField::Title, Some("Mine"))
        .unwrap();
    library
        .set_review(TrackId(1), ReviewStatus::VerifiedOk)
        .unwrap();
    library.forget_track(TrackId(1)).unwrap();
    for kind in [OrganizationKind::Review, OrganizationKind::Override] {
        let events = library.organization_history(None, 1, Some(kind)).unwrap();
        assert_eq!(events[0].track_path.as_deref(), Some("/fixture/one.flac"));
        assert!(events[0].current.is_none());
    }
}

#[test]
fn linked_catalog_changes_are_unavailable_but_local_track_edits_can_be_recovered() {
    let (_dir, library) = fixture();
    let vibe = library.create_vibe(&"Shared".parse().unwrap()).unwrap();
    library
        .companion_client()
        .upsert_companion_host(
            &HostId::new("host"),
            "Server",
            "http://host",
            &Secret::new("fixture"),
        )
        .unwrap();
    library
        .companion_client()
        .upsert_companion_track(TrackId(1), &HostId::new("host"), RemoteTrackId(4), None)
        .unwrap();
    library
        .conn
        .execute_batch(
            "INSERT INTO tracks (id, path, file_size, modified_at, added_at, updated_at)
           VALUES (3, '/fixture/mirrored.flac', 15, 10, 1, 1);
         INSERT INTO mirror_tracks (track_id, host_id, remote_track_id, state, linked_at)
           VALUES (3, 'host', 5, 'linked', 1);",
        )
        .unwrap();
    let saved = library.create_backup().unwrap();
    library
        .set_user_field(TrackId(1), MetadataField::Title, Some("Host track"))
        .unwrap();
    library
        .set_user_field(TrackId(2), MetadataField::Title, Some("Local track"))
        .unwrap();
    library
        .rename_vibe(vibe.id, &"Changed".parse().unwrap())
        .unwrap();
    library
        .set_user_field(TrackId(3), MetadataField::Title, Some("Mirrored track"))
        .unwrap();
    let changes = library.preview_recovery(&saved.id).unwrap();
    let blocked = changes.iter().filter(|diff| diff.unavailable.is_some());
    assert_eq!(blocked.count(), 3);
    let local = changes
        .iter()
        .find(|diff| diff.unavailable.is_none())
        .unwrap();
    assert_eq!(local.track_path.as_deref(), Some("/fixture/two.flac"));
    let remote = changes
        .iter()
        .find(|diff| diff.track_path.as_deref() == Some("/fixture/one.flac"))
        .unwrap();
    assert!(
        library
            .recover_organization(&saved.id, &[local.id.clone(), remote.id.clone()])
            .is_err()
    );
    assert_eq!(
        library
            .recover_organization(&saved.id, std::slice::from_ref(&local.id))
            .unwrap()
            .applied,
        1
    );
}
