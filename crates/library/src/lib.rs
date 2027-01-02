//! Local SQLite library store for Overtone.
//!
//! Tracks, overlapping vibe groupings, quality reports, tag snapshots, and
//! sync history live here as the single source of truth shared by the
//! desktop app and CLI.

mod backups;
mod blocks;
mod collection_import;
mod companion;
mod conversions;
mod edit_times;
mod energy;
mod error;
mod health;
mod import_checks;
mod integrity;
mod key_bpm;
mod metadata;
mod migrations;
mod mirror;
mod music_maps;
mod play_history;
mod quality;
mod recovery;
mod roots;
mod serato_block_crates;
mod set_plans;
mod settings;
mod snapshots;
mod steady_clock;
mod sync_runs;
mod tracks;
mod transaction;
mod vibes;
mod waveforms;

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};

use rusqlite::{Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub use backups::{
    BackupInfo, BackupPolicy, BackupReason, BackupStatus, BackupVerification, BackupsRepo,
    BulkBackup,
};
pub use companion::{
    CompanionAudioQuality, CompanionClientRepo, CompanionDevice, CompanionHost,
    CompanionOutboxEntry, CompanionPinnedVibe, CompanionRejectedOp, CompanionServerRepo,
    CompanionSetSheets, CompanionTrack,
};
pub use error::LibraryError;
pub use health::{
    HealthAction, HealthCategory, HealthCount, HealthEvidence, HealthFinding, HealthIntegrity,
    HealthSeverity, HealthSnapshot, LibraryHealthReport,
};
pub use key_bpm::{Analyzed, Analyzer, DjKeyBpm};
pub use metadata::FieldOverrides;
pub use migrations::SCHEMA_VERSION;
pub use mirror::{MirrorConfig, MirrorLink, MirrorState};
pub use music_maps::{MapVersion, StoredMusicMap};
pub use overtone_model as model;
pub(crate) use overtone_model::now_millis;
pub use play_history::{
    HistoryChanges, HistoryDecisions, HistorySource, NewEntry, NewSession, PlayHistoryRepo,
    SetLabel, StoredEntry, StoredSession, same_session,
};
pub use recovery::{OrganizationEvent, OrganizationKind, RecoveryChange, RecoveryResult};
pub use roots::LibraryRoot;
pub use serato_block_crates::SeratoBlockCrate;
pub use snapshots::TagSnapshot;
pub use steady_clock::{SteadyTime, on_todays_clock};
pub use sync_runs::{SyncRun, SyncStatus};
pub use tracks::{ScannedTrack, StoredFileState, TracksRepo, UpsertOutcome};
pub use vibes::VibesRepo;
pub use waveforms::{AnalysisRecord, StoredWaveform};

/// File name of the library database inside the app data directory.
pub const LIBRARY_FILE_NAME: &str = "library.sqlite";

/// High-level summary of a library database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct LibrarySummary {
    pub schema_version: i64,
    pub track_count: u64,
    pub missing_count: u64,
    pub vibe_count: u64,
    /// Tracks whose automated verdict is Warning or Suspect and that the DJ
    /// hasn't reviewed yet.
    pub needs_review_count: u64,
}

/// Handle to an open Overtone SQLite library.
pub struct Library {
    conn: Connection,
    path: Option<PathBuf>,
    pending_backup: RefCell<Option<backups::PendingBackup>>,
}

impl Library {
    /// Opens the library at `path`, creating it and its parent folder if
    /// needed, and applies pending schema migrations.
    pub fn open(path: &Path) -> Result<Self, LibraryError> {
        Self::open_file(path, true)
    }

    /// Inspect or manage snapshots without first creating an automatic one
    /// that might prune the snapshot the caller needs.
    pub fn open_for_backup_work(path: &Path) -> Result<Self, LibraryError> {
        Self::open_file(path, false)
    }

    fn open_file(path: &Path, automatic: bool) -> Result<Self, LibraryError> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|source| LibraryError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let conn = Connection::open(path)?;
        let path = std::fs::canonicalize(path).map_err(|source| LibraryError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let (library, version) = Self::init(conn, Some(path))?;
        if automatic && version == SCHEMA_VERSION {
            library.run_automatic_backup();
        }
        Ok(library)
    }

    /// Opens an ephemeral in-memory library, for tests.
    pub fn open_in_memory() -> Result<Self, LibraryError> {
        Self::init(Connection::open_in_memory()?, None).map(|(library, _)| library)
    }

    fn init(mut conn: Connection, path: Option<PathBuf>) -> Result<(Self, i64), LibraryError> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // Every transaction here writes, so it takes the write lock at the
        // start, waiting its turn. One that reads first and then writes fails
        // at once with "database is locked", without waiting, if another
        // connection wrote in between.
        conn.set_transaction_behavior(TransactionBehavior::Immediate);
        let version = migrations::current_version(&conn)?;
        if let Some(db) = path.as_deref().filter(|_| version < SCHEMA_VERSION) {
            Self::migrate_with_backup(&mut conn, db)?;
        } else {
            migrations::apply(&mut conn)?;
        }
        Ok((Self::from_connection(conn, path), version))
    }

    fn from_connection(conn: Connection, path: Option<PathBuf>) -> Self {
        Self {
            conn,
            path,
            pending_backup: RefCell::default(),
        }
    }

    /// Opens an existing library read-only without migrating it or running
    /// automatic backups.
    pub fn open_read_only(path: &Path) -> Result<Self, LibraryError> {
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let path = std::fs::canonicalize(path).map_err(|source| LibraryError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(Self::from_connection(conn, Some(path)))
    }

    /// SQLite's `PRAGMA data_version` for this connection, which increments
    /// whenever another connection commits a write to the database.
    pub fn data_version(&self) -> Result<i64, LibraryError> {
        Ok(self
            .conn
            .pragma_query_value(None, "data_version", |row| row.get(0))?)
    }

    /// The schema version of the database at `path`, read without changing it:
    /// `None` if the file does not exist. A server compares it with
    /// [`SCHEMA_VERSION`] before opening, to back up a database an upgrade is
    /// about to migrate.
    pub fn schema_version_on_disk(path: &Path) -> Result<Option<i64>, LibraryError> {
        if !path.is_file() {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        Ok(Some(migrations::current_version(&conn)?))
    }

    /// Copies the database at `path` to `dest` with SQLite's online backup,
    /// without migrating it.
    pub fn backup_file(path: &Path, dest: &Path) -> Result<(), LibraryError> {
        backups::copy_database(&backups::read_only(path)?, dest)
    }

    pub fn summary(&self) -> Result<LibrarySummary, LibraryError> {
        let count = |sql: &str| -> Result<u64, LibraryError> {
            Ok(self.conn.query_row(sql, [], |row| row.get::<_, u64>(0))?)
        };
        Ok(LibrarySummary {
            schema_version: migrations::current_version(&self.conn)?,
            track_count: count("SELECT COUNT(*) FROM tracks WHERE missing_since IS NULL")?,
            missing_count: count("SELECT COUNT(*) FROM tracks WHERE missing_since IS NOT NULL")?,
            vibe_count: count("SELECT COUNT(*) FROM vibes")?,
            needs_review_count: count(
                "SELECT COUNT(*) FROM quality_reports \
                 WHERE verdict IN ('warning', 'suspect') AND review = 'unreviewed'",
            )?,
        })
    }

    /// Copies the whole database to `dest` using SQLite's online backup, for
    /// snapshots before bulk edits.
    pub fn backup_to(&self, dest: &Path) -> Result<(), LibraryError> {
        backups::copy_database(&self.conn, dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn an_older_database_is_seen_and_can_be_copied_before_it_is_migrated() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("lib.sqlite");
        assert_eq!(Library::schema_version_on_disk(&path).expect("none"), None);
        {
            let lib = Library::open(&path).expect("open");
            lib.set_setting("note", &"before").expect("setting");
        }
        assert_eq!(
            Library::schema_version_on_disk(&path).expect("version"),
            Some(SCHEMA_VERSION)
        );
        // Make it look like it came from the version before.
        Connection::open(&path)
            .expect("raw")
            .pragma_update(None, "user_version", SCHEMA_VERSION - 1)
            .expect("older");
        assert_eq!(
            Library::schema_version_on_disk(&path).expect("version"),
            Some(SCHEMA_VERSION - 1),
            "reading the version does not migrate"
        );

        let backup = dir.path().join("backup.sqlite");
        Library::backup_file(&path, &backup).expect("backup");
        assert_eq!(
            Library::schema_version_on_disk(&backup).expect("version"),
            Some(SCHEMA_VERSION - 1),
            "the copy is the old database, not migrated"
        );
        let copy = Connection::open(&backup).expect("copy");
        let note: String = copy
            .query_row("SELECT value FROM settings WHERE key = 'note'", [], |r| {
                r.get(0)
            })
            .expect("data is there");
        assert_eq!(note, "\"before\"");
    }

    #[test]
    fn opens_in_memory_library_with_empty_summary() {
        let lib = Library::open_in_memory().expect("open in-memory library");
        let summary = lib.summary().expect("read summary");
        assert_eq!(summary.schema_version, SCHEMA_VERSION);
        assert_eq!(summary.track_count, 0);
        assert_eq!(summary.vibe_count, 0);
    }

    #[test]
    fn creates_parent_folders_and_reopens() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("nested/app/library.sqlite");
        {
            let lib = Library::open(&path).expect("create");
            lib.create_vibe(&"Warmup".parse().expect("vibe"))
                .expect("create vibe");
        }
        let lib = Library::open(&path).expect("reopen");
        assert_eq!(lib.summary().expect("summary").vibe_count, 1);
    }

    #[test]
    fn backs_up_to_a_new_file() {
        let dir = TempDir::new().expect("tempdir");
        let lib = Library::open_in_memory().expect("open");
        lib.create_vibe(&"Dubs".parse().expect("vibe"))
            .expect("create vibe");
        let dest = dir.path().join("snapshot.sqlite");
        lib.backup_to(&dest).expect("backup");
        let copy = Library::open(&dest).expect("open copy");
        assert_eq!(copy.summary().expect("summary").vibe_count, 1);
    }

    #[test]
    fn read_only_data_version_changes_when_another_connection_writes() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("lib.sqlite");
        let writer = Library::open(&path).expect("open writer");
        let observer = Library::open_read_only(&path).expect("open observer");
        let before = observer.data_version().expect("version before");
        assert_eq!(
            observer.data_version().expect("unchanged"),
            before,
            "data_version stays stable without writes"
        );
        writer.set_setting("k", &"v").expect("write");
        let after = observer.data_version().expect("version after");
        assert_ne!(
            after, before,
            "data_version increments after another connection commits"
        );
    }
}
