use overtone_model::{DeviceId, HostId, Secret};

use super::*;
use tempfile::TempDir;

fn named_library(dir: &TempDir, name: &str) -> Library {
    Library::open(&dir.path().join(name)).expect("open test library")
}

#[test]
fn automatic_snapshots_are_consistent_and_deduplicated() {
    let dir = TempDir::new().unwrap();
    let library = named_library(&dir, "library.sqlite");
    let other = named_library(&dir, "library.sqlite");
    library.create_vibe(&"Warmup".parse().unwrap()).unwrap();
    let now = 1_790_000_000_000;
    library.automatic_backup_at(now).unwrap();

    // The second connection sees both committed writes and the same retention folder.
    other.automatic_backup_at(now + 1).unwrap();
    let status = other.backup_status().unwrap();
    assert_eq!(
        status
            .snapshots
            .iter()
            .filter(|copy| copy.created_at == now)
            .count(),
        1
    );
    assert!(
        !status
            .snapshots
            .iter()
            .any(|copy| copy.created_at == now + 1)
    );
    let original = status
        .snapshots
        .iter()
        .find(|copy| copy.created_at == now)
        .unwrap();

    // Another connection can hold uncommitted writes without them leaking into a copy.
    let tx = other.write_tx().unwrap();
    tx.execute("UPDATE vibes SET path = 'Uncommitted'", [])
        .unwrap();
    let before = library.create_backup().unwrap();
    drop(tx);
    for id in [&before.id, &original.id] {
        let source = read_only(&library.backup_path(id).unwrap()).unwrap();
        let saved: String = source
            .query_row("SELECT path FROM vibes", [], |row| row.get(0))
            .unwrap();
        assert_eq!(saved, "Warmup");
        assert_eq!(
            library.verify_backup(id).unwrap().schema_version,
            SCHEMA_VERSION
        );
    }
}

#[test]
fn retention_keeps_the_newest_complete_snapshot_and_leaves_other_files_alone() {
    let dir = TempDir::new().unwrap();
    let library = named_library(&dir, "library.sqlite");
    let store = library.backup_store().unwrap();
    let unknown = store.dir.join("notes.sqlite");
    fs::write(&unknown, "belongs to the user").unwrap();
    let interrupted = store.dir.join("interrupted.partial");
    fs::write(&interrupted, "not a published backup").unwrap();
    let now = 1_790_000_000_000;
    store
        .save(&library.conn, BackupReason::Automatic, now)
        .unwrap();
    let migration = store
        .save(&library.conn, BackupReason::BeforeMigration, now + 1)
        .unwrap();
    let newest = store
        .save(&library.conn, BackupReason::Manual, now + 2)
        .unwrap();
    drop(store);

    let count_limit = library
        .update_backup_policy(BackupPolicy {
            max_snapshots: 2,
            max_bytes: u64::MAX,
        })
        .unwrap();
    assert_eq!(count_limit.snapshots, vec![newest.clone(), migration]);
    let byte_limit = library
        .update_backup_policy(BackupPolicy {
            max_snapshots: 2,
            max_bytes: 1,
        })
        .unwrap();
    assert_eq!(byte_limit.snapshots, vec![newest]);
    assert_eq!(fs::read_to_string(unknown).unwrap(), "belongs to the user");
    assert!(interrupted.is_file());
    assert!(library.backup_path("../notes").is_err());
}

#[test]
fn an_old_schema_is_preserved_and_verified_before_migration() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("library.sqlite");
    let mut db = Connection::open(&path).unwrap();
    migrations::apply_up_to(&mut db, 31).unwrap();
    db.execute(
        "INSERT INTO vibes (id, path, slug, created_at) VALUES (1, 'Dubs', 'dubs', 1)",
        [],
    )
    .unwrap();
    drop(db);
    let store = BackupStore::directory(&path);
    fs::write(&store, "block directory").unwrap();
    assert!(Library::open(&path).is_err());
    assert_eq!(Library::schema_version_on_disk(&path).unwrap(), Some(31));
    fs::remove_file(store).unwrap();

    let library = Library::open(&path).unwrap();
    let status = library.backup_status().unwrap();
    let [saved] = &status.snapshots[..] else {
        panic!("expected one migration snapshot")
    };
    assert_eq!(saved.reason, BackupReason::BeforeMigration);
    assert_eq!(library.verify_backup(&saved.id).unwrap().schema_version, 31);
    assert_eq!(library.vibes().unwrap()[0].path.to_string(), "Dubs");
}

#[test]
fn portable_archive_round_trips_and_refuses_overwrites() {
    let dir = TempDir::new().unwrap();
    let source = named_library(&dir, "source.sqlite");
    source.create_vibe(&"Rollers".parse().unwrap()).unwrap();
    let old_epoch = source.companion_server().companion_catalog_epoch().unwrap();
    let archive = dir.path().join("portable.overtone-backup");
    source.export_archive(&archive).unwrap();
    let original = fs::read(&archive).unwrap();
    assert!(source.export_archive(&archive).is_err());
    assert_eq!(fs::read(&archive).unwrap(), original);

    let target = dir.path().join("restored.sqlite");
    Library::restore_archive_to(&archive, &target).unwrap();
    let restored = Library::open(&target).unwrap();
    assert_eq!(restored.vibes().unwrap(), source.vibes().unwrap());
    assert_ne!(
        restored
            .companion_server()
            .companion_catalog_epoch()
            .unwrap(),
        old_epoch
    );
    assert!(Library::restore_archive_to(&archive, &target).is_err());
    assert!(restored.import_archive(&archive).is_err());
    assert_eq!(restored.vibes().unwrap(), source.vibes().unwrap());

    let empty = named_library(&dir, "empty.sqlite");
    let same_db = named_library(&dir, "empty.sqlite");
    empty.import_archive(&archive).unwrap();
    assert_eq!(same_db.vibes().unwrap(), source.vibes().unwrap());
    assert_eq!(
        same_db.organization_history(None, 10, None).unwrap().len(),
        1
    );
}

#[test]
fn invalid_archives_do_not_change_the_live_db_or_publish_a_new_one() {
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("restored.sqlite");
    let archive = dir.path().join("bogus.overtone-backup");
    let invalid = Connection::open(&archive).unwrap();
    invalid
        .pragma_update(None, "user_version", SCHEMA_VERSION)
        .unwrap();
    invalid
        .execute("CREATE TABLE tracks (id INTEGER PRIMARY KEY)", [])
        .unwrap();
    drop(invalid);
    let empty = named_library(&dir, "empty.sqlite");
    assert!(Library::verify_archive(&archive).is_err());
    assert!(empty.import_archive(&archive).is_err());
    assert!(empty.vibes().unwrap().is_empty());
    assert!(Library::restore_archive_to(&archive, &target).is_err());
    assert!(!target.exists());
}

#[test]
fn failed_install_rolls_back_data_and_keeps_the_destination_readable() {
    let dir = TempDir::new().unwrap();
    let source = named_library(&dir, "source.sqlite");
    source.create_vibe(&"Rollers".parse().unwrap()).unwrap();
    // A damaged destination schema fails after the transaction has started
    // copying tables. Earlier writes must all roll back.
    let empty = named_library(&dir, "empty.sqlite");
    empty
        .conn
        .execute("ALTER TABLE vibes ADD COLUMN unknown TEXT", [])
        .unwrap();
    let archive = dir.path().join("portable.overtone-backup");
    source.export_archive(&archive).unwrap();
    assert!(empty.import_archive(&archive).is_err());
    assert!(empty.vibes().unwrap().is_empty());
    assert!(
        empty
            .organization_history(None, 10, None)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn failed_migration_retries_deduplicate_only_identical_contents() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("library.sqlite");
    let mut db = Connection::open(&path).unwrap();
    migrations::apply_up_to(&mut db, 31).unwrap();
    db.execute("CREATE TABLE organization_history (blocker INTEGER)", [])
        .unwrap();
    drop(db);

    for _ in 0..3 {
        assert!(Library::open(&path).is_err());
        assert_eq!(Library::schema_version_on_disk(&path).unwrap(), Some(31));
    }
    let store = BackupStore::lock(&path).unwrap();
    let [original] = &store.list().unwrap()[..] else {
        panic!("one backup of the same contents")
    };
    let original_path = store.snapshot_path(&original.id).unwrap();
    let original_bytes = fs::read(&original_path).unwrap();
    drop(store);

    // An earlier build edited the data before the next upgrade attempt.
    let db = Connection::open(&path).unwrap();
    db.execute(
        "INSERT INTO vibes (id, path, slug, created_at) VALUES (1, 'New', 'new', 1)",
        [],
    )
    .unwrap();
    drop(db);
    assert!(Library::open(&path).is_err());

    let store = BackupStore::lock(&path).unwrap();
    assert_eq!(store.list().unwrap().len(), 2);
    assert_eq!(fs::read(original_path).unwrap(), original_bytes);
}

#[test]
fn no_op_bulk_membership_edits_do_not_consume_retention() {
    use overtone_model::TrackId;

    let dir = TempDir::new().unwrap();
    let library = named_library(&dir, "library.sqlite");
    library
        .update_backup_policy(BackupPolicy {
            max_snapshots: 1,
            ..Default::default()
        })
        .unwrap();
    library
        .conn
        .execute_batch(
            "WITH RECURSIVE ids(id) AS (VALUES(1) UNION ALL SELECT id + 1 FROM ids WHERE id < 10)
         INSERT INTO tracks (id, path, file_size, modified_at, added_at, updated_at)
         SELECT id, '/fixture/' || id || '.flac', 40, 10, 1, 1 FROM ids;",
        )
        .unwrap();
    let track_ids = (1..=10).map(TrackId).collect::<Vec<_>>();
    let vibe = library.create_vibe(&"Vibe".parse().unwrap()).unwrap();

    library.assign_vibe(&track_ids, vibe.id).unwrap();
    let original = library.create_backup().unwrap();
    library.assign_vibe(&track_ids, vibe.id).unwrap();
    assert_eq!(library.backup_status().unwrap().snapshots, [original]);

    library.unassign_vibe(&track_ids, vibe.id).unwrap();
    let original = library.create_backup().unwrap();
    library.unassign_vibe(&track_ids, vibe.id).unwrap();
    assert_eq!(library.backup_status().unwrap().snapshots, [original]);

    // A no-op nested edit must also leave an earlier pending snapshot intact.
    library
        .transaction(|lib| -> Result<(), LibraryError> {
            lib.assign_vibe(&track_ids, vibe.id)?;
            lib.assign_vibe(&track_ids, vibe.id)
        })
        .unwrap();
    let saved = library.backup_status().unwrap();
    assert_eq!(saved.snapshots[0].reason, BackupReason::BeforeBulkEdit);
    assert_eq!(library.tracks_in_vibe(vibe.id).unwrap().len(), 10);
}

#[test]
fn portable_copies_and_full_restores_require_pairing_again() {
    let dir = TempDir::new().unwrap();
    let source = named_library(&dir, "source.sqlite");
    source.create_vibe(&"Warmup".parse().unwrap()).unwrap();
    source.set_setting("companion_host_enabled", &true).unwrap();
    source
        .set_setting(COMPANION_HOST_ID_KEY, &"previous-host")
        .unwrap();
    source
        .companion_client()
        .upsert_companion_host(
            &HostId::new("other-host"),
            "Mac",
            "http://mac",
            &Secret::new("fixture-archive-bearer-token"),
        )
        .unwrap();
    source
        .companion_server()
        .insert_companion_device(&DeviceId::new("phone"), "Phone", "fixture-device-hash")
        .unwrap();
    source
        .companion_server()
        .start_companion_pairing("123456", i64::MAX)
        .unwrap();
    let raw = source.create_backup().unwrap();
    assert!(
        source
            .companion_server()
            .revoke_companion_device(&DeviceId::new("phone"))
            .unwrap()
    );

    let archive = dir.path().join("portable.overtone-backup");
    source.export_backup(&raw.id, &archive).unwrap();
    let bytes = fs::read(&archive).unwrap();
    for secret in ["fixture-archive-bearer-token", "fixture-device-hash"] {
        assert!(
            !bytes
                .windows(secret.len())
                .any(|window| window == secret.as_bytes())
        );
    }

    let saved = source.backup_path(&raw.id).unwrap();
    let restored_path = dir.path().join("restored.sqlite");
    Library::restore_archive_to(&saved, &restored_path).unwrap();
    let restored = Library::open(&restored_path).unwrap();
    let active = named_library(&dir, "empty.sqlite");
    active
        .set_setting(COMPANION_HOST_ID_KEY, &"provisioned-on-settings-open")
        .unwrap();
    active.import_archive(&saved).unwrap();
    for target in [restored, active] {
        assert_eq!(target.vibes().unwrap(), source.vibes().unwrap());
        assert!(
            target
                .setting::<bool>("companion_host_enabled")
                .unwrap()
                .is_none()
        );
        assert!(
            target
                .setting::<String>(COMPANION_HOST_ID_KEY)
                .unwrap()
                .is_none()
        );
        assert!(
            target
                .companion_client()
                .list_companion_hosts()
                .unwrap()
                .is_empty()
        );
        assert!(
            target
                .companion_server()
                .find_active_companion_device_by_token_hash("fixture-device-hash")
                .unwrap()
                .is_none()
        );
        assert!(
            !target
                .companion_server()
                .redeem_companion_pairing("123456", 1, 2)
                .unwrap()
        );
    }
}

#[test]
fn failed_outer_edit_preserves_the_existing_snapshot() {
    let dir = TempDir::new().unwrap();
    let library = named_library(&dir, "library.sqlite");
    library
        .update_backup_policy(BackupPolicy {
            max_snapshots: 1,
            ..Default::default()
        })
        .unwrap();
    let vibe = library.create_vibe(&"Before".parse().unwrap()).unwrap();
    let original = library.create_backup().unwrap();
    let failed: Result<(), LibraryError> = library.transaction(|lib| {
        lib.rename_vibe(vibe.id, &"After".parse().unwrap())?;
        Err(backup_error("cancel outer transaction"))
    });
    assert!(failed.is_err());
    assert_eq!(library.vibe(vibe.id).unwrap().path.to_string(), "Before");
    assert_eq!(library.backup_status().unwrap().snapshots, [original]);
}

#[test]
fn guarded_archive_operations_refuse_protected_roots() {
    let dir = TempDir::new().unwrap();
    let protected_dir = dir.path().join("protected");
    fs::create_dir_all(&protected_dir).unwrap();
    let roots = ProtectedRoots::new([protected_dir.clone()]);

    let library = named_library(&dir, "source.sqlite");
    library.create_vibe(&"Warmup".parse().unwrap()).unwrap();
    let snapshot = library.create_backup().unwrap();
    let archive = dir.path().join("portable.sqlite");
    library.export_archive_guarded(&roots, &archive).unwrap();

    let blocked_export = protected_dir.join("export.sqlite");
    assert!(matches!(
        library.export_archive_guarded(&roots, &blocked_export),
        Err(LibraryError::Fs(overtone_fs::FsError::Protected { .. }))
    ));
    assert!(!blocked_export.exists());

    let blocked_snapshot_export = protected_dir.join("snapshot-export.sqlite");
    assert!(matches!(
        library.export_backup_guarded(&roots, &snapshot.id, &blocked_snapshot_export),
        Err(LibraryError::Fs(overtone_fs::FsError::Protected { .. }))
    ));
    assert!(!blocked_snapshot_export.exists());

    let blocked_restore = protected_dir.join("restored.sqlite");
    assert!(matches!(
        Library::restore_archive_to_guarded(&roots, &archive, &blocked_restore),
        Err(LibraryError::Fs(overtone_fs::FsError::Protected { .. }))
    ));
    assert!(!blocked_restore.exists());

    let protected_library = Library::open(&protected_dir.join("empty.sqlite")).unwrap();
    assert!(matches!(
        protected_library.import_archive_guarded(&roots, &archive),
        Err(LibraryError::Fs(overtone_fs::FsError::Protected { .. }))
    ));
    assert!(protected_library.vibes().unwrap().is_empty());
}
