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
];

/// Schema version this build creates and understands.
#[allow(clippy::cast_possible_wrap, reason = "a handful of migrations")]
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

pub(crate) fn current_version(conn: &Connection) -> Result<i64, LibraryError> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

pub(crate) fn apply(conn: &mut Connection) -> Result<(), LibraryError> {
    let found = current_version(conn)?;
    if found > SCHEMA_VERSION {
        return Err(LibraryError::SchemaTooNew {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    for (index, sql) in MIGRATIONS
        .iter()
        .enumerate()
        .skip(usize::try_from(found).unwrap_or(0))
    {
        let version = i64::try_from(index + 1).unwrap_or(i64::MAX);
        // The write lock comes first, then the version is read again: another
        // process may have migrated the database while this one waited.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if current_version(&tx)? >= version {
            continue;
        }
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
    }
    Ok(())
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
}
