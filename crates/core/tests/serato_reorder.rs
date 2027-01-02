//! Taking over an order changed in Serato.

use std::path::{Path, PathBuf};

use overtone_core::CoreError;
use overtone_core::dj_write::SyncFolders;
use overtone_core::fs::ProtectedRoots;
use overtone_core::library::{Library, ScannedTrack};
use overtone_core::model::{BlockId, BlockTrack, DjApp, TrackId};
use overtone_core::restore::{self, BackupRef};
use overtone_core::sync::{
    FileAction, SeratoKeptOrder, SeratoReorder, SeratoSyncPlan, apply_serato_with,
    plan_serato_keeping, take_serato_order,
};
use overtone_sync_serato::CrateFile;
use tempfile::TempDir;

struct Setup {
    dir: TempDir,
    library: Library,
    serato_dir: PathBuf,
    ids: Vec<TrackId>,
}

#[expect(clippy::unnecessary_wraps, reason = "the shape of the process check")]
fn closed(_: DjApp) -> Result<(), CoreError> {
    Ok(())
}

impl Setup {
    fn new() -> Self {
        let dir = TempDir::new().expect("tempdir");
        let library = Library::open_in_memory().expect("open");
        let ids = (0..4)
            .map(|n| {
                let track = ScannedTrack {
                    path: dir.path().join(format!("{n}.flac")).display().to_string(),
                    ..ScannedTrack::default()
                };
                library.upsert_scanned(&track).expect("track").0
            })
            .collect();
        let serato_dir = dir.path().join("_Serato_");
        Self {
            dir,
            library,
            serato_dir,
            ids,
        }
    }

    fn folders(&self) -> SyncFolders {
        SyncFolders::under(self.dir.path())
    }

    /// A block of the tracks at `order`.
    fn block(&self, name: &str, order: &[usize]) -> BlockId {
        let tracks: Vec<TrackId> = order.iter().map(|&n| self.ids[n]).collect();
        self.library.create_block(name, &tracks).expect("block").id
    }

    fn set(&self, block: BlockId, order: &[usize]) {
        let tracks: Vec<BlockTrack> = order
            .iter()
            .map(|&n| BlockTrack {
                track_id: self.ids[n],
                transition_id: None,
            })
            .collect();
        self.library.set_block_tracks(block, &tracks).expect("set");
    }

    /// The block's tracks, as the numbers they were made with.
    fn order(&self, block: BlockId) -> Vec<usize> {
        let tracks = self.library.block(block).expect("block").tracks;
        tracks
            .iter()
            .map(|t| {
                self.ids
                    .iter()
                    .position(|&id| id == t.track_id)
                    .expect("id")
            })
            .collect()
    }

    fn plan_keeping(&self, keep: &[SeratoKeptOrder]) -> SeratoSyncPlan {
        plan_serato_keeping(&self.library, Some(&self.serato_dir), keep)
            .expect("plan")
            .remove(0)
    }

    fn plan(&self) -> SeratoSyncPlan {
        self.plan_keeping(&[])
    }

    fn apply_plan(&self, plan: &SeratoSyncPlan) -> Result<(), CoreError> {
        apply_serato_with(
            &self.library,
            std::slice::from_ref(plan),
            &self.folders(),
            &ProtectedRoots::none(),
            &closed,
        )
        .map(drop)
    }

    fn apply(&self) {
        self.apply_plan(&self.plan()).expect("apply");
    }

    fn crate_file(&self, name: &str) -> PathBuf {
        self.serato_dir
            .join(format!("Subcrates/Overtone%%Blocks%%{name}.crate"))
    }

    /// The track numbers in a crate, in its order.
    fn in_serato(&self, name: &str) -> Vec<usize> {
        let bytes = std::fs::read(self.crate_file(name)).expect("crate");
        let paths = CrateFile::parse(&bytes)
            .expect("parse")
            .track_paths()
            .expect("paths");
        paths
            .iter()
            .map(|path| {
                let stem = Path::new(path).file_stem().expect("stem");
                stem.to_str().expect("text").parse().expect("number")
            })
            .collect()
    }

    /// What Serato does when the DJ drags tracks, adds, or removes them.
    fn save_in_serato(&self, name: &str, order: &[usize]) {
        let file = self.crate_file(name);
        let bytes = std::fs::read(&file).expect("crate");
        let mut saved = CrateFile::parse(&bytes).expect("parse");
        let paths: Vec<String> = order
            .iter()
            .map(|n| {
                let path = self.dir.path().join(format!("{n}.flac"));
                path.display()
                    .to_string()
                    .trim_start_matches('/')
                    .to_owned()
            })
            .collect();
        saved.set_track_paths(&paths);
        std::fs::write(&file, saved.to_bytes().expect("bytes")).expect("write");
    }

    fn take(&self, block: BlockId) {
        take_serato_order(&self.library, &[self.plan()], block, None, None).expect("take");
    }
}

fn numbers(reorder: &SeratoReorder) -> Vec<usize> {
    reorder
        .tracks
        .iter()
        .map(|path| {
            let stem = path.file_stem().expect("stem");
            stem.to_str().expect("text").parse().expect("number")
        })
        .collect()
}

fn action<'a>(plan: &'a SeratoSyncPlan, name: &str) -> Option<&'a FileAction> {
    let filename = format!("Overtone%%Blocks%%{name}.crate");
    plan.files
        .iter()
        .find(|file| file.filename == filename)
        .map(|file| &file.action)
}

#[test]
fn an_order_changed_in_serato_is_left_alone_until_chosen_and_the_rest_syncs() {
    let setup = Setup::new();
    let peak = setup.block("Peak", &[0, 1, 2]);
    let late = setup.block("Late", &[0, 1]);
    setup.apply();
    assert!(!setup.plan().has_changes(), "neither changed");
    assert!(setup.plan().reorders.is_empty());

    setup.save_in_serato("Peak", &[2, 0, 1]);
    setup.set(late, &[1, 0]);
    let plan = setup.plan();
    assert_eq!(plan.reorders.len(), 1);
    let reorder = &plan.reorders[0];
    assert_eq!((reorder.block_id, reorder.name.as_str()), (peak.0, "Peak"));
    assert_eq!(numbers(reorder), [2, 0, 1]);
    assert!(!reorder.block_changed && !reorder.keep_overtone);
    assert_eq!(action(&plan, "Peak"), Some(&FileAction::Held));
    assert!(
        matches!(
            action(&plan, "Late"),
            Some(FileAction::Update {
                reordered: true,
                ..
            })
        ),
        "only Overtone changed this one"
    );

    setup.apply_plan(&plan).expect("apply");
    assert_eq!(setup.in_serato("Peak"), [2, 0, 1]);
    assert_eq!(setup.in_serato("Late"), [1, 0]);
    assert_eq!(setup.plan().reorders.len(), 1, "still to be chosen");

    setup.take(peak);
    assert_eq!(setup.order(peak), [2, 0, 1]);
    let after = setup.plan();
    assert!(after.reorders.is_empty() && !after.has_changes());

    // Applying remembers the taken order, so a later change is Overtone's.
    setup.apply();
    setup.set(peak, &[0, 1, 2]);
    assert!(setup.plan().reorders.is_empty());
}

#[test]
fn both_changed_offers_the_same_choice_and_keeping_overtones_writes_it() {
    let setup = Setup::new();
    let peak = setup.block("Peak", &[0, 1, 2]);
    setup.apply();
    setup.save_in_serato("Peak", &[2, 0, 1]);
    setup.set(peak, &[1, 0, 2, 3]);

    let plan = setup.plan();
    assert!(plan.reorders[0].block_changed);
    assert_eq!(action(&plan, "Peak"), Some(&FileAction::Held));

    let keep = setup.plan_keeping(&[SeratoKeptOrder {
        block_id: peak,
        serato_dir: None,
        seen: None,
    }]);
    assert!(keep.reorders[0].keep_overtone);
    setup.apply_plan(&keep).expect("apply");
    assert_eq!(setup.in_serato("Peak"), [1, 0, 2, 3]);
    assert!(setup.plan().reorders.is_empty());
}

#[test]
fn a_track_the_crate_lacks_stays_after_the_one_it_followed() {
    let setup = Setup::new();
    let peak = setup.block("Peak", &[3, 0, 1, 2]);
    // A missing file isn't in the crate.
    setup
        .library
        .set_missing(&[setup.ids[3], setup.ids[1]], Some(1))
        .expect("missing");
    setup.apply();
    assert_eq!(setup.in_serato("Peak"), [0, 2]);
    setup.save_in_serato("Peak", &[2, 0]);
    setup.take(peak);
    assert_eq!(setup.order(peak), [3, 2, 0, 1]);
    assert!(!setup.plan().has_changes());
}

#[test]
fn a_chosen_transition_stays_only_while_the_same_track_follows() {
    let setup = Setup::new();
    let peak = setup.block("Peak", &[0, 1, 2, 3]);
    let chosen = |a: usize, b: usize| {
        let saved = setup
            .library
            .note_transition(setup.ids[a], setup.ids[b], "", false)
            .expect("note");
        Some(saved.id)
    };
    let transitions = [chosen(0, 1), None, chosen(2, 3), None];
    let tracks: Vec<BlockTrack> = transitions
        .iter()
        .zip(&setup.ids)
        .map(|(&transition_id, &track_id)| BlockTrack {
            track_id,
            transition_id,
        })
        .collect();
    setup.library.set_block_tracks(peak, &tracks).expect("set");
    setup.apply();
    setup.save_in_serato("Peak", &[2, 0, 1, 3]);
    setup.take(peak);
    let kept: Vec<_> = setup
        .library
        .block(peak)
        .expect("block")
        .tracks
        .iter()
        .map(|t| t.transition_id)
        .collect();
    assert_eq!(kept, [None, transitions[0], None, None]);
}

#[test]
fn adds_and_removes_in_serato_repeats_and_no_record_sync_as_before() {
    let setup = Setup::new();
    let peak = setup.block("Peak", &[0, 1, 2]);
    setup.apply();

    for saved in [&[3, 2, 0, 1][..], &[2, 0]] {
        setup.save_in_serato("Peak", saved);
        let plan = setup.plan();
        assert!(plan.reorders.is_empty(), "{saved:?}");
        assert!(matches!(
            action(&plan, "Peak"),
            Some(FileAction::Update { .. })
        ));
    }

    setup.set(peak, &[0, 1, 2, 0]);
    setup.apply();
    setup.save_in_serato("Peak", &[2, 0, 1]);
    assert!(setup.plan().reorders.is_empty(), "repeats a track");
    assert!(take_serato_order(&setup.library, &[setup.plan()], peak, None, None).is_err());

    setup.set(peak, &[0, 1, 2]);
    setup.apply();
    setup
        .library
        .forget_serato_block_crates(&setup.serato_dir.display().to_string())
        .expect("forget");
    setup.save_in_serato("Peak", &[2, 0, 1]);
    let plan = setup.plan();
    assert!(plan.reorders.is_empty(), "synced by an older version");
    setup.apply_plan(&plan).expect("apply");
    assert_eq!(setup.in_serato("Peak"), [0, 1, 2]);
}

#[test]
fn a_renamed_block_keeps_its_serato_order_and_a_deleted_one_goes() {
    let setup = Setup::new();
    let peak = setup.block("Peak", &[0, 1, 2]);
    setup.apply();
    setup.save_in_serato("Peak", &[2, 0, 1]);
    setup.library.rename_block(peak, "Drop").expect("rename");

    let plan = setup.plan();
    assert_eq!(plan.reorders[0].filename, "Overtone%%Blocks%%Peak.crate");
    assert_eq!(action(&plan, "Peak"), Some(&FileAction::Held));
    assert_eq!(action(&plan, "Drop"), None);
    setup.apply_plan(&plan).expect("apply");
    assert!(setup.crate_file("Peak").exists());

    setup.take(peak);
    setup.apply();
    assert!(!setup.crate_file("Peak").exists());
    assert_eq!(setup.in_serato("Drop"), [2, 0, 1]);

    setup.save_in_serato("Drop", &[0, 1, 2]);
    setup.library.delete_block(peak).expect("delete");
    assert!(setup.plan().reorders.is_empty());
    assert!(setup.library.serato_block_crates().expect("all").is_empty());
}

#[test]
fn a_failed_apply_keeps_the_record_and_a_restore_forgets_it() {
    let setup = Setup::new();
    let peak = setup.block("Peak", &[0, 1, 2]);
    setup.apply();
    let written = setup.library.serato_block_crates().expect("record");
    setup.set(peak, &[1, 0, 2]);

    let plan = setup.plan();
    setup.save_in_serato("Peak", &[2, 0, 1]);
    assert!(setup.apply_plan(&plan).is_err(), "changed since the plan");
    assert_eq!(
        setup.library.serato_block_crates().expect("record"),
        written
    );

    setup.save_in_serato("Peak", &[0, 1, 2]);
    setup.apply();
    let run = setup.library.sync_runs(1).expect("runs")[0].id;
    restore::apply_restore_with(
        &setup.library,
        &BackupRef::Run(run),
        None,
        &setup.folders(),
        &ProtectedRoots::none(),
        &closed,
    )
    .expect("restore");
    assert_eq!(setup.in_serato("Peak"), [0, 1, 2]);
    assert!(
        setup
            .library
            .serato_block_crates()
            .expect("record")
            .is_empty()
    );
    assert!(setup.plan().reorders.is_empty());
}

#[test]
fn each_serato_folder_has_its_own_order_to_take() {
    let mut setup = Setup::new();
    let peak = setup.block("Peak", &[0, 1, 2]);
    let first = setup.serato_dir.clone();
    let second = setup.dir.path().join("other/_Serato_");
    let mut plans = Vec::new();
    for (dir, saved) in [(&first, [2, 0, 1]), (&second, [1, 0, 2])] {
        setup.serato_dir.clone_from(dir);
        setup.apply();
        setup.save_in_serato("Peak", &saved);
        plans.push(setup.plan());
    }
    let take = |folder| take_serato_order(&setup.library, &plans, peak, folder, None);
    assert!(take(None).is_err(), "which folder?");
    take(Some(&second)).expect("take");
    assert_eq!(setup.order(peak), [1, 0, 2]);
    // The other folder now differs from both.
    setup.serato_dir = first;
    assert!(setup.plan().reorders[0].block_changed);
}

#[test]
fn dragging_back_after_taking_an_order_is_offered_again() {
    let setup = Setup::new();
    let peak = setup.block("Peak", &[0, 1, 2]);
    setup.apply();
    setup.save_in_serato("Peak", &[2, 0, 1]);
    setup.take(peak);
    setup.save_in_serato("Peak", &[0, 1, 2]);
    let plan = setup.plan();
    setup.apply_plan(&plan).expect("apply");
    assert_eq!(setup.in_serato("Peak"), [0, 1, 2], "{:?}", plan.reorders);
}

#[test]
fn a_folder_given_with_a_trailing_slash_is_the_same_folder() {
    let mut setup = Setup::new();
    setup.block("Peak", &[0, 1, 2]);
    setup.apply();
    setup.save_in_serato("Peak", &[2, 0, 1]);
    setup.serato_dir = PathBuf::from(format!("{}/", setup.serato_dir.display()));
    assert_eq!(setup.plan().reorders.len(), 1);
}

#[test]
fn a_new_block_with_the_old_name_waits_for_the_renamed_blocks_choice() {
    let setup = Setup::new();
    let peak = setup.block("Peak", &[0, 1, 2]);
    setup.apply();
    setup.save_in_serato("Peak", &[2, 0, 1]);
    setup.library.rename_block(peak, "Drop").expect("rename");
    setup.block("Peak", &[3]);
    let plan = setup.plan();
    assert_eq!(plan.reorders.len(), 1);
    assert_eq!(action(&plan, "Peak"), Some(&FileAction::Held));
    assert_eq!(action(&plan, "Drop"), None);
    setup.apply_plan(&plan).expect("apply");
    assert_eq!(setup.in_serato("Peak"), [2, 0, 1]);

    setup.take(peak);
    setup.apply();
    assert_eq!(setup.in_serato("Drop"), [2, 0, 1]);
    assert_eq!(setup.in_serato("Peak"), [3]);
}

#[test]
fn blocks_that_swap_names_keep_each_serato_order_until_chosen() {
    let setup = Setup::new();
    let a = setup.block("A", &[0, 1]);
    let b = setup.block("B", &[2, 3]);
    setup.apply();
    setup.save_in_serato("A", &[1, 0]);
    setup.library.rename_block(a, "Spare").expect("rename");
    setup.library.rename_block(b, "A").expect("rename");
    setup.library.rename_block(a, "B").expect("rename");

    let plan = setup.plan();
    assert_eq!(plan.reorders.len(), 1);
    assert_eq!(plan.reorders[0].block_id, a.0);
    setup.apply_plan(&plan).expect("apply");
    assert_eq!(setup.in_serato("A"), [1, 0]);

    setup.take(a);
    setup.apply();
    assert_eq!(
        (setup.in_serato("A"), setup.in_serato("B")),
        (vec![2, 3], vec![1, 0])
    );

    // Both reordered, then swapped back.
    setup.save_in_serato("A", &[3, 2]);
    setup.save_in_serato("B", &[0, 1]);
    setup.library.rename_block(a, "Spare").expect("rename");
    setup.library.rename_block(b, "B").expect("rename");
    setup.library.rename_block(a, "A").expect("rename");
    let plan = setup.plan();
    assert_eq!(plan.reorders.len(), 2);
    setup.apply_plan(&plan).expect("apply");
    assert_eq!(
        (setup.in_serato("A"), setup.in_serato("B")),
        (vec![3, 2], vec![0, 1])
    );
}

#[test]
fn a_file_gone_missing_keeps_its_place_in_seratos_order() {
    let setup = Setup::new();
    let peak = setup.block("Peak", &[0, 1, 2]);
    setup.apply();
    setup.save_in_serato("Peak", &[2, 1, 0]);
    setup
        .library
        .set_missing(&[setup.ids[1]], Some(1))
        .expect("missing");
    let plan = setup.plan();
    assert!(!plan.reorders[0].block_changed);
    assert_eq!(numbers(&plan.reorders[0]), [2, 1, 0]);
    setup.take(peak);
    assert_eq!(setup.order(peak), [2, 1, 0]);
}

#[test]
fn moving_only_a_missing_track_is_still_offered() {
    let setup = Setup::new();
    let peak = setup.block("Peak", &[0, 1, 2]);
    setup.apply();
    setup.save_in_serato("Peak", &[1, 0, 2]);
    setup
        .library
        .set_missing(&[setup.ids[1]], Some(1))
        .expect("missing");
    assert_eq!(action(&setup.plan(), "Peak"), Some(&FileAction::Held));
    setup.take(peak);
    assert_eq!(setup.order(peak), [1, 0, 2]);
}

#[test]
fn a_track_removed_from_the_block_is_not_listed_though_another_crate_has_it() {
    let setup = Setup::new();
    let peak = setup.block("Peak", &[0, 1, 2]);
    setup.block("Other", &[1]);
    setup.apply();
    setup.save_in_serato("Peak", &[2, 1, 0]);
    setup.set(peak, &[0, 2]);
    assert_eq!(numbers(&setup.plan().reorders[0]), [2, 0]);
}

#[test]
fn keeping_overtones_order_does_not_cover_a_newer_serato_order() {
    let setup = Setup::new();
    let peak = setup.block("Peak", &[0, 1, 2]);
    setup.apply();
    setup.save_in_serato("Peak", &[2, 0, 1]);
    let mut keep = [SeratoKeptOrder {
        block_id: peak,
        serato_dir: None,
        seen: None,
    }];
    keep[0].seen = Some(setup.plan().reorders[0].tracks.clone());
    assert!(setup.plan_keeping(&keep).reorders[0].keep_overtone);
    setup.save_in_serato("Peak", &[1, 2, 0]);
    setup.apply_plan(&setup.plan_keeping(&keep)).expect("apply");
    assert_eq!(setup.in_serato("Peak"), [1, 2, 0]);
}

#[test]
fn a_preview_where_crate_and_block_match_starts_the_record() {
    let setup = Setup::new();
    setup.block("Peak", &[0, 1, 2]);
    setup.apply();
    setup
        .library
        .forget_serato_block_crates(&setup.serato_dir.display().to_string())
        .expect("forget");
    assert!(!setup.plan().has_changes());
    setup.save_in_serato("Peak", &[2, 0, 1]);
    assert_eq!(setup.plan().reorders.len(), 1);
}

#[test]
fn a_damaged_old_crate_of_a_renamed_block_is_left_alone_with_a_warning() {
    let setup = Setup::new();
    let peak = setup.block("Peak", &[0, 1, 2]);
    setup.apply();
    std::fs::write(setup.crate_file("Peak"), b"not a crate").expect("damage");
    setup.library.rename_block(peak, "Drop").expect("rename");
    for _ in 0..2 {
        let plan = setup.plan();
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("Blocks%%Peak.crate")),
            "{:?}",
            plan.warnings
        );
        assert_eq!(action(&plan, "Peak"), None);
        setup.apply_plan(&plan).expect("apply");
    }
    assert_eq!(setup.in_serato("Drop"), [0, 1, 2]);
    assert_eq!(
        std::fs::read(setup.crate_file("Peak")).expect("kept"),
        b"not a crate"
    );
}

#[test]
fn a_damaged_block_crate_is_named() {
    let setup = Setup::new();
    setup.block("Peak", &[0, 1, 2]);
    setup.apply();
    std::fs::write(setup.crate_file("Peak"), b"not a crate").expect("damage");
    let error =
        plan_serato_keeping(&setup.library, Some(&setup.serato_dir), &[]).expect_err("damaged");
    assert!(error.to_string().contains("Blocks%%Peak.crate"), "{error}");
}
