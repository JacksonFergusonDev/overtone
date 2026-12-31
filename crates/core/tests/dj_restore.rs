//! Interrupted writes and restores of DJ software data, for every app: a
//! sync, a recovery, or a restore that stops at any step ends exactly in the
//! state before or after it.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use overtone_core::CoreError;
use overtone_core::dj_write::{
    InterruptedState, InterruptedWrite, SyncFolders, interrupted_writes_with, keep_current_with,
    recover_with,
};
use overtone_core::rekordbox_db::{apply_rekordbox_tags_with, plan_rekordbox_tags};
use overtone_core::restore::{
    BackupRef, RestoreAction, RestorePlan, RestoreReport, apply_restore_with, plan_restore_with,
    sync_backups,
};
use overtone_core::sync::{
    apply_serato_with, export_rekordbox_xml_with, plan_rekordbox_export, plan_serato,
};
use overtone_core::traktor::{apply_traktor_sync_with, plan_traktor_sync};
use overtone_fs::ProtectedRoots;
use overtone_fs::backup::MANIFEST_NAME;
use overtone_fs::faults::{Fault, Run, run, run_while, run_while_in_window};
use overtone_library::{Library, ScannedTrack, SyncRun, SyncStatus};
use overtone_model::{DjApp, ErrorCode};
use overtone_sync_rekordbox::RekordboxError;
use overtone_sync_rekordbox::master_db::fixture::AppSession;
use overtone_sync_rekordbox::master_db::{self, MasterDb, fixture};
use overtone_sync_serato::{CrateFile, NewOrder, SeratoError};
use overtone_sync_traktor as traktor;
use tempfile::TempDir;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Serato,
    RekordboxDb,
    RekordboxXml,
    Traktor,
}

const TARGETS: [Target; 4] = [
    Target::Serato,
    Target::RekordboxDb,
    Target::RekordboxXml,
    Target::Traktor,
];

type Files = BTreeMap<String, Vec<u8>>;

/// A library whose vibes differ from what one DJ app holds, which also has
/// data of its own.
struct World {
    target: Target,
    library: Library,
    folders: SyncFolders,
    /// The folder with the app's data.
    data: PathBuf,
    /// What the sync history calls the target.
    path: PathBuf,
    /// Deleted with the world.
    dir: Option<TempDir>,
}

#[allow(
    clippy::unnecessary_wraps,
    reason = "it stands in for a check that can fail"
)]
fn open(_: DjApp) -> Result<(), CoreError> {
    Ok(())
}

fn running(app: DjApp) -> Result<(), CoreError> {
    Err(match app {
        DjApp::Serato => SeratoError::SeratoRunning.into(),
        DjApp::Rekordbox => RekordboxError::AppRunning.into(),
        DjApp::Traktor => traktor::TraktorError::AppRunning.into(),
    })
}

fn collection(files: &[&Path]) -> String {
    let entries: String = files
        .iter()
        .map(|file| {
            let l = traktor::location_for(file, traktor::DEFAULT_STARTUP_VOLUME).expect("location");
            format!(
                "<ENTRY TITLE=\"{}\"><LOCATION DIR=\"{}\" FILE=\"{}\" VOLUME=\"{}\" VOLUMEID=\"x\"></LOCATION></ENTRY>\n",
                l.file, l.dir, l.file, l.volume
            )
        })
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n<NML VERSION=\"20\"><HEAD COMPANY=\"www.native-instruments.com\" PROGRAM=\"Traktor Pro 4\"></HEAD>\n<COLLECTION ENTRIES=\"{}\">{entries}</COLLECTION>\n<PLAYLISTS><NODE TYPE=\"FOLDER\" NAME=\"$ROOT\"><SUBNODES COUNT=\"1\"><NODE TYPE=\"PLAYLIST\" NAME=\"Mine\"><PLAYLIST ENTRIES=\"0\" TYPE=\"LIST\" UUID=\"0a1b2c3d4e5f60718293a4b5c6d7e8f9\"></PLAYLIST>\n</NODE>\n</SUBNODES>\n</NODE>\n</PLAYLISTS>\n<INDEXING></INDEXING>\n</NML>\n",
        files.len()
    )
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn crate_with(track: &str) -> Vec<u8> {
    let mut file = CrateFile::new();
    file.set_track_paths(&[track.to_owned()]);
    file.to_bytes().expect("crate")
}

/// Every file under `data` but `-shm`.
fn files_in(data: &Path) -> Files {
    fn walk(root: &Path, dir: &Path, out: &mut Files) {
        for entry in std::fs::read_dir(dir).expect("list") {
            let path = entry.expect("entry").path();
            let name = path
                .strip_prefix(root)
                .expect("inside")
                .display()
                .to_string();
            if path.is_dir() {
                walk(root, &path, out);
            } else if !name.ends_with("-shm") {
                out.insert(name, std::fs::read(&path).expect("read"));
            }
        }
    }
    let mut out = Files::new();
    walk(data, data, &mut out);
    out
}

impl World {
    fn new(target: Target) -> Self {
        let dir = TempDir::new().expect("tempdir");
        let mut world = Self::at(target, &dir.path().canonicalize().expect("canonical"));
        world.dir = Some(dir);
        world
    }

    /// Opens the world in `dir`, creating it the first time.
    fn at(target: Target, dir: &Path) -> Self {
        fixture::use_fast_keys();
        let data = dir.join("data");
        let fresh = !data.exists();
        let library = Library::open(&dir.join("library.sqlite")).expect("library");
        // These don't exist, and syncing doesn't look.
        let music = Path::new("/Overtone test music");
        let (a, b) = (music.join("a.mp3"), music.join("b.mp3"));
        if fresh {
            std::fs::create_dir_all(&data).expect("mkdir");
            let mut ids = Vec::new();
            for path in [&a, &b] {
                let scanned = ScannedTrack {
                    path: path.display().to_string(),
                    ..ScannedTrack::default()
                };
                ids.push(library.upsert_scanned(&scanned).expect("track").0);
            }
            for (vibe, tracks) in [("Dubs", &ids[..1]), ("Dubs/Deep", &ids[..])] {
                let vibe = library
                    .create_vibe(&vibe.parse().expect("vibe"))
                    .expect("vibe");
                library.assign_vibe(tracks, vibe.id).expect("assign");
            }
        }
        let path = match target {
            Target::Serato => {
                let folder = data.join("_Serato_");
                if fresh {
                    let crates = folder.join("Subcrates");
                    std::fs::create_dir_all(&crates).expect("mkdir");
                    let mut order =
                        NewOrder::parse(&utf16("[begin record]\n[end record]\n")).expect("order");
                    for name in ["Mine", "Overtone", "Overtone%%Dubs", "Overtone%%Old"] {
                        std::fs::write(crates.join(format!("{name}.crate")), crate_with(name))
                            .expect("crate");
                        order.insert(name);
                    }
                    std::fs::write(folder.join("neworder.pref"), order.to_bytes()).expect("order");
                }
                folder
            }
            Target::RekordboxDb => {
                if fresh {
                    for entry in std::fs::read_dir(live_db(&a, &b)).expect("list") {
                        let from = entry.expect("entry").path();
                        std::fs::copy(&from, data.join(from.file_name().expect("name")))
                            .expect("copy");
                    }
                    std::fs::write(data.join("masterPlaylists6.xml"), b"<playlists/>")
                        .expect("xml");
                }
                data.join("master.db")
            }
            Target::RekordboxXml => {
                let path = data.join("rekordbox.xml");
                if fresh {
                    let empty = overtone_sync_rekordbox::RekordboxXml::default();
                    std::fs::write(&path, overtone_sync_rekordbox::to_xml(&empty)).expect("xml");
                }
                path
            }
            Target::Traktor => {
                let path = data.join("collection.nml");
                if fresh {
                    std::fs::write(&path, collection(&[&a, &b])).expect("nml");
                }
                path
            }
        };
        Self {
            target,
            library,
            folders: SyncFolders::under(&dir.join("app")),
            data,
            path,
            dir: None,
        }
    }

    fn sync(&self) -> Result<(), CoreError> {
        self.sync_with(&ProtectedRoots::none(), &open)
    }

    fn sync_with(
        &self,
        roots: &ProtectedRoots,
        closed: &dyn Fn(DjApp) -> Result<(), CoreError>,
    ) -> Result<(), CoreError> {
        let (library, path, folders) = (&self.library, Some(&*self.path), &self.folders);
        match self.target {
            Target::Serato => {
                let plans = plan_serato(library, path)?;
                apply_serato_with(library, &plans, folders, roots, closed).map(drop)
            }
            Target::RekordboxDb => {
                apply_rekordbox_tags_with(library, path, folders, roots, closed).map(drop)
            }
            Target::RekordboxXml => {
                export_rekordbox_xml_with(library, path, folders, roots).map(drop)
            }
            Target::Traktor => {
                apply_traktor_sync_with(library, path, folders, roots, closed).map(drop)
            }
        }
    }

    fn recover(&self) -> Vec<InterruptedWrite> {
        self.recover_while(&open)
    }

    fn recover_while(
        &self,
        closed: &dyn Fn(DjApp) -> Result<(), CoreError>,
    ) -> Vec<InterruptedWrite> {
        recover_with(
            &self.library,
            &self.folders,
            &ProtectedRoots::none(),
            closed,
            None,
        )
        .expect("recover")
    }

    fn preview(&self, backup: &BackupRef) -> RestorePlan {
        plan_restore_with(&self.library, backup, &open).expect("preview")
    }

    fn restore(&self, backup: &BackupRef) -> Result<RestoreReport, CoreError> {
        apply_restore_with(
            &self.library,
            backup,
            None,
            &self.folders,
            &ProtectedRoots::none(),
            &open,
        )
    }

    /// Every file of the app. SQLite rebuilds `-shm`, so it doesn't count.
    fn files(&self) -> Files {
        files_in(&self.data)
    }

    /// Whether the app holds exactly what the vibes say, plus its own data.
    fn is_synced(&self) -> bool {
        let path = Some(&*self.path);
        match self.target {
            Target::Serato => {
                !plan_serato(&self.library, path).expect("plan")[0].has_changes()
                    && self.data.join("_Serato_/Subcrates/Mine.crate").exists()
            }
            Target::RekordboxDb => {
                !plan_rekordbox_tags(&self.library, path)
                    .expect("plan")
                    .changed
                    && has_wal_tag(&self.path)
                    && !self.data.join("master.db-wal").exists()
            }
            Target::RekordboxXml => {
                !plan_rekordbox_export(&self.library, path)
                    .expect("plan")
                    .changed
            }
            Target::Traktor => {
                !plan_traktor_sync(&self.library, path)
                    .expect("plan")
                    .changed
                    && std::fs::read_to_string(&self.path)
                        .expect("read")
                        .contains("NAME=\"Mine\"")
            }
        }
    }

    fn runs(&self) -> Vec<SyncRun> {
        self.library.sync_runs(20).expect("runs")
    }

    fn last_run(&self) -> SyncRun {
        self.runs().remove(0)
    }

    fn journals(&self) -> usize {
        std::fs::read_dir(&self.folders.journal).map_or(0, |list| {
            list.filter(|e| e.as_ref().expect("entry").path().is_dir())
                .count()
        })
    }

    /// Whether the write in progress got as far as its journal.
    fn is_decided(&self) -> bool {
        std::fs::read_dir(&self.folders.journal)
            .expect("list")
            .any(|e| e.expect("entry").path().join("journal.json").exists())
    }

    /// Changes the app's own data, as using it would.
    fn use_app(&self) {
        match self.target {
            Target::Serato => std::fs::write(
                self.data.join("_Serato_/Subcrates/Overtone%%Dubs.crate"),
                crate_with("later"),
            )
            .expect("write"),
            Target::RekordboxDb => fixture::add_user_tag(&self.path, "Later").expect("tag"),
            Target::RekordboxXml | Target::Traktor => {
                let text = std::fs::read_to_string(&self.path).expect("read");
                let text = text
                    .replace("Name=\"ROOT\"", "Name=\"ROOT\" Later=\"1\"")
                    .replace("NAME=\"Mine\"", "NAME=\"Later\"");
                std::fs::write(&self.path, text).expect("write");
            }
        }
    }

    fn data_of_backup(&self) -> PathBuf {
        let path = PathBuf::from(self.last_run().backup_path.expect("backup"));
        if path.is_file() {
            path.parent().expect("folder").to_path_buf()
        } else {
            path
        }
    }
}

/// A folder with a `master.db` that has changes in its WAL, made once.
fn live_db(a: &Path, b: &Path) -> &'static Path {
    static DIR: OnceLock<TempDir> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = TempDir::new().expect("tempdir");
        let paths = [a.display().to_string(), b.display().to_string()];
        fixture::create_live(dir.path(), &[("11", &paths[0]), ("12", &paths[1])]).expect("fixture");
        dir
    })
    .path()
}

/// A copy of the database that can be opened without touching it.
fn opened(path: &Path) -> (TempDir, MasterDb) {
    let dir = TempDir::new().expect("tempdir");
    let copy = dir.path().join("master.db");
    std::fs::copy(path, &copy).expect("copy");
    let wal = path.with_file_name("master.db-wal");
    if wal.exists() {
        std::fs::copy(&wal, dir.path().join("master.db-wal")).expect("copy");
    }
    let db = MasterDb::open(&copy).expect("open");
    (dir, db)
}

fn has_wal_tag(path: &Path) -> bool {
    let (_dir, db) = opened(path);
    let tags = db.my_tags_named(fixture::WAL_ONLY_TAG).expect("query");
    tags.len() == 1
}

/// The state after an interruption and a recovery: no loose ends, and all or
/// nothing. Returns whether the write happened.
fn assert_settled(world: &World, before: &Files, at: &str) -> bool {
    assert_eq!(world.journals(), 0, "{at}");
    let files = world.files();
    let stray: Vec<_> = files.keys().filter(|name| name.contains(".tmp")).collect();
    assert!(stray.is_empty(), "{at}: {stray:?}");
    assert!(
        world.runs().iter().all(|r| r.status != SyncStatus::Running),
        "{at}"
    );
    if &files == before {
        return false;
    }
    assert!(world.is_synced(), "{at}: neither before nor after");
    true
}

/// How many steps a sync takes, and the first after which it is decided.
fn steps_of_a_sync(target: Target) -> (usize, usize) {
    static STEPS: Mutex<Vec<(Target, usize, usize)>> = Mutex::new(Vec::new());
    let mut known = STEPS.lock().expect("steps");
    if let Some((_, steps, decided)) = known.iter().find(|(other, ..)| *other == target) {
        return (*steps, *decided);
    }
    let Run::Returned(result, steps) = run(usize::MAX, Fault::Crash, || World::new(target).sync())
    else {
        panic!("no crash was asked for");
    };
    result.expect("sync");
    let (mut decided, mut end) = (0, steps - 1);
    while decided < end {
        let middle = usize::midpoint(decided, end);
        let (world, _) = crashed_sync(target, middle).expect("a step");
        // Just before the end, the journal is gone again.
        if world.is_decided() || world.last_run().status == SyncStatus::Succeeded {
            end = middle;
        } else {
            decided = middle + 1;
        }
    }
    known.push((target, steps, decided));
    (steps, decided)
}

/// Runs `test` for each number on a few threads.
fn in_parallel(numbers: impl Iterator<Item = usize>, test: impl Fn(usize) + Sync) {
    let numbers = Mutex::new(numbers.collect::<Vec<_>>());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let Some(at) = numbers.lock().expect("numbers").pop() else {
                        return;
                    };
                    test(at);
                }
            });
        }
    });
}

/// Syncs in a new world, crashing at step `at`. `None` once there are no more
/// steps.
fn crashed_sync(target: Target, at: usize) -> Option<(World, Files)> {
    let world = World::new(target);
    let before = world.files();
    match run(at, Fault::Crash, || world.sync()) {
        Run::Returned(result, _) => {
            result.expect("sync");
            assert!(world.is_synced());
            None
        }
        Run::Crashed => Some((world, before)),
    }
}

#[test]
fn a_sync_that_crashes_at_any_step_ends_before_or_after_it() {
    for target in TARGETS {
        let (undone, finished) = (AtomicUsize::new(0), AtomicUsize::new(0));
        in_parallel(0..steps_of_a_sync(target).0, |at| {
            let (world, before) = crashed_sync(target, at).expect("a step");
            let name = format!("{target:?} at {at}");
            if target == Target::RekordboxDb {
                assert!(has_wal_tag(&world.path), "{name}: whole at every step");
            }
            world.recover();
            let done = assert_settled(&world, &before, &name);
            let run = world.last_run();
            assert_eq!(run.status == SyncStatus::Succeeded, done, "{name}");
            assert_eq!(run.backup_path.is_some(), done, "{name}");
            let settled = world.files();
            assert_eq!(world.recover(), [], "{name}: nothing left to do");
            assert_eq!(world.files(), settled, "{name}");
            let count = if done { &finished } else { &undone };
            count.fetch_add(1, Ordering::Relaxed);
        });
        let (undone, finished) = (undone.into_inner(), finished.into_inner());
        println!("{target:?}: {undone} steps before the decision, {finished} after");
        assert!(
            undone > 2 && finished > 4,
            "{target:?}: {undone} {finished}"
        );
    }
}

#[test]
fn a_recovery_that_crashes_at_any_step_can_run_again() {
    for target in TARGETS {
        let (steps, decided) = steps_of_a_sync(target);
        // Recovery starts from these. Before the decision there is nothing
        // to recover, and after it the start only sets how much is left.
        let starts = match target {
            Target::RekordboxDb => vec![decided, decided + 9],
            _ => vec![decided, usize::midpoint(decided, steps), steps - 1],
        };
        for at in starts {
            let recovery = |again| {
                let (world, before) = crashed_sync(target, at).expect("a step");
                let stopped = run(again, Fault::Crash, || world.recover());
                (world, before, stopped)
            };
            let Run::Returned(_, reached) = recovery(usize::MAX).2 else {
                panic!("no crash was asked for");
            };
            in_parallel(0..reached, |again| {
                let (world, before, stopped) = recovery(again);
                assert!(matches!(stopped, Run::Crashed));
                world.recover();
                let done = assert_settled(&world, &before, &format!("{target:?} at {at}, {again}"));
                assert!(done, "{target:?} at {at}, {again}");
            });
        }
    }
}

#[test]
fn a_write_error_at_any_step_puts_everything_back() {
    for target in TARGETS {
        for fault in [Fault::Fail, Fault::FailFromHere] {
            in_parallel(0..steps_of_a_sync(target).0, |at| {
                let world = World::new(target);
                let before = world.files();
                let Run::Returned(result, _) = run(at, fault, || world.sync()) else {
                    panic!("no crash was asked for");
                };
                let name = format!("{target:?} {fault:?} at {at}");
                let partway =
                    matches!(&result, Err(err) if err.code() == ErrorCode::SyncInterrupted);
                if result.is_err() && !partway {
                    assert_eq!(world.files(), before, "{name}");
                }
                assert!(!partway || fault == Fault::FailFromHere, "{name}");
                world.recover();
                let done = assert_settled(&world, &before, &name);
                assert!(partway || done == result.is_ok(), "{name}");
                let recorded = world.last_run().status == SyncStatus::Succeeded;
                assert_eq!(recorded, done, "{name}");
            });
        }
    }
}

#[test]
fn restoring_undoes_a_sync_and_restoring_again_redoes_it() {
    for target in TARGETS {
        let world = World::new(target);
        let before = world.files();
        world.sync().expect("sync");
        let synced = world.files();
        assert_ne!(before, synced, "{target:?}");
        let first = world.last_run();

        let plan = world.preview(&BackupRef::Run(first.id));
        assert!(plan.changed && !plan.changes.is_empty(), "{plan:?}");
        assert!(plan.lost.is_empty() && !plan.lost_unknown, "{target:?}");
        assert_eq!(
            world.files(),
            synced,
            "{target:?}: a preview writes nothing"
        );
        assert_eq!(world.runs().len(), 1);

        let report = world.restore(&BackupRef::Run(first.id)).expect("restore");
        assert!(report.changed);
        assert_eq!(report.restored_run, Some(first.id));
        if target == Target::RekordboxDb {
            // The same database, with its WAL folded in.
            let (_a, now) = opened(&world.path);
            assert!(now.overtone_tags().expect("tags").is_empty());
            let (_b, then) = opened(&PathBuf::from(&report.restored_from).join("master.db"));
            assert!(master_db::compare(&now, &then).expect("compare").is_empty());
            assert!(has_wal_tag(&world.path));
        } else {
            assert_eq!(world.files(), before, "{target:?}: byte for byte");
        }
        assert!(!world.preview(&BackupRef::Run(first.id)).changed);
        assert!(
            !world
                .restore(&BackupRef::Run(first.id))
                .expect("again")
                .changed
        );
        assert_eq!(world.runs().len(), 2, "nothing to do leaves no history");

        let second = world.last_run();
        let backups = sync_backups(&world.library, 10).expect("backups");
        let kinds: Vec<_> = backups.iter().map(|b| (b.run_id, b.is_restore)).collect();
        assert_eq!(kinds, [(second.id, true), (first.id, false)]);
        assert!(
            backups
                .iter()
                .all(|b| b.size_bytes.is_some_and(|size| size > 0))
        );

        // The restore's own backup, found by its folder.
        let folder = world.data_of_backup();
        world.restore(&BackupRef::Path(folder)).expect("redo");
        assert_eq!(world.files(), synced, "{target:?}: the sync is back");
    }
}

#[test]
fn a_restore_that_crashes_at_any_step_ends_before_or_after_it() {
    for target in TARGETS {
        let finished = AtomicUsize::new(0);
        let restore = |at| {
            let world = World::new(target);
            world.sync().expect("sync");
            let synced = world.files();
            let backup = BackupRef::Run(world.last_run().id);
            let stopped = run(at, Fault::Crash, || world.restore(&backup).map(drop));
            (world, synced, backup, stopped)
        };
        let Run::Returned(result, steps) = restore(usize::MAX).3 else {
            panic!("no crash was asked for");
        };
        result.expect("restore");
        in_parallel(0..steps, |at| {
            let (world, synced, backup, _) = restore(at);
            let name = format!("{target:?} at {at}");
            let found = world.recover();
            assert!(found.iter().all(|write| write.restoring), "{name}");
            assert_eq!(world.journals(), 0, "{name}");
            let done = world.files() != synced;
            if done {
                assert!(!world.preview(&backup).changed, "{name}: neither");
                finished.fetch_add(1, Ordering::Relaxed);
            }
            let restored = overtone_core::restore::is_restore(&world.last_run());
            assert_eq!(restored, done, "{name}");
        });
        let finished = finished.into_inner();
        assert!(finished > 4, "{target:?}: {finished}");
    }
}

/// What a write that a DJ app interferes with is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Job {
    Sync,
    Restore,
    Recovery,
}

impl Job {
    const ALL: [Self; 3] = [Self::Sync, Self::Restore, Self::Recovery];

    /// A world where the job is next.
    fn world(self, target: Target) -> World {
        match self {
            Self::Sync => World::new(target),
            Self::Restore => {
                let world = World::new(target);
                world.sync().expect("sync");
                if target == Target::RekordboxDb {
                    fixture::leave_wal(&world.path).expect("wal");
                }
                world
            }
            Self::Recovery => {
                let (_, decided) = steps_of_a_sync(target);
                crashed_sync(target, decided).expect("a step").0
            }
        }
    }

    /// How many files it replaces or deletes, one by one.
    fn changes_to_rekordbox(self) -> usize {
        let world = self.world(Target::RekordboxDb);
        run_while_in_window(usize::MAX, || {}, || self.run(&world, &open)).1
    }

    /// Runs it. Recovery that isn't finished counts as an error too.
    fn run(
        self,
        world: &World,
        closed: &dyn Fn(DjApp) -> Result<(), CoreError>,
    ) -> Result<(), CoreError> {
        match self {
            Self::Sync => world.sync_with(&ProtectedRoots::none(), closed),
            Self::Restore => apply_restore_with(
                &world.library,
                &BackupRef::Run(world.last_run().id),
                None,
                &world.folders,
                &ProtectedRoots::none(),
                closed,
            )
            .map(drop),
            Self::Recovery => {
                let found = world.recover_while(closed);
                match found.iter().find(|found| !found.state.is_settled()) {
                    Some(found) => Err(CoreError::Interrupted(found.message.clone())),
                    None => Ok(()),
                }
            }
        }
    }
}

/// Fails when a database is damaged or misses a tag that Rekordbox added.
fn assert_has_session(path: &Path, tags: usize, what: &str) {
    let (_dir, db) = opened(path);
    db.check_integrity()
        .unwrap_or_else(|err| panic!("{what}: {err}"));
    let older = db.my_tags_named(fixture::WAL_ONLY_TAG).expect("query");
    assert_eq!(older.len(), 1, "{what}: older changes are gone");
    let every = (tags / 5).max(1);
    for number in (1..=tags).filter(|n| n % every == 0 || n + 3 > tags) {
        let found = db.my_tags_named(&AppSession::tag(number)).expect("query");
        assert_eq!(found.len(), 1, "{what}: tag {number} of {tags} is gone");
    }
}

/// Rekordbox opens the live database at every point of a job. The process
/// check either sees it or doesn't, since the check can be wrong.
fn rekordbox_opens_during(job: Job) {
    let target = Target::RekordboxDb;
    {
        let points = {
            let world = job.world(target);
            run_while(usize::MAX, || {}, || job.run(&world, &open)).1
        };
        assert!(points > 5, "{job:?}: {points}");
        for (rows, noticed) in [(400, false), (0, false), (0, true)] {
            let partway = AtomicUsize::new(0);
            in_parallel(0..points, |at| {
                let what = format!("{job:?} at {at}, {rows} rows, noticed: {noticed}");
                let world = job.world(target);
                let session = Rc::new(RefCell::new(None));
                let is_open = Rc::new(Cell::new(false));
                let intrude = {
                    let (session, is_open, path) =
                        (session.clone(), is_open.clone(), world.path.clone());
                    move || {
                        let mut app = AppSession::open(&path).expect("open");
                        app.add_tags(rows).expect("write");
                        session.replace(Some(app));
                        is_open.set(true);
                    }
                };
                let closed = |app| {
                    if noticed && is_open.get() {
                        return running(app);
                    }
                    Ok(())
                };
                let result = run_while(at, intrude, || job.run(&world, &closed)).0;
                let what = format!("{what}: {result:?}");
                if let Err(err) = &result
                    && err.code() == ErrorCode::SyncInterrupted
                {
                    partway.fetch_add(1, Ordering::Relaxed);
                    assert_eq!(world.journals(), 1, "{what}");
                    assert_eq!(world.last_run().status, SyncStatus::Running, "{what}");
                }

                // It goes on working, then quits.
                let mut app: AppSession = session.take().expect("it opened");
                app.add_tags(3)
                    .unwrap_or_else(|err| panic!("{what}: {err}"));
                app.close().unwrap_or_else(|err| panic!("{what}: {err}"));
                is_open.set(false);
                if result.is_err() {
                    assert_has_session(&world.path, rows + 3, &what);
                }
                world.recover();
                assert_has_session(&world.path, rows + 3, &what);
                if result.is_ok() {
                    let (_dir, db) = opened(&world.path);
                    let tags = db.overtone_tags().expect("tags").len();
                    assert_eq!(tags > 0, job != Job::Restore, "{what}");
                    assert_eq!(world.journals(), 0, "{what}");
                }
            });
            assert!(partway.into_inner() > 2, "{job:?} {rows} {noticed}");
        }
    }
}

#[test]
fn rekordbox_opening_the_database_during_a_sync_loses_nothing() {
    rekordbox_opens_during(Job::Sync);
}

#[test]
fn rekordbox_opening_the_database_during_a_restore_loses_nothing() {
    rekordbox_opens_during(Job::Restore);
}

#[test]
fn rekordbox_opening_the_database_during_a_recovery_loses_nothing() {
    rekordbox_opens_during(Job::Recovery);
}

/// The one moment nothing can guard: Rekordbox opens after the last check
/// and before the change. That is seen right after, so it's never called a
/// success, and the journal and the backup stay.
#[test]
fn rekordbox_opening_right_before_a_change_is_never_a_success() {
    for job in Job::ALL {
        let changes = job.changes_to_rekordbox();
        assert!(changes > 2, "{job:?}: {changes}");
        for at in 0..changes {
            let world = job.world(Target::RekordboxDb);
            let session = Rc::new(RefCell::new(None));
            let intrude = {
                let (session, path) = (session.clone(), world.path.clone());
                move || {
                    let mut app = AppSession::open(&path).expect("open");
                    app.add_tags(5).expect("write");
                    session.replace(Some(app));
                }
            };
            // The process check misses it, too.
            let (result, _) = run_while_in_window(at, intrude, || job.run(&world, &open));
            let what = format!("{job:?} at {at}: {result:?}");
            let err = result.expect_err(&what);
            assert_eq!(err.code(), ErrorCode::SyncInterrupted, "{what}");
            assert_eq!(world.journals(), 1, "{what}");
            let listed = interrupted_writes_with(&world.library, &world.folders, None);
            let backup = listed.expect("list")[0]
                .backup_path
                .clone()
                .expect("backup");
            if job != Job::Recovery {
                assert!(err.to_string().contains("Quit Rekordbox now"), "{what}");
                assert!(err.to_string().contains(&backup), "{what}");
            }
            assert_has_session(&Path::new(&backup).join("master.db"), 0, &what);
            drop(session.take());
        }
    }
}

/// The worst that can happen in that moment: Rekordbox writes a lot and
/// quits, and its WAL ends up beside a database it doesn't belong to.
#[test]
fn a_database_damaged_in_the_window_is_called_that_and_can_be_restored() {
    let mut damaged = 0;
    for at in 0..Job::Sync.changes_to_rekordbox() {
        let world = Job::Sync.world(Target::RekordboxDb);
        // Enough for the sync and the app to use the same new pages.
        let tracks: Vec<_> = world.library.tracks().expect("tracks");
        let tracks: Vec<_> = tracks.iter().map(|track| track.id).collect();
        for number in 0..50 {
            let vibe = format!("Extra {number}").parse().expect("vibe");
            let vibe = world.library.create_vibe(&vibe).expect("vibe");
            world.library.assign_vibe(&tracks, vibe.id).expect("assign");
        }
        let session = Rc::new(RefCell::new(None));
        let intrude = {
            let (session, path) = (session.clone(), world.path.clone());
            move || {
                let mut app = AppSession::open(&path).expect("open");
                app.add_tags(400).expect("write");
                session.replace(Some(app));
            }
        };
        let (result, _) = run_while_in_window(at, intrude, || world.sync());
        let err = result.expect_err("never a success");
        assert_eq!(err.code(), ErrorCode::SyncInterrupted, "at {at}");
        session.take().expect("it opened").leave();
        let whole = || {
            let dir = TempDir::new().expect("tempdir");
            let copy = dir.path().join("master.db");
            std::fs::copy(&world.path, &copy).expect("copy");
            let wal = world.data.join("master.db-wal");
            if wal.exists() {
                std::fs::copy(wal, dir.path().join("master.db-wal")).expect("copy");
            }
            MasterDb::open(&copy)
                .and_then(|db| db.check_integrity())
                .is_ok()
        };
        let found = world.recover().remove(0);
        assert_eq!(found.damaged, !whole(), "at {at}: {found:?}");
        if !found.damaged {
            assert!(!found.message.contains("damaged"), "{found:?}");
            continue;
        }
        damaged += 1;
        assert_eq!(found.state, InterruptedState::NeedsDecision);
        for part in ["is damaged", "won't repair it", "Restore the backup"] {
            assert!(found.message.contains(part), "{part}: {found:?}");
        }
        let blocked = world.sync().expect_err("blocked");
        assert!(blocked.to_string().contains("is damaged"), "{blocked}");
        let run = found.run_id.expect("it's in the history");
        keep_current_with(
            &world.library,
            &world.folders,
            &ProtectedRoots::none(),
            None,
            &found.id,
        )
        .expect("keep");
        assert!(!whole(), "keeping it repairs nothing");
        world.restore(&BackupRef::Run(run)).expect("restore");
        assert_has_session(&world.path, 0, "restored");
        world.sync().expect("and syncing works again");
        assert!(world.is_synced());
    }
    assert!(damaged > 0, "no window damages it anymore");
}

#[test]
fn an_app_that_opens_partway_stops_every_job_until_it_quits() {
    for target in [Target::Serato, Target::RekordboxDb, Target::Traktor] {
        for job in Job::ALL {
            let points = {
                let world = job.world(target);
                run_while(usize::MAX, || {}, || job.run(&world, &open)).1
            };
            let partway = AtomicUsize::new(0);
            in_parallel(0..points, |at| {
                let world = job.world(target);
                let is_open = Rc::new(Cell::new(false));
                let seen = Rc::new(RefCell::new(Files::new()));
                let closed = |app| if is_open.get() { running(app) } else { Ok(()) };
                let intrude = {
                    let (is_open, seen, data) = (is_open.clone(), seen.clone(), world.data.clone());
                    move || {
                        is_open.set(true);
                        seen.replace(files_in(&data));
                    }
                };
                let result = run_while(at, intrude, || job.run(&world, &closed)).0;
                let what = format!("{target:?} {job:?} at {at}: {result:?}");
                let whole = |mut files: Files| {
                    files.retain(|name, _| !name.contains(".tmp"));
                    files
                };
                assert!(
                    whole(world.files()) == whole(seen.take()),
                    "{what}: files moved under the app"
                );
                is_open.set(false);
                match &result {
                    Ok(()) => {}
                    Err(err) if err.code() == ErrorCode::SyncInterrupted => {
                        partway.fetch_add(1, Ordering::Relaxed);
                        let found = world.recover();
                        assert_eq!(found[0].state, InterruptedState::Finished, "{what}");
                    }
                    Err(err) => assert_eq!(err.code(), ErrorCode::DjAppRunning, "{what}"),
                }
                assert_eq!(world.journals(), 0, "{what}");
                assert_eq!(world.recover(), [], "{what}");
            });
            assert!(partway.into_inner() > 0, "{target:?} {job:?}");
        }
    }
}

#[test]
fn an_app_used_after_a_finished_sync_isnt_mistaken_for_trouble() {
    for target in TARGETS {
        let steps = steps_of_a_sync(target).0;
        let mut recorded = [0, 0];
        for at in (0..steps).rev() {
            let (world, _) = crashed_sync(target, at).expect("a step");
            let journal = std::fs::read_dir(&world.folders.journal)
                .expect("list")
                .map(|entry| entry.expect("entry").path().join("journal.json"))
                .find(|path| path.exists());
            let Some(journal) = journal else {
                continue;
            };
            let journal = std::fs::read_to_string(journal).expect("read");
            if !journal.contains("\"done\": true") {
                break;
            }
            let in_history = world.last_run().status == SyncStatus::Succeeded;
            recorded[usize::from(in_history)] += 1;
            world.use_app();
            let used = world.files();
            let listed = interrupted_writes_with(&world.library, &world.folders, None);
            assert_eq!(listed.expect("list"), [], "{target:?} at {at}");
            let found = world.recover_while(&running);
            if in_history {
                assert_eq!(found, [], "{target:?} at {at}: it was over");
            } else {
                assert_eq!(found[0].state, InterruptedState::Finished);
                assert!(found[0].message.contains("right after"), "{found:?}");
            }
            assert_eq!(world.files(), used, "{target:?} at {at}");
            assert_eq!(world.last_run().status, SyncStatus::Succeeded);
            assert_eq!(world.journals(), 0);
            world.sync().expect("nothing blocks the next one");
        }
        assert!(
            recorded.iter().all(|count| *count > 0),
            "{target:?} {recorded:?}"
        );
    }
}

#[test]
fn another_library_finishing_a_sync_doesnt_make_the_history_say_nothing_changed() {
    let (world, before) = interrupted(Target::Traktor);
    let other = Library::open_in_memory().expect("library");
    let none = ProtectedRoots::none();
    let found = recover_with(&other, &world.folders, &none, &open, None).expect("recover");
    assert_eq!(found[0].state, InterruptedState::Finished);
    assert_ne!(world.files(), before);
    assert_eq!(world.recover(), []);
    let run = world.last_run();
    assert_eq!(run.status, SyncStatus::Failed);
    let summary = run.summary.expect("summary");
    assert!(!summary.contains("nothing was changed"), "{summary}");
}

/// A world whose sync crashed after it was decided, with some files replaced
/// where it replaces several.
fn interrupted(target: Target) -> (World, Files) {
    let (steps, decided) = steps_of_a_sync(target);
    let at = match target {
        Target::Serato | Target::RekordboxDb => usize::midpoint(decided, steps),
        Target::RekordboxXml | Target::Traktor => decided,
    };
    let (world, before) = crashed_sync(target, at).expect("a step");
    assert!(world.is_decided());
    (world, before)
}

#[test]
fn recovery_waits_for_the_app_and_the_drive() {
    for target in TARGETS {
        let (world, before) = interrupted(target);
        let stopped = world.files();
        if target != Target::RekordboxXml {
            let found = world.recover_while(&running);
            assert_eq!(found.len(), 1);
            assert_eq!(
                found[0].state,
                InterruptedState::WaitingForApp,
                "{target:?}"
            );
            assert_eq!(world.files(), stopped, "{target:?}: untouched");
            assert_eq!(world.last_run().status, SyncStatus::Running);
        }

        let elsewhere = world.data.with_file_name("unplugged");
        std::fs::rename(&world.data, &elsewhere).expect("unplug");
        let found = world.recover();
        assert_eq!(
            found[0].state,
            InterruptedState::WaitingForDrive,
            "{target:?}"
        );
        assert!(
            !world.data.exists(),
            "nothing was written without the drive"
        );
        // Another drive in its place is not the one the sync was for.
        std::fs::create_dir_all(world.path.parent().expect("parent")).expect("mkdir");
        let found = world.recover();
        assert!(!found[0].state.is_settled(), "{target:?}: {found:?}");
        std::fs::remove_dir_all(&world.data).expect("remove");
        std::fs::rename(&elsewhere, &world.data).expect("plug in");

        let found = world.recover();
        assert_eq!(found[0].state, InterruptedState::Finished, "{target:?}");
        assert!(assert_settled(&world, &before, "after the drive is back"));
    }
}

#[test]
fn changes_made_after_the_crash_are_never_overwritten() {
    for target in TARGETS {
        let (world, before) = interrupted(target);
        world.use_app();
        let mut used = world.files();
        let found = world.recover();
        assert_eq!(found[0].state, InterruptedState::NeedsDecision, "{found:?}");
        assert!(found[0].backup_path.is_some());
        assert_eq!(world.files(), used, "{target:?}: untouched");
        let err = world.sync().expect_err("blocked until it's decided");
        assert_eq!(err.code(), ErrorCode::SyncInterrupted, "{target:?}: {err}");
        assert_eq!(world.files(), used, "{target:?}: untouched");

        keep_current_with(
            &world.library,
            &world.folders,
            &ProtectedRoots::none(),
            None,
            &found[0].id,
        )
        .expect("keep");
        // Only a half-written temporary file goes.
        used.retain(|name, _| !name.contains(".tmp"));
        assert!(world.files() == used, "{target:?}: kept");
        let kept = world.last_run();
        assert_eq!(kept.status, SyncStatus::Failed);
        assert_eq!(kept.backup_path, found[0].backup_path, "{target:?}");
        assert_eq!(world.recover(), []);
        world.sync().expect("syncing works again");
        let written = world.files();
        assert!(written != used, "{target:?}");
        world.sync().expect("again");
        assert!(
            world.files() == written,
            "{target:?}: nothing left to write"
        );
        // History still goes back to before the sync that was cut off.
        world.restore(&BackupRef::Run(kept.id)).expect("restore");
        if target == Target::RekordboxDb {
            let (_a, now) = opened(&world.path);
            assert!(now.overtone_tags().expect("tags").is_empty());
            assert!(has_wal_tag(&world.path));
        } else {
            assert_eq!(world.files(), before, "{target:?}");
        }
    }
}

#[test]
fn a_new_sync_finishes_the_interrupted_one_first() {
    for target in TARGETS {
        let (world, _) = interrupted(target);
        // A Serato plan made before the recovery is out of date after it.
        if let Err(err) = world.sync() {
            assert_eq!(
                (target, err.code()),
                (Target::Serato, ErrorCode::Serato),
                "{err}"
            );
            world.sync().expect("a new plan");
        }
        assert!(world.is_synced(), "{target:?}");
        assert_eq!(world.journals(), 0);
        let runs = world.runs();
        assert!(
            runs.iter()
                .any(|r| r.status == SyncStatus::Succeeded && r.backup_path.is_some())
        );
    }
}

#[test]
fn a_preview_names_what_would_be_lost_and_goes_stale() {
    for target in TARGETS {
        let world = World::new(target);
        world.sync().expect("sync");
        let backup = BackupRef::Run(world.last_run().id);
        let early = world.preview(&backup);
        world.use_app();
        let used = world.files();
        let plan = world.preview(&backup);
        assert!(!plan.lost.is_empty(), "{target:?}: {plan:?}");
        assert_ne!(plan.token, early.token);
        let apply = |token: &str, closed: &dyn Fn(DjApp) -> Result<(), CoreError>, roots| {
            apply_restore_with(
                &world.library,
                &backup,
                Some(token),
                &world.folders,
                roots,
                closed,
            )
        };
        let none = ProtectedRoots::none();
        let err = apply(&early.token, &open, &none).expect_err("stale");
        assert_eq!(err.code(), ErrorCode::RestoreChanged);
        if target != Target::RekordboxXml {
            let err = apply(&plan.token, &running, &none).expect_err("running");
            assert_eq!(err.code(), ErrorCode::DjAppRunning);
            assert!(
                plan_restore_with(&world.library, &backup, &running)
                    .expect("preview")
                    .app_running
            );
        }
        let roots = ProtectedRoots::new([world.data.clone()]);
        let err = apply(&plan.token, &open, &roots).expect_err("protected");
        assert_eq!(err.code(), ErrorCode::ProtectedPath);
        assert_eq!(world.files(), used, "{target:?}: untouched");
        assert!(apply(&plan.token, &open, &none).expect("restore").changed);
        // Undoing it brings back what was lost.
        world
            .restore(&BackupRef::Run(world.last_run().id))
            .expect("undo");
        assert_eq!(world.files(), used, "{target:?}");
    }
}

#[test]
fn recovery_respects_protected_folders() {
    for target in TARGETS {
        let (world, _) = interrupted(target);
        let stopped = world.files();
        let roots = ProtectedRoots::new([world.data.clone()]);
        let found =
            recover_with(&world.library, &world.folders, &roots, &open, None).expect("recover");
        assert_eq!(found[0].state, InterruptedState::Failed);
        assert_eq!(world.files(), stopped, "{target:?}");
    }
}

#[test]
fn damaged_and_missing_backups_are_refused() {
    for target in TARGETS {
        let world = World::new(target);
        world.sync().expect("sync");
        let run = world.last_run();
        let backup = BackupRef::Run(run.id);
        let folder = world.data_of_backup();
        let synced = world.files();
        let file = match target {
            Target::Serato => "Overtone%%Old.crate",
            Target::RekordboxDb => "master.db",
            Target::RekordboxXml => "rekordbox.xml",
            Target::Traktor => "collection.nml",
        };
        let file = folder.join(file);
        let good = std::fs::read(&file).expect("read");
        // The history names the file itself for a single one, so a missing
        // file is a missing backup.
        let single = matches!(target, Target::RekordboxXml | Target::Traktor);
        let missing = if single {
            ErrorCode::Restore
        } else {
            ErrorCode::BackupDamaged
        };
        let refused = |code: ErrorCode| {
            let err = plan_restore_with(&world.library, &backup, &open).expect_err("preview");
            assert_eq!(err.code(), code, "{target:?}: {err}");
            let err = world.restore(&backup).expect_err("restore");
            assert_eq!(err.code(), code, "{target:?}: {err}");
            assert_eq!(world.files(), synced, "{target:?}: untouched");
        };
        std::fs::write(&file, &good[..good.len() / 2]).expect("cut");
        refused(ErrorCode::BackupDamaged);
        std::fs::remove_file(&file).expect("remove");
        refused(missing);
        // Without the manifest there is no hash, so the contents must parse.
        std::fs::remove_file(folder.join(MANIFEST_NAME)).expect("remove");
        refused(missing);
        std::fs::write(&file, &good[..good.len() / 2]).expect("cut");
        refused(ErrorCode::Restore);
        std::fs::remove_dir_all(&folder).expect("remove");
        refused(ErrorCode::Restore);
        assert_eq!(
            sync_backups(&world.library, 1).expect("backups")[0].size_bytes,
            None
        );
        let err = world
            .restore(&BackupRef::Run(999))
            .expect_err("no such run");
        assert_eq!(err.code(), ErrorCode::Restore);
        let err = world
            .restore(&BackupRef::Path(world.data.clone()))
            .expect_err("not a backup");
        assert_eq!(err.code(), ErrorCode::Restore);
    }
}

#[test]
fn backups_from_older_versions_restore_too() {
    for target in TARGETS {
        let world = World::new(target);
        let before = world.files();
        world.sync().expect("sync");
        let backup = BackupRef::Run(world.last_run().id);
        std::fs::remove_file(world.data_of_backup().join(MANIFEST_NAME)).expect("remove");
        let plan = world.preview(&backup);
        assert!(plan.changed);
        // The databases and collections are compared as they are, but a crate
        // or an XML file only with what the manifest says.
        let unknown = matches!(target, Target::Serato | Target::RekordboxXml);
        assert_eq!(plan.lost_unknown, unknown, "{target:?}");
        if target == Target::Serato {
            assert!(plan.notes[0].contains("older version"), "{:?}", plan.notes);
            assert!(
                plan.changes
                    .iter()
                    .any(|c| c.action == RestoreAction::Remove)
            );
        }
        world.restore(&backup).expect("restore");
        if target == Target::RekordboxDb {
            assert!(has_wal_tag(&world.path));
        } else {
            assert_eq!(world.files(), before, "{target:?}");
        }
    }
}

/// The states an older version's swap could leave: it moved the WAL aside,
/// deleted `-shm`, replaced the database, and deleted the WAL.
#[test]
fn repairs_a_wal_an_older_version_moved_aside() {
    let recovered = |world: &World| {
        let mut found = world.recover();
        assert_eq!(found.len(), 1, "{found:?}");
        found.remove(0)
    };
    for (replaced, used) in [(false, false), (true, false), (false, true), (true, true)] {
        let world = World::new(Target::RekordboxDb);
        let before = world.files();
        world.sync().expect("sync");
        let synced = world.files();
        let folder = world.data_of_backup();
        std::fs::remove_file(folder.join(MANIFEST_NAME)).expect("remove");
        let parked = world.data.join("master.db-wal.overtone-stale");
        std::fs::write(&parked, &before["master.db-wal"]).expect("park");
        if !replaced {
            std::fs::write(&world.path, &before["master.db"]).expect("old");
        }
        if used {
            world.use_app();
        }
        let state = world.files();
        let waiting = world.recover_while(&running);
        assert_eq!(waiting[0].state, InterruptedState::WaitingForApp);
        assert_eq!(world.files(), state);

        let found = recovered(&world);
        if used {
            assert_eq!(found.state, InterruptedState::NeedsDecision);
            assert_eq!(world.files(), state, "untouched");
            assert_eq!(
                world.sync().expect_err("blocked").code(),
                ErrorCode::SyncInterrupted
            );
            keep_current_with(
                &world.library,
                &world.folders,
                &ProtectedRoots::none(),
                None,
                &found.id,
            )
            .expect("keep");
            assert!(!parked.exists());
        } else if replaced {
            assert_eq!(found.state, InterruptedState::Finished);
            assert_eq!(world.files(), synced);
        } else {
            assert_eq!(found.state, InterruptedState::Undone);
            assert_eq!(world.files(), before);
        }
        assert_eq!(world.recover(), []);
        world.sync().expect("sync works");
    }
}

#[test]
fn rekordbox_opening_during_the_repair_of_a_parked_wal_is_noticed() {
    // The process check is made before looking, before changing, and after.
    for opens_at in 1..=2 {
        let world = World::new(Target::RekordboxDb);
        let before = world.files();
        world.sync().expect("sync");
        let parked = world.data.join("master.db-wal.overtone-stale");
        std::fs::write(&parked, &before["master.db-wal"]).expect("park");
        std::fs::write(&world.path, &before["master.db"]).expect("old");
        let checks = Cell::new(0);
        let closed = |app| {
            checks.set(checks.get() + 1);
            if checks.get() > opens_at {
                running(app)
            } else {
                Ok(())
            }
        };
        let found = world.recover_while(&closed);
        assert!(!found[0].state.is_settled(), "{found:?}");
        assert!(found[0].message.contains("Quit Rekordbox"), "{found:?}");
        assert_eq!(parked.exists(), opens_at == 1);
    }
}

#[test]
fn a_parked_wal_without_a_backup_is_kept_when_set_aside() {
    let world = World::new(Target::RekordboxDb);
    world.sync().expect("sync");
    let parked = world.data.join("master.db-wal.overtone-stale");
    std::fs::write(&parked, b"only copy").expect("park");
    let found = world.recover();
    assert_eq!(found[0].state, InterruptedState::NeedsDecision);
    keep_current_with(
        &world.library,
        &world.folders,
        &ProtectedRoots::none(),
        None,
        &found[0].id,
    )
    .expect("keep");
    assert!(!parked.exists());
    let kept = std::fs::read_dir(world.folders.backups.join("rekordbox-db"))
        .expect("list")
        .map(|e| {
            e.expect("entry")
                .path()
                .join("master.db-wal.overtone-stale")
        })
        .find(|path| path.exists())
        .expect("a copy among the backups");
    assert_eq!(std::fs::read(kept).expect("read"), b"only copy");
}

const CHILD_ENV: &str = "OVERTONE_DJ_WRITE_CHILD";

/// Kills the child when dropped, so a failed assertion leaves none behind.
struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs only inside the child process: syncs until step `at`, then waits to
/// be killed.
#[test]
#[ignore = "helper for killing_the_process_partway_loses_nothing"]
fn sync_child() {
    let Ok(job) = std::env::var(CHILD_ENV) else {
        return;
    };
    let mut parts = job.splitn(3, '|');
    let index: usize = parts.next().expect("target").parse().expect("number");
    let at: usize = parts.next().expect("step").parse().expect("number");
    let world = World::at(TARGETS[index], Path::new(parts.next().expect("folder")));
    let _ = run(at, Fault::Hold, || world.sync());
    println!("finished");
}

#[test]
fn killing_the_process_partway_loses_nothing() {
    for (index, target) in TARGETS.into_iter().enumerate() {
        let steps = match run(usize::MAX, Fault::Crash, || World::new(target).sync()) {
            Run::Returned(result, steps) => {
                result.expect("sync");
                steps
            }
            Run::Crashed => unreachable!("no fault"),
        };
        let mut finished = 0;
        for at in [1, steps / 2, steps * 2 / 3, steps - 4] {
            let dir = TempDir::new().expect("tempdir");
            let root = dir.path().canonicalize().expect("canonical");
            let world = World::at(target, &root);
            let before = world.files();
            let mut child = KillOnDrop(
                Command::new(std::env::current_exe().expect("exe"))
                    .args(["--exact", "sync_child", "--ignored", "--nocapture"])
                    .env(CHILD_ENV, format!("{index}|{at}|{}", root.display()))
                    .stdout(Stdio::piped())
                    .spawn()
                    .expect("spawn"),
            );
            let mut reader = BufReader::new(child.0.stdout.take().expect("stdout"));
            let deadline = Instant::now() + Duration::from_secs(60);
            let mut seen = String::new();
            while !seen.ends_with("held\n") {
                let read = reader.read_line(&mut seen).expect("read child stdout");
                assert!(
                    read > 0 && Instant::now() < deadline,
                    "{target:?} {at}: {seen}"
                );
            }
            // While it lives, nobody else recovers its write, or takes it
            // for one that stopped.
            let none = ProtectedRoots::none();
            let busy = recover_with(&world.library, &world.folders, &none, &open, None);
            assert_eq!(
                busy.expect_err("busy").code(),
                ErrorCode::SyncBusy,
                "{target:?} {at}"
            );
            let listed = interrupted_writes_with(&world.library, &world.folders, None);
            assert!(
                listed.map_or_else(
                    |err| err.code() == ErrorCode::SyncBusy,
                    |found| found.is_empty()
                ),
                "{target:?} {at}"
            );
            assert_eq!(
                world.sync().expect_err("busy").code(),
                ErrorCode::SyncBusy,
                "{target:?} {at}"
            );
            child.0.kill().expect("kill");
            child.0.wait().expect("wait");
            world.recover();
            finished += usize::from(assert_settled(&world, &before, &format!("{target:?} {at}")));
        }
        assert!(finished > 0, "{target:?}: no kill came after the decision");
    }
}

/// Syncs into and restores a copy of a real `master.db`. Set
/// `OVERTONE_RB_FIXTURE=/path/to/master.db`; the file is only copied.
#[test]
#[ignore = "needs OVERTONE_RB_FIXTURE pointing at a master.db"]
fn a_real_master_db_comes_back_logically_identical() {
    let Some(source) = std::env::var_os("OVERTONE_RB_FIXTURE").map(PathBuf::from) else {
        return;
    };
    let dir = TempDir::new().expect("tempdir");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("mkdir");
    let path = data.join("master.db");
    std::fs::copy(&source, &path).expect("copy");
    let wal = source.with_file_name("master.db-wal");
    if wal.exists() {
        std::fs::copy(wal, data.join("master.db-wal")).expect("copy");
    }
    let tracks: Vec<String> = {
        let (_dir, db) = opened(&path);
        let contents = db.contents_by_path().expect("contents");
        contents.into_keys().take(500).collect()
    };
    let library = Library::open_in_memory().expect("library");
    let ids: Vec<_> = tracks
        .iter()
        .map(|path| {
            let scanned = ScannedTrack {
                path: path.clone(),
                ..ScannedTrack::default()
            };
            library.upsert_scanned(&scanned).expect("track").0
        })
        .collect();
    let vibe = library
        .create_vibe(&"Overtone restore check".parse().expect("vibe"))
        .expect("vibe");
    library.assign_vibe(&ids, vibe.id).expect("assign");
    let folders = SyncFolders::under(&dir.path().join("app"));
    let none = ProtectedRoots::none();

    let started = Instant::now();
    let report =
        apply_rekordbox_tags_with(&library, Some(&path), &folders, &none, &open).expect("sync");
    let synced = started.elapsed();
    assert!(report.changed && report.added == ids.len());
    let backup = BackupRef::Run(library.sync_runs(1).expect("runs")[0].id);
    let started = Instant::now();
    let plan = plan_restore_with(&library, &backup, &open).expect("preview");
    let previewed = started.elapsed();
    assert!(plan.lost.is_empty(), "a sync changes nothing else");
    let started = Instant::now();
    apply_restore_with(&library, &backup, Some(&plan.token), &folders, &none, &open)
        .expect("restore");
    println!(
        "{} bytes: sync {synced:?}, preview {previewed:?}, restore {:?}",
        plan.size_bytes,
        started.elapsed()
    );
    let (_a, now) = opened(&path);
    let (_b, then) = opened(&source);
    assert!(master_db::compare(&now, &then).expect("compare").is_empty());
    let tags = |db: &MasterDb| {
        let tags = db.overtone_tags().expect("tags");
        let ids: Vec<String> = tags.iter().map(|tag| tag.id.clone()).collect();
        (tags, db.tag_assignments(&ids).expect("rows"))
    };
    assert_eq!(tags(&now), tags(&then));
    assert_eq!(
        now.local_usn().expect("usn"),
        then.local_usn().expect("usn")
    );
    now.check_integrity().expect("intact");
}
