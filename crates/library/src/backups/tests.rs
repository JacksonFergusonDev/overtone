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
    let old_epoch = source.companion_catalog_epoch().unwrap();
    let archive = dir.path().join("portable.overtone-backup");
    source.export_archive(&archive).unwrap();
    let original = fs::read(&archive).unwrap();
    assert!(source.export_archive(&archive).is_err());
    assert_eq!(fs::read(&archive).unwrap(), original);

    let target = dir.path().join("restored.sqlite");
    Library::restore_archive_to(&archive, &target).unwrap();
    let restored = Library::open(&target).unwrap();
    assert_eq!(restored.vibes().unwrap(), source.vibes().unwrap());
    assert_ne!(restored.companion_catalog_epoch().unwrap(), old_epoch);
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
