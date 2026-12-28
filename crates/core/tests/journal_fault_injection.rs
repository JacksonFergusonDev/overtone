//! Adversarial crash-recovery and corrupted-journal fault-injection tests
//! across all four DJ sync writers (Serato, Rekordbox XML, Rekordbox
//! `master.db`, and Traktor `collection.nml`).
//!
//! Verifies that:
//! - Crashes at every phase boundary either roll cleanly forward to the exact
//!   new state or roll cleanly back to the byte-identical pre-sync state,
//!   leaving zero `.overtone-*.tmp` files behind after recovery.
//! - Multi-file Serato swaps interrupted mid-swap (with leftover temp files
//!   and half-swapped crates) recover cleanly and restore byte-identically.
//! - Corrupted, truncated, future-version, or structurally unsound
//!   `journal.json` files and missing/damaged staged or backup copies NEVER
//!   panic, NEVER modify live DJ files, report `NeedsDecision`, and clean up
//!   via `keep_current_with`.

#![cfg(feature = "dj-sync")]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use overtone_core::CoreError;
use overtone_core::dj_write::{
    InterruptedState, SyncFolders, interrupted_writes_with, keep_current_with, recover_with,
};
use overtone_core::rekordbox_db::apply_rekordbox_tags_with;
use overtone_core::restore::{BackupRef, apply_restore_with};
use overtone_core::sync::{apply_serato_with, export_rekordbox_xml_with, plan_serato};
use overtone_core::traktor::apply_traktor_sync_with;
use overtone_fs::ProtectedRoots;
use overtone_fs::faults::{Fault, Run, run};
use overtone_library::{Library, ScannedTrack};
use overtone_model::DjApp;
use overtone_sync_rekordbox::master_db::{MasterDb, fixture};
use overtone_sync_serato::{CrateFile, NewOrder};
use overtone_sync_traktor as traktor;
use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;
use tempfile::TempDir;

fn config(default: u32) -> ProptestConfig {
    let mut config = ProptestConfig::default();
    if std::env::var_os("PROPTEST_CASES").is_none() {
        config.cases = default;
    }
    config.failure_persistence = Some(Box::new(FileFailurePersistence::WithSource(
        "proptest-regressions",
    )));
    config
}

#[allow(clippy::unnecessary_wraps, reason = "ClosedCheck callback")]
fn app_closed(_: DjApp) -> Result<(), CoreError> {
    Ok(())
}

type Snapshot = BTreeMap<String, Vec<u8>>;

fn snapshot_tree(root: &Path) -> Snapshot {
    fn walk(base: &Path, dir: &Path, out: &mut Snapshot) {
        for entry in fs::read_dir(dir).expect("read_dir") {
            let path = entry.expect("entry").path();
            let rel = path.strip_prefix(base).expect("rel").display().to_string();
            if path.is_dir() {
                walk(base, &path, out);
            } else if !rel.ends_with("-shm") {
                out.insert(rel, fs::read(&path).expect("read"));
            }
        }
    }
    let mut out = Snapshot::new();
    walk(root, root, &mut out);
    out
}

fn has_temp_files(root: &Path) -> bool {
    snapshot_tree(root).keys().any(|name| {
        name.contains(".overtone-")
            && Path::new(name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"))
    })
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn crate_bytes(paths: &[&str]) -> Vec<u8> {
    let mut file = CrateFile::new();
    file.set_track_paths(paths);
    file.to_bytes().expect("crate bytes")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Serato,
    RekordboxXml,
    RekordboxDb,
    Traktor,
}

struct Harness {
    target: Target,
    _dir: TempDir,
    library: Library,
    folders: SyncFolders,
    data: PathBuf,
    path: PathBuf,
}

impl Harness {
    fn new(target: Target) -> Self {
        fixture::use_fast_keys();
        let dir = TempDir::new().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        let data = root.join("data");
        fs::create_dir_all(&data).expect("mkdir data");
        let mut library = Library::open(&root.join("library.sqlite")).expect("library");

        let music = Path::new("/Overtone fault test");
        let tracks = [
            music.join("a.mp3"),
            music.join("b.mp3"),
            music.join("c.flac"),
        ];
        let mut ids = Vec::new();
        for path in &tracks {
            let scanned = ScannedTrack {
                path: path.display().to_string(),
                ..ScannedTrack::default()
            };
            ids.push(library.upsert_scanned(&scanned).expect("track").0);
        }
        for (vibe, members) in [
            ("Warmup", &ids[..1]),
            ("Peak", &ids[1..]),
            ("Peak/Deep", &ids[..]),
        ] {
            let v = library
                .create_vibe(&vibe.parse().expect("vibe"))
                .expect("create vibe");
            library.assign_vibe(members, v.id).expect("assign");
        }

        let path = match target {
            Target::Serato => {
                let serato = data.join("_Serato_");
                let subcrates = serato.join("Subcrates");
                fs::create_dir_all(&subcrates).expect("subcrates");
                let mut order =
                    NewOrder::parse(&utf16("[begin record]\n[end record]\n")).expect("order");
                for name in [
                    "Mine",
                    "Overtone",
                    "Overtone%%Warmup",
                    "Overtone%%Stale1",
                    "Overtone%%Stale2",
                ] {
                    fs::write(
                        subcrates.join(format!("{name}.crate")),
                        crate_bytes(&[name]),
                    )
                    .expect("write crate");
                    order.insert(name);
                }
                fs::write(serato.join("neworder.pref"), order.to_bytes()).expect("write neworder");
                serato
            }
            Target::RekordboxXml => {
                let xml = data.join("rekordbox.xml");
                let doc = overtone_sync_rekordbox::RekordboxXml::default();
                fs::write(&xml, overtone_sync_rekordbox::to_xml(&doc)).expect("write xml");
                xml
            }
            Target::RekordboxDb => {
                static SEED: OnceLock<TempDir> = OnceLock::new();
                let seed_dir = SEED.get_or_init(|| {
                    let dir = TempDir::new().expect("seed dir");
                    let track_strs: Vec<String> =
                        tracks.iter().map(|p| p.display().to_string()).collect();
                    let pairs = [
                        ("1", track_strs[0].as_str()),
                        ("2", track_strs[1].as_str()),
                        ("3", track_strs[2].as_str()),
                    ];
                    fixture::create_live(dir.path(), &pairs).expect("create live master.db");
                    dir
                });
                for entry in fs::read_dir(seed_dir.path()).expect("list seed") {
                    let from = entry.expect("entry").path();
                    fs::copy(&from, data.join(from.file_name().expect("name"))).expect("copy");
                }
                fs::write(data.join("masterPlaylists6.xml"), b"<playlists/>").expect("playlists");
                data.join("master.db")
            }
            Target::Traktor => {
                let nml = data.join("collection.nml");
                let entries: String = tracks
                    .iter()
                    .map(|p| {
                        let l = traktor::location_for(p, traktor::DEFAULT_STARTUP_VOLUME)
                            .expect("loc");
                        format!(
                            "<ENTRY TITLE=\"{}\"><LOCATION DIR=\"{}\" FILE=\"{}\" VOLUME=\"{}\" VOLUMEID=\"x\"></LOCATION></ENTRY>\n",
                            l.file, l.dir, l.file, l.volume
                        )
                    })
                    .collect();
                let doc = format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n\
<NML VERSION=\"20\"><HEAD COMPANY=\"www.native-instruments.com\" PROGRAM=\"Traktor Pro 4\"></HEAD>\n\
<COLLECTION ENTRIES=\"{}\">{entries}</COLLECTION>\n\
<PLAYLISTS><NODE TYPE=\"FOLDER\" NAME=\"$ROOT\"><SUBNODES COUNT=\"1\">\
<NODE TYPE=\"PLAYLIST\" NAME=\"Mine\"><PLAYLIST ENTRIES=\"0\" TYPE=\"LIST\" UUID=\"0a1b2c3d4e5f60718293a4b5c6d7e8f9\"></PLAYLIST>\n</NODE>\n\
</SUBNODES>\n</NODE>\n</PLAYLISTS>\n<INDEXING></INDEXING>\n</NML>\n",
                    tracks.len()
                );
                fs::write(&nml, doc).expect("write nml");
                nml
            }
        };

        Self {
            target,
            _dir: dir,
            library,
            folders: SyncFolders::under(&root.join("app")),
            data,
            path,
        }
    }

    fn sync(&self) -> Result<(), CoreError> {
        let roots = ProtectedRoots::none();
        match self.target {
            Target::Serato => {
                let plans = plan_serato(&self.library, Some(&self.path))?;
                apply_serato_with(&self.library, &plans, &self.folders, &roots, &app_closed)
                    .map(drop)
            }
            Target::RekordboxXml => {
                export_rekordbox_xml_with(&self.library, Some(&self.path), &self.folders, &roots)
                    .map(drop)
            }
            Target::RekordboxDb => apply_rekordbox_tags_with(
                &self.library,
                Some(&self.path),
                &self.folders,
                &roots,
                &app_closed,
            )
            .map(drop),
            Target::Traktor => apply_traktor_sync_with(
                &self.library,
                Some(&self.path),
                &self.folders,
                &roots,
                &app_closed,
            )
            .map(drop),
        }
    }

    fn recover(&self) -> Vec<overtone_core::dj_write::InterruptedWrite> {
        recover_with(
            &self.library,
            &self.folders,
            &ProtectedRoots::none(),
            &app_closed,
            None,
        )
        .expect("recover")
    }

    fn journal_folders(&self) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(&self.folders.journal) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect()
    }
}

fn measure_before_after_and_points(target: Target) -> (Snapshot, Snapshot, usize) {
    let h = Harness::new(target);
    let before = snapshot_tree(&h.data);
    let points = match run(usize::MAX, Fault::Crash, || h.sync()) {
        Run::Returned(res, points) => {
            res.expect("baseline sync");
            points
        }
        Run::Crashed => unreachable!(),
    };
    let after = snapshot_tree(&h.data);
    assert_ne!(before, after, "{target:?} sync made no changes");
    (before, after, points)
}

/// Logical summary of a Rekordbox `master.db` (integrity, credential row,
/// Overtone tags + assignments), independent of SQLCipher salt / timestamps.
fn db_logical_state(path: &Path) -> Vec<(String, Vec<String>)> {
    let dir = TempDir::new().expect("copy dir");
    for suffix in ["", "-wal", "-shm"] {
        let mut src = path.as_os_str().to_owned();
        src.push(suffix);
        let src = PathBuf::from(src);
        if src.exists() {
            let mut dst = dir.path().join("master.db").into_os_string();
            dst.push(suffix);
            fs::copy(&src, PathBuf::from(dst)).expect("copy db");
        }
    }
    let copy = dir.path().join("master.db");
    let db = MasterDb::open(&copy).expect("open master.db");
    db.check_integrity().expect("integrity_check");
    assert_eq!(
        fixture::credential_row(&copy).expect("cred"),
        Some(fixture::CREDENTIAL_SECRET.to_owned())
    );
    assert_eq!(
        db.my_tags_named(fixture::WAL_ONLY_TAG)
            .expect("wal tag")
            .len(),
        1,
        "WAL-only user tag was lost"
    );
    let tags = db.overtone_tags().expect("overtone_tags");
    let ids: Vec<String> = tags.iter().map(|t| t.id.clone()).collect();
    let mut assigned = db.tag_assignments(&ids).expect("assignments");
    let mut rows: Vec<(String, Vec<String>)> = tags
        .into_iter()
        .map(|t| {
            let mut content_ids: Vec<String> = assigned
                .remove(&t.id)
                .unwrap_or_default()
                .into_iter()
                .map(|r| r.content_id)
                .collect();
            content_ids.sort();
            (t.name, content_ids)
        })
        .collect();
    rows.sort();
    rows
}

#[test]
fn every_phase_crash_recovers_cleanly_without_temp_files_and_restores_exact_original() {
    for target in [
        Target::Serato,
        Target::RekordboxXml,
        Target::RekordboxDb,
        Target::Traktor,
    ] {
        let (before, after, points) = measure_before_after_and_points(target);
        assert!(points >= 10, "{target:?} had only {points} fault points");
        let after_db_state = (target == Target::RekordboxDb).then(|| {
            let h = Harness::new(target);
            h.sync().expect("baseline db sync");
            db_logical_state(&h.path)
        });

        let mut rolled_back = 0usize;
        let mut rolled_forward = 0usize;

        for at in 0..points {
            let h = Harness::new(target);
            assert!(
                matches!(run(at, Fault::Crash, || h.sync()), Run::Crashed),
                "{target:?} did not crash at point {at}"
            );

            // Recovery must settle cleanly and leave no temp files behind.
            let found = h.recover();
            assert!(
                !has_temp_files(&h.data),
                "{target:?} left .overtone-*.tmp after recovery from crash at {at}"
            );
            let now = snapshot_tree(&h.data);
            let is_before = now == before;
            let is_after = if target == Target::RekordboxDb {
                !is_before && db_logical_state(&h.path) == *after_db_state.as_ref().unwrap()
            } else {
                now == after
            };
            assert!(
                is_before || is_after,
                "{target:?} crash at {at} left half-applied state! found={found:?}"
            );

            // Second recovery is a clean no-op.
            assert!(h.recover().is_empty());

            if is_before {
                rolled_back += 1;
            } else {
                rolled_forward += 1;
                if target == Target::RekordboxDb {
                    assert!(
                        !h.data.join("master.db-wal").exists()
                            && !h.data.join("master.db-shm").exists(),
                        "rolled-forward master.db left stale WAL/SHM sidecars after crash at {at}"
                    );
                }
                // When rolled forward, restoring the backup puts back the
                // exact pre-sync state (byte-for-byte for Serato/XML/Traktor;
                // verified row/integrity state for master.db).
                let runs = h.library.sync_runs(10).expect("runs");
                let run_id = runs
                    .iter()
                    .find(|r| r.backup_path.is_some())
                    .expect("backup recorded")
                    .id;
                apply_restore_with(
                    &h.library,
                    &BackupRef::Run(run_id),
                    None,
                    &h.folders,
                    &ProtectedRoots::none(),
                    &app_closed,
                )
                .expect("restore");
                assert!(!has_temp_files(&h.data));
                if target == Target::RekordboxDb {
                    assert!(
                        db_logical_state(&h.path).is_empty(),
                        "restored master.db still had Overtone tags after crash at {at}"
                    );
                } else {
                    assert_eq!(
                        snapshot_tree(&h.data),
                        before,
                        "{target:?} restore after crash at {at} did not match exact pre-sync state"
                    );
                }
            }
        }

        assert!(rolled_back > 0, "{target:?} never crashed before decision");
        assert!(
            rolled_forward > 0,
            "{target:?} never crashed after decision"
        );
    }
}

#[test]
fn mid_multi_file_serato_swap_with_leftover_temps_recovers_and_restores_byte_for_byte() {
    let (before, after, points) = measure_before_after_and_points(Target::Serato);
    // Find a crash point strictly mid-swap (after at least one crate was
    // changed on disk, before all crates + neworder + deletions completed).
    let mut mid_swap_seen = 0usize;
    for at in 0..points {
        let h = Harness::new(Target::Serato);
        assert!(matches!(run(at, Fault::Crash, || h.sync()), Run::Crashed));
        let mid = snapshot_tree(&h.data);
        if mid != before && mid != after {
            mid_swap_seen += 1;
            // Also plant an extra leftover `.overtone-<id>.tmp` beside a crate
            // to verify recovery cleans up temp files from the crashed swap.
            let journal_id = h.journal_folders()[0]
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let stray_tmp = h
                .path
                .join("Subcrates")
                .join(format!(".overtone-{journal_id}.tmp"));
            fs::write(&stray_tmp, b"partial crate bytes").unwrap();

            let found = h.recover();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].state, InterruptedState::Finished);
            assert!(!stray_tmp.exists(), "stray temp file was not cleaned up");
            assert!(!has_temp_files(&h.data));
            assert_eq!(snapshot_tree(&h.data), after);
        }
    }
    assert!(
        mid_swap_seen >= 3,
        "expected multiple mid-swap Serato states, saw {mid_swap_seen}"
    );
}

#[test]
fn missing_or_corrupted_staged_copy_reports_needs_decision_without_touching_live_files() {
    let (_, _, points) = measure_before_after_and_points(Target::Traktor);
    // Crash right after journal.json is written, before the target is replaced.
    let mut tested = false;
    for at in 0..points {
        let h = Harness::new(Target::Traktor);
        let live_before = snapshot_tree(&h.data);
        assert!(matches!(run(at, Fault::Crash, || h.sync()), Run::Crashed));
        let folders = h.journal_folders();
        let Some(folder) = folders
            .into_iter()
            .find(|f| f.join("journal.json").is_file() && f.join("0").is_file())
        else {
            continue;
        };
        if snapshot_tree(&h.data) != live_before {
            continue;
        }
        // Corrupt the staged copy `0`.
        fs::write(folder.join("0"), b"corrupted staged file").unwrap();
        let found = h.recover();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].state, InterruptedState::NeedsDecision);
        assert_eq!(
            snapshot_tree(&h.data),
            live_before,
            "corrupted staged copy must never touch live target"
        );
        // Deleting the staged copy altogether also yields NeedsDecision.
        fs::remove_file(folder.join("0")).unwrap();
        let found = h.recover();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].state, InterruptedState::NeedsDecision);
        assert_eq!(snapshot_tree(&h.data), live_before);

        // User chooses "keep current" -> journal cleaned up cleanly.
        keep_current_with(
            &h.library,
            &h.folders,
            &ProtectedRoots::none(),
            None,
            &found[0].id,
        )
        .expect("keep current");
        assert!(h.recover().is_empty());
        assert_eq!(snapshot_tree(&h.data), live_before);
        tested = true;
        break;
    }
    assert!(tested, "never found a post-journal pre-swap crash point");
}

#[test]
fn structurally_unsound_and_future_version_journals_are_rejected_without_touching_files() {
    let h = Harness::new(Target::Serato);
    let live_before = snapshot_tree(&h.data);

    let bad_journals = [
        // Truncated JSON
        r#"{"version": 1, "goal": "finish""#.to_owned(),
        // Future version
        r#"{"version":99,"goal":"finish","done":false,"target":"/tmp/x","started_at":1,"anchor":"/tmp","anchor_created":null,"new_folders":[],"backup_dir":null,"slots":[],"steps":[],"details":{}}"#.to_owned(),
        // Out-of-range step index (step 5 when slots is empty)
        r#"{"version":1,"goal":"finish","done":false,"target":"/tmp/x","started_at":1,"anchor":"/tmp","anchor_created":null,"new_folders":[],"backup_dir":null,"slots":[],"steps":[5],"details":{}}"#.to_owned(),
        // Mismatched versions.len() (slot 0 has 1 version but 2 steps reference it)
        r#"{"version":1,"goal":"finish","done":false,"target":"/tmp/x","started_at":1,"anchor":"/tmp","anchor_created":null,"new_folders":[],"backup_dir":null,"slots":[{"path":"/tmp/x","role":"tracked","versions":[null]}],"steps":[0,0],"details":{}}"#.to_owned(),
    ];

    for (idx, payload) in bad_journals.iter().enumerate() {
        let dir = h.folders.journal.join(format!("bad-{idx}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("journal.json"), payload).unwrap();
    }

    let listed = interrupted_writes_with(&h.library, &h.folders, None).expect("list");
    assert_eq!(listed.len(), bad_journals.len());
    for item in &listed {
        assert_eq!(item.state, InterruptedState::NeedsDecision);
    }

    let found = h.recover();
    assert_eq!(found.len(), bad_journals.len());
    for item in &found {
        assert_eq!(item.state, InterruptedState::NeedsDecision);
    }
    assert_eq!(snapshot_tree(&h.data), live_before);

    for item in found {
        keep_current_with(
            &h.library,
            &h.folders,
            &ProtectedRoots::none(),
            None,
            &item.id,
        )
        .expect("discard unreadable");
    }
    assert!(h.recover().is_empty());
    assert_eq!(snapshot_tree(&h.data), live_before);
}

/// Precomputed post-journal, pre-swap crash point and clean before/after
/// snapshots for `Target::RekordboxXml`.
fn xml_post_journal_crash_point() -> &'static (usize, Snapshot, Snapshot) {
    static INFO: OnceLock<(usize, Snapshot, Snapshot)> = OnceLock::new();
    INFO.get_or_init(|| {
        let (before, after, points) = measure_before_after_and_points(Target::RekordboxXml);
        for at in 0..points {
            let h = Harness::new(Target::RekordboxXml);
            let _ = run(at, Fault::Crash, || h.sync());
            let has_journal = h
                .journal_folders()
                .into_iter()
                .any(|d| d.join("journal.json").is_file());
            if has_journal && snapshot_tree(&h.data) == before {
                return (at, before, after);
            }
        }
        panic!("never found a post-journal pre-swap crash point for RekordboxXml");
    })
}

proptest! {
    #![proptest_config(config(64))]

    /// Arbitrary byte flips or truncations on a live `journal.json` never
    /// panic during `interrupted_writes_with` or `recover_with`, and leave
    /// the live DJ target byte-identical to either `live_before` or `live_after`.
    #[test]
    fn mutated_or_truncated_journal_json_never_panics_or_corrupts(
        flips in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..6),
        cut in prop::option::of(any::<prop::sample::Index>()),
    ) {
        let &(crash_at, ref live_before, ref live_after) = xml_post_journal_crash_point();
        let h = Harness::new(Target::RekordboxXml);
        prop_assert!(matches!(run(crash_at, Fault::Crash, || h.sync()), Run::Crashed));
        let journal_path = h
            .journal_folders()
            .into_iter()
            .find(|d| d.join("journal.json").is_file())
            .expect("journal created")
            .join("journal.json");

        let mut bytes = fs::read(&journal_path).unwrap();
        for (idx, val) in flips {
            let at = idx.index(bytes.len());
            bytes[at] ^= val | 1;
        }
        if let Some(cut) = cut {
            bytes.truncate(cut.index(bytes.len()));
        }
        fs::write(&journal_path, &bytes).unwrap();

        let _ = interrupted_writes_with(&h.library, &h.folders, None);
        let res = recover_with(
            &h.library,
            &h.folders,
            &ProtectedRoots::none(),
            &app_closed,
            None,
        );
        prop_assert!(res.is_ok(), "recover errored unexpectedly: {res:?}");
        let now = snapshot_tree(&h.data);
        prop_assert!(
            now == *live_before || now == *live_after,
            "live XML left in unexpected state after mutated journal recovery"
        );
    }
}
