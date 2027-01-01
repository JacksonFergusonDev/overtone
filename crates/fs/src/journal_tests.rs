use tempfile::TempDir;

use super::*;
use crate::ProtectedRoots;
use crate::backup::BackupManifest;
use crate::faults::{Fault, Run, run, run_while, run_while_in_window};

/// Files `a` to `e`, and a write that creates, replaces, deletes, replaces
/// twice, and drops a disposable one.
struct Fixture {
    dir: TempDir,
    data: PathBuf,
}

#[allow(
    clippy::unnecessary_wraps,
    reason = "it stands in for a check that can fail"
)]
fn idle() -> Result<(), FsError> {
    Ok(())
}

type State = Vec<(String, Vec<u8>)>;

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new().expect("tempdir");
        let data = dir.path().join("data");
        std::fs::create_dir(&data).expect("mkdir");
        for (name, contents) in [("b", "b1"), ("c", "c1"), ("d", "d1"), ("e", "e1")] {
            std::fs::write(data.join(name), contents).expect("seed");
        }
        Self { dir, data }
    }

    fn journal(&self) -> PathBuf {
        self.dir.path().join("journal")
    }

    fn backups(&self) -> PathBuf {
        self.dir.path().join("backups")
    }

    fn lock(&self) -> JournalLock {
        JournalLock::acquire(&ProtectedRoots::none(), &self.journal()).expect("lock")
    }

    fn set(&self) -> WriteSet {
        let file = |name: &str, role| {
            let path = self.data.join(name);
            WriteFile {
                expected: Digest::of_file(&path).expect("digest"),
                backup_name: name.replace('/', "_"),
                path,
                role,
            }
        };
        WriteSet {
            kind: "test".into(),
            target: self.data.clone(),
            details: serde_json::json!({ "run": 7 }),
            files: vec![
                file("new/a", FileRole::Tracked),
                file("b", FileRole::Tracked),
                file("c", FileRole::Tracked),
                file("d", FileRole::Tracked),
                file("e", FileRole::Disposable),
            ],
            steps: vec![
                (3, NewContent::Bytes(b"d2".to_vec())),
                (4, NewContent::Absent),
                (0, NewContent::Bytes(b"a2".to_vec())),
                (1, NewContent::CopyOf(self.data.join("b"))),
                (1, NewContent::Bytes(b"b2".to_vec())),
                (2, NewContent::Absent),
                (3, NewContent::Bytes(b"d3".to_vec())),
            ],
            always_back_up: false,
        }
    }

    fn write(&self) -> Result<(), FsError> {
        let roots = ProtectedRoots::none();
        let mut write = self.lock().begin(&roots, &self.backups(), self.set())?;
        write.apply(&roots, &idle)?;
        write.close()
    }

    /// Settles everything pending, as recovery does.
    fn recover(&self) -> Vec<Settled> {
        let mut settled = Vec::new();
        for pending in self.lock().pending().expect("pending") {
            let Pending::Write(mut write) = pending else {
                panic!("unreadable: {pending:?}");
            };
            assert_eq!(write.details()["run"], 7);
            let result = write
                .settle(&ProtectedRoots::none(), &idle)
                .expect("settle");
            if matches!(result, Settled::Finished | Settled::Undone) {
                write.close().expect("close");
            }
            settled.push(result);
        }
        settled
    }

    /// Every file and folder, without the disposable one.
    fn state(&self) -> State {
        let mut state = Vec::new();
        for entry in std::fs::read_dir(&self.data).expect("list") {
            let path = entry.expect("entry").path();
            let name = folder_name(&path);
            if path.is_dir() {
                for entry in std::fs::read_dir(&path).expect("list") {
                    let path = entry.expect("entry").path();
                    state.push((
                        format!("{name}/{}", folder_name(&path)),
                        std::fs::read(&path).expect("read"),
                    ));
                }
                state.push((name, Vec::new()));
            } else if name != "e" {
                state.push((name, std::fs::read(&path).expect("read")));
            }
        }
        state.sort();
        state
    }
}

fn points() -> usize {
    let fx = Fixture::new();
    match run(usize::MAX, Fault::Crash, || fx.write()) {
        Run::Returned(result, points) => {
            result.expect("write");
            points
        }
        Run::Crashed => panic!("nothing was armed"),
    }
}

fn before_and_after() -> (State, State) {
    let fx = Fixture::new();
    let before = fx.state();
    fx.write().expect("write");
    (before, fx.state())
}

#[test]
fn a_write_replaces_everything_and_leaves_only_a_backup() {
    let fx = Fixture::new();
    fx.write().expect("write");
    let text = |name: &str| std::fs::read_to_string(fx.data.join(name)).ok();
    assert_eq!(text("new/a").as_deref(), Some("a2"));
    assert_eq!(text("b").as_deref(), Some("b2"));
    assert_eq!(text("c"), None);
    assert_eq!(text("d").as_deref(), Some("d3"));
    assert_eq!(text("e"), None);
    assert_eq!(fx.state().len(), 4, "no temporary files: {:?}", fx.state());
    assert!(fx.recover().is_empty());

    let folders: Vec<_> = std::fs::read_dir(fx.backups()).expect("list").collect();
    assert_eq!(folders.len(), 1);
    let folder = folders[0].as_ref().expect("entry").path();
    let manifest = BackupManifest::read(&folder)
        .expect("read")
        .expect("manifest");
    manifest.check(&folder).expect("intact");
    assert_eq!(manifest.kind, "test");
    assert_eq!(manifest.entry("new_a").expect("a").before, None);
    let d = manifest.entry("d").expect("d");
    assert_eq!(d.before, Some(Digest::of_bytes(b"d1")));
    assert_eq!(d.after, Some(Digest::of_bytes(b"d3")));
    assert_eq!(manifest.entry("c").expect("c").after, None);

    std::fs::write(folder.join("d"), "dX").expect("damage");
    assert!(matches!(
        manifest.check(&folder),
        Err(FsError::Damaged { .. })
    ));
}

#[test]
fn a_crash_at_any_point_of_the_write_or_the_recovery_ends_before_or_after() {
    let (before, after) = before_and_after();
    let points = points();
    assert!(points > 25, "only {points} points");
    let mut finished = 0;
    for at in 0..points {
        // How far the first recovery gets before it crashes too. The last
        // round lets it finish.
        for again in 0..=points {
            let fx = Fixture::new();
            assert!(matches!(run(at, Fault::Crash, || fx.write()), Run::Crashed));
            let whole = matches!(run(again, Fault::Crash, || fx.recover()), Run::Returned(..));
            fx.recover();
            let state = fx.state();
            assert!(
                state == before || state == after,
                "crash at {at}, then {again}: {state:?}"
            );
            assert!(fx.recover().is_empty(), "nothing is left to do");
            assert_eq!(fx.state(), state);
            if whole {
                finished += usize::from(state == after);
                break;
            }
        }
    }
    assert!(finished > 10, "most crashes come after the decision");
}

#[test]
fn a_failure_at_any_point_leaves_everything_as_it_was() {
    let (before, after) = before_and_after();
    for at in 0..points() {
        let fx = Fixture::new();
        let Run::Returned(result, _) = run(at, Fault::Fail, || fx.write()) else {
            panic!("crashed");
        };
        let state = fx.state();
        if result.is_ok() || state == after {
            // Only forgetting the journal failed: the write itself is done.
            assert_eq!(state, after, "at {at}");
        } else {
            assert_eq!(state, before, "at {at}: {result:?}");
        }
        fx.recover();
        assert_eq!(fx.state(), state);
    }
}

#[test]
fn a_drive_that_goes_away_mid_write_is_put_right_later() {
    let (before, after) = before_and_after();
    for at in 0..points() {
        for again in [None, Some(3), Some(8)] {
            let fx = Fixture::new();
            let Run::Returned(result, _) = run(at, Fault::FailFromHere, || fx.write()) else {
                panic!("crashed");
            };
            assert!(result.is_err(), "at {at}");
            if let Some(again) = again {
                run(again, Fault::Crash, || fx.recover());
            }
            fx.recover();
            let state = fx.state();
            assert!(state == before || state == after, "at {at}: {state:?}");
        }
    }
}

/// A fixture stopped after some files were replaced.
fn interrupted() -> Fixture {
    let (before, after) = before_and_after();
    for at in 0.. {
        let fx = Fixture::new();
        assert!(matches!(run(at, Fault::Crash, || fx.write()), Run::Crashed));
        let state = fx.state();
        if state != before && state != after && fx.data.join("new/a").exists() {
            return fx;
        }
    }
    unreachable!()
}

#[test]
fn a_file_changed_since_the_crash_stops_recovery_before_it_touches_anything() {
    let fx = interrupted();
    std::fs::write(fx.data.join("c"), "from the DJ app").expect("change");
    let state = fx.state();
    assert_eq!(fx.recover(), [Settled::ChangedSince(fx.data.join("c"))]);
    assert_eq!(fx.recover().len(), 1, "it stays until someone decides");
    let without_leftovers = |state: State| -> State {
        state
            .into_iter()
            .filter(|(name, _)| !name.contains(".tmp"))
            .collect()
    };
    assert_eq!(without_leftovers(fx.state()), without_leftovers(state));

    let lock = fx.lock();
    let id = pending(&fx.journal()).expect("pending")[0].id();
    assert!(!discard(&lock, &ProtectedRoots::none(), "other").expect("none"));
    assert!(discard(&lock, &ProtectedRoots::none(), &id).expect("discard"));
    drop(lock);
    assert!(fx.recover().is_empty());
    assert_eq!(
        std::fs::read(fx.data.join("c")).expect("read"),
        b"from the DJ app"
    );
}

#[test]
fn a_missing_drive_waits_and_another_drive_isnt_mistaken_for_it() {
    let fx = interrupted();
    let away = fx.dir.path().join("away");
    std::fs::rename(&fx.data, &away).expect("unplug");
    assert_eq!(fx.recover(), [Settled::Unavailable(fx.data.clone())]);
    std::fs::create_dir(&fx.data).expect("another drive");
    assert!(matches!(fx.recover()[..], [Settled::ChangedSince(_)]));
    assert!(fx.state().is_empty());
    std::fs::remove_dir(&fx.data).expect("unplug");
    std::fs::rename(&away, &fx.data).expect("plug in");
    assert_eq!(fx.recover(), [Settled::Finished]);
    assert_eq!(fx.state(), before_and_after().1);
}

#[test]
fn an_empty_folder_with_the_same_name_isnt_the_drive_the_write_began_on() {
    // Every file is new, so contents alone can't tell two empty drives apart.
    let fx = Fixture::new();
    let mut set = fx.set();
    set.files.truncate(1);
    set.steps = vec![(0, NewContent::Bytes(b"a2".to_vec()))];
    let write = fx
        .lock()
        .begin(&ProtectedRoots::none(), &fx.backups(), set)
        .expect("begin");
    let created_at = write.journal.anchor_created;
    let folder = write.folder.clone();
    drop(write);
    if created_at.is_none() {
        return; // This file system doesn't record it.
    }
    let path = folder.join(JOURNAL_FILE);
    let mut journal: Journal =
        serde_json::from_slice(&std::fs::read(&path).expect("read")).expect("parse");
    journal.anchor_created = created_at.map(|at| at - 60_000);
    write_json(&path, &journal).expect("write");
    assert_eq!(fx.recover(), [Settled::ChangedSince(fx.data.clone())]);
    assert!(!fx.data.join("new").exists());
}

#[test]
fn damaged_or_unreadable_journals_change_nothing() {
    let fx = interrupted();
    let folder = write_folders(&fx.journal()).expect("list").remove(0);
    // The last step's stored contents.
    std::fs::write(folder.join("6"), "??").expect("damage");
    let state = fx.state();
    assert_eq!(fx.recover(), [Settled::Damaged(folder.join("6"))]);
    assert_eq!(
        std::fs::read(fx.data.join("c")).ok(),
        Some(b"c1".to_vec()),
        "{state:?}"
    );

    std::fs::write(folder.join(JOURNAL_FILE), "{").expect("damage");
    let found = fx.lock().pending().expect("pending");
    assert!(matches!(&found[..], [Pending::Unreadable { .. }]));
    assert!(discard(&fx.lock(), &ProtectedRoots::none(), &found[0].id()).expect("discard"));
    assert!(fx.recover().is_empty());
}

#[test]
fn refuses_files_that_changed_since_they_were_read() {
    let fx = Fixture::new();
    let set = fx.set();
    std::fs::write(fx.data.join("b"), "newer").expect("change");
    let result = fx.lock().begin(&ProtectedRoots::none(), &fx.backups(), set);
    assert!(matches!(result, Err(FsError::Changed { .. })));
    assert!(!fx.backups().exists());

    // And between the check and the replacement.
    let fx = Fixture::new();
    let roots = ProtectedRoots::none();
    let before = fx.state();
    let mut write = fx
        .lock()
        .begin(&roots, &fx.backups(), fx.set())
        .expect("begin");
    std::fs::write(fx.data.join("b"), "newer").expect("change");
    assert!(matches!(
        write.apply(&roots, &idle),
        Err(FsError::Changed { .. })
    ));
    std::fs::write(fx.data.join("b"), "b1").expect("change back");
    assert_eq!(fx.state(), before);
    assert!(fx.recover().is_empty());
}

#[test]
fn protected_folders_are_refused_when_writing_and_when_recovering() {
    let fx = Fixture::new();
    let before = fx.state();
    let roots = ProtectedRoots::new([fx.data.clone()]);
    assert!(matches!(
        fx.lock().begin(&roots, &fx.backups(), fx.set()),
        Err(FsError::Protected { .. })
    ));
    assert_eq!(fx.state(), before);
    assert!(!fx.backups().exists());

    let fx = interrupted();
    let lock = fx.lock();
    let mut found = lock.pending().expect("pending");
    let id = found[0].id();
    let Pending::Write(write) = &mut found[0] else {
        panic!("unreadable");
    };
    let state = fx.state();
    let roots = ProtectedRoots::new([fx.data.clone()]);
    assert!(matches!(
        write.settle(&roots, &idle),
        Err(FsError::Protected { .. })
    ));
    assert!(discard(&lock, &roots, &id).is_err());
    assert_eq!(fx.state(), state);
}

#[test]
fn only_one_writer_at_a_time() {
    let fx = Fixture::new();
    let lock = fx.lock();
    assert!(matches!(
        JournalLock::acquire(&ProtectedRoots::none(), &fx.journal()),
        Err(FsError::Busy)
    ));
    drop(lock);
    drop(fx.lock());
}

#[test]
fn a_crash_while_undoing_keeps_undoing() {
    let (before, after) = before_and_after();
    // The first failure after something was replaced.
    let at = (0..points())
        .find(|at| {
            let fx = Fixture::new();
            assert!(matches!(
                run(*at, Fault::Crash, || fx.write()),
                Run::Crashed
            ));
            fx.data.join("new/a").exists()
        })
        .expect("a step in the middle");
    let mut partly_undone = 0;
    for later in 1.. {
        let fx = Fixture::new();
        let stopped = run(at, Fault::FailThenCrash(later), || fx.write());
        if matches!(stopped, Run::Returned(..)) {
            break;
        }
        let state = fx.state();
        let undoing = pending(&fx.journal()).expect("pending").iter().any(
            |found| matches!(found, Pending::Write(write) if write.journal.goal == Goal::Undo),
        );
        fx.recover();
        let settled = fx.state();
        if undoing {
            assert_eq!(settled, before, "{later} points after the failure");
            partly_undone += usize::from(state != before);
        } else {
            assert!(settled == before || settled == after, "{later}");
        }
    }
    assert!(partly_undone > 5, "only {partly_undone}");
}

/// What another program may do to the files while they're written.
const INTRUSIONS: [(&str, &str); 5] = [
    ("new/a", "it made this"),
    ("b", "it saved this"),
    ("c", "it saved this"),
    ("d", "it saved this"),
    // As SQLite does with `-shm` on opening a database.
    ("e", "it is open"),
];

#[test]
fn a_file_another_program_writes_is_noticed_at_every_point() {
    let points = points();
    for (name, text) in INTRUSIONS {
        let mut noting = 0;
        for at in 0..points {
            let fx = Fixture::new();
            let path = fx.data.join(name);
            let journal = fx.journal();
            let done = std::rc::Rc::new(std::cell::Cell::new(false));
            let c = fx.data.join("c");
            let intrude = {
                let (path, done) = (path.clone(), done.clone());
                move || {
                    let pending = pending(&journal).expect("pending");
                    let undecided = |found: &Pending| !matches!(found, Pending::Write(write) if write.is_done());
                    // "c" goes near the end, so without it and without an
                    // open journal the write is over.
                    done.set(!c.exists() && !pending.iter().any(undecided));
                    let _ = std::fs::create_dir(path.parent().expect("parent"));
                    std::fs::write(&path, text).expect("intrude");
                }
            };
            let set = fx.set();
            let (result, _) = run_while(at, intrude, || {
                let roots = ProtectedRoots::none();
                let mut write = fx.lock().begin(&roots, &fx.backups(), set)?;
                write.apply(&roots, &idle)?;
                write.close()
            });
            let what = format!("{name} at {at}: {result:?}");
            // Once it's done, the file is the program's to change. Noting
            // that takes two steps after the last check.
            assert!(result.is_ok() || !done.get(), "{what}");
            noting += usize::from(result.is_ok() && !done.get());
            assert_eq!(std::fs::read_to_string(&path).expect(&what), text, "{what}");
            let settled = fx.recover();
            assert_eq!(std::fs::read_to_string(&path).expect(&what), text, "{what}");
            assert!(
                settled
                    .iter()
                    .all(|s| *s == Settled::ChangedSince(path.clone())),
                "{what}: {settled:?}"
            );
        }
        assert_eq!(noting, 2, "{name}");
    }
}

#[test]
fn a_program_that_opens_partway_stops_the_write_until_it_closes() {
    let (before, after) = before_and_after();
    let mut partway = 0;
    for at in 0..points() {
        let fx = Fixture::new();
        let open = std::rc::Rc::new(std::cell::Cell::new(false));
        let check = || {
            if open.get() {
                Err(FsError::InUse("open".into()))
            } else {
                Ok(())
            }
        };
        let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
        let intrude = {
            let (open, seen, data) = (open.clone(), seen.clone(), fx.data.clone());
            move || {
                open.set(true);
                seen.replace(Some(listing(&data)));
            }
        };
        let (result, _) = run_while(at, intrude, || {
            let roots = ProtectedRoots::none();
            let mut write = fx.lock().begin(&roots, &fx.backups(), fx.set())?;
            write.apply(&roots, &check)?;
            write.close()
        });
        let seen = seen.take().expect("it opened");
        assert_eq!(listing(&fx.data), seen, "at {at}: nothing moved under it");
        match result {
            Ok(()) => assert_eq!(fx.state(), after),
            Err(FsError::Unfinished(_)) => {
                partway += 1;
                open.set(false);
                assert_eq!(fx.recover(), [Settled::Finished], "at {at}");
                assert_eq!(fx.state(), after);
            }
            Err(FsError::InUse(_)) => assert_eq!(fx.state(), before),
            Err(err) => panic!("at {at}: {err}"),
        }
    }
    assert!(partway > 5, "only {partway}");
}

#[test]
fn a_program_that_opens_between_a_check_and_a_change_is_never_a_success() {
    let changes = {
        let fx = Fixture::new();
        run_while_in_window(usize::MAX, || {}, || fx.write()).1
    };
    assert!(changes > 4);
    for at in 0..changes {
        let fx = Fixture::new();
        let open = std::rc::Rc::new(std::cell::Cell::new(false));
        let check = || {
            if open.get() {
                Err(FsError::InUse("open".into()))
            } else {
                Ok(())
            }
        };
        let intrude = {
            let open = open.clone();
            move || open.set(true)
        };
        let (result, windows) = run_while_in_window(at, intrude, || {
            let roots = ProtectedRoots::none();
            let mut write = fx.lock().begin(&roots, &fx.backups(), fx.set())?;
            write.apply(&roots, &check)?;
            write.close()
        });
        assert_eq!(windows, at + 1, "it stopped right there");
        assert!(
            matches!(result, Err(FsError::Unfinished(_))),
            "at {at}: {result:?}"
        );
        assert!(!pending(&fx.journal()).expect("pending").is_empty());
    }
}

/// The files and their contents, without temporary ones.
fn listing(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let mut found = Vec::new();
    for name in ["new/a", "b", "c", "d", "e"] {
        let path = dir.join(name);
        found.push((path.clone(), std::fs::read(path).ok()));
    }
    found
}

#[test]
fn a_write_noted_as_done_is_never_looked_at_again() {
    let fx = Fixture::new();
    let roots = ProtectedRoots::none();
    let mut write = fx
        .lock()
        .begin(&roots, &fx.backups(), fx.set())
        .expect("begin");
    assert!(!write.is_done());
    write.apply(&roots, &idle).expect("apply");
    // The process ends before it forgets the journal, and the program saves.
    drop(write);
    std::fs::write(fx.data.join("b"), "newer").expect("use");
    let state = fx.state();
    assert_eq!(fx.recover(), [Settled::Finished]);
    assert_eq!(fx.state(), state);
    assert!(fx.recover().is_empty());
}
