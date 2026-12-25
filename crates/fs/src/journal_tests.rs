use tempfile::TempDir;

use super::*;
use crate::faults::{Fault, Run, run};

/// Files `a` to `e`, and a write that creates, replaces, deletes, replaces
/// twice, and drops a disposable one.
struct Fixture {
    dir: TempDir,
    data: PathBuf,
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
        write.apply(&roots)?;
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
            let result = write.settle(&ProtectedRoots::none()).expect("settle");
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
    assert!(matches!(write.apply(&roots), Err(FsError::Changed { .. })));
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
        write.settle(&roots),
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
