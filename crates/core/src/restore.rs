//! Putting a backup made before a sync back in place.
//!
//! [`plan_restore`] reads the backup and the live files and says what would
//! change. [`apply_restore`] plans again, refuses if the files changed since
//! the preview, and writes through [`crate::dj_write`] like a sync does: the
//! DJ app must be closed, the current state is backed up first, and a crash
//! partway is finished later. So restoring that second backup undoes it.
//!
//! Where files go comes from the kind of backup and its target, never from
//! file paths stored in the backup. See
//! `engineering/decisions/interrupted-writes.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use overtone_fs::backup::BackupManifest;
use overtone_fs::journal::{NewContent, WriteSet};
use overtone_fs::{Digest, FsError, ProtectedRoots};
use overtone_library::{Library, SyncRun};
use overtone_model::{DjApp, ErrorCode, UnixMillis};
use overtone_sync_rekordbox::master_db::{self, MasterDb};
use overtone_sync_rekordbox::{self as rekordbox, PlaylistNode};
use overtone_sync_serato::{self as serato, CrateBackup, CrateChange};
use overtone_sync_traktor as traktor;
use serde::Serialize;
use ts_rs::TS;

use crate::CoreError;
use crate::dj_write::{
    ClosedCheck, SyncFolders, WriteKind, Writer, ensure_app_closed, ensure_closed_for,
};
use crate::rekordbox_db::{
    LiveFiles, NewDb, PLAYLISTS_XML, db_changed, finish_single_file, refuse_rollback_journal, swap,
    working_copy,
};
use crate::sync::{ROOT_FOLDER, file_name, read_existing, serato_changed, single_file};
use crate::traktor::collection_changed;

/// Which backup to restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupRef {
    /// The one made before this run in the sync history.
    Run(i64),
    /// A backup folder, or a file in one.
    Path(PathBuf),
}

/// What restoring does to one crate, tag, playlist, or file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RestoreAction {
    /// It's gone now and comes back.
    BringBack,
    /// It changes back.
    Replace,
    /// It wasn't there then, so it goes.
    Remove,
}

/// One of Overtone's own crates, tags, or playlists that changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct RestoreChange {
    pub name: String,
    pub action: RestoreAction,
    /// Tracks in it now and afterwards, where that's known.
    pub tracks_now: Option<usize>,
    pub tracks_after: Option<usize>,
}

/// What restoring a backup would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct RestorePlan {
    /// The sync the backup was made for, when it's in the history.
    pub run_id: Option<i64>,
    pub app: DjApp,
    /// The folder or file that is restored.
    pub target: String,
    pub backup_path: String,
    pub made_at: Option<UnixMillis>,
    pub size_bytes: u64,
    /// False when everything already matches the backup.
    pub changed: bool,
    /// Whether the app has to be closed first.
    pub app_running: bool,
    pub changes: Vec<RestoreChange>,
    /// Changes made since the backup that would be lost, besides
    /// Overtone's own.
    pub lost: Vec<String>,
    /// Whether the backup doesn't say how the sync left the files, so
    /// `lost` can't tell whether they changed since. One made by an older
    /// version doesn't.
    pub lost_unknown: bool,
    pub notes: Vec<String>,
    /// Identifies the state this preview describes. Pass it to
    /// [`apply_restore`] to restore only if nothing has changed.
    pub token: String,
}

/// What a restore did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct RestoreReport {
    pub app: DjApp,
    pub target: String,
    /// False when everything already matched, in which case nothing was
    /// written.
    pub changed: bool,
    /// The backup folder that was restored.
    pub restored_from: String,
    pub restored_run: Option<i64>,
    /// The state from before the restore. Restore it to undo.
    pub backup_path: Option<String>,
}

/// The backup of one run in the sync history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct SyncBackup {
    pub run_id: i64,
    /// `None` when the backup is no longer there.
    pub size_bytes: Option<u64>,
    /// Whether the run restored a backup rather than syncing.
    pub is_restore: bool,
}

/// The backups of the most recent `limit` runs that made one.
pub fn sync_backups(library: &Library, limit: u32) -> Result<Vec<SyncBackup>, CoreError> {
    Ok(library
        .sync_runs(limit)?
        .into_iter()
        .filter_map(|run| {
            let path = PathBuf::from(run.backup_path.as_ref()?);
            Some(SyncBackup {
                run_id: run.id,
                size_bytes: path.exists().then(|| folder_size(&backup_folder(&path))),
                is_restore: is_restore(&run),
            })
        })
        .collect())
}

/// Whether a run in the history restored a backup.
pub fn is_restore(run: &SyncRun) -> bool {
    run.summary
        .as_deref()
        .and_then(|summary| serde_json::from_str::<serde_json::Value>(summary).ok())
        .is_some_and(|summary| summary.get("restored_from").is_some())
}

fn folder_size(folder: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.metadata().ok())
        .filter(std::fs::Metadata::is_file)
        .map(|metadata| metadata.len())
        .sum()
}

/// The history names the file for backups of a single file, and the folder
/// for the rest.
fn backup_folder(path: &Path) -> PathBuf {
    if path.is_file() {
        return path.parent().unwrap_or(path).to_path_buf();
    }
    path.to_path_buf()
}

/// A backup that was found, before its contents are looked at.
struct Source {
    run: Option<SyncRun>,
    folder: PathBuf,
    manifest: Option<BackupManifest>,
    kind: WriteKind,
    target: PathBuf,
}

fn refuse<T>(why: impl Into<String>) -> Result<T, CoreError> {
    Err(CoreError::Restore(why.into()))
}

impl Source {
    fn find(library: &Library, backup: &BackupRef) -> Result<Self, CoreError> {
        let (run, path) = match backup {
            BackupRef::Run(id) => {
                let Some(run) = library.sync_run(*id)? else {
                    return refuse(format!("there is no sync with ID {id} in the history"));
                };
                let Some(path) = &run.backup_path else {
                    return refuse(format!(
                        "sync {id} has no backup, because it replaced nothing"
                    ));
                };
                let path = PathBuf::from(path);
                (Some(run), path)
            }
            BackupRef::Path(path) => {
                let path =
                    std::path::absolute(path).map_err(|err| FsError::io(path.clone(), err))?;
                (None, path)
            }
        };
        if !path.exists() {
            return refuse(format!("the backup {} isn't there anymore", path.display()));
        }
        let folder = backup_folder(&path);
        let manifest = BackupManifest::read(&folder)?;
        let run = match run {
            Some(run) => Some(run),
            None => find_run(library, &folder)?,
        };
        let (kind, target) = match (&manifest, &run) {
            (Some(manifest), _) => {
                let Some(kind) = WriteKind::ALL
                    .into_iter()
                    .find(|kind| kind.name() == manifest.kind)
                else {
                    return refuse(format!(
                        "{} isn't a backup this version of Overtone can restore",
                        folder.display()
                    ));
                };
                (kind, manifest.target.clone())
            }
            (None, Some(run)) => {
                let target = PathBuf::from(&run.target);
                let kind = match run.app {
                    DjApp::Serato => WriteKind::Serato,
                    DjApp::Traktor => WriteKind::Traktor,
                    DjApp::Rekordbox if target.extension().is_some_and(|ext| ext == "xml") => {
                        WriteKind::RekordboxXml
                    }
                    DjApp::Rekordbox => WriteKind::RekordboxDb,
                };
                (kind, target)
            }
            (None, None) => {
                return refuse(format!(
                    "{} isn't an Overtone backup, or it was made by an older version and isn't in this library's sync history",
                    folder.display()
                ));
            }
        };
        if let Some(run) = &run
            && (run.app != kind.app() || Path::new(&run.target) != target)
        {
            return refuse(format!(
                "the backup in {} doesn't belong to sync {}",
                folder.display(),
                run.id
            ));
        }
        if let Some(manifest) = &manifest {
            manifest.check(&folder)?;
        }
        Ok(Self {
            run,
            folder,
            manifest,
            kind,
            target,
        })
    }

    /// Reads a file of the backup, or fails when it's missing.
    fn file(&self, name: &str) -> Result<Vec<u8>, CoreError> {
        let path = self.folder.join(name);
        match read_existing(&path)? {
            Some(bytes) => Ok(bytes),
            None => Err(FsError::Damaged { path }.into()),
        }
    }

    /// Whether a file still holds what the sync left there. `None` when the
    /// backup doesn't say.
    fn changed_since(&self, name: &str, now: Option<&Digest>) -> Option<bool> {
        let entry = self.manifest.as_ref()?.entry(name)?;
        Some(entry.after.as_ref() != now)
    }
}

/// The run that made the backup in `folder`.
fn find_run(library: &Library, folder: &Path) -> Result<Option<SyncRun>, CoreError> {
    if let Some(run) = library.sync_run_with_backup(&folder.display().to_string())? {
        return Ok(Some(run));
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Ok(None);
    };
    for entry in entries.filter_map(Result::ok) {
        if let Some(run) = library.sync_run_with_backup(&entry.path().display().to_string())? {
            return Ok(Some(run));
        }
    }
    Ok(None)
}

/// What a backup and the live files work out to.
#[derive(Default)]
struct Prepared {
    changes: Vec<RestoreChange>,
    lost: Vec<String>,
    lost_unknown: bool,
    notes: Vec<String>,
    /// `None` when nothing changes.
    write: Option<WriteSet>,
    /// Copies that `write` still reads from.
    work: Vec<tempfile::TempDir>,
}

/// Says what restoring `backup` would change, without writing anything.
pub fn plan_restore(library: &Library, backup: &BackupRef) -> Result<RestorePlan, CoreError> {
    plan_restore_with(library, backup, &ensure_app_closed)
}

/// [`plan_restore`] with an explicit process check.
pub fn plan_restore_with(
    library: &Library,
    backup: &BackupRef,
    closed: ClosedCheck<'_>,
) -> Result<RestorePlan, CoreError> {
    let source = Source::find(library, backup)?;
    let app_running = match ensure_closed_for(source.kind, closed) {
        Ok(()) => false,
        Err(err) if err.code() == ErrorCode::DjAppRunning => true,
        Err(err) => return Err(err),
    };
    let mut prepared = prepare(&source)?;
    if prepared.write.is_some() {
        prepared.notes.extend(general_notes(library, &source)?);
    }
    Ok(RestorePlan {
        run_id: source.run.as_ref().map(|run| run.id),
        app: source.kind.app(),
        target: source.target.display().to_string(),
        backup_path: source.folder.display().to_string(),
        made_at: source
            .manifest
            .as_ref()
            .map(|manifest| manifest.made_at)
            .or(source.run.as_ref().map(|run| run.started_at)),
        size_bytes: folder_size(&source.folder),
        changed: prepared.write.is_some(),
        app_running,
        token: token(&source, prepared.write.as_ref()),
        changes: prepared.changes,
        lost: prepared.lost,
        lost_unknown: prepared.lost_unknown,
        notes: prepared.notes,
    })
}

fn general_notes(library: &Library, source: &Source) -> Result<Vec<String>, CoreError> {
    let mut notes = Vec::new();
    if let Some(run) = &source.run {
        let later = library.count_later_sync_runs(run.app, &run.target, run.id)?;
        if later > 0 {
            notes.push(format!(
                "This also undoes {later} later {} to the same place.",
                if later == 1 { "sync" } else { "syncs" }
            ));
        }
    }
    notes.push(
        "Your vibes in Overtone stay as they are, so the next sync writes them again.".to_owned(),
    );
    Ok(notes)
}

/// Restores `backup`, recording it in the sync history. With the `token` of
/// a preview, only if nothing has changed since.
pub fn apply_restore(
    library: &Library,
    backup: &BackupRef,
    token: Option<&str>,
    roots: &ProtectedRoots,
) -> Result<RestoreReport, CoreError> {
    apply_restore_with(
        library,
        backup,
        token,
        &SyncFolders::standard()?,
        roots,
        &ensure_app_closed,
    )
}

/// [`apply_restore`] with explicit folders and process check.
pub fn apply_restore_with(
    library: &Library,
    backup: &BackupRef,
    expected: Option<&str>,
    folders: &SyncFolders,
    roots: &ProtectedRoots,
    closed: ClosedCheck<'_>,
) -> Result<RestoreReport, CoreError> {
    let source = Source::find(library, backup)?;
    roots.check(&source.target)?;
    ensure_closed_for(source.kind, closed)?;
    let writer = Writer::new(library, folders, roots, closed)?;
    writer.settle_target(&source.target)?;
    let prepared = prepare(&source)?;
    if expected.is_some_and(|expected| expected != token(&source, prepared.write.as_ref())) {
        return Err(CoreError::RestoreChanged);
    }
    let target = source.target.display().to_string();
    let mut report = RestoreReport {
        app: source.kind.app(),
        target: target.clone(),
        changed: false,
        restored_from: source.folder.display().to_string(),
        restored_run: source.run.as_ref().map(|run| run.id),
        backup_path: None,
    };
    let Some(set) = prepared.write else {
        return Ok(report);
    };
    report.changed = true;
    let run = library.start_sync_run(source.kind.app(), &target, false)?;
    let written = ensure_closed_for(source.kind, closed)
        .and_then(|()| writer.write(source.kind, run, &report, true, set))
        .map_err(|err| match source.kind {
            WriteKind::Serato => serato_changed(err),
            WriteKind::RekordboxDb => db_changed(err),
            WriteKind::Traktor => collection_changed(err),
            WriteKind::RekordboxXml => err,
        });
    let written = match written {
        Ok(written) => written,
        Err(err) => return Err(writer.fail(run, err)),
    };
    // The crates are no longer what the last sync wrote.
    if source.kind == WriteKind::Serato {
        library.forget_serato_block_crates(&target)?;
    }
    let saved = written.backup_dir().map(Path::to_path_buf);
    report.backup_path = saved.as_ref().map(|path| path.display().to_string());
    writer.succeed(run, Some(written), saved.as_deref(), &report)?;
    Ok(report)
}

/// A hash of what the live files hold and what they would hold.
fn token(source: &Source, write: Option<&WriteSet>) -> String {
    let mut hasher = blake3::Hasher::new();
    let mut add = |part: &str| {
        hasher.update(&(part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    };
    add(&source.folder.display().to_string());
    if let Some(write) = write {
        for file in &write.files {
            add(&file.path.display().to_string());
            add(file.expected.as_ref().map_or("", |d| &d.blake3));
        }
        for (file, content) in &write.steps {
            add(&file.to_string());
            match content {
                NewContent::Bytes(bytes) => add(&Digest::of_bytes(bytes).blake3),
                NewContent::CopyOf(_) => add("copy"),
                NewContent::Absent => add("absent"),
            }
        }
    }
    hasher.finalize().to_hex().to_string()
}

fn prepare(source: &Source) -> Result<Prepared, CoreError> {
    if let Some(parent) = source.target.parent()
        && !parent.is_dir()
    {
        return refuse(format!(
            "{} isn't there. If it's on another drive, connect it and try again",
            parent.display()
        ));
    }
    match source.kind {
        WriteKind::Serato => prepare_serato(source),
        WriteKind::RekordboxDb => prepare_rekordbox(source),
        WriteKind::RekordboxXml => prepare_xml(source),
        WriteKind::Traktor => prepare_traktor(source),
    }
}

fn prepare_serato(source: &Source) -> Result<Prepared, CoreError> {
    let mut out = Prepared::default();
    let backup = if let Some(manifest) = &source.manifest {
        CrateBackup::read(&source.folder, manifest)?
    } else {
        out.notes.push(
            "An older version of Overtone made this backup, and it only holds the crates that sync changed. Crates it doesn't mention stay as they are.".to_owned(),
        );
        old_crate_backup(source)?
    };
    for (name, bytes) in &backup.crates {
        let Some(Err(err)) = bytes.as_ref().map(|bytes| serato::CrateFile::parse(bytes)) else {
            continue;
        };
        if source.manifest.is_none() {
            return refuse(format!(
                "{name} in the backup can't be read ({err}), so nothing was restored"
            ));
        }
        // It matches its hash, so it was already like this back then.
        out.notes.push(format!(
            "{name} couldn't be read when it was backed up either. It comes back as it was."
        ));
    }
    let restore = serato::plan_restore(&source.target, ROOT_FOLDER, &backup)?;
    if let Some(write) = &restore.write {
        let changed = write
            .files
            .iter()
            .filter(|file| file.backup_name != serato::NEWORDER_FILE)
            .filter(|file| {
                source
                    .changed_since(&file.backup_name, file.expected.as_ref())
                    // A crate made since isn't in the backup's list.
                    .unwrap_or(source.manifest.is_some())
            })
            .count();
        if changed > 0 {
            out.lost.push(format!(
                "Crates under {ROOT_FOLDER}: {changed} changed after that sync"
            ));
        }
    }
    if restore.plan.neworder_changed {
        out.notes.push(
            "The order of Overtone's crates goes back too. The order of your own crates stays."
                .to_owned(),
        );
    }
    out.changes = restore
        .plan
        .crates
        .into_iter()
        .map(|restored| RestoreChange {
            name: serato::parse_crate_filename(&restored.filename)
                .map_or(restored.filename, |segments| segments.join(" / ")),
            action: match restored.change {
                CrateChange::BringBack => RestoreAction::BringBack,
                CrateChange::Replace => RestoreAction::Replace,
                CrateChange::Remove => RestoreAction::Remove,
            },
            tracks_now: restored.tracks_now,
            tracks_after: restored.tracks_after,
        })
        .collect();
    out.lost_unknown = source.manifest.is_none() && restore.write.is_some();
    out.write = restore.write;
    Ok(out)
}

/// Reads a backup without a manifest: the crates that sync replaced or
/// deleted are in the folder, and the history lists the ones it created.
fn old_crate_backup(source: &Source) -> Result<CrateBackup, CoreError> {
    let summary: Option<serde_json::Value> = source
        .run
        .as_ref()
        .and_then(|run| serde_json::from_str(run.summary.as_deref()?).ok());
    let Some(summary) = summary else {
        return refuse(
            "the sync history doesn't say which crates that sync changed, so its backup can't be restored",
        );
    };
    let names = |key: &str| -> Vec<String> {
        summary
            .get(key)
            .and_then(|list| list.as_array())
            .into_iter()
            .flatten()
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect()
    };
    let mut backup = CrateBackup::default();
    for name in names("created") {
        backup.crates.insert(name, None);
    }
    for name in names("updated").into_iter().chain(names("deleted")) {
        if name.contains(['/', '\\']) {
            return refuse(format!(
                "the sync history lists {name:?}, which isn't a crate"
            ));
        }
        let bytes = source.file(&name)?;
        backup.crates.insert(name, Some(bytes));
    }
    backup.neworder = read_existing(&source.folder.join(serato::NEWORDER_FILE))?;
    Ok(backup)
}

/// Overtone's My Tags by name, with the tracks in each.
type Tags = BTreeMap<String, BTreeSet<String>>;

fn overtone_tags(db: &MasterDb) -> Result<Tags, CoreError> {
    let tags = db.overtone_tags()?;
    let ids: Vec<String> = tags.iter().map(|tag| tag.id.clone()).collect();
    let mut assigned = db.tag_assignments(&ids)?;
    Ok(tags
        .into_iter()
        .map(|tag| {
            let rows = assigned.remove(&tag.id).unwrap_or_default();
            (
                tag.name,
                rows.into_iter().map(|row| row.content_id).collect(),
            )
        })
        .collect())
}

/// Lists what differs between two versions of Overtone's tags or playlists.
fn changes<V: PartialEq>(
    now: &BTreeMap<String, V>,
    then: &BTreeMap<String, V>,
    count: impl Fn(&V) -> usize,
) -> Vec<RestoreChange> {
    let names: BTreeSet<&String> = now.keys().chain(then.keys()).collect();
    names
        .into_iter()
        .filter_map(|name| {
            let (now, then) = (now.get(name), then.get(name));
            let action = match (now, then) {
                (None, _) => RestoreAction::BringBack,
                (_, None) => RestoreAction::Remove,
                (now, then) if now == then => return None,
                _ => RestoreAction::Replace,
            };
            Some(RestoreChange {
                name: name.clone(),
                action,
                tracks_now: now.map(&count),
                tracks_after: then.map(&count),
            })
        })
        .collect()
}

/// "Tracks: 3 added, 1 changed", or `None` without any.
fn counted(what: &str, added: usize, changed: usize, removed: usize) -> Option<String> {
    let parts: Vec<String> = [(added, "added"), (changed, "changed"), (removed, "removed")]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, verb)| format!("{count} {verb}"))
        .collect();
    (!parts.is_empty()).then(|| format!("{what}: {}", parts.join(", ")))
}

/// What a table of `master.db` holds, for the ones a DJ would recognize.
fn table_label(table: &str) -> Option<&'static str> {
    Some(match table {
        "djmdContent" => "Tracks",
        "djmdCue" => "Cue points and loops",
        "djmdPlaylist" => "Playlists and folders",
        "djmdSongPlaylist" => "Tracks in playlists",
        "djmdHistory" => "History sessions",
        "djmdSongHistory" => "Tracks in history sessions",
        "djmdMyTag" => "Your own My Tags",
        "djmdSongMyTag" => "Tracks in your own My Tags",
        "djmdHotCueBanklist" => "Hot cue banks",
        "djmdSongHotCueBanklist" => "Hot cues in banks",
        "djmdRelatedTracks" => "Related tracks lists",
        "djmdSongRelatedTracks" => "Tracks in related tracks lists",
        "djmdSampler" => "Sampler lists",
        "djmdSongSampler" => "Tracks in sampler lists",
        _ => return None,
    })
}

fn describe_lost(diff: &master_db::DbDiff) -> Vec<String> {
    let mut lost = Vec::new();
    let mut other = 0;
    for table in &diff.tables {
        match table_label(&table.table) {
            Some(label) => {
                lost.extend(counted(label, table.added, table.changed, table.removed));
            }
            None => other += table.added + table.changed + table.removed,
        }
    }
    if other > 0 {
        lost.push(format!("Other Rekordbox data: {other} changed"));
    }
    lost
}

/// A database with its WAL folded in, in a temporary folder.
struct OneFile {
    dir: tempfile::TempDir,
    path: PathBuf,
    db: MasterDb,
}

fn fold(dir: tempfile::TempDir, path: PathBuf) -> Result<OneFile, CoreError> {
    let db = MasterDb::open(&path)?;
    db.check_integrity()?;
    finish_single_file(db, &path)?;
    // Read from another copy, so nothing touches the one that gets used.
    let reading = dir.path().join("reading.db");
    std::fs::copy(&path, &reading).map_err(|err| FsError::io(&path, err))?;
    let db = MasterDb::open(&reading)?;
    Ok(OneFile { dir, path, db })
}

fn prepare_rekordbox(source: &Source) -> Result<Prepared, CoreError> {
    let mut out = Prepared::default();
    let path = &source.target;
    refuse_rollback_journal(path)?;
    let copy = source.folder.join(file_name(path));
    if !copy.is_file() {
        return Err(FsError::Damaged { path: copy }.into());
    }
    let then = working_copy(&copy)
        .and_then(|(dir, path)| fold(dir, path))
        .map_err(|err| {
            CoreError::Restore(format!(
                "the database in {} can't be restored: {err}",
                source.folder.display()
            ))
        })?;
    let playlists = read_existing(&source.folder.join(PLAYLISTS_XML))?;

    let live = LiveFiles::of(path)?;
    let mut now = None;
    if live.db.is_some() {
        let (dir, copy) = live.working_copy(path)?;
        match fold(dir, copy) {
            Ok(folded) => now = Some(folded),
            Err(_) => out.lost.push(
                "Overtone can't read the current database, so it can't tell what changed since the backup"
                    .to_owned(),
            ),
        }
    }
    let new_playlists =
        playlists.filter(|xml| live.playlists.as_ref() != Some(&Digest::of_bytes(xml)));
    if live.db == Digest::of_file(&then.path)? && !live.has_wal_changes() && new_playlists.is_none()
    {
        return Ok(out);
    }

    let tags = now
        .as_ref()
        .map(|now| overtone_tags(&now.db))
        .transpose()?
        .unwrap_or_default();
    out.changes = changes(&tags, &overtone_tags(&then.db)?, BTreeSet::len);
    if let Some(now) = &now {
        let diff = master_db::compare(&now.db, &then.db)?;
        out.lost = describe_lost(&diff);
        if diff.schema_changed {
            out.notes.push(
                "Rekordbox changed the database's format since, most likely in an update. It may convert it again the next time you open it."
                    .to_owned(),
            );
        }
    }
    let new = NewDb {
        folded: now
            .as_ref()
            .filter(|_| live.has_wal_changes())
            .map(|now| now.path.as_path()),
        edited: &then.path,
        playlists: new_playlists,
    };
    out.write = Some(swap(path, &live, new));
    out.work.push(then.dir);
    out.work.extend(now.map(|now| now.dir));
    Ok(out)
}

fn prepare_xml(source: &Source) -> Result<Prepared, CoreError> {
    let mut out = Prepared::default();
    let bytes = source.file(&file_name(&source.target))?;
    let document = |bytes: &[u8]| rekordbox::parse_xml(&String::from_utf8_lossy(bytes));
    let then = match document(&bytes) {
        Ok(then) => then,
        Err(err) => return refuse(format!("the file in the backup can't be restored: {err}")),
    };
    let existing = read_existing(&source.target)?;
    if existing.as_ref() == Some(&bytes) {
        return Ok(out);
    }
    let digest = existing.as_deref().map(Digest::of_bytes);
    if existing.is_some() {
        match source.changed_since(&file_name(&source.target), digest.as_ref()) {
            Some(true) => out
                .lost
                .push("The file changed after that export".to_owned()),
            Some(false) => {}
            None => out.lost_unknown = true,
        }
    }
    let mut now_playlists = BTreeMap::new();
    let mut then_playlists = BTreeMap::new();
    collect(&then.playlists, "", &mut then_playlists);
    if let Some(now) = existing.as_deref().and_then(|bytes| document(bytes).ok()) {
        collect(&now.playlists, "", &mut now_playlists);
    }
    out.changes = changes(&now_playlists, &then_playlists, Vec::len);
    out.notes
        .push("Import the file in Rekordbox again to see the change there.".to_owned());
    out.write = Some(single_file(
        WriteKind::RekordboxXml,
        &source.target,
        existing.as_deref(),
        bytes,
    ));
    Ok(out)
}

fn collect(nodes: &[PlaylistNode], prefix: &str, out: &mut BTreeMap<String, Vec<u32>>) {
    for node in nodes {
        let path = if prefix.is_empty() {
            node.name().to_owned()
        } else {
            format!("{prefix} / {}", node.name())
        };
        match node {
            PlaylistNode::Folder { children, .. } => collect(children, &path, out),
            PlaylistNode::Playlist { track_ids, .. } => {
                out.insert(path, track_ids.clone());
            }
        }
    }
}

fn prepare_traktor(source: &Source) -> Result<Prepared, CoreError> {
    let mut out = Prepared::default();
    let bytes = source.file(&file_name(&source.target))?;
    let read = |bytes: &[u8]| traktor::scan(bytes).and_then(|_| traktor::summarize(bytes));
    let then = match read(&bytes) {
        Ok(then) => then,
        Err(err) => {
            return refuse(format!(
                "the collection in the backup can't be restored: {err}"
            ));
        }
    };
    let existing = read_existing(&source.target)?;
    if existing.as_ref() == Some(&bytes) {
        return Ok(out);
    }
    let named = |summary: &traktor::CollectionSummary| -> BTreeMap<String, (usize, [u8; 32])> {
        summary
            .overtone_playlists
            .iter()
            .map(|(path, contents)| (path.join(" / "), *contents))
            .collect()
    };
    let now = existing.as_deref().map(read).transpose();
    match &now {
        Ok(Some(now)) => {
            out.changes = changes(&named(now), &named(&then), |(tracks, _)| *tracks);
            let tracks = traktor::count_changes(&now.entries, &then.entries);
            let playlists = traktor::count_changes(&now.playlists, &then.playlists);
            for (what, counts) in [("Tracks", tracks), ("Your own playlists", playlists)] {
                out.lost
                    .extend(counted(what, counts.added, counts.changed, counts.removed));
            }
            if now.rest != then.rest {
                out.lost
                    .push("Sorting and other settings saved with the collection".to_owned());
            }
        }
        Ok(None) => out.changes = changes(&BTreeMap::new(), &named(&then), |(tracks, _)| *tracks),
        Err(_) => out.lost.push(
            "Overtone can't read the current collection, so it can't tell what changed since the backup"
                .to_owned(),
        ),
    }
    out.write = Some(single_file(
        WriteKind::Traktor,
        &source.target,
        existing.as_deref(),
        bytes,
    ));
    Ok(out)
}
