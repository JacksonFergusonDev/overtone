//! Adversarial fault-injection and property tests for library backup
//! snapshots, retention pruning, portable archives, and selective
//! organization recovery.

use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use overtone_library::{BackupPolicy, BackupReason, Library, OrganizationKind, ScannedTrack};
use overtone_model::{
    MetadataField, QualityReport, QualityVerdict, ReviewStatus, TrackId, VibePath,
};
use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;
use rusqlite::Connection;
use tempfile::TempDir;

fn config(default: u32) -> ProptestConfig {
    let mut config = ProptestConfig::default();
    if std::env::var_os("PROPTEST_CASES").is_none() {
        config.cases = default;
    }
    config.failure_persistence = Some(Box::new(FileFailurePersistence::WithSource(
        "proptest-regressions",
    )));
    config
}

fn check_db_integrity(path: &Path) {
    let conn = Connection::open(path).expect("open db");
    let status: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .expect("integrity_check");
    assert_eq!(status, "ok", "SQLite integrity failed: {status}");
    let mut stmt = conn.prepare("PRAGMA foreign_key_check").expect("fk");
    let violations = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .expect("fk query")
        .collect::<Result<Vec<_>, _>>()
        .expect("fk collect");
    assert!(violations.is_empty(), "FK violations: {violations:?}");
}

fn seed_library(dir: &TempDir, name: &str) -> (Library, Vec<TrackId>) {
    let path = dir.path().join(name);
    let lib = Library::open(&path).expect("open");
    let mut ids = Vec::new();
    for i in 0..4 {
        let scanned = ScannedTrack {
            path: format!("/fixture/track_{i}.flac"),
            file_size: 1000 + i,
            modified_at: 100,
            ..ScannedTrack::default()
        };
        ids.push(lib.upsert_scanned(&scanned).expect("track").0);
    }
    // Seed quality reports for tracks 0 and 1 so review recovery is exercised.
    let report = QualityReport {
        verdict: QualityVerdict::Warning,
        cutoff_hz: None,
        confidence: None,
        reason: None,
        analyzer_version: 1,
        analyzed_at: 20,
        review: ReviewStatus::Unreviewed,
        reviewed_at: None,
        spectral_verdict: None,
        spectral_confidence: None,
        model: None,
        bit_depth_padded: false,
    };
    for &id in &ids[..2] {
        lib.save_quality_report(id, &report)
            .expect("quality report");
    }
    (lib, ids)
}

#[test]
fn corrupted_truncated_and_partial_files_in_backup_dir_never_break_status_or_pruning() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("library.sqlite");
    let (lib, ids) = seed_library(&dir, "library.sqlite");
    let v = lib.create_vibe(&"Dubs".parse().unwrap()).unwrap();
    lib.assign_vibe(&[ids[0]], v.id).unwrap();

    let healthy = lib.create_backup().unwrap();
    let backup_dir = lib.backup_directory().unwrap();

    // Simulate interrupted / corrupted artifacts inside `.backups/`:
    // 1. Leftover tempfile from a crashed backup copy.
    fs::write(backup_dir.join(".tmpABCDEF"), b"SQLite format 3\0partial").unwrap();
    // 2. Zero-byte file carrying a syntactically valid snapshot ID name.
    let zero_id = "1790000000001-0123456789abcdef0123456789abcdef-manual";
    fs::write(backup_dir.join(format!("{zero_id}.sqlite")), b"").unwrap();
    // 3. Truncated copy of the healthy snapshot with a valid older snapshot ID.
    let trunc_id = "1790000000002-fedcba9876543210fedcba9876543210-automatic";
    let healthy_bytes = fs::read(lib.backup_path(&healthy.id).unwrap()).unwrap();
    fs::write(
        backup_dir.join(format!("{trunc_id}.sqlite")),
        &healthy_bytes[..healthy_bytes.len() / 3],
    )
    .unwrap();
    // 4. Bit-flipped corrupt snapshot with a valid ID.
    let corrupt_id = "1790000000003-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-manual";
    let mut corrupt_bytes = healthy_bytes;
    for byte in &mut corrupt_bytes[100..200] {
        *byte ^= 0xFF;
    }
    fs::write(
        backup_dir.join(format!("{corrupt_id}.sqlite")),
        corrupt_bytes,
    )
    .unwrap();
    // 5. Symlink with a valid snapshot ID pointing outside the backup folder.
    #[cfg(unix)]
    {
        let outside = dir.path().join("outside.sqlite");
        fs::write(&outside, b"secret").unwrap();
        let sym_id = "1790000000004-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-manual";
        std::os::unix::fs::symlink(&outside, backup_dir.join(format!("{sym_id}.sqlite"))).unwrap();
        // `backup_path` must refuse symlinks!
        assert!(lib.backup_path(sym_id).is_err());
    }

    // Listing must succeed without panicking and must ignore tempfiles & symlinks.
    let status = lib.backup_status().unwrap();
    assert!(status.snapshots.iter().any(|s| s.id == healthy.id));
    assert!(!status.snapshots.iter().any(|s| s.id.contains("bbbbbbbb")));

    // Verifying or previewing recovery from any corrupted snapshot fails cleanly.
    for bad in [zero_id, trunc_id, corrupt_id] {
        assert!(lib.verify_backup(bad).is_err(), "{bad} should fail verify");
        assert!(
            lib.preview_recovery(bad).is_err(),
            "{bad} should fail preview_recovery"
        );
    }

    // Creating a new snapshot and pruning down to 1 keeps the newest healthy snapshot.
    let newest = lib.create_backup().unwrap();
    let pruned = lib
        .update_backup_policy(BackupPolicy {
            max_snapshots: 1,
            max_bytes: u64::MAX,
        })
        .unwrap();
    assert_eq!(pruned.snapshots, vec![newest.clone()]);
    assert!(lib.verify_backup(&newest.id).is_ok());

    // Invalid retention policies are refused without touching snapshots.
    assert!(
        lib.update_backup_policy(BackupPolicy {
            max_snapshots: 0,
            max_bytes: 1024,
        })
        .is_err()
    );
    assert!(
        lib.update_backup_policy(BackupPolicy {
            max_snapshots: 1,
            max_bytes: 0,
        })
        .is_err()
    );
    assert_eq!(lib.backup_status().unwrap().snapshots, vec![newest]);
    check_db_integrity(&db_path);
}

#[test]
fn stale_sidecars_and_tampered_archives_are_refused_without_leaving_partial_files() {
    let dir = TempDir::new().unwrap();
    let (source, ids) = seed_library(&dir, "source.sqlite");
    let v = source.create_vibe(&"House".parse().unwrap()).unwrap();
    source.assign_vibe(&[ids[0]], v.id).unwrap();

    let archive = dir.path().join("good.overtone-backup");
    source.export_archive(&archive).unwrap();

    // Stale sidecars (-wal, -shm, -journal) at destination must cause refusal.
    for suffix in ["-wal", "-shm", "-journal"] {
        let dest = dir.path().join(format!("restore_{suffix}.sqlite"));
        let mut sidecar = dest.as_os_str().to_owned();
        sidecar.push(suffix);
        fs::write(&sidecar, b"stale").unwrap();
        assert!(
            Library::restore_archive_to(&archive, &dest).is_err(),
            "stale {suffix} must block restore"
        );
        assert!(!dest.exists(), "failed restore must not publish {dest:?}");
    }

    // Tampered archive with future schema version or missing lineage row.
    let future = dir.path().join("future.overtone-backup");
    fs::copy(&archive, &future).unwrap();
    {
        let conn = Connection::open(&future).unwrap();
        conn.pragma_update(None, "user_version", 99_999).unwrap();
    }
    assert!(Library::verify_archive(&future).is_err());

    let no_lineage = dir.path().join("no_lineage.overtone-backup");
    fs::copy(&archive, &no_lineage).unwrap();
    {
        let conn = Connection::open(&no_lineage).unwrap();
        conn.execute("DELETE FROM library_identity", []).unwrap();
    }
    assert!(Library::verify_archive(&no_lineage).is_err());

    let empty_path = dir.path().join("empty.sqlite");
    let empty = Library::open(&empty_path).unwrap();
    assert!(empty.import_archive(&future).is_err());
    assert!(empty.import_archive(&no_lineage).is_err());
    assert!(empty.vibes().unwrap().is_empty());
    check_db_integrity(&empty_path);
}

#[test]
fn failed_bulk_transaction_discards_pending_snapshot_and_keeps_earlier_snapshot() {
    let dir = TempDir::new().unwrap();
    let (lib, ids) = seed_library(&dir, "library.sqlite");
    lib.update_backup_policy(BackupPolicy {
        max_snapshots: 1,
        max_bytes: u64::MAX,
    })
    .unwrap();
    let original = lib.create_backup().unwrap();
    let v = lib.create_vibe(&"Keep".parse().unwrap()).unwrap();

    let failed: Result<(), overtone_library::LibraryError> = lib.transaction(|tx| {
        let _bulk = tx.backup_before_bulk_edit()?.expect("bulk backup");
        tx.assign_vibe(&[ids[0]], v.id)?;
        Err(overtone_library::LibraryError::Backup(
            "simulated crash before commit".into(),
        ))
    });
    assert!(failed.is_err());
    assert!(lib.tracks_in_vibe(v.id).unwrap().is_empty());
    // Retention must not have evicted `original` for a rolled-back transaction.
    assert_eq!(lib.backup_status().unwrap().snapshots, vec![original]);
}

fn sample_exported_archive() -> &'static [u8] {
    static ARCHIVE: OnceLock<Vec<u8>> = OnceLock::new();
    ARCHIVE.get_or_init(|| {
        let dir = TempDir::new().expect("seed dir");
        let (source, ids) = seed_library(&dir, "source.sqlite");
        let v = source.create_vibe(&"House/Deep".parse().unwrap()).unwrap();
        source.assign_vibe(&[ids[0], ids[1]], v.id).unwrap();
        source
            .set_user_field(ids[0], MetadataField::Title, Some("Seed Title"))
            .unwrap();
        let archive = dir.path().join("seed.overtone-backup");
        source.export_archive(&archive).unwrap();
        fs::read(&archive).unwrap()
    })
}

proptest! {
    #![proptest_config(config(48))]

    /// Bit-flipping or truncating a real exported `.overtone-backup` SQLite
    /// archive exercises B-tree/header/schema corruption paths: it must never
    /// panic, never publish a partial restored file, and never corrupt an
    /// empty library on failed import.
    #[test]
    fn corrupted_or_truncated_exported_archive_never_panics_or_corrupts(
        flips in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..8),
        cut in prop::option::of(any::<prop::sample::Index>()),
    ) {
        let mut bytes = sample_exported_archive().to_vec();
        for (idx, val) in flips {
            let at = idx.index(bytes.len());
            bytes[at] ^= val | 1;
        }
        if let Some(cut) = cut {
            bytes.truncate(cut.index(bytes.len()));
        }
        let dir = TempDir::new().unwrap();
        let mutated = dir.path().join("mutated.overtone-backup");
        fs::write(&mutated, &bytes).unwrap();
        let dest = dir.path().join("restored.sqlite");

        let verified = Library::verify_archive(&mutated).is_ok();
        if verified {
            // If a flip hit unused free space and SQLite integrity/schema
            // checks still pass, restoring must produce an intact database.
            Library::restore_archive_to(&mutated, &dest).expect("verified archive restores");
            check_db_integrity(&dest);
        } else {
            prop_assert!(Library::restore_archive_to(&mutated, &dest).is_err());
            prop_assert!(!dest.exists());
            let empty_path = dir.path().join("empty.sqlite");
            let empty = Library::open(&empty_path).unwrap();
            prop_assert!(empty.import_archive(&mutated).is_err());
            prop_assert!(empty.vibes().unwrap().is_empty());
            check_db_integrity(&empty_path);
        }
    }

    /// Arbitrary or bit-flipped/truncated SQLite archives never panic during
    /// `verify_archive`, `restore_archive_to`, or `import_archive`, never
    /// leave partial restored files, and never corrupt the target library.
    #[test]
    fn adversarial_archive_bytes_never_panic_or_corrupt(
        random_bytes in prop::collection::vec(any::<u8>(), 0..512),
    ) {
        let dir = TempDir::new().unwrap();
        let bad = dir.path().join("bad.overtone-backup");
        fs::write(&bad, &random_bytes).unwrap();
        let dest = dir.path().join("restored.sqlite");

        prop_assert!(Library::verify_archive(&bad).is_err());
        prop_assert!(Library::restore_archive_to(&bad, &dest).is_err());
        prop_assert!(!dest.exists());

        let empty_path = dir.path().join("empty.sqlite");
        let empty = Library::open(&empty_path).unwrap();
        prop_assert!(empty.import_archive(&bad).is_err());
        prop_assert!(empty.vibes().unwrap().is_empty());
        check_db_integrity(&empty_path);
    }

    /// Randomized sequences of vibe renames/swaps/deletions, memberships,
    /// reviews, and field overrides -> snapshot -> mutations -> selective
    /// recovery always preserve SQLite integrity, foreign keys, and exact
    /// expected state.
    #[test]
    fn selective_recovery_under_conflicting_mutations_maintains_integrity(
        swap_vibes in any::<bool>(),
        delete_second_vibe in any::<bool>(),
        delete_track_1 in any::<bool>(),
        assign_mask in prop::array::uniform4(any::<bool>()),
        override_text in "[a-zA-Z0-9 é]{1,16}",
        recover_every_available in any::<bool>(),
    ) {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("library.sqlite");
        let (lib, ids) = seed_library(&dir, "library.sqlite");

        let v1 = lib.create_vibe(&VibePath::parse("Alpha").unwrap()).unwrap();
        let v2 = lib.create_vibe(&VibePath::parse("Beta").unwrap()).unwrap();
        let v3 = lib
            .create_vibe(&VibePath::parse("Alpha/Sub").unwrap())
            .unwrap();
        for (i, &assigned) in assign_mask.iter().enumerate() {
            if assigned {
                lib.assign_vibe(&[ids[i]], v1.id).unwrap();
                lib.assign_vibe(&[ids[i]], v3.id).unwrap();
            } else {
                lib.assign_vibe(&[ids[i]], v2.id).unwrap();
            }
        }
        lib.set_review(ids[0], ReviewStatus::VerifiedOk).unwrap();
        lib.set_user_field(ids[0], MetadataField::Title, Some("Before Title"))
            .unwrap();

        let snap = lib.create_backup().unwrap();

        // Wave 2: mutate vibes, memberships, reviews, overrides, and optionally delete a track.
        if swap_vibes {
            // Swap names of v1 and v2 via a temporary name.
            lib.rename_vibe(v1.id, &VibePath::parse("TempSwap").unwrap())
                .unwrap();
            lib.rename_vibe(v2.id, &VibePath::parse("Alpha").unwrap())
                .unwrap();
            lib.rename_vibe(v1.id, &VibePath::parse("Beta").unwrap())
                .unwrap();
        }
        if delete_second_vibe {
            lib.delete_vibe(v2.id).unwrap();
        }
        for &id in &ids {
            lib.unassign_vibe(&[id], v3.id).unwrap();
        }
        lib.set_review(ids[0], ReviewStatus::ReplaceWanted).unwrap();
        lib.set_user_field(ids[0], MetadataField::Title, Some(&override_text))
            .unwrap();
        if delete_track_1 {
            lib.forget_track(ids[1]).unwrap();
        }

        let diff = lib.preview_recovery(&snap.id).unwrap();

        // Any unavailable item must be refused cleanly without mutating the DB.
        if let Some(unavail) = diff.iter().find(|c| c.unavailable.is_some()) {
            prop_assert!(
                lib.recover_organization(&snap.id, std::slice::from_ref(&unavail.id))
                    .is_err()
            );
        }

        let available: Vec<String> = if recover_every_available {
            diff.iter()
                .filter(|c| c.unavailable.is_none())
                .map(|c| c.id.clone())
                .collect()
        } else {
            // Recover only non-vibe overrides/reviews (no parent/child conflicts).
            diff.iter()
                .filter(|c| {
                    c.unavailable.is_none()
                        && matches!(c.kind, OrganizationKind::Override | OrganizationKind::Review)
                })
                .map(|c| c.id.clone())
                .collect()
        };

        if !available.is_empty() {
            let res = lib.recover_organization(&snap.id, &available);
            // If we selected every available change, recovery must succeed cleanly.
            let result = res.expect("valid recovery selection must succeed");
            prop_assert_eq!(result.applied, available.len());
            prop_assert_eq!(result.backup.reason, BackupReason::BeforeRecovery);

            // Track 0's review and title override are back to pre-mutation values.
            prop_assert_eq!(
                lib.track(ids[0]).unwrap().quality.unwrap().review,
                ReviewStatus::VerifiedOk
            );
            let overrides = lib.all_field_overrides().unwrap();
            prop_assert_eq!(
                overrides[&ids[0]][0].1.as_deref(),
                Some("Before Title")
            );
        }

        check_db_integrity(&db_path);
    }
}
