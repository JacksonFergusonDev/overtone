//! Schema migrations tracked with SQLite's `user_version` pragma.
//!
//! Each migration is an append-only SQL file applied in its own
//! transaction. Never edit a migration that has shipped; add a new one.

use rusqlite::{Connection, TransactionBehavior};

use crate::LibraryError;

const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_initial.sql"),
    include_str!("../migrations/0002_waveforms.sql"),
    include_str!("../migrations/0003_metadata_provenance.sql"),
    include_str!("../migrations/0004_integrity_checks.sql"),
    include_str!("../migrations/0005_lookup_runs.sql"),
    include_str!("../migrations/0006_loudness.sql"),
    include_str!("../migrations/0007_conversions.sql"),
    include_str!("../migrations/0008_more_tags.sql"),
    include_str!("../migrations/0009_import_checks.sql"),
    include_str!("../migrations/0010_key_bpm.sql"),
    include_str!("../migrations/0011_analyzed_key_bpm.sql"),
    include_str!("../migrations/0012_music_maps.sql"),
    include_str!("../migrations/0013_music_summaries.sql"),
    include_str!("../migrations/0014_model_opinion.sql"),
    include_str!("../migrations/0015_grid_review.sql"),
    include_str!("../migrations/0016_grid_check.sql"),
    include_str!("../migrations/0017_companion_sync.sql"),
    include_str!("../migrations/0018_companion_revision.sql"),
    include_str!("../migrations/0019_companion_pairing.sql"),
    include_str!("../migrations/0020_companion_conflicts.sql"),
    include_str!("../migrations/0021_mirror.sql"),
    include_str!("../migrations/0022_mirror_vibe_ids.sql"),
    include_str!("../migrations/0023_review_fixes.sql"),
    include_str!("../migrations/0024_clear_edit_authors.sql"),
    include_str!("../migrations/0025_companion_music_maps.sql"),
    include_str!("../migrations/0026_collection_import.sql"),
    include_str!("../migrations/0027_companion_opus.sql"),
    include_str!("../migrations/0028_opus_vorbis_tracks.sql"),
    include_str!("../migrations/0029_play_history.sql"),
    include_str!("../migrations/0030_library_health.sql"),
    include_str!("../migrations/0031_play_history_decisions.sql"),
    include_str!("../migrations/0032_organization_history.sql"),
    include_str!("../migrations/0033_companion_outbox_track_id.sql"),
    include_str!("../migrations/0034_bit_depth_padded.sql"),
    include_str!("../migrations/0035_blocks.sql"),
    include_str!("../migrations/0036_set_plans.sql"),
    include_str!("../migrations/0037_track_energy.sql"),
    include_str!("../migrations/0038_companion_set_sheets.sql"),
    include_str!("../migrations/0039_serato_block_crates.sql"),
];

/// Schema version this build creates and understands.
#[allow(clippy::cast_possible_wrap, reason = "a handful of migrations")]
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

pub(crate) fn current_version(conn: &Connection) -> Result<i64, LibraryError> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

pub(crate) fn apply(conn: &mut Connection) -> Result<(), LibraryError> {
    apply_up_to(conn, MIGRATIONS.len())
}

pub(crate) fn apply_up_to(conn: &mut Connection, count: usize) -> Result<(), LibraryError> {
    let found = current_version(conn)?;
    if found > SCHEMA_VERSION {
        return Err(LibraryError::SchemaTooNew {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    let start = usize::try_from(found).unwrap_or(0);
    if start >= count {
        return Ok(());
    }
    // Follow SQLite's documented ALTER TABLE rebuild procedure: disable
    // foreign_keys outside the transaction so parent-table rebuilds do not
    // cascade-delete child rows, check foreign-key integrity inside each
    // transaction, and restore the original setting afterward.
    let fk_was_on: bool = conn.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
    if fk_was_on {
        conn.pragma_update(None, "foreign_keys", "OFF")?;
    }
    let result = (|| -> Result<(), LibraryError> {
        for (index, sql) in MIGRATIONS.iter().enumerate().take(count).skip(start) {
            let version = i64::try_from(index + 1).unwrap_or(i64::MAX);
            // The write lock comes first, then the version is read again: another
            // process may have migrated the database while this one waited.
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if current_version(&tx)? >= version {
                continue;
            }
            tx.execute_batch(sql)?;
            if fk_was_on {
                let mut stmt = tx.prepare("PRAGMA foreign_key_check")?;
                let mut rows = stmt.query([])?;
                if let Some(row) = rows.next()? {
                    let table: String = row.get(0)?;
                    return Err(LibraryError::Corrupt {
                        column: "foreign_key_check",
                        value: table,
                    });
                }
            }
            tx.pragma_update(None, "user_version", version)?;
            tx.commit()?;
        }
        Ok(())
    })();
    if fk_was_on {
        let _ = conn.pragma_update(None, "foreign_keys", "ON");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_all_migrations_once() {
        let mut conn = Connection::open_in_memory().expect("open");
        apply(&mut conn).expect("first apply");
        assert_eq!(current_version(&conn).expect("version"), SCHEMA_VERSION);
        apply(&mut conn).expect("second apply is a no-op");
        assert_eq!(current_version(&conn).expect("version"), SCHEMA_VERSION);
    }

    #[test]
    fn several_processes_can_open_an_old_database_at_once() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        for round in 0..10 {
            let path = dir.path().join(format!("{round}.sqlite"));
            let open = || {
                let conn = Connection::open(&path).expect("open");
                conn.busy_timeout(std::time::Duration::from_secs(5))
                    .expect("timeout");
                conn
            };
            open()
                .pragma_update(None, "journal_mode", "WAL")
                .expect("wal");
            let start = std::sync::Barrier::new(4);
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        let mut conn = open();
                        start.wait();
                        apply(&mut conn).expect("migrate");
                        assert_eq!(current_version(&conn).expect("version"), SCHEMA_VERSION);
                    });
                }
            });
        }
    }

    #[test]
    fn a_library_in_use_before_migration_20_keeps_its_review_times_and_ids() {
        let mut conn = Connection::open_in_memory().expect("open");
        apply_up_to(&mut conn, 18).expect("old schema");
        conn.execute_batch(
            "INSERT INTO tracks (id, path, file_size, modified_at, added_at, updated_at) VALUES
                 (3, '/m/a.flac', 1, 1, 1, 1), (7, '/m/b.flac', 1, 1, 1, 1);
             INSERT INTO vibes (id, path, slug, created_at) VALUES (5, 'Dubs', 'dubs', 1);
             INSERT INTO track_vibes (track_id, vibe_id, added_at) VALUES (3, 5, 111);
             INSERT INTO track_field_overrides (track_id, field, value, source, set_at)
                 VALUES (3, 'title', 'Mine', 'user', 222);
             INSERT INTO quality_reports
                 (track_id, verdict, analyzer_version, analyzed_at, review, reviewed_at) VALUES
                 (3, 'warning', 1, 1, 'verified_ok', 333),
                 (7, 'warning', 1, 1, 'unreviewed', NULL);",
        )
        .expect("a library in use");
        apply(&mut conn).expect("migrate");

        let one = |sql: &str| -> Option<i64> {
            conn.query_row(sql, [], |row| row.get(0)).expect("query")
        };
        assert_eq!(
            one("SELECT review_changed_at FROM quality_reports WHERE track_id = 3"),
            Some(333)
        );
        assert_eq!(
            one("SELECT review_changed_at FROM quality_reports WHERE track_id = 7"),
            None
        );
        assert_eq!(one("SELECT added_at FROM track_vibes"), Some(111));
        assert_eq!(one("SELECT set_at FROM track_field_overrides"), Some(222));
        assert_eq!(one("SELECT high FROM track_id_high_water"), Some(7));
        assert_eq!(one("SELECT high FROM vibe_id_high_water"), Some(5));
        // Nothing was removed, so there is nothing to remember.
        assert_eq!(one("SELECT COUNT(*) FROM track_vibe_tombstones"), Some(0));
        assert_eq!(
            one("SELECT COUNT(*) FROM field_override_tombstones"),
            Some(0)
        );
    }

    #[test]
    fn a_mirror_set_up_before_migration_22_keeps_its_choices_and_knows_no_vibe_ids() {
        let mut conn = Connection::open_in_memory().expect("open");
        apply_up_to(&mut conn, 21).expect("old schema");
        conn.execute_batch(
            "INSERT INTO companion_hosts (host_id, name, base_url, token, created_at)
                 VALUES ('pi', 'Pi', 'http://pi', 't', 1);
             INSERT INTO mirror_hosts (host_id, root, all_tracks, vibe_slugs)
                 VALUES ('pi', '/Mirror', 0, '[\"dubs\"]');",
        )
        .expect("a mirror in use");
        apply(&mut conn).expect("migrate");
        let (slugs, ids): (String, String) = conn
            .query_row(
                "SELECT vibe_slugs, vibe_ids FROM mirror_hosts WHERE host_id = 'pi'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("query");
        assert_eq!((slugs.as_str(), ids.as_str()), ("[\"dubs\"]", "{}"));
    }

    #[test]
    fn a_library_from_before_migration_23_keeps_its_reader_version_mapping_and_queue() {
        let mut conn = Connection::open_in_memory().expect("open");
        apply_up_to(&mut conn, 22).expect("old schema");
        conn.execute_batch(
            "INSERT INTO settings (key, value) VALUES ('scan.reader_version', '3');
             INSERT INTO tracks (id, path, file_size, modified_at, added_at, updated_at)
                 VALUES (1, '/m/a.flac', 1, 1, 1, 1);
             INSERT INTO vibes (id, path, slug, created_at) VALUES (5, 'Dubs', 'dubs', 1);
             INSERT INTO companion_hosts (host_id, name, base_url, token, created_at)
                 VALUES ('mac', 'Mac', 'http://mac', 't', 1);
             INSERT INTO companion_vibes (vibe_id, host_id, remote_vibe_id) VALUES (5, 'mac', 9);
             INSERT INTO companion_outbox (op_id, host_id, kind, payload, created_at)
                 VALUES ('op', 'mac', 'vibe_create', '{}', 7);",
        )
        .expect("a library in use");
        apply(&mut conn).expect("migrate");
        let one = |sql: &str| -> i64 { conn.query_row(sql, [], |row| row.get(0)).expect("query") };
        assert_eq!(one("SELECT reader_version FROM tracks"), 3);
        assert_eq!(
            one("SELECT remote_vibe_id FROM companion_vibes WHERE vibe_id = 5 AND host_id = 'mac'"),
            9
        );
        assert_eq!(
            one("SELECT COUNT(*) FROM companion_outbox WHERE created_at = 7 AND boot_id IS NULL"),
            1
        );
    }

    #[test]
    fn a_library_from_before_migration_29_keeps_its_tracks_and_starts_with_no_history() {
        let mut conn = Connection::open_in_memory().expect("open");
        apply_up_to(&mut conn, 28).expect("old schema");
        conn.execute_batch(
            "INSERT INTO tracks (id, path, file_size, modified_at, added_at, updated_at)
                 VALUES (1, '/m/a.flac', 1, 1, 1, 1);
             INSERT INTO vibes (id, path, slug, created_at) VALUES (5, 'Dubs', 'dubs', 1);
             INSERT INTO track_vibes (track_id, vibe_id, added_at) VALUES (1, 5, 111);",
        )
        .expect("a library in use");
        apply(&mut conn).expect("migrate");
        let one = |sql: &str| -> i64 { conn.query_row(sql, [], |row| row.get(0)).expect("query") };
        assert_eq!(one("SELECT added_at FROM track_vibes"), 111);
        assert_eq!(one("SELECT COUNT(*) FROM play_history_entries"), 0);
        assert_eq!(one("SELECT COUNT(*) FROM play_history_sources"), 0);
    }

    #[test]
    fn refuses_newer_schema() {
        let mut conn = Connection::open_in_memory().expect("open");
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .expect("set version");
        assert!(matches!(
            apply(&mut conn),
            Err(LibraryError::SchemaTooNew { .. })
        ));
    }

    #[test]
    fn schema_passes_integrity_and_foreign_key_checks() {
        let mut conn = Connection::open_in_memory().expect("open");
        apply(&mut conn).expect("apply");
        let integrity: String = conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .expect("integrity");
        assert_eq!(integrity, "ok");
        let fk_violations: i64 = conn
            .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })
            .expect("fk check");
        assert_eq!(fk_violations, 0);
    }

    #[test]
    fn companion_opus_migration_preserves_child_rows_and_accepts_opus_quality() {
        let mut conn = Connection::open_in_memory().expect("open");
        conn.pragma_update(None, "foreign_keys", "ON")
            .expect("fk on");
        apply_up_to(&mut conn, 26).expect("v26 schema");
        conn.execute_batch(
            "INSERT INTO tracks (id, path, file_size, modified_at, added_at, updated_at)
                 VALUES (1, '/m/a.flac', 100, 1, 1, 1);
             INSERT INTO companion_hosts (host_id, name, base_url, token, audio_quality, created_at, catalog_epoch, last_rev)
                 VALUES ('mac', 'Mac', 'http://mac', 't', 'aac256', 1, 'ep-1', 7);
             INSERT INTO companion_tracks (track_id, host_id, remote_track_id, cache_quality, remote_waveform_at, remote_music_map_at)
                 VALUES (1, 'mac', 42, 'aac256', 10, 20);
             INSERT INTO companion_pinned_vibes (host_id, vibe_slug, pinned_at)
                 VALUES ('mac', 'dubs', 5);",
        )
        .expect("seed v26");

        apply(&mut conn).expect("migrate");

        let fk_still_on: bool = conn
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .expect("fk pragma");
        assert!(fk_still_on);

        let one = |sql: &str| -> i64 { conn.query_row(sql, [], |row| row.get(0)).expect("query") };
        assert_eq!(
            one(
                "SELECT COUNT(*) FROM companion_hosts WHERE catalog_epoch = 'ep-1' AND last_rev = 0"
            ),
            1
        );
        assert_eq!(
            one(
                "SELECT COUNT(*) FROM companion_tracks WHERE remote_track_id = 42 AND remote_waveform_at = 10 AND remote_music_map_at = 20"
            ),
            1
        );
        assert_eq!(
            one("SELECT COUNT(*) FROM companion_pinned_vibes WHERE vibe_slug = 'dubs'"),
            1
        );

        conn.execute(
            "UPDATE companion_hosts SET audio_quality = 'opus160' WHERE host_id = 'mac'",
            [],
        )
        .expect("opus160 host quality");
        conn.execute(
            "UPDATE companion_tracks SET cache_quality = 'opus128' WHERE track_id = 1",
            [],
        )
        .expect("opus128 track cache quality");
    }

    #[test]
    fn tracks_accept_opus_and_vorbis_and_keep_everything_attached_to_them() {
        let mut conn = Connection::open_in_memory().expect("open");
        conn.pragma_update(None, "foreign_keys", "ON")
            .expect("fk on");
        apply_up_to(&mut conn, 27).expect("v27 schema");
        conn.execute_batch(
            "INSERT INTO tracks (id, path, file_size, modified_at, audio_hash, format, title,
                                 added_at, updated_at, isrc, embedded_key, reader_version)
                 VALUES (7, '/m/a.flac', 100, 2, 'hash', 'flac', 'A', 3, 4, 'ISRC', '8A', 5);
             INSERT INTO track_field_overrides (track_id, field, value, source, set_at)
                 VALUES (7, 'title', 'Mine', 'user', 1);",
        )
        .expect("seed v27");
        // Everything attached to the table, by name and with its text.
        let attached = |conn: &Connection| -> Vec<(String, String)> {
            conn.prepare(
                "SELECT name, sql FROM sqlite_master
                 WHERE tbl_name = 'tracks' AND type != 'table' AND sql IS NOT NULL ORDER BY name",
            )
            .and_then(|mut stmt| {
                stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect()
            })
            .expect("schema")
        };
        let columns = |conn: &Connection| -> Vec<String> {
            conn.prepare("SELECT name FROM pragma_table_info('tracks')")
                .and_then(|mut stmt| stmt.query_map([], |row| row.get(0))?.collect())
                .expect("columns")
        };
        let one = |conn: &Connection, sql: &str| -> i64 {
            conn.query_row(sql, [], |row| row.get(0)).expect("query")
        };
        let before = (attached(&conn), columns(&conn));
        let rev = one(&conn, "SELECT rev FROM companion_revision");

        apply_up_to(&mut conn, 28).expect("migrate to v28");

        assert_eq!((attached(&conn), columns(&conn)), before);
        assert_eq!(one(&conn, "SELECT rev FROM companion_revision"), rev);
        assert_eq!(
            one(
                &conn,
                "SELECT COUNT(*) FROM tracks WHERE id = 7 AND path = '/m/a.flac'
                 AND file_size = 100 AND modified_at = 2 AND audio_hash = 'hash'
                 AND format = 'flac' AND title = 'A' AND added_at = 3 AND updated_at = 4
                 AND isrc = 'ISRC' AND embedded_key = '8A' AND reader_version = 5"
            ),
            1
        );
        assert_eq!(one(&conn, "SELECT COUNT(*) FROM track_field_overrides"), 1);
        conn.execute_batch(
            "INSERT INTO tracks (path, file_size, modified_at, format, added_at, updated_at)
                 VALUES ('/m/b.opus', 1, 1, 'opus', 1, 1), ('/m/c.ogg', 1, 1, 'vorbis', 1, 1);
             DELETE FROM tracks WHERE id = 7;",
        )
        .expect("new formats");
        assert_eq!(
            one(&conn, "SELECT COUNT(*) FROM track_field_overrides"),
            0,
            "deleting a track still deletes what belongs to it"
        );
    }

    #[test]
    fn migration_33_backfills_companion_outbox_remote_track_id() {
        let mut conn = Connection::open_in_memory().expect("open");
        apply_up_to(&mut conn, 32).expect("v32 schema");
        conn.execute_batch(
            "INSERT INTO companion_hosts (host_id, name, base_url, token, created_at)
                 VALUES ('mac', 'Mac', 'http://mac', 't', 1);
             INSERT INTO companion_outbox (op_id, host_id, kind, payload, created_at) VALUES
                 ('op-global', 'mac', 'vibe_create', '{\"kind\":\"vibe_create\",\"path\":\"Dubs\"}', 10),
                 ('op-track-1', 'mac', 'set_review', '{\"kind\":\"set_review\",\"remote_track_id\":42,\"review\":\"verified_ok\"}', 11),
                 ('op-track-2', 'mac', 'vibe_assign', '{\"kind\":\"vibe_assign\",\"remote_track_id\":99,\"vibe_slug\":\"dubs\"}', 12),
                 ('op-track-dup', 'mac', 'clear_field_override', '{\"kind\":\"clear_field_override\",\"remote_track_id\":42,\"field\":\"title\"}', 13),
                 ('op-bad-json', 'mac', 'set_review', '{not-json', 14),
                 ('op-str-id', 'mac', 'set_review', '{\"kind\":\"set_review\",\"remote_track_id\":\"42\"}', 15);",
        )
        .expect("seed v32 outbox");

        apply(&mut conn).expect("migrate");

        let lookup = |op_id: &str| -> Option<i64> {
            conn.query_row(
                "SELECT remote_track_id FROM companion_outbox WHERE op_id = ?1",
                [op_id],
                |row| row.get(0),
            )
            .expect("query")
        };
        assert_eq!(lookup("op-global"), None);
        assert_eq!(lookup("op-track-1"), Some(42));
        assert_eq!(lookup("op-track-2"), Some(99));
        assert_eq!(lookup("op-track-dup"), Some(42));
        assert_eq!(lookup("op-bad-json"), None);
        assert_eq!(lookup("op-str-id"), None);
    }

    #[test]
    fn migration_34_backfills_bit_depth_padded_from_reason() {
        let mut conn = Connection::open_in_memory().expect("open");
        apply_up_to(&mut conn, 33).expect("v33 schema");
        conn.execute_batch(
            "INSERT INTO tracks (id, path, file_size, modified_at, added_at, updated_at) VALUES
                 (1, '/m/full.flac', 100, 1, 1, 1),
                 (2, '/m/partly.flac', 100, 1, 1, 1),
                 (3, '/m/clean.flac', 100, 1, 1, 1),
                 (4, '/m/none.flac', 100, 1, 1, 1);
             INSERT INTO quality_reports (track_id, verdict, reason, analyzer_version, analyzed_at) VALUES
                 (1, 'pass', 'Full-band spectrum. The audio is 16-bit, padded with zeros to 24 bits: it sounds the same as the 16-bit original, but it isn''t a 24-bit master', 8, 10),
                 (2, 'pass', 'Full-band spectrum. About 40% of the audio is 16-bit padded with zeros to 24 bits, in whole passages: often an edit that splices in a 16-bit source', 8, 10),
                 (3, 'pass', 'Full-band spectrum', 8, 10),
                 (4, 'unchecked', NULL, 8, 10);",
        )
        .expect("seed v33 reports");

        apply(&mut conn).expect("migrate");

        let padded = |id: i64| -> bool {
            conn.query_row(
                "SELECT bit_depth_padded FROM quality_reports WHERE track_id = ?1",
                [id],
                |row| row.get(0),
            )
            .expect("query")
        };
        assert!(padded(1));
        assert!(padded(2));
        assert!(!padded(3));
        assert!(!padded(4));

        let history_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM organization_history", [], |row| {
                row.get(0)
            })
            .expect("history count");
        assert_eq!(history_count, 0);
    }
}
