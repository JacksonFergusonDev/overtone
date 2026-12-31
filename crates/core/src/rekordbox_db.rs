//! Syncing vibes into Rekordbox's `master.db` as My Tags.
//!
//! Overtone never opens the live database: opening a WAL database creates
//! `-wal` and `-shm` files beside it, and a bug could corrupt it in place.
//! Planning reads a copy in a temporary folder. Applying edits a copy too,
//! and the edited copy replaces `master.db` only after it passes
//! verification, with Rekordbox and `rekordboxAgent` closed, the database and
//! its sidecar files backed up, and the live files unchanged since the copy
//! was taken. See "Rekordbox master.db: own My Tag writer over rusqlite with
//! SQLCipher, not rbox" in `engineering/decisions/dj-software-sync.md`.
//!
//! A sync, in order:
//!
//! 1. Copy `master.db` and `master.db-wal` into a temporary folder and check
//!    the copies against the live files' hashes. The copy replays the WAL
//!    when opened, so changes Rekordbox left there are kept. `-shm` is not
//!    copied: it is an index SQLite rebuilds from the WAL.
//! 2. Plan on the copy. If nothing changes, stop: nothing is written.
//! 3. Fold the copy's WAL into its main file with
//!    `wal_checkpoint(TRUNCATE)` and keep that as the *folded* copy: the live
//!    database exactly as it is, in one self-contained file.
//! 4. Apply and verify on the copy, fold it again, reopen it, and check once
//!    more. This is the *edited* copy.
//! 5. Check Rekordbox is still closed, then hand the swap to
//!    [`overtone_fs::journal`], which checks the live files' hashes, backs up
//!    `master.db`, `-wal`, `-shm`, and `masterPlaylists6.xml`, and records
//!    the new files before it changes anything.
//!
//! [`swap`] orders the replacements so that `master.db` and the files beside
//! it are a whole database after every one of them, even if the journal were
//! lost:
//!
//! 1. Replace `master.db` with the folded copy. The WAL is still there, but
//!    replaying it writes pages the file already has.
//! 2. Delete `-shm`, then `-wal`. Neither holds anything `master.db` lacks.
//! 3. Replace `master.db` with the edited copy.
//!
//! Anything that fails before the swap leaves the live files untouched.
//! Versions before this moved the WAL aside first, so a crash could leave
//! `master.db` without it; [`crate::rekordbox_parked`] repairs that.

use std::path::{Path, PathBuf};

use overtone_fs::journal::{FileRole, NewContent, WriteFile, WriteSet};
use overtone_fs::{Digest, FsError, ProtectedRoots};
use overtone_library::Library;
use overtone_model::DjApp;
use overtone_sync_rekordbox::master_db::{self, DesiredTag, MasterDb, MyTagPlan};
use overtone_sync_rekordbox::{RekordboxError, RunningState};
use serde::Serialize;
use ts_rs::TS;

use crate::CoreError;
use crate::dj_write::{ClosedCheck, SyncFolders, WriteKind, Writer, Written, ensure_app_closed};
use crate::sync::{file_name, link_target};
use crate::vibe_tree::VibeTree;

/// Where Rekordbox 6 and 7 keep `master.db`, relative to the home folder.
pub const MASTER_DB_RELATIVE: &str = "Library/Pioneer/rekordbox/master.db";

/// Rekordbox's playlist index beside `master.db`. Overtone doesn't change
/// it, but backs it up with the database.
pub(crate) const PLAYLISTS_XML: &str = "masterPlaylists6.xml";

/// The default `master.db`: `~/Library/Pioneer/rekordbox/master.db`.
pub fn default_master_db_path() -> Option<PathBuf> {
    overtone_fs::paths::home_dir().map(|home| home.join(MASTER_DB_RELATIVE))
}

fn master_db_path(explicit: Option<&Path>) -> Result<PathBuf, CoreError> {
    let path = match explicit {
        Some(path) => path.to_path_buf(),
        None => default_master_db_path().ok_or(CoreError::NoDataDir)?,
    };
    // SQLite keeps `-wal` and `-shm` beside the file itself, not a link to it.
    Ok(link_target(&path))
}

/// One tag per vibe, named by its full path such as `Dubs/Deep`, holding
/// the tracks assigned directly to that vibe that aren't missing.
pub fn desired_tags(library: &Library) -> Result<Vec<DesiredTag>, CoreError> {
    let tree = VibeTree::from_library(library)?;
    Ok(tree
        .flat_vibes()
        .iter()
        .map(|entry| DesiredTag {
            name: entry.path.to_string(),
            tracks: entry
                .tracks
                .iter()
                .filter_map(|id| tree.track(*id).map(|track| PathBuf::from(&track.path)))
                .collect(),
        })
        .collect())
}

/// What happens to one My Tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RekordboxTagAction {
    Create,
    Update,
    Unchanged,
    Delete,
}

/// One tag in the `Overtone` My Tag category.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct RekordboxTagChange {
    pub name: String,
    pub action: RekordboxTagAction,
    /// Tracks in the tag afterwards (before, for a deleted tag).
    pub track_count: usize,
    pub added: usize,
    pub removed: usize,
}

/// What a My Tag sync would change in `master.db`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct RekordboxTagPlan {
    pub db_path: PathBuf,
    /// Whether the `Overtone` category would be created.
    pub create_category: bool,
    pub tags: Vec<RekordboxTagChange>,
    pub added: usize,
    pub removed: usize,
    /// Tracks Rekordbox doesn't have. Import them in Rekordbox to tag them.
    pub skipped_tracks: Vec<PathBuf>,
    /// Whether applying would write anything.
    pub changed: bool,
    /// Applying refuses while either runs.
    pub rekordbox_running: bool,
    pub agent_running: bool,
}

/// Result of a My Tag sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct RekordboxTagReport {
    pub db_path: PathBuf,
    /// False when the tags already matched, in which case nothing was written.
    pub changed: bool,
    pub created_category: bool,
    pub created_tags: Vec<String>,
    pub deleted_tags: Vec<String>,
    pub added: usize,
    pub removed: usize,
    pub skipped_tracks: Vec<PathBuf>,
    /// Folder holding the replaced `master.db` and its sidecar files.
    pub backup_dir: Option<PathBuf>,
}

fn summarize(path: &Path, plan: &MyTagPlan, running: RunningState) -> RekordboxTagPlan {
    let mut tags: Vec<RekordboxTagChange> = plan
        .desired
        .iter()
        .map(|tag| {
            let added = plan.add.iter().filter(|a| a.tag == tag.name).count();
            let removed = plan.remove.iter().filter(|r| r.tag == tag.name).count();
            let action = if plan.create_tags.contains(&tag.name) {
                RekordboxTagAction::Create
            } else if added + removed > 0 {
                RekordboxTagAction::Update
            } else {
                RekordboxTagAction::Unchanged
            };
            RekordboxTagChange {
                name: tag.name.clone(),
                action,
                track_count: tag.content_ids.len(),
                added,
                removed,
            }
        })
        .collect();
    tags.extend(plan.delete_tags.iter().map(|tag| RekordboxTagChange {
        name: tag.name.clone(),
        action: RekordboxTagAction::Delete,
        track_count: tag.track_count,
        added: 0,
        removed: tag.track_count,
    }));
    RekordboxTagPlan {
        db_path: path.to_path_buf(),
        create_category: plan.create_category,
        tags,
        added: plan.add.len(),
        removed: plan.remove.len(),
        skipped_tracks: plan.skipped_tracks.clone(),
        changed: !plan.is_empty(),
        rekordbox_running: running.app,
        agent_running: running.agent,
    }
}

/// `master.db` plus `suffix`, such as `master.db-wal`.
pub(crate) fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// Hashes of the live files, to detect a write that happened while Overtone
/// worked on its copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiveFiles {
    pub(crate) db: Option<Digest>,
    pub(crate) wal: Option<Digest>,
    pub(crate) shm: Option<Digest>,
    pub(crate) playlists: Option<Digest>,
}

impl LiveFiles {
    pub(crate) fn of(path: &Path) -> Result<Self, CoreError> {
        Ok(Self {
            db: Digest::of_file(path)?,
            wal: Digest::of_file(&sidecar(path, "-wal"))?,
            shm: Digest::of_file(&sidecar(path, "-shm"))?,
            playlists: Digest::of_file(&path.with_file_name(PLAYLISTS_XML))?,
        })
    }

    /// Whether the WAL holds changes that aren't in the main file yet.
    pub(crate) fn has_wal_changes(&self) -> bool {
        self.wal.as_ref().is_some_and(|wal| wal.len > 0)
    }

    /// Copies the live database for reading or editing, and checks the copy
    /// is the version these hashes describe.
    pub(crate) fn working_copy(
        &self,
        path: &Path,
    ) -> Result<(tempfile::TempDir, PathBuf), CoreError> {
        let (dir, copy) = working_copy(path)?;
        if Digest::of_file(&copy)? != self.db
            || Digest::of_file(&sidecar(&copy, "-wal"))? != self.wal
        {
            return Err(RekordboxError::Stale(path.to_path_buf()).into());
        }
        Ok((dir, copy))
    }
}

/// Copies that replace the live database.
pub(crate) struct NewDb<'a> {
    /// The live database with its WAL folded in, when it had changes there.
    /// `None` while there are some only if the live database can't be read.
    pub(crate) folded: Option<&'a Path>,
    pub(crate) edited: &'a Path,
    /// A new `masterPlaylists6.xml`, when that changes too.
    pub(crate) playlists: Option<Vec<u8>>,
}

/// The write that replaces the live database. See the module docs for why
/// the steps come in this order.
pub(crate) fn swap(path: &Path, live: &LiveFiles, new: NewDb<'_>) -> WriteSet {
    let file = |path: PathBuf, expected: &Option<Digest>, role| WriteFile {
        backup_name: file_name(&path),
        path,
        expected: expected.clone(),
        role,
    };
    let copy = |path: &Path| NewContent::CopyOf(path.to_path_buf());
    let files = vec![
        file(path.to_path_buf(), &live.db, FileRole::Tracked),
        file(sidecar(path, "-shm"), &live.shm, FileRole::Disposable),
        // Tracked even without one now: a new WAL means Rekordbox ran.
        file(sidecar(path, "-wal"), &live.wal, FileRole::Tracked),
        file(
            path.with_file_name(PLAYLISTS_XML),
            &live.playlists,
            if new.playlists.is_some() {
                FileRole::Tracked
            } else {
                FileRole::BackupOnly
            },
        ),
    ];
    let mut steps = Vec::new();
    steps.extend(new.folded.map(|folded| (0, copy(folded))));
    steps.extend(live.shm.is_some().then_some((1, NewContent::Absent)));
    steps.extend(live.wal.is_some().then_some((2, NewContent::Absent)));
    steps.push((0, copy(new.edited)));
    steps.extend(new.playlists.map(|xml| (3, NewContent::Bytes(xml))));
    WriteSet {
        kind: WriteKind::RekordboxDb.name().to_owned(),
        target: path.to_path_buf(),
        details: serde_json::Value::Null,
        files,
        steps,
        always_back_up: false,
    }
}

/// Fails when SQLite would roll `master.db` back on opening it, which only a
/// crash of Rekordbox itself leaves behind.
pub(crate) fn refuse_rollback_journal(path: &Path) -> Result<(), CoreError> {
    if !sidecar(path, "-journal").exists() {
        return Ok(());
    }
    Err(RekordboxError::Unsupported(
        "master.db has a rollback journal beside it; open and close Rekordbox, then try again"
            .into(),
    )
    .into())
}

/// Names the database in the error for one that changed meanwhile.
pub(crate) fn db_changed(err: CoreError) -> CoreError {
    match err {
        CoreError::Fs(FsError::Changed { path }) => RekordboxError::Stale(path).into(),
        err => err,
    }
}

/// Copies a SQLite database and its `-wal` (if any) into a new temporary
/// folder, only reading the originals. Returns the folder and the copy's
/// path.
pub(crate) fn working_copy(live: &Path) -> Result<(tempfile::TempDir, PathBuf), CoreError> {
    let live = &link_target(live);
    let dir = tempfile::Builder::new()
        .prefix("overtone-db-")
        .tempdir()
        .map_err(|err| FsError::io(std::env::temp_dir(), err))?;
    let copy = dir.path().join(
        live.file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new("copy.db")),
    );
    copy_writable(live, &copy)?;
    let wal = sidecar(live, "-wal");
    if wal.exists() {
        copy_writable(&wal, &sidecar(&copy, "-wal"))?;
    }
    Ok((dir, copy))
}

pub(crate) fn copy_writable(from: &Path, to: &Path) -> Result<(), CoreError> {
    std::fs::copy(from, to).map_err(|err| FsError::io(from, err))?;
    let mut permissions = std::fs::metadata(to)
        .map_err(|err| FsError::io(to, err))?
        .permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(to, permissions).map_err(|err| FsError::io(to, err))?;
    Ok(())
}

/// Whether the database at `path`, read with the WAL beside it, is damaged.
/// Looks at a copy.
pub(crate) fn is_damaged(path: &Path) -> Result<bool, CoreError> {
    if !path.is_file() {
        return Ok(false);
    }
    let (_dir, copy) = working_copy(path)?;
    match MasterDb::open(&copy).and_then(|db| db.check_integrity()) {
        Ok(()) => Ok(false),
        Err(err) if err.is_damage() => Ok(true),
        Err(err) => Err(err.into()),
    }
}

fn require_file(path: &Path) -> Result<(), CoreError> {
    if path.is_file() {
        return Ok(());
    }
    Err(FsError::io(
        path,
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no Rekordbox master.db here; open Rekordbox once to create it",
        ),
    )
    .into())
}

/// Plans a My Tag sync without writing anything. `db` defaults to
/// `~/Library/Pioneer/rekordbox/master.db`, which is only read (copied).
pub fn plan_rekordbox_tags(
    library: &Library,
    db: Option<&Path>,
) -> Result<RekordboxTagPlan, CoreError> {
    let path = master_db_path(db)?;
    require_file(&path)?;
    let desired = desired_tags(library)?;
    let (_dir, copy) = working_copy(&path)?;
    let copy_db = MasterDb::open(&copy)?;
    let plan = master_db::plan(&copy_db, &desired)?;
    copy_db.close()?;
    Ok(summarize(
        &path,
        &plan,
        overtone_sync_rekordbox::running_state(),
    ))
}

/// Writes vibes into `master.db` as My Tags, recording the run in the sync
/// history. Refuses while Rekordbox or `rekordboxAgent` runs. Backups go to
/// `rekordbox-db/` in the app data folder's backups.
pub fn apply_rekordbox_tags(
    library: &Library,
    db: Option<&Path>,
    roots: &ProtectedRoots,
) -> Result<RekordboxTagReport, CoreError> {
    apply_rekordbox_tags_with(
        library,
        db,
        &SyncFolders::standard()?,
        roots,
        &ensure_app_closed,
    )
}

/// [`apply_rekordbox_tags`] with explicit folders and process check.
pub fn apply_rekordbox_tags_with(
    library: &Library,
    db: Option<&Path>,
    folders: &SyncFolders,
    roots: &ProtectedRoots,
    closed: ClosedCheck<'_>,
) -> Result<RekordboxTagReport, CoreError> {
    let path = master_db_path(db)?;
    let writer = Writer::new(library, folders, roots, closed)?;
    writer.settle_target(&path)?;
    let run = library.start_sync_run(DjApp::Rekordbox, &path.display().to_string(), false)?;
    let (written, mut report) = match write_tags(&writer, &path, run) {
        Ok(written) => written,
        Err(err) => return Err(writer.fail(run, err)),
    };
    report.backup_dir = written
        .as_ref()
        .and_then(|written| written.backup_dir().map(Path::to_path_buf));
    writer.succeed(run, written, report.backup_dir.as_deref(), &report)?;
    Ok(report)
}

fn write_tags(
    writer: &Writer<'_>,
    path: &Path,
    run: i64,
) -> Result<(Option<Written>, RekordboxTagReport), CoreError> {
    for target in [path, &sidecar(path, "-wal"), &sidecar(path, "-shm")] {
        writer.roots.check(target)?;
    }
    (writer.closed)(DjApp::Rekordbox)?;
    require_file(path)?;
    refuse_rollback_journal(path)?;
    let desired = desired_tags(writer.library)?;

    // 1. Copy.
    let live = LiveFiles::of(path)?;
    let (work, copy) = live.working_copy(path)?;

    // 2. Plan on the copy.
    let db = MasterDb::open_guarded(writer.roots, &copy)?;
    let plan = master_db::plan(&db, &desired)?;
    let mut report = RekordboxTagReport {
        db_path: path.to_path_buf(),
        changed: false,
        created_category: false,
        created_tags: Vec::new(),
        deleted_tags: Vec::new(),
        added: 0,
        removed: 0,
        skipped_tracks: plan.skipped_tracks.clone(),
        backup_dir: None,
    };
    if plan.is_empty() {
        db.close()?;
        return Ok((None, report));
    }

    // 3. Keep the live database in one file.
    finish_single_file(db, &copy)?;
    let folded = work.path().join("folded.db");
    copy_writable(&copy, &folded)?;

    // 4. Apply and verify.
    let mut db = MasterDb::open_guarded(writer.roots, &copy)?;
    let outcome = master_db::apply(&mut db, &plan)?;
    finish_single_file(db, &copy)?;
    let reopened = MasterDb::open_guarded(writer.roots, &copy)?;
    let replan = master_db::plan(&reopened, &desired)?;
    if !replan.is_empty() {
        return Err(RekordboxError::VerifyFailed(
            "the edited copy doesn't match the vibes after reopening".into(),
        )
        .into());
    }
    finish_single_file(reopened, &copy)?;
    report.changed = true;
    report.created_category = outcome.created_category;
    report.created_tags = outcome.created_tags;
    report.deleted_tags = outcome.deleted_tags;
    report.added = outcome.added;
    report.removed = outcome.removed;

    // 5. Swap.
    (writer.closed)(DjApp::Rekordbox)?;
    let new = NewDb {
        folded: live.has_wal_changes().then_some(folded.as_path()),
        edited: &copy,
        playlists: None,
    };
    let written = writer
        .write(
            WriteKind::RekordboxDb,
            run,
            &report,
            false,
            swap(path, &live, new),
        )
        .map_err(db_changed)?;
    Ok((Some(written), report))
}

/// Checkpoints and closes `db`, then checks its WAL is gone (or empty), so
/// the main file holds every change.
pub(crate) fn finish_single_file(db: MasterDb, copy: &Path) -> Result<(), CoreError> {
    let journal = db.journal_mode()?;
    if journal == "wal" {
        db.checkpoint()?;
    }
    db.close()?;
    let wal = sidecar(copy, "-wal");
    if std::fs::metadata(&wal).is_ok_and(|meta| meta.len() > 0) {
        return Err(RekordboxError::VerifyFailed(
            "the edited copy still has WAL frames after closing".into(),
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use overtone_library::{ScannedTrack, SyncStatus};
    use overtone_model::ErrorCode;
    use overtone_sync_rekordbox::master_db::fixture;
    use tempfile::TempDir;

    use super::*;

    struct Setup {
        dir: TempDir,
        library: Library,
        db: PathBuf,
        tracks: Vec<PathBuf>,
    }

    /// A library with two tracks in `Dubs/Deep` (one of them unknown to
    /// Rekordbox), and a live-looking master.db with WAL frames in a
    /// `Pioneer/rekordbox` folder.
    fn setup() -> Setup {
        let dir = TempDir::new().expect("tempdir");
        let music = dir.path().join("music");
        let a = music.join("a.flac");
        let b = music.join("b.flac");
        let unknown = music.join("unknown.flac");
        let db = fixture::create_live(
            &dir.path().join("Pioneer/rekordbox"),
            &[
                ("11", a.to_str().expect("utf8")),
                ("12", b.to_str().expect("utf8")),
            ],
        )
        .expect("fixture");
        std::fs::write(db.with_file_name(PLAYLISTS_XML), b"<playlists/>").expect("xml");
        let library = Library::open_in_memory().expect("library");
        let mut ids = Vec::new();
        for track in [&a, &unknown] {
            let (id, _) = library
                .upsert_scanned(&ScannedTrack {
                    path: track.display().to_string(),
                    ..ScannedTrack::default()
                })
                .expect("track");
            ids.push(id);
        }
        let vibe = library
            .create_vibe(&"Dubs/Deep".parse().expect("vibe"))
            .expect("vibe");
        library.assign_vibe(&ids, vibe.id).expect("assign");
        Setup {
            dir,
            library,
            db,
            tracks: vec![a, b, unknown],
        }
    }

    fn apply(setup: &Setup, folders: &SyncFolders) -> Result<RekordboxTagReport, CoreError> {
        apply_rekordbox_tags_with(
            &setup.library,
            Some(&setup.db),
            folders,
            &ProtectedRoots::none(),
            &|_| Ok(()),
        )
    }

    fn tag_names(db: &Path) -> Vec<String> {
        let dir = TempDir::new().expect("tempdir");
        let copy = dir.path().join("master.db");
        std::fs::copy(db, &copy).expect("copy");
        let db = MasterDb::open(&copy).expect("open");
        db.overtone_tags()
            .expect("tags")
            .into_iter()
            .map(|t| t.name)
            .collect()
    }

    #[test]
    fn plans_on_a_copy_without_touching_the_live_files() {
        let setup = setup();
        let folder = setup.db.parent().expect("parent").to_path_buf();
        let before: Vec<_> = std::fs::read_dir(&folder)
            .expect("list")
            .map(|e| e.expect("entry").file_name())
            .collect();
        let fingerprint = LiveFiles::of(&setup.db).expect("fingerprint");
        let plan = plan_rekordbox_tags(&setup.library, Some(&setup.db)).expect("plan");
        assert!(plan.changed && plan.create_category);
        assert_eq!(plan.added, 1);
        assert_eq!(plan.skipped_tracks, [setup.tracks[2].clone()]);
        assert_eq!(plan.tags.len(), 2, "Dubs and Dubs/Deep");
        assert_eq!(LiveFiles::of(&setup.db).expect("fingerprint"), fingerprint);
        let after: Vec<_> = std::fs::read_dir(&folder)
            .expect("list")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(before, after);
    }

    #[test]
    fn swaps_in_the_edited_copy_and_removes_stale_sidecars() {
        let setup = setup();
        let folders = SyncFolders::under(setup.dir.path());
        let wal = sidecar(&setup.db, "-wal");
        let shm = sidecar(&setup.db, "-shm");
        let original = std::fs::read(&setup.db).expect("read");
        let original_wal = std::fs::read(&wal).expect("wal");
        assert!(!original_wal.is_empty());

        let report = apply(&setup, &folders).expect("apply");
        assert!(report.changed && report.created_category);
        assert_eq!(report.created_tags, ["Dubs", "Dubs/Deep"]);
        assert_eq!(report.added, 1);
        assert_eq!(report.skipped_tracks.len(), 1);

        assert!(!wal.exists(), "stale WAL removed");
        assert!(!shm.exists(), "stale shm removed");
        assert!(!sidecar(&setup.db, "-wal.overtone-stale").exists());
        let leftovers: Vec<_> = std::fs::read_dir(setup.db.parent().expect("parent"))
            .expect("list")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        let mut leftovers = leftovers;
        leftovers.sort();
        assert_eq!(leftovers, ["master.db", PLAYLISTS_XML]);

        // The WAL's committed changes made it into the new file.
        let dir = TempDir::new().expect("tempdir");
        let copy = dir.path().join("master.db");
        std::fs::copy(&setup.db, &copy).expect("copy");
        let db = MasterDb::open(&copy).expect("open new");
        assert_eq!(
            db.my_tags_named(fixture::WAL_ONLY_TAG)
                .expect("query")
                .len(),
            1,
            "the WAL's committed changes made it in"
        );
        assert_eq!(
            db.local_usn().expect("usn"),
            fixture::INITIAL_USN + 1 + 2 + 2
        );
        db.close().expect("close");

        // Backups hold all four files, byte for byte.
        let folder = report.backup_dir.expect("backup");
        assert!(folder.starts_with(&folders.backups));
        assert_eq!(
            std::fs::read(folder.join("master.db")).expect("db"),
            original
        );
        assert_eq!(
            std::fs::read(folder.join("master.db-wal")).expect("wal"),
            original_wal
        );
        assert!(folder.join("master.db-shm").exists());
        assert!(folder.join(PLAYLISTS_XML).exists());
        assert_eq!(
            fixture::credential_row(&copy).expect("secret").as_deref(),
            Some(fixture::CREDENTIAL_SECRET)
        );

        // A second run writes nothing.
        let modified = std::fs::metadata(&setup.db).expect("stat").modified().ok();
        let again = apply(&setup, &folders).expect("again");
        assert!(!again.changed && again.backup_dir.is_none());
        assert_eq!(
            std::fs::metadata(&setup.db).expect("stat").modified().ok(),
            modified
        );
        assert_eq!(tag_names(&setup.db), ["Dubs", "Dubs/Deep"]);
        let runs = setup.library.sync_runs(10).expect("runs");
        assert_eq!(runs.len(), 2);
    }

    #[test]
    fn refuses_while_rekordbox_or_its_agent_runs() {
        let setup = setup();
        let folders = SyncFolders::under(setup.dir.path());
        let original = std::fs::read(&setup.db).expect("read");
        for (state, code) in [
            (
                RunningState {
                    app: true,
                    agent: false,
                },
                ErrorCode::DjAppRunning,
            ),
            (
                RunningState {
                    app: false,
                    agent: true,
                },
                ErrorCode::DjAppRunning,
            ),
        ] {
            let err = apply_rekordbox_tags_with(
                &setup.library,
                Some(&setup.db),
                &folders,
                &ProtectedRoots::none(),
                &|_| Ok(overtone_sync_rekordbox::ensure_closed(state)?),
            )
            .expect_err("refused");
            assert_eq!(err.code(), code);
            assert_eq!(
                err.to_string().contains("rekordboxAgent"),
                state.agent && !state.app
            );
        }
        assert_eq!(std::fs::read(&setup.db).expect("read"), original);
        assert!(!folders.backups.exists());
        assert!(sidecar(&setup.db, "-wal").exists());
    }

    #[test]
    fn aborts_when_the_live_file_changes_before_the_swap() {
        let setup = setup();
        let folders = SyncFolders::under(setup.dir.path());
        let db = setup.db.clone();
        let calls = std::cell::Cell::new(0);
        // The second running check happens right before the swap; touch the
        // live WAL then, as Rekordbox would if it started in between.
        let err = apply_rekordbox_tags_with(
            &setup.library,
            Some(&setup.db),
            &folders,
            &ProtectedRoots::none(),
            &|_| {
                calls.set(calls.get() + 1);
                if calls.get() == 2 {
                    let wal = sidecar(&db, "-wal");
                    let mut bytes = std::fs::read(&wal).expect("wal");
                    bytes.extend_from_slice(&[0; 16]);
                    std::fs::write(&wal, bytes).expect("touch");
                }
                Ok(())
            },
        )
        .expect_err("stale");
        assert_eq!(err.code(), ErrorCode::RekordboxDbChanged);
        assert!(sidecar(&setup.db, "-wal").exists(), "live WAL untouched");
        assert!(sidecar(&setup.db, "-shm").exists());
        assert!(tag_names(&setup.db).is_empty(), "live db unchanged");
        let run = &setup.library.sync_runs(1).expect("runs")[0];
        assert_eq!(run.status, SyncStatus::Failed);
    }

    #[test]
    fn refuses_protected_targets_before_reading() {
        let setup = setup();
        let folders = SyncFolders::under(setup.dir.path());
        let roots = ProtectedRoots::new([setup.dir.path().join("Pioneer")]);
        let err =
            apply_rekordbox_tags_with(&setup.library, Some(&setup.db), &folders, &roots, &|_| {
                Ok(())
            })
            .expect_err("protected");
        assert_eq!(err.code(), ErrorCode::ProtectedPath);
        assert!(!folders.backups.exists());
    }

    #[test]
    fn default_path_is_under_pioneer() {
        if let Some(path) = default_master_db_path() {
            assert!(path.ends_with("Library/Pioneer/rekordbox/master.db"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_database_stays_a_link_and_keeps_its_wal_changes() {
        let mut setup = setup();
        let real = setup.db.clone();
        let link = setup.dir.path().join("master.db");
        std::os::unix::fs::symlink(&real, &link).expect("link");
        setup.db = link.clone();
        let folders = SyncFolders::under(setup.dir.path());
        let report = apply(&setup, &folders).expect("apply");
        assert!(report.changed);
        assert!(link.is_symlink());
        assert_eq!(tag_names(&real), ["Dubs", "Dubs/Deep"]);

        let dir = TempDir::new().expect("tempdir");
        let copy = dir.path().join("master.db");
        std::fs::copy(&real, &copy).expect("copy");
        let db = MasterDb::open(&copy).expect("open");
        let from_wal = db.my_tags_named(fixture::WAL_ONLY_TAG).expect("query");
        assert_eq!(from_wal.len(), 1, "changes only in the WAL are kept");
    }
}
