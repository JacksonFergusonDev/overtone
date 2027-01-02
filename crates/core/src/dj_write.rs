//! Writing to DJ software's own files so that a crash never leaves them
//! half-changed, and finishing or undoing a write that was cut off.
//!
//! Serato, Rekordbox, and Traktor writes all go through [`Writer`], which
//! adds two things to [`overtone_fs::journal`]: the app must be closed, and
//! the sync history says what happened. [`recover`] runs when the desktop app
//! starts, when its Sync view opens, and before each write. See
//! `engineering/decisions/interrupted-writes.md`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use overtone_fs::journal::{self, JournalLock, OpenWrite, Pending, Settled, WriteSet};
use overtone_fs::{FsError, ProtectedRoots};
use overtone_library::{Library, SyncStatus};
use overtone_model::{DjApp, ErrorCode, UnixMillis};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CoreError;
use crate::{rekordbox_db, rekordbox_parked};

/// Where backups and journals of interrupted writes are kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncFolders {
    pub backups: PathBuf,
    pub journal: PathBuf,
}

impl SyncFolders {
    /// The folders in Overtone's data folder.
    pub fn standard() -> Result<Self, CoreError> {
        let data = overtone_fs::paths::app_data_dir().ok_or(CoreError::NoDataDir)?;
        Ok(Self::under(&data))
    }

    /// The same folders under `dir`.
    pub fn under(dir: &Path) -> Self {
        Self {
            backups: dir.join("backups"),
            journal: dir.join("journal"),
        }
    }
}

/// The files a write or a backup is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum WriteKind {
    /// Crates and `neworder.pref` in a `_Serato_` folder.
    Serato,
    /// `master.db` and the files beside it.
    RekordboxDb,
    /// The exported `rekordbox.xml`.
    RekordboxXml,
    /// `collection.nml`.
    Traktor,
}

impl WriteKind {
    pub(crate) const ALL: [Self; 4] = [
        Self::Serato,
        Self::RekordboxDb,
        Self::RekordboxXml,
        Self::Traktor,
    ];

    /// Its name in backup manifests.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Serato => overtone_sync_serato::WRITE_KIND,
            Self::RekordboxDb => "rekordbox-db",
            Self::RekordboxXml => "rekordbox-xml",
            Self::Traktor => "traktor",
        }
    }

    /// The folder its backups go in.
    pub(crate) fn backup_folder(self) -> &'static str {
        match self {
            Self::RekordboxXml => "rekordbox",
            other => other.name(),
        }
    }

    pub(crate) fn app(self) -> DjApp {
        match self {
            Self::Serato => DjApp::Serato,
            Self::RekordboxDb | Self::RekordboxXml => DjApp::Rekordbox,
            Self::Traktor => DjApp::Traktor,
        }
    }
}

/// Fails when a DJ app is running, naming what to quit. Tests pass their own.
pub type ClosedCheck<'a> = &'a dyn Fn(DjApp) -> Result<(), CoreError>;

/// The [`ClosedCheck`] that looks at the processes running now.
pub fn ensure_app_closed(app: DjApp) -> Result<(), CoreError> {
    match app {
        DjApp::Serato if overtone_sync_serato::serato_running() => {
            Err(overtone_sync_serato::SeratoError::SeratoRunning.into())
        }
        DjApp::Traktor if overtone_sync_traktor::traktor_running() => {
            Err(overtone_sync_traktor::TraktorError::AppRunning.into())
        }
        DjApp::Rekordbox => Ok(overtone_sync_rekordbox::ensure_closed(
            overtone_sync_rekordbox::running_state(),
        )?),
        DjApp::Serato | DjApp::Traktor => Ok(()),
    }
}

/// Checks that whatever has to be closed for `kind` is. An XML export is
/// only read when you import it, so Rekordbox may be open.
pub(crate) fn ensure_closed_for(kind: WriteKind, closed: ClosedCheck<'_>) -> Result<(), CoreError> {
    if kind == WriteKind::RekordboxXml {
        return Ok(());
    }
    closed(kind.app())
}

/// A [`ClosedCheck`] in the form the journal takes, which keeps the error so
/// that the caller still knows which app to name.
struct Idle<'a> {
    kind: WriteKind,
    closed: ClosedCheck<'a>,
    refusal: RefCell<Option<CoreError>>,
}

impl<'a> Idle<'a> {
    fn new(kind: WriteKind, closed: ClosedCheck<'a>) -> Self {
        Self {
            kind,
            closed,
            refusal: RefCell::new(None),
        }
    }

    fn check(&self) -> Result<(), FsError> {
        ensure_closed_for(self.kind, self.closed).map_err(|err| {
            let reason = err.to_string();
            self.refusal.replace(Some(err));
            FsError::InUse(reason)
        })
    }

    /// What the check said when it last failed.
    fn refusal(self, err: FsError) -> CoreError {
        self.refusal.into_inner().unwrap_or(CoreError::Fs(err))
    }
}

/// What a journal remembers for the sync history.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    kind: WriteKind,
    run_id: i64,
    /// What the history gets when the write is finished later.
    summary: Option<String>,
    restoring: bool,
}

/// Writes to DJ software's files, one Overtone at a time.
pub(crate) struct Writer<'a> {
    lock: JournalLock,
    pub(crate) library: &'a Library,
    pub(crate) folders: &'a SyncFolders,
    pub(crate) roots: &'a ProtectedRoots,
    pub(crate) closed: ClosedCheck<'a>,
}

/// A write whose files are all in place. The journal stays until the sync
/// history has it, so a crash in between is still recorded as a success.
pub(crate) struct Written(OpenWrite);

impl Written {
    pub(crate) fn backup_dir(&self) -> Option<&Path> {
        self.0.backup_dir()
    }
}

impl<'a> Writer<'a> {
    pub(crate) fn new(
        library: &'a Library,
        folders: &'a SyncFolders,
        roots: &'a ProtectedRoots,
        closed: ClosedCheck<'a>,
    ) -> Result<Self, CoreError> {
        Ok(Self {
            lock: JournalLock::acquire(roots, &folders.journal)?,
            library,
            folders,
            roots,
            closed,
        })
    }

    /// Finishes or undoes an interrupted write to `target` before a new one.
    /// Fails when that isn't possible, so nothing is built on files in an
    /// unknown state.
    pub(crate) fn settle_target(&self, target: &Path) -> Result<(), CoreError> {
        let name = target.display().to_string();
        for found in self.recover(&|write| write == target, &[target.to_path_buf()])? {
            if found.target == name && !found.state.is_settled() {
                return Err(CoreError::Interrupted(found.message));
            }
        }
        Ok(())
    }

    /// Backs up and makes a write. On an error every file is as it was,
    /// unless the error is [`FsError::Unfinished`].
    pub(crate) fn write(
        &self,
        kind: WriteKind,
        run_id: i64,
        report: &impl Serialize,
        restoring: bool,
        mut set: WriteSet,
    ) -> Result<Written, CoreError> {
        set.details = serde_json::to_value(Record {
            kind,
            run_id,
            summary: serde_json::to_string(report).ok(),
            restoring,
        })
        .map_err(|err| FsError::io(&set.target, err.into()))?;
        let backups = self.folders.backups.join(kind.backup_folder());
        let mut write = self.lock.begin(self.roots, &backups, set)?;
        let idle = Idle::new(kind, self.closed);
        match write.apply(self.roots, &|| idle.check()) {
            Ok(()) => Ok(Written(write)),
            Err(err @ FsError::InUse(_)) => Err(idle.refusal(err)),
            Err(FsError::Unfinished(cause))
                if matches!(*cause, FsError::InUse(_) | FsError::Changed { .. }) =>
            {
                Err(CoreError::OpenedPartway(opened_partway(&write, kind)))
            }
            Err(err) => Err(err.into()),
        }
    }

    /// Records a run that worked and forgets its journal.
    pub(crate) fn succeed(
        &self,
        run_id: i64,
        written: Option<Written>,
        backup: Option<&Path>,
        report: &impl Serialize,
    ) -> Result<(), CoreError> {
        self.library.finish_sync_run(
            run_id,
            SyncStatus::Succeeded,
            backup.map(|path| path.display().to_string()).as_deref(),
            serde_json::to_string(report).ok().as_deref(),
        )?;
        if let Some(Written(write)) = written {
            // It's noted as done, so one that couldn't be deleted is only
            // tidied up later.
            let _ = write.close();
        }
        Ok(())
    }

    /// Records a run that didn't work and returns its error. One that
    /// stopped partway stays open: how it ends is up to [`recover`].
    pub(crate) fn fail(&self, run_id: i64, err: CoreError) -> CoreError {
        if matches!(
            err,
            CoreError::Fs(FsError::Unfinished(_)) | CoreError::OpenedPartway(_)
        ) {
            return err;
        }
        match self
            .library
            .finish_sync_run(run_id, SyncStatus::Failed, None, Some(&err.to_string()))
        {
            Ok(()) => err,
            Err(library) => library.into(),
        }
    }

    /// Settles interrupted writes to targets that `wanted` accepts, and
    /// anything an older version left beside the databases in `db_paths`.
    fn recover(
        &self,
        wanted: &dyn Fn(&Path) -> bool,
        db_paths: &[PathBuf],
    ) -> Result<Vec<InterruptedWrite>, CoreError> {
        let mut found = Vec::new();
        for pending in self.lock.pending()? {
            match pending {
                Pending::Write(write) if wanted(write.target()) => {
                    found.extend(self.settle(write)?);
                }
                // Only its tidying up is left.
                Pending::Write(write) if write.is_done() => {}
                Pending::Write(write) => found.push(describe(&write)),
                Pending::Unreadable { id, reason } => found.push(unreadable(id, &reason)),
            }
        }
        for path in db_paths {
            found.extend(rekordbox_parked::recover(
                path,
                self.folders,
                self.roots,
                self.closed,
            )?);
        }
        Ok(found)
    }

    /// Settles one write. `None` when it was over and in the history, so
    /// that only its journal was left.
    fn settle(&self, mut write: OpenWrite) -> Result<Option<InterruptedWrite>, CoreError> {
        let mut found = describe(&write);
        let Some(record) = record(&write) else {
            return Ok(Some(found));
        };
        let was_done = write.is_done();
        let run = self
            .library
            .sync_run(record.run_id)?
            .filter(|run| run.target == found.target);
        found.run_id = run.as_ref().map(|run| run.id);
        if was_done && run.is_some_and(|run| run.status != SyncStatus::Running) {
            let _ = write.close();
            return Ok(None);
        }
        let app = record.kind.app().display_name();
        let (what, target) = (found.what(), found.target.clone());
        let idle = Idle::new(record.kind, self.closed);
        let settled = match write.settle(self.roots, &|| idle.check()) {
            Ok(settled) => settled,
            Err(err @ FsError::InUse(_)) => {
                let err = idle.refusal(err);
                if err.code() != ErrorCode::DjAppRunning {
                    return Err(err);
                }
                found.state = InterruptedState::WaitingForApp;
                found.message = format!(
                    "Overtone stopped partway through {what} to {target}. Quit {app}, and Overtone will finish it. ({err}.)"
                );
                return Ok(Some(found));
            }
            Err(err) => {
                found.state = InterruptedState::Failed;
                found.message = format!(
                    "Overtone stopped partway through {what} to {target}, and couldn't finish it: {err}"
                );
                return Ok(Some(found));
            }
        };
        // Which order was last written is no longer known.
        if record.kind == WriteKind::Serato {
            self.library.forget_serato_block_crates(&found.target)?;
        }
        let backup = write.backup_dir().map_or_else(String::new, |dir| {
            format!(" The files from before it are in {}.", dir.display())
        });
        (found.state, found.message) = match settled {
            Settled::Finished if was_done => (
                InterruptedState::Finished,
                format!(
                    "Overtone stopped right after {what} to {target}. Every file was in place."
                ),
            ),
            Settled::Finished => (
                InterruptedState::Finished,
                format!("Overtone stopped partway through {what} to {target}. It's finished now."),
            ),
            Settled::Undone => (
                InterruptedState::Undone,
                format!(
                    "Overtone couldn't complete {what} to {target}, so it put every file back as it was."
                ),
            ),
            Settled::Unavailable(folder) => (
                InterruptedState::WaitingForDrive,
                format!(
                    "Overtone stopped partway through {what} to {target}. It will finish when {} is available again.",
                    folder.display()
                ),
            ),
            Settled::ChangedSince(path) => (
                InterruptedState::NeedsDecision,
                format!(
                    "Overtone stopped partway through {what} to {target}, and {} has changed since. Overtone left everything as it is.{backup}",
                    path.display()
                ),
            ),
            Settled::Damaged(path) => (
                InterruptedState::NeedsDecision,
                format!(
                    "Overtone stopped partway through {what} to {target}, and {} is missing or damaged, so it can't be finished. Overtone left everything as it is.{backup}",
                    path.display()
                ),
            ),
        };
        if found.state == InterruptedState::NeedsDecision && record.kind == WriteKind::RekordboxDb {
            match rekordbox_db::is_damaged(write.target()) {
                Ok(false) => {}
                Ok(true) => {
                    found.damaged = true;
                    found.message = format!(
                        "Overtone stopped partway through {what} to {target}, and the database is damaged, most likely because Rekordbox opened at that moment. Keeping the current files won't repair it. Restore the backup from before that instead.{backup}"
                    );
                }
                Err(err) => {
                    use std::fmt::Write as _;
                    let _ = write!(
                        found.message,
                        " Overtone couldn't check whether the database is damaged: {err}."
                    );
                }
            }
        }
        if found.state.is_settled() {
            let done = found.state == InterruptedState::Finished;
            self.library.settle_sync_run(
                record.run_id,
                &target,
                if done {
                    SyncStatus::Succeeded
                } else {
                    SyncStatus::Failed
                },
                found.backup_path.as_deref().filter(|_| done),
                if done {
                    record.summary.as_deref()
                } else {
                    Some(&found.message)
                },
            )?;
            // As in `succeed`.
            let _ = write.close();
        }
        Ok(Some(found))
    }
}

/// How an interrupted write stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum InterruptedState {
    /// It was finished just now.
    Finished,
    /// It was undone just now.
    Undone,
    /// The DJ app is open.
    WaitingForApp,
    /// The drive isn't connected.
    WaitingForDrive,
    /// The files changed since, so you decide what to do with them.
    NeedsDecision,
    /// Finishing it failed. Overtone tries again later.
    Failed,
    /// Nothing has been tried: this is only a look.
    Pending,
}

impl InterruptedState {
    pub fn is_settled(self) -> bool {
        matches!(self, Self::Finished | Self::Undone)
    }
}

/// A write to DJ software that didn't run to its end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct InterruptedWrite {
    pub id: String,
    /// `None` when its journal can't be read.
    pub app: Option<DjApp>,
    pub target: String,
    pub started_at: Option<UnixMillis>,
    /// Whether it was restoring a backup rather than syncing.
    pub restoring: bool,
    pub state: InterruptedState,
    /// What happened and what to do, as a sentence or two.
    pub message: String,
    /// The files from before it.
    pub backup_path: Option<String>,
    /// The run in this library's sync history, once Overtone has tried to
    /// settle it. Its backup can be restored after keeping the files.
    pub run_id: Option<i64>,
    /// Whether it left a database that is damaged, which keeping the current
    /// files doesn't repair.
    pub damaged: bool,
}

impl InterruptedWrite {
    fn what(&self) -> &'static str {
        if self.restoring {
            "restoring a backup"
        } else {
            "a sync"
        }
    }
}

fn record(write: &OpenWrite) -> Option<Record> {
    serde_json::from_value(write.details().clone()).ok()
}

fn describe(write: &OpenWrite) -> InterruptedWrite {
    let record = record(write);
    let mut found = InterruptedWrite {
        id: write.id(),
        app: record.as_ref().map(|record| record.kind.app()),
        target: write.target().display().to_string(),
        started_at: Some(write.started_at()),
        restoring: record.is_some_and(|record| record.restoring),
        state: InterruptedState::Pending,
        message: String::new(),
        backup_path: write.backup_dir().map(|dir| dir.display().to_string()),
        run_id: None,
        damaged: false,
    };
    found.message = format!(
        "Overtone stopped partway through {} to {}.",
        found.what(),
        found.target
    );
    found
}

/// What to say when the DJ app opened, or wrote to its files, in the middle
/// of a write.
fn opened_partway(write: &OpenWrite, kind: WriteKind) -> String {
    let app = kind.app().display_name();
    let backup = write.backup_dir().map_or_else(String::new, |dir| {
        format!(" The files from before are in {}.", dir.display())
    });
    if kind == WriteKind::RekordboxXml {
        return format!(
            "Another program changed {} while Overtone was writing it, so Overtone stopped.{backup}",
            write.target().display()
        );
    }
    format!(
        "{app} opened or changed its files while Overtone was writing to {}, so Overtone stopped partway. Quit {app} now, without making changes. Overtone then finishes, or asks you what to do if the files have changed.{backup}",
        write.target().display()
    )
}

fn unreadable(id: String, reason: &str) -> InterruptedWrite {
    InterruptedWrite {
        id,
        app: None,
        target: String::new(),
        started_at: None,
        restoring: false,
        state: InterruptedState::NeedsDecision,
        message: format!(
            "Overtone stopped partway through writing to a DJ app, but its record of that can't be read ({reason}). Preview a sync to see what is different now."
        ),
        backup_path: None,
        run_id: None,
        damaged: false,
    }
}

/// Finishes or undoes every interrupted write that it can, and returns them
/// all. Fails with [`FsError::Busy`] while another Overtone is writing.
pub fn recover(
    library: &Library,
    roots: &ProtectedRoots,
) -> Result<Vec<InterruptedWrite>, CoreError> {
    recover_with(
        library,
        &SyncFolders::standard()?,
        roots,
        &ensure_app_closed,
        crate::rekordbox_db::default_master_db_path().as_deref(),
    )
}

/// [`recover`] with explicit folders, process check, and `master.db` to look
/// at besides the ones in the sync history.
pub fn recover_with(
    library: &Library,
    folders: &SyncFolders,
    roots: &ProtectedRoots,
    closed: ClosedCheck<'_>,
    default_db: Option<&Path>,
) -> Result<Vec<InterruptedWrite>, CoreError> {
    let writer = Writer::new(library, folders, roots, closed)?;
    let found = writer.recover(&|_| true, &db_paths(library, default_db)?)?;
    // Runs that stopped before they decided anything have no journal. Nobody
    // else is writing, so any that still say "running" are such.
    let open: Vec<i64> = writer
        .lock
        .pending()?
        .iter()
        .filter_map(|pending| match pending {
            Pending::Write(write) => record(write).map(|record| record.run_id),
            Pending::Unreadable { .. } => None,
        })
        .collect();
    library.fail_unfinished_sync_runs(
        &open,
        // Usually nothing was changed. But another Overtone library may have
        // settled its journal, and that isn't known here.
        "Overtone stopped before it recorded how this ended. Preview a sync to see whether anything is left to do.",
    )?;
    Ok(found)
}

/// Lists interrupted writes without changing any DJ software's files. Fails
/// with [`FsError::Busy`] while another Overtone is writing, because its
/// write looks just like an interrupted one.
pub fn interrupted_writes(library: &Library) -> Result<Vec<InterruptedWrite>, CoreError> {
    interrupted_writes_with(
        library,
        &SyncFolders::standard()?,
        crate::rekordbox_db::default_master_db_path().as_deref(),
    )
}

/// [`interrupted_writes`] with explicit folders and `master.db`.
pub fn interrupted_writes_with(
    library: &Library,
    folders: &SyncFolders,
    default_db: Option<&Path>,
) -> Result<Vec<InterruptedWrite>, CoreError> {
    let mut found = Vec::new();
    // Only when there is something to list, so that a preview hardly ever
    // makes a sync that starts at the same moment wait.
    if !journal::pending(&folders.journal)?.is_empty() {
        let lock = JournalLock::acquire(&ProtectedRoots::none(), &folders.journal)?;
        found.extend(
            journal::pending(&folders.journal)?
                .into_iter()
                .filter_map(|pending| match pending {
                    Pending::Write(write) if write.is_done() => None,
                    Pending::Write(write) => Some(describe(&write)),
                    Pending::Unreadable { id, reason } => Some(unreadable(id, &reason)),
                }),
        );
        drop(lock);
    }
    for path in db_paths(library, default_db)? {
        found.extend(rekordbox_parked::inspect(&path, folders)?.map(|(found, _)| found));
    }
    Ok(found)
}

/// Stops tracking the interrupted write `id`, leaving the files as they are.
pub fn keep_current(library: &Library, roots: &ProtectedRoots, id: &str) -> Result<(), CoreError> {
    keep_current_with(
        library,
        &SyncFolders::standard()?,
        roots,
        crate::rekordbox_db::default_master_db_path().as_deref(),
        id,
    )
}

/// [`keep_current`] with explicit folders.
pub fn keep_current_with(
    library: &Library,
    folders: &SyncFolders,
    roots: &ProtectedRoots,
    default_db: Option<&Path>,
    id: &str,
) -> Result<(), CoreError> {
    let writer = Writer::new(library, folders, roots, &|_| Ok(()))?;
    for path in db_paths(library, default_db)? {
        if rekordbox_parked::id(&path) == id {
            return rekordbox_parked::set_aside(&path, folders, roots);
        }
    }
    for pending in writer.lock.pending()? {
        if let Pending::Write(write) = &pending
            && write.id() == id
            && let Some(record) = record(write)
        {
            library.settle_sync_run(
                record.run_id,
                &write.target().display().to_string(),
                SyncStatus::Failed,
                // Its backup is most useful now, so the history keeps it.
                write
                    .backup_dir()
                    .map(|dir| dir.display().to_string())
                    .as_deref(),
                Some("Overtone stopped partway, and you kept the files as they were then."),
            )?;
        }
    }
    if journal::discard(&writer.lock, roots, id)? {
        return Ok(());
    }
    Err(CoreError::Interrupted(format!(
        "there is no interrupted write called {id}"
    )))
}

/// Every `master.db` an older version may have left a parked file beside.
fn db_paths(library: &Library, default_db: Option<&Path>) -> Result<Vec<PathBuf>, CoreError> {
    let mut paths: Vec<PathBuf> = library
        .sync_run_targets(DjApp::Rekordbox)?
        .into_iter()
        .map(PathBuf::from)
        .filter(|path| path.extension().is_some_and(|ext| ext == "db"))
        .collect();
    paths.extend(default_db.map(crate::sync::link_target));
    paths.sort();
    paths.dedup();
    Ok(paths)
}
