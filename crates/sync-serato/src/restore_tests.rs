use std::path::PathBuf;

use overtone_fs::faults::{Fault, Run, run};
use overtone_fs::journal::{JournalLock, Pending, Settled};
use overtone_fs::{FsError, ProtectedRoots};

use super::*;
use crate::plan::{DEFAULT_ROOT_CRATE, DesiredCrate, plan_sync};
use crate::testutil::{Fixture, apply, write};

fn sync(fx: &Fixture, desired: &[(&[&str], &[&str])]) -> PathBuf {
    let desired: Vec<_> = desired
        .iter()
        .map(|(segments, tracks)| DesiredCrate {
            segments: segments.iter().map(|s| (*s).to_owned()).collect(),
            tracks: tracks.iter().map(|t| fx.track(t)).collect(),
            ordered: false,
        })
        .collect();
    let plan = plan_sync(&fx.serato, &fx.home, DEFAULT_ROOT_CRATE, &desired).unwrap();
    let backups = fx.dir.path().join("backups");
    apply(&plan, &ProtectedRoots::none(), &backups)
        .unwrap()
        .backup_dir
        .unwrap()
}

fn read(folder: &Path) -> CrateBackup {
    let manifest = BackupManifest::read(folder).unwrap().unwrap();
    CrateBackup::read(folder, &manifest).unwrap()
}

fn plan(fx: &Fixture, backup: &CrateBackup) -> SeratoRestore {
    plan_restore(&fx.serato, DEFAULT_ROOT_CRATE, backup).unwrap()
}

fn restore(fx: &Fixture, backup: &CrateBackup) -> PathBuf {
    write(
        plan(fx, backup).write.unwrap(),
        &ProtectedRoots::none(),
        &fx.dir.path().join("backups"),
    )
    .unwrap()
}

/// Every crate file and `neworder.pref`, temporary files left out.
fn state(fx: &Fixture) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = fx
        .list()
        .into_iter()
        .filter(|name| !name.contains(".tmp"))
        .map(|name| {
            let bytes = std::fs::read(fx.crate_path(&name)).unwrap();
            (name, bytes)
        })
        .collect();
    files.push((
        NEWORDER_FILE.to_owned(),
        std::fs::read(fx.serato.join(NEWORDER_FILE)).unwrap(),
    ));
    files
}

/// [`state`] in a form that compares equal between two fixtures, whose
/// tracks are in different temporary folders.
fn tracks(fx: &Fixture) -> Vec<(String, Vec<String>)> {
    let mut files: Vec<_> = state(fx)
        .into_iter()
        .filter(|(name, _)| name != NEWORDER_FILE)
        .map(|(name, _)| {
            let tracks = fx.read_tracks(&name);
            let names = tracks
                .iter()
                .map(|t| t.rsplit('/').next().unwrap_or(t).to_owned());
            (name, names.collect())
        })
        .collect();
    files.push((NEWORDER_FILE.to_owned(), order(fx)));
    files
}

fn set_order(fx: &Fixture, names: &[&str]) {
    let mut text = String::from("[begin record]\n");
    for name in names {
        text.push_str(&format!("[crate]{name}\n"));
    }
    text.push_str("[end record]\n");
    std::fs::write(
        fx.serato.join(NEWORDER_FILE),
        crate::codec::encode_utf16be(&text),
    )
    .unwrap();
}

fn order(fx: &Fixture) -> Vec<String> {
    let bytes = std::fs::read(fx.serato.join(NEWORDER_FILE)).unwrap();
    let order = NewOrder::parse(&bytes).unwrap();
    order.crates().into_iter().map(str::to_owned).collect()
}

#[test]
fn restoring_brings_back_replaces_and_removes_crates() {
    let fx = Fixture::new(&["Pop"]);
    fx.write_crate("Pop.crate", &[&fx.ptrk("pop.flac")]);
    let empty = state(&fx);
    let first = sync(&fx, &[(&["A"], &["a.flac"]), (&["B"], &["b.flac"])]);
    let synced = state(&fx);
    let second = sync(
        &fx,
        &[(&["A"], &["a.flac", "x.flac"]), (&["C"], &["c.flac"])],
    );
    let latest = state(&fx);

    let planned = plan(&fx, &read(&second));
    let changes: Vec<_> = planned
        .plan
        .crates
        .iter()
        .map(|c| (c.filename.as_str(), c.change, c.tracks_now, c.tracks_after))
        .collect();
    assert_eq!(
        changes,
        [
            ("Overtone%%A.crate", CrateChange::Replace, Some(2), Some(1)),
            ("Overtone%%B.crate", CrateChange::BringBack, None, Some(1)),
            ("Overtone%%C.crate", CrateChange::Remove, Some(1), None),
        ]
    );
    assert_eq!(planned.plan.unchanged, 1, "Overtone.crate itself");
    assert!(planned.plan.neworder_changed);
    assert_eq!(state(&fx), latest, "planning writes nothing");

    let undo = restore(&fx, &read(&second));
    assert_eq!(state(&fx), synced);
    assert!(plan(&fx, &read(&second)).write.is_none(), "nothing left");
    restore(&fx, &read(&undo));
    assert_eq!(state(&fx), latest, "a restore can be undone");

    // The first backup is from before Overtone had any crates, whatever has
    // been synced since.
    restore(&fx, &read(&first));
    assert_eq!(state(&fx), empty);
}

#[test]
fn your_own_crates_and_their_order_stay_as_they_are_now() {
    let fx = Fixture::new(&["Pop", "Rock"]);
    fx.write_crate("Pop.crate", &[&fx.ptrk("pop.flac")]);
    sync(&fx, &[(&["A"], &["a.flac"])]);
    let folder = sync(&fx, &[(&["B"], &["b.flac"])]);
    // Since then you added, changed, and reordered crates in Serato.
    fx.write_crate("Pop.crate", &[&fx.ptrk("new.flac")]);
    fx.write_crate("Overtones.crate", &[&fx.ptrk("mine.flac")]);
    set_order(
        &fx,
        &["Rock", "Overtones", "Overtone", "Overtone%%B", "Pop"],
    );

    restore(&fx, &read(&folder));
    assert_eq!(fx.read_tracks("Pop.crate"), [fx.ptrk("new.flac")]);
    assert_eq!(fx.read_tracks("Overtones.crate"), [fx.ptrk("mine.flac")]);
    assert_eq!(fx.read_tracks("Overtone%%A.crate"), [fx.ptrk("a.flac")]);
    assert_eq!(
        order(&fx),
        ["Rock", "Overtones", "Pop", "Overtone", "Overtone%%A"]
    );
}

#[test]
fn a_backup_from_an_older_version_only_undoes_what_it_holds() {
    let fx = Fixture::new(&["Pop"]);
    sync(&fx, &[(&["A"], &["a.flac"])]);
    let a = std::fs::read(fx.crate_path("Overtone%%A.crate")).unwrap();
    let old_order = std::fs::read(fx.serato.join(NEWORDER_FILE)).unwrap();
    sync(&fx, &[(&["B"], &["b.flac"])]);
    sync(&fx, &[(&["B"], &["b.flac"]), (&["Later"], &["l.flac"])]);
    // The second sync, as an older version recorded it.
    let backup = CrateBackup {
        crates: BTreeMap::from([
            ("Overtone%%A.crate".to_owned(), Some(a)),
            ("Overtone%%B.crate".to_owned(), None),
        ]),
        complete: false,
        neworder: Some(old_order),
    };
    restore(&fx, &backup);
    assert_eq!(
        fx.list(),
        [
            "Overtone%%A.crate",
            "Overtone%%Later.crate",
            "Overtone.crate"
        ]
    );
    assert_eq!(
        order(&fx),
        ["Pop", "Overtone", "Overtone%%A", "Overtone%%Later"]
    );
}

#[test]
fn a_backup_naming_other_crates_or_missing_files_is_refused() {
    let fx = Fixture::new(&["Pop"]);
    let folder = sync(&fx, &[(&["A"], &["a.flac"])]);
    let before = state(&fx);
    for name in [
        "Pop.crate",
        "Overtones.crate",
        "Overtone%%../../x.crate",
        "Overtone.txt",
    ] {
        let backup = CrateBackup {
            crates: BTreeMap::from([(name.to_owned(), Some(Vec::new()))]),
            ..CrateBackup::default()
        };
        assert!(
            matches!(
                plan_restore(&fx.serato, DEFAULT_ROOT_CRATE, &backup),
                Err(SeratoError::InvalidName(_))
            ),
            "{name}"
        );
    }
    let manifest = BackupManifest::read(&folder).unwrap().unwrap();
    std::fs::remove_file(folder.join(NEWORDER_FILE)).unwrap();
    assert!(matches!(
        CrateBackup::read(&folder, &manifest),
        Err(SeratoError::Fs(FsError::Damaged { .. }))
    ));
    assert_eq!(state(&fx), before);
}

#[test]
fn a_missing_neworder_stays_missing() {
    let fx = Fixture::new(&["Pop"]);
    let folder = sync(&fx, &[(&["A"], &["a.flac"])]);
    std::fs::remove_file(fx.serato.join(NEWORDER_FILE)).unwrap();
    restore(&fx, &read(&folder));
    assert!(fx.list().is_empty());
    assert!(!fx.serato.join(NEWORDER_FILE).exists());
}

/// Settles whatever the crash left.
fn recover(fx: &Fixture) -> Vec<Settled> {
    let roots = ProtectedRoots::none();
    let lock = JournalLock::acquire(&roots, &fx.dir.path().join("journal")).unwrap();
    let mut settled = Vec::new();
    for pending in lock.pending().unwrap() {
        let Pending::Write(mut write) = pending else {
            panic!("unreadable");
        };
        settled.push(write.settle(&roots, &|| Ok(())).unwrap());
        write.close().unwrap();
    }
    settled
}

#[test]
fn a_sync_or_restore_crashing_at_any_step_ends_whole() {
    let build = || {
        let fx = Fixture::new(&["Pop"]);
        fx.write_crate("Pop.crate", &[&fx.ptrk("pop.flac")]);
        let first = sync(&fx, &[(&["A"], &["a.flac"]), (&["B"], &["b.flac"])]);
        (fx, first)
    };
    let resync = |fx: &Fixture| sync(fx, &[(&["A"], &["x.flac"]), (&["C", "D"], &["c.flac"])]);
    let go_back = |fx: &Fixture, first: &Path| {
        restore(fx, &read(first));
    };
    for restoring in [false, true] {
        let (fx, first) = build();
        let before = tracks(&fx);
        if restoring {
            go_back(&fx, &first);
        } else {
            resync(&fx);
        }
        let after = tracks(&fx);
        assert_ne!(before, after);
        for at in 0.. {
            let (fx, first) = build();
            let crashed = run(at, Fault::Crash, || {
                if restoring {
                    go_back(&fx, &first);
                } else {
                    resync(&fx);
                }
            });
            // What the crash itself leaves: a plain sync still repairs it.
            for (name, contents) in tracks(&fx) {
                let known = |state: &[(String, Vec<String>)]| {
                    state.iter().any(|(n, b)| *n == name && *b == contents)
                };
                assert!(known(&before) || known(&after), "{name} at {at}");
            }
            if matches!(crashed, Run::Returned(..)) {
                assert_eq!(tracks(&fx), after);
                assert!(at > 20, "only {at} points");
                break;
            }
            let settled = recover(&fx);
            let state = tracks(&fx);
            if settled == [Settled::Finished] {
                assert_eq!(state, after, "crash at {at}");
            } else {
                // Before the write was decided, or after it was recorded.
                assert!(settled.is_empty(), "crash at {at}: {settled:?}");
                assert!(state == before || state == after, "crash at {at}");
            }
        }
    }
}

#[test]
fn syncing_again_repairs_a_sync_that_stopped_partway_without_a_journal() {
    // What interrupted syncs were like before there was a journal: this is
    // why Serato's data was never at risk.
    let desired: [(&[&str], &[&str]); 2] = [(&["A"], &["x.flac"]), (&["C"], &["c.flac"])];
    let fx = Fixture::new(&["Pop"]);
    sync(&fx, &[(&["A"], &["a.flac"]), (&["B"], &["b.flac"])]);
    sync(&fx, &desired);
    let after = tracks(&fx);
    for at in 0..60 {
        let fx = Fixture::new(&["Pop"]);
        sync(&fx, &[(&["A"], &["a.flac"]), (&["B"], &["b.flac"])]);
        if matches!(
            run(at, Fault::Crash, || sync(&fx, &desired)),
            Run::Returned(..)
        ) {
            assert!(at > 20, "only {at} points");
            break;
        }
        std::fs::remove_dir_all(fx.dir.path().join("journal")).unwrap();
        let plan: Vec<DesiredCrate> = desired
            .iter()
            .map(|(segments, tracks)| DesiredCrate {
                segments: segments.iter().map(|s| (*s).to_owned()).collect(),
                tracks: tracks.iter().map(|t| fx.track(t)).collect(),
                ordered: false,
            })
            .collect();
        let plan = plan_sync(&fx.serato, &fx.home, DEFAULT_ROOT_CRATE, &plan).unwrap();
        apply(
            &plan,
            &ProtectedRoots::none(),
            &fx.dir.path().join("backups"),
        )
        .unwrap();
        // Only the order may differ, as new crates go after existing ones.
        let crates = |fx: &Fixture| {
            let mut files = tracks(fx);
            files.pop();
            files
        };
        assert_eq!(crates(&fx), after[..after.len() - 1], "at {at}");
        assert!(!order(&fx).contains(&"Overtone%%B".to_owned()));
        assert!(order(&fx).contains(&"Overtone%%C".to_owned()));
    }
}
