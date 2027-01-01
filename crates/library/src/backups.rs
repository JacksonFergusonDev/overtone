//! Managed SQLite snapshots and portable, self-contained library archives.

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use overtone_fs::{Digest, ProtectedRoots};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;
use ts_rs::TS;
use uuid::Uuid;

use crate::{Library, LibraryError, SCHEMA_VERSION, migrations, now_millis};

const POLICY_KEY: &str = "library.backup_policy";
const COMPANION_HOST_ID_KEY: &str = "companion_host_id";
const DAILY_INTERVAL_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BackupPolicy {
    pub max_snapshots: u32,
    #[ts(type = "number")]
    pub max_bytes: u64,
}

impl Default for BackupPolicy {
    fn default() -> Self {
        Self {
            max_snapshots: 20,
            max_bytes: 2 * 1024 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BackupReason {
    Automatic,
    Manual,
    BeforeMigration,
    BeforeBulkEdit,
    BeforeRecovery,
}

impl BackupReason {
    fn name(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::Manual => "manual",
            Self::BeforeMigration => "migration",
            Self::BeforeBulkEdit => "bulk-edit",
            Self::BeforeRecovery => "recovery",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        [
            Self::Automatic,
            Self::Manual,
            Self::BeforeMigration,
            Self::BeforeBulkEdit,
            Self::BeforeRecovery,
        ]
        .into_iter()
        .find(|reason| reason.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct BackupInfo {
    pub id: String,
    #[ts(type = "number")]
    pub created_at: i64,
    pub reason: BackupReason,
    #[ts(type = "number")]
    pub bytes: u64,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct BackupStatus {
    pub directory: String,
    pub policy: BackupPolicy,
    pub snapshots: Vec<BackupInfo>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct BackupVerification {
    #[ts(type = "number")]
    pub schema_version: i64,
}

fn backup_error(message: impl Into<String>) -> LibraryError {
    LibraryError::Backup(message.into())
}

fn io_at(path: &Path, source: io::Error) -> LibraryError {
    LibraryError::Io {
        path: path.to_path_buf(),
        source,
    }
}

pub(super) fn read_only(path: &Path) -> Result<Connection, LibraryError> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.pragma_update(None, "trusted_schema", "OFF")?;
    Ok(conn)
}

fn check_integrity(conn: &Connection) -> Result<(), LibraryError> {
    let status: String = conn.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if status != "ok" {
        return Err(backup_error(format!(
            "SQLite integrity check failed: {status}"
        )));
    }
    let mut check = conn.prepare("PRAGMA foreign_key_check")?;
    if let Some(row) = check.query([])?.next()? {
        let table: String = row.get(0)?;
        return Err(backup_error(format!("Broken library reference in {table}")));
    }
    Ok(())
}

fn check_version(conn: &Connection) -> Result<i64, LibraryError> {
    let version = migrations::current_version(conn)?;
    if version > SCHEMA_VERSION {
        return Err(LibraryError::SchemaTooNew {
            found: version,
            supported: SCHEMA_VERSION,
        });
    }
    if version < 1 {
        return Err(backup_error("This file is not an Overtone library"));
    }
    Ok(version)
}

pub(super) fn copy_database(source: &Connection, dest: &Path) -> Result<(), LibraryError> {
    let mut target = Connection::open(dest)?;
    // One backup step sees a single committed snapshot. Bound the wait if a
    // database stays busy and normalize the copy to a single portable file.
    target.busy_timeout(Duration::from_secs(5))?;
    target.pragma_update(None, "trusted_schema", "OFF")?;
    {
        let backup = rusqlite::backup::Backup::new(source, &mut target)?;
        match backup.step(-1)? {
            rusqlite::backup::StepResult::Done => {}
            _ => return Err(backup_error("The library is busy. Try the backup again.")),
        }
    }
    target.pragma_update(None, "journal_mode", "DELETE")?;
    check_integrity(&target)?;
    target.close().map_err(|(_, error)| error)?;
    Ok(())
}

/// Publish only a complete copy, and never replace a file selected by the user.
fn publish(temp: NamedTempFile, dest: &Path) -> Result<(), LibraryError> {
    temp.as_file()
        .sync_all()
        .map_err(|error| io_at(dest, error))?;
    temp.persist_noclobber(dest)
        .map_err(|error| io_at(dest, error.error))?;
    sync_parent(dest)
}

fn sync_parent(dest: &Path) -> Result<(), LibraryError> {
    #[cfg(not(unix))]
    let _ = dest;
    #[cfg(unix)]
    if let Some(parent) = dest.parent() {
        File::open(parent)
            .and_then(|file| file.sync_all())
            .map_err(|error| io_at(parent, error))?;
    }
    Ok(())
}

fn new_temp(dir: &Path) -> Result<NamedTempFile, LibraryError> {
    NamedTempFile::new_in(dir).map_err(|error| io_at(dir, error))
}

fn parse_id(id: &str) -> Option<(i64, BackupReason)> {
    let (time, rest) = id.split_once('-')?;
    let (uuid, reason) = rest.split_once('-')?;
    let parsed = Uuid::parse_str(uuid).ok()?;
    if uuid != parsed.simple().to_string() || time.len() != 13 {
        return None;
    }
    let millis: i64 = time.parse().ok()?;
    if format!("{millis:013}") != time {
        return None;
    }
    Some((millis, BackupReason::parse(reason)?))
}

pub(super) struct BackupStore {
    pub(super) dir: PathBuf,
    _lock: File,
}

impl BackupStore {
    pub(super) fn directory(db: &Path) -> PathBuf {
        let mut name = db.file_name().unwrap_or_default().to_os_string();
        name.push(".backups");
        db.with_file_name(name)
    }

    fn lock(db: &Path) -> Result<Self, LibraryError> {
        // All callers acquire the lock before touching snapshots.
        let (dir, lock_path, file) = Self::open_lockfile(db)?;
        file.lock().map_err(|error| io_at(&lock_path, error))?;
        Ok(Self { dir, _lock: file })
    }

    fn try_lock(db: &Path) -> Result<Option<Self>, LibraryError> {
        let (dir, lock_path, file) = Self::open_lockfile(db)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { dir, _lock: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(io_at(&lock_path, error)),
        }
    }

    fn open_lockfile(db: &Path) -> Result<(PathBuf, PathBuf, File), LibraryError> {
        let dir = Self::directory(db);
        fs::create_dir_all(&dir).map_err(|error| io_at(&dir, error))?;
        if !fs::symlink_metadata(&dir)
            .map_err(|error| io_at(&dir, error))?
            .is_dir()
        {
            return Err(backup_error("The backup folder must be a real directory"));
        }
        let lock_path = dir.join(".lock");
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)
            .map_err(|error| io_at(&lock_path, error))?;
        Ok((dir, lock_path, file))
    }

    fn list(&self) -> Result<Vec<BackupInfo>, LibraryError> {
        let mut snapshots = Vec::new();
        for entry in fs::read_dir(&self.dir).map_err(|error| io_at(&self.dir, error))? {
            let entry = entry.map_err(|error| io_at(&self.dir, error))?;
            if !entry
                .file_type()
                .map_err(|error| io_at(&entry.path(), error))?
                .is_file()
            {
                continue;
            }
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".sqlite")) else {
                continue;
            };
            if let Some((created_at, reason)) = parse_id(id) {
                let bytes = entry
                    .metadata()
                    .map_err(|error| io_at(&entry.path(), error))?
                    .len();
                snapshots.push(BackupInfo {
                    id: id.to_owned(),
                    created_at,
                    reason,
                    bytes,
                });
            }
        }
        snapshots.sort_unstable_by(|a, b| b.id.cmp(&a.id));
        Ok(snapshots)
    }

    pub(super) fn snapshot_path(&self, id: &str) -> Result<PathBuf, LibraryError> {
        if parse_id(id).is_none() {
            return Err(backup_error("Invalid snapshot ID"));
        }
        let path = self.dir.join(format!("{id}.sqlite"));
        if !fs::symlink_metadata(&path)
            .map_err(|error| io_at(&path, error))?
            .is_file()
        {
            return Err(backup_error("The snapshot must be a regular file"));
        }
        Ok(path)
    }

    fn save(
        &self,
        source: &Connection,
        reason: BackupReason,
        at: i64,
    ) -> Result<BackupInfo, LibraryError> {
        let temp = new_temp(&self.dir)?;
        copy_database(source, temp.path())?;
        let bytes = temp
            .as_file()
            .metadata()
            .map_err(|error| io_at(temp.path(), error))?
            .len();
        if reason == BackupReason::BeforeMigration
            && let Some(existing) = self.identical_migration_copy(temp.path(), bytes)?
        {
            return Ok(existing);
        }
        let id = format!("{at:013}-{}-{}", Uuid::new_v4().simple(), reason.name());
        publish(temp, &self.dir.join(format!("{id}.sqlite")))?;
        Ok(BackupInfo {
            created_at: at,
            id,
            reason,
            bytes,
        })
    }

    fn identical_migration_copy(
        &self,
        candidate: &Path,
        bytes: u64,
    ) -> Result<Option<BackupInfo>, LibraryError> {
        // A failed upgrade can be retried indefinitely. Reuse its copy
        // only when the entire normalized SQLite file is identical.
        let mut candidates = self
            .list()?
            .into_iter()
            .filter(|snapshot| {
                snapshot.reason == BackupReason::BeforeMigration && snapshot.bytes == bytes
            })
            .peekable();
        if candidates.peek().is_none() {
            return Ok(None);
        }
        let Some(digest) = Digest::of_file(candidate)? else {
            return Ok(None);
        };
        for snapshot in candidates {
            let path = self.snapshot_path(&snapshot.id)?;
            if let Ok(Some(previous)) = Digest::of_file(&path)
                && previous == digest
            {
                return Ok(Some(snapshot));
            }
        }
        Ok(None)
    }

    fn prune(&self, policy: BackupPolicy, keep: Option<&str>) -> Result<(), LibraryError> {
        let snapshots = self.list()?;
        let Some(newest) = keep
            .and_then(|id| snapshots.iter().find(|snapshot| snapshot.id == id))
            .or_else(|| snapshots.first())
        else {
            return Ok(());
        };
        let mut count = 1;
        let mut bytes = newest.bytes;
        for snapshot in &snapshots {
            if snapshot.id == newest.id {
                continue;
            }
            if count < policy.max_snapshots
                && bytes.saturating_add(snapshot.bytes) <= policy.max_bytes
            {
                count += 1;
                bytes += snapshot.bytes;
            } else {
                // Once a newer snapshot exceeds a limit, prune the older suffix.
                count = policy.max_snapshots;
                let path = self.snapshot_path(&snapshot.id)?;
                fs::remove_file(&path).map_err(|error| io_at(&path, error))?;
            }
        }
        Ok(())
    }
}

/// A pre-edit copy held until the outer database transaction finishes.
pub(super) struct PendingBackup {
    store: BackupStore,
    info: BackupInfo,
    policy: BackupPolicy,
    committed: bool,
}

/// Location of the pre-edit snapshot of a bulk operation.
pub struct BulkBackup {
    pub path: PathBuf,
    pub(super) info: BackupInfo,
    started: bool,
}

impl PendingBackup {
    fn path(&self) -> PathBuf {
        self.store.dir.join(format!("{}.sqlite", self.info.id))
    }

    fn keep(mut self) {
        self.committed = true;
        if let Err(error) = self.store.prune(self.policy, Some(&self.info.id)) {
            log::warn!("Couldn't prune library snapshots: {error}");
        }
    }
}

impl Drop for PendingBackup {
    fn drop(&mut self) {
        if !self.committed
            && let Err(error) = fs::remove_file(self.path())
        {
            log::warn!("Couldn't discard the snapshot from an unfinished edit: {error}");
        }
    }
}

/// Borrowed repository view for managed SQLite snapshots and portable archives.
#[derive(Clone, Copy)]
pub struct BackupsRepo<'a> {
    library: &'a Library,
}

impl<'a> BackupsRepo<'a> {
    pub(crate) fn new(library: &'a Library) -> Self {
        Self { library }
    }

    pub fn backup_policy(&self) -> Result<BackupPolicy, LibraryError> {
        read_policy(&self.library.conn)
    }

    pub fn update_backup_policy(&self, policy: BackupPolicy) -> Result<BackupStatus, LibraryError> {
        if policy.max_snapshots == 0 || policy.max_bytes == 0 {
            return Err(backup_error(
                "Keep at least one snapshot and use a positive storage limit",
            ));
        }
        let tx = self.library.write_tx()?;
        let store = self.library.backup_store()?;
        self.library.set_setting(POLICY_KEY, &policy)?;
        tx.commit()?;
        store.prune(policy, None)?;
        status(&store, policy)
    }

    pub fn backup_status(&self) -> Result<BackupStatus, LibraryError> {
        let store = self.library.backup_store()?;
        status(&store, self.backup_policy()?)
    }

    pub fn create_backup(&self) -> Result<BackupInfo, LibraryError> {
        if !self.library.conn.is_autocommit() {
            return Err(backup_error(
                "Finish the library edit before creating a snapshot",
            ));
        }
        let backup = self.library.stage_backup(BackupReason::Manual)?;
        let info = backup.info.clone();
        backup.keep();
        Ok(info)
    }

    /// Requires the pending write transaction. Nested changes share its
    /// pre-edit snapshot, and only the outer commit consumes retention.
    pub fn backup_before_bulk_edit(&self) -> Result<Option<BulkBackup>, LibraryError> {
        self.library
            .path
            .as_ref()
            .map(|_| {
                self.library
                    .backup_for_transaction(BackupReason::BeforeBulkEdit)
            })
            .transpose()
    }

    pub fn discard_unchanged_bulk_backup(&self, backup: &BulkBackup) {
        let mut pending = self.library.pending_backup.borrow_mut();
        if backup.started
            && pending
                .as_ref()
                .is_some_and(|copy| copy.info.id == backup.info.id)
        {
            pending.take();
        }
    }

    pub fn backup_directory(&self) -> Option<PathBuf> {
        self.library.path.as_deref().map(BackupStore::directory)
    }

    pub fn backup_path(&self, id: &str) -> Result<PathBuf, LibraryError> {
        self.library.backup_store()?.snapshot_path(id)
    }

    pub fn verify_backup(&self, id: &str) -> Result<BackupVerification, LibraryError> {
        let store = self.library.backup_store()?;
        Self::verify_archive(&store.snapshot_path(id)?)
    }

    /// Verify a normal restore by copying and migrating a scratch database.
    pub fn verify_archive(path: &Path) -> Result<BackupVerification, LibraryError> {
        let dir = tempfile::tempdir().map_err(|error| io_at(&std::env::temp_dir(), error))?;
        let scratch = dir.path().join("library.sqlite");
        let schema_version = prepare_archive(path, &scratch)?;
        Ok(BackupVerification { schema_version })
    }

    pub fn export_archive(&self, destination: &Path) -> Result<BackupVerification, LibraryError> {
        self.export_archive_guarded(ProtectedRoots::global(), destination)
    }

    pub fn export_archive_guarded(
        &self,
        roots: &ProtectedRoots,
        destination: &Path,
    ) -> Result<BackupVerification, LibraryError> {
        roots.check(destination)?;
        export_archive_from(&self.library.conn, destination)
    }

    pub fn export_backup(
        &self,
        id: &str,
        destination: &Path,
    ) -> Result<BackupVerification, LibraryError> {
        self.export_backup_guarded(ProtectedRoots::global(), id, destination)
    }

    pub fn export_backup_guarded(
        &self,
        roots: &ProtectedRoots,
        id: &str,
        destination: &Path,
    ) -> Result<BackupVerification, LibraryError> {
        roots.check(destination)?;
        let store = self.library.backup_store()?;
        let source = read_only(&store.snapshot_path(id)?)?;
        export_archive_from(&source, destination)
    }

    /// Restores an archive as a new file. The validated, migrated copy is
    /// published only after it is ready, and never over an existing path.
    pub fn restore_archive_to(
        from: &Path,
        destination: &Path,
    ) -> Result<BackupVerification, LibraryError> {
        Self::restore_archive_to_guarded(ProtectedRoots::global(), from, destination)
    }

    pub fn restore_archive_to_guarded(
        roots: &ProtectedRoots,
        from: &Path,
        destination: &Path,
    ) -> Result<BackupVerification, LibraryError> {
        roots.check(destination)?;
        let dest = std::path::absolute(destination).map_err(|error| io_at(destination, error))?;
        let parent = dest
            .parent()
            .ok_or_else(|| backup_error("Choose a file for the restored library"))?;
        fs::create_dir_all(parent).map_err(|error| io_at(parent, error))?;
        if dest.try_exists().map_err(|error| io_at(&dest, error))? {
            return Err(backup_error("The destination library already exists"));
        }
        // Stale WAL sidecars must not be mistaken for part of the restored file.
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut sidecar = dest.as_os_str().to_owned();
            sidecar.push(suffix);
            let sidecar = PathBuf::from(sidecar);
            match fs::symlink_metadata(&sidecar) {
                Ok(_) => {
                    return Err(backup_error(
                        "The destination still has SQLite sidecar files",
                    ));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(io_at(&sidecar, error)),
            }
        }
        let temp = new_temp(parent)?;
        let schema_version = prepare_archive(from, temp.path())?;
        prepare_restored_catalog(temp.path())?;
        publish(temp, &dest)?;
        Ok(BackupVerification { schema_version })
    }

    /// Imports a complete archive into a new, empty library. Copy data into
    /// the existing database under one writer lock, so open desktop connections
    /// see the new library as one commit and never see a replaced SQLite file.
    pub fn import_archive(&self, from: &Path) -> Result<BackupVerification, LibraryError> {
        self.import_archive_guarded(ProtectedRoots::global(), from)
    }

    pub fn import_archive_guarded(
        &self,
        roots: &ProtectedRoots,
        from: &Path,
    ) -> Result<BackupVerification, LibraryError> {
        use rusqlite::config::DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER;

        let db = self.library.disk_path()?;
        roots.check(db)?;
        let dir = tempfile::tempdir().map_err(|error| io_at(&std::env::temp_dir(), error))?;
        let scratch = dir.path().join("archive.sqlite");
        let schema_version = prepare_archive(from, &scratch)?;
        prepare_restored_catalog(&scratch)?;
        let scratch_path = scratch
            .to_str()
            .ok_or_else(|| backup_error("Cannot read the temporary archive path"))?;
        // Use a private connection because only this import should suppress triggers.
        let conn = Connection::open(db)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.set_db_config(SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
        conn.execute("ATTACH DATABASE ?1 AS archive", [scratch_path])?;
        let library = Library::from_connection(conn, Some(db.to_path_buf()));
        library.transaction(|library| -> Result<(), LibraryError> {
            let tables = schema_objects(&library.conn)?
                .into_iter()
                .filter_map(|(kind, name, _)| (kind == "table").then_some(name))
                .collect::<Vec<_>>();
            require_empty(&library.conn, &tables)?;
            library.backup_for_transaction(BackupReason::BeforeRecovery)?;
            library.conn.pragma_update(None, "defer_foreign_keys", "ON")?;
            for table in &tables {
                let quoted = format!("\"{}\"", table.replace('"', "\"\""));
                library.conn.execute_batch(&format!(
                    "DELETE FROM main.{quoted}; INSERT INTO main.{quoted} SELECT * FROM archive.{quoted};"
                ))?;
            }
            check_integrity(&library.conn)?;
            check_library_rows(&library.conn)?;
            Ok(())
        })?;
        Ok(BackupVerification { schema_version })
    }
}

impl Library {
    /// Returns a borrowed repository view for snapshot and archive persistence.
    pub fn backups(&self) -> BackupsRepo<'_> {
        BackupsRepo::new(self)
    }

    pub(crate) fn has_pending_backup(&self) -> bool {
        self.pending_backup.borrow().is_some()
    }

    pub(crate) fn finish_pending_backup(&self, committed: bool) {
        if let Some(backup) = self.pending_backup.borrow_mut().take()
            && committed
        {
            backup.keep();
        }
    }

    fn disk_path(&self) -> Result<&Path, LibraryError> {
        self.path
            .as_deref()
            .ok_or_else(|| backup_error("This library has no database file"))
    }

    pub(super) fn backup_store(&self) -> Result<BackupStore, LibraryError> {
        BackupStore::lock(self.disk_path()?)
    }

    pub(super) fn migrate_with_backup(
        conn: &mut Connection,
        db: &Path,
    ) -> Result<(), LibraryError> {
        let store = BackupStore::lock(db)?;
        let version = migrations::current_version(conn)?;
        if (1..SCHEMA_VERSION).contains(&version) {
            let info = store.save(conn, BackupReason::BeforeMigration, now_millis())?;
            migrations::apply(conn)?;
            if let Err(error) =
                read_policy(conn).and_then(|policy| store.prune(policy, Some(&info.id)))
            {
                log::warn!("Couldn't prune library snapshots: {error}");
            }
        } else {
            migrations::apply(conn)?;
        }
        Ok(())
    }

    /// On ordinary opens this is best effort. Migrations, user requests, and
    /// bulk edits report errors to the caller when a snapshot cannot be saved.
    pub(super) fn run_automatic_backup(&self) {
        if self.path.is_some()
            && let Err(error) = self.automatic_backup_at(now_millis())
        {
            log::warn!("Couldn't save the automatic library snapshot: {error}");
        }
    }

    fn automatic_backup_at(&self, at: i64) -> Result<(), LibraryError> {
        let Some(store) = BackupStore::try_lock(self.disk_path()?)? else {
            return Ok(());
        };
        if store
            .list()?
            .iter()
            .any(|latest| at.abs_diff(latest.created_at) < DAILY_INTERVAL_MS.unsigned_abs())
        {
            return Ok(());
        }
        let has_tracks_or_vibes: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM tracks UNION ALL SELECT 1 FROM vibes)",
            [],
            |row| row.get(0),
        )?;
        if has_tracks_or_vibes {
            let info = store.save(&self.conn, BackupReason::Automatic, at)?;
            store.prune(self.backup_policy()?, Some(&info.id))?;
        }
        Ok(())
    }

    pub fn backup_policy(&self) -> Result<BackupPolicy, LibraryError> {
        self.backups().backup_policy()
    }

    pub fn update_backup_policy(&self, policy: BackupPolicy) -> Result<BackupStatus, LibraryError> {
        self.backups().update_backup_policy(policy)
    }

    pub fn backup_status(&self) -> Result<BackupStatus, LibraryError> {
        self.backups().backup_status()
    }

    pub fn create_backup(&self) -> Result<BackupInfo, LibraryError> {
        self.backups().create_backup()
    }

    /// Requires the pending write transaction. Nested changes share its
    /// pre-edit snapshot, and only the outer commit consumes retention.
    pub fn backup_before_bulk_edit(&self) -> Result<Option<BulkBackup>, LibraryError> {
        self.backups().backup_before_bulk_edit()
    }

    pub fn discard_unchanged_bulk_backup(&self, backup: &BulkBackup) {
        self.backups().discard_unchanged_bulk_backup(backup);
    }

    pub fn backup_directory(&self) -> Option<PathBuf> {
        self.backups().backup_directory()
    }

    pub fn backup_path(&self, id: &str) -> Result<PathBuf, LibraryError> {
        self.backups().backup_path(id)
    }

    pub(super) fn backup_for_transaction(
        &self,
        reason: BackupReason,
    ) -> Result<BulkBackup, LibraryError> {
        if self.conn.is_autocommit() {
            return Err(backup_error(
                "A pre-edit snapshot needs a write transaction",
            ));
        }
        let mut pending = self.pending_backup.borrow_mut();
        let started = pending.is_none();
        if started {
            *pending = Some(self.stage_backup(reason)?);
        }
        let backup = pending.as_ref().expect("snapshot is present");
        Ok(BulkBackup {
            path: backup.path(),
            info: backup.info.clone(),
            started,
        })
    }

    fn stage_backup(&self, reason: BackupReason) -> Result<PendingBackup, LibraryError> {
        let policy = self.backup_policy()?;
        let store = self.backup_store()?;
        // This connection reads the committed database while the writer
        // transaction prevents further changes.
        let source = read_only(self.disk_path()?)?;
        let info = store.save(&source, reason, now_millis())?;
        Ok(PendingBackup {
            store,
            info,
            policy,
            committed: false,
        })
    }

    pub fn verify_backup(&self, id: &str) -> Result<BackupVerification, LibraryError> {
        self.backups().verify_backup(id)
    }

    /// Verify a normal restore by copying and migrating a scratch database.
    pub fn verify_archive(path: &Path) -> Result<BackupVerification, LibraryError> {
        BackupsRepo::verify_archive(path)
    }

    pub fn export_archive(&self, destination: &Path) -> Result<BackupVerification, LibraryError> {
        self.backups().export_archive(destination)
    }

    pub fn export_archive_guarded(
        &self,
        roots: &ProtectedRoots,
        destination: &Path,
    ) -> Result<BackupVerification, LibraryError> {
        self.backups().export_archive_guarded(roots, destination)
    }

    pub fn export_backup(
        &self,
        id: &str,
        destination: &Path,
    ) -> Result<BackupVerification, LibraryError> {
        self.backups().export_backup(id, destination)
    }

    pub fn export_backup_guarded(
        &self,
        roots: &ProtectedRoots,
        id: &str,
        destination: &Path,
    ) -> Result<BackupVerification, LibraryError> {
        self.backups().export_backup_guarded(roots, id, destination)
    }

    /// Restores an archive as a new file. The validated, migrated copy is
    /// published only after it is ready, and never over an existing path.
    pub fn restore_archive_to(
        from: &Path,
        destination: &Path,
    ) -> Result<BackupVerification, LibraryError> {
        BackupsRepo::restore_archive_to(from, destination)
    }

    pub fn restore_archive_to_guarded(
        roots: &ProtectedRoots,
        from: &Path,
        destination: &Path,
    ) -> Result<BackupVerification, LibraryError> {
        BackupsRepo::restore_archive_to_guarded(roots, from, destination)
    }

    /// Imports a complete archive into a new, empty library. Copy data into
    /// the existing database under one writer lock, so open desktop connections
    /// see the new library as one commit and never see a replaced SQLite file.
    pub fn import_archive(&self, from: &Path) -> Result<BackupVerification, LibraryError> {
        self.backups().import_archive(from)
    }

    pub fn import_archive_guarded(
        &self,
        roots: &ProtectedRoots,
        from: &Path,
    ) -> Result<BackupVerification, LibraryError> {
        self.backups().import_archive_guarded(roots, from)
    }
}

fn export_archive_from(
    source: &Connection,
    destination: &Path,
) -> Result<BackupVerification, LibraryError> {
    let dest = std::path::absolute(destination).map_err(|error| io_at(destination, error))?;
    let parent = dest
        .parent()
        .ok_or_else(|| backup_error("Choose a file for the export"))?;
    let temp = new_temp(parent)?;
    copy_database(source, temp.path())?;
    {
        let mut copy = Connection::open(temp.path())?;
        copy.pragma_update(None, "trusted_schema", "OFF")?;
        validate_schema(&copy, check_version(&copy)?)?;
        remove_companion_access(&mut copy)?;
    }
    let verification = Library::verify_archive(temp.path())?;
    publish(temp, &dest)?;
    Ok(verification)
}

fn read_policy(conn: &Connection) -> Result<BackupPolicy, LibraryError> {
    let raw = conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        [POLICY_KEY],
        |row| row.get::<_, String>(0),
    );
    match raw {
        Ok(raw) => serde_json::from_str(&raw).map_err(|err| backup_error(err.to_string())),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(BackupPolicy::default()),
        Err(err) => Err(err.into()),
    }
}

fn status(store: &BackupStore, policy: BackupPolicy) -> Result<BackupStatus, LibraryError> {
    Ok(BackupStatus {
        directory: store.dir.display().to_string(),
        policy,
        snapshots: store.list()?,
    })
}

fn prepare_archive(from: &Path, scratch: &Path) -> Result<i64, LibraryError> {
    let source = read_only(from)?;
    check_version(&source)?;
    copy_database(&source, scratch)?;
    let mut copy = Connection::open(scratch)?;
    copy.pragma_update(None, "trusted_schema", "OFF")?;
    let version = check_version(&copy)?;
    validate_schema(&copy, version)?;
    copy.pragma_update(None, "foreign_keys", "ON")?;
    migrations::apply(&mut copy)?;
    check_integrity(&copy)?;
    check_library_rows(&copy)?;
    Ok(version)
}

fn validate_schema(conn: &Connection, version: i64) -> Result<(), LibraryError> {
    let mut expected = Connection::open_in_memory()?;
    migrations::apply_up_to(&mut expected, usize::try_from(version).unwrap_or_default())?;
    if schema_objects(conn)? != schema_objects(&expected)? {
        return Err(backup_error(
            "The file's schema does not match its Overtone library version",
        ));
    }
    Ok(())
}

type SchemaObject = (String, String, Option<String>);

fn schema_objects(conn: &Connection) -> Result<Vec<SchemaObject>, LibraryError> {
    let mut stmt = conn.prepare("SELECT type, name, sql FROM sqlite_schema ORDER BY type, name")?;
    let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn check_library_rows(conn: &Connection) -> Result<(), LibraryError> {
    let valid: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM library_identity WHERE id = 1 AND length(lineage) = 32)
         AND NOT EXISTS(SELECT 1 FROM organization_delete_paths)
         AND EXISTS(SELECT 1 FROM companion_revision WHERE id = 1 AND rev >= 1)
         AND EXISTS(SELECT 1 FROM library_health_current WHERE id = 1)
         AND EXISTS(SELECT 1 FROM track_id_high_water
                    WHERE id = 1 AND high >= COALESCE((SELECT MAX(id) FROM tracks), 0))
         AND EXISTS(SELECT 1 FROM vibe_id_high_water
                    WHERE id = 1 AND high >= COALESCE((SELECT MAX(id) FROM vibes), 0))",
        [],
        |row| row.get(0),
    )?;
    if !valid {
        return Err(backup_error(
            "The backup is missing library identity or bookkeeping data",
        ));
    }
    Ok(())
}

fn require_empty(conn: &Connection, tables: &[String]) -> Result<(), LibraryError> {
    for table in tables {
        let quoted = format!("\"{}\"", table.replace('"', "\"\""));
        let condition = match table.as_str() {
            "library_identity" => continue,
            "companion_revision" => "WHERE rev != 1",
            "track_id_high_water" | "vibe_id_high_water" => "WHERE high != 0",
            "library_health_current" => "WHERE captured_at IS NOT NULL",
            "settings" => "WHERE key != ?1",
            _ => "",
        };
        let sql = format!("SELECT EXISTS(SELECT 1 FROM main.{quoted} {condition})");
        let args = if table == "settings" {
            &[COMPANION_HOST_ID_KEY][..]
        } else {
            &[]
        };
        let has_data: bool =
            conn.query_row(&sql, rusqlite::params_from_iter(args), |row| row.get(0))?;
        if has_data {
            return Err(backup_error(
                "Import needs a new, empty library. You can restore the archive to a new file with the CLI.",
            ));
        }
    }
    Ok(())
}

fn prepare_restored_catalog(path: &Path) -> Result<(), LibraryError> {
    let mut conn = Connection::open(path)?;
    remove_companion_access(&mut conn)?;
    let library = Library::from_connection(conn, None);
    library
        .companion_server()
        .rotate_companion_catalog_epoch()?;
    library.companion_server().skip_reused_ids()?;
    check_integrity(&library.conn)
}

/// An archived token can predate a revocation. Portable copies must contain
/// neither old authorizations nor defaults that start sharing automatically.
/// SQLite may retain deleted rows on its free pages; VACUUM clears them.
fn remove_companion_access(conn: &mut Connection) -> Result<(), LibraryError> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    let tx = conn.transaction()?;
    for table in [
        "companion_hosts",
        "companion_devices",
        "companion_pairing",
        "companion_applied_ops",
        "companion_edit_authors",
    ] {
        let present: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = ?1 AND type = 'table')",
            [table],
            |row| row.get(0),
        )?;
        if present {
            tx.execute(&format!("DELETE FROM {table}"), [])?;
        }
    }
    tx.execute(
        "DELETE FROM settings WHERE key IN (?1, 'companion_host_enabled')",
        [COMPANION_HOST_ID_KEY],
    )?;
    tx.commit()?;
    conn.execute_batch("VACUUM")?;
    Ok(())
}

#[cfg(test)]
mod tests;
