//! Planning around smart crates: they are listed, never written, and no new
//! crate may take their name.

use super::*;
use crate::codec::{CrateFile, Record, TAG_VERSION};
use crate::smart::SMART_CRATE_VERSION;
use crate::testutil::Fixture;
use crate::testutil::apply;
use overtone_fs::ProtectedRoots;

fn want(fx: &Fixture, segments: &[&str], tracks: &[&str]) -> DesiredCrate {
    DesiredCrate {
        segments: segments.iter().map(|s| (*s).to_owned()).collect(),
        tracks: tracks.iter().map(|t| fx.track(t)).collect(),
        ordered: false,
    }
}

fn make_plan(fx: &Fixture, desired: &[DesiredCrate]) -> SeratoSyncPlan {
    plan_sync(&fx.serato, &fx.home, DEFAULT_ROOT_CRATE, desired).unwrap()
}

fn write_smart_crate(fx: &Fixture, filename: &str) {
    let dir = fx.serato.join("SmartCrates");
    std::fs::create_dir_all(&dir).unwrap();
    let bytes = CrateFile {
        records: vec![
            Record::text(TAG_VERSION, SMART_CRATE_VERSION),
            Record::track("Users/dj/Music/a.mp3"),
        ],
    }
    .to_bytes()
    .unwrap();
    std::fs::write(dir.join(filename), bytes).unwrap();
}

fn smart_warning(plan: &SeratoSyncPlan) -> Option<&String> {
    plan.warnings.iter().find(|w| w.contains("smart crate"))
}

#[test]
fn smart_crates_are_listed_and_never_written() {
    let fx = Fixture::new(&[]);
    write_smart_crate(&fx, "Fast.scrate");
    let before = std::fs::read(fx.serato.join("SmartCrates/Fast.scrate")).unwrap();
    let plan = make_plan(&fx, &[want(&fx, &["Dubs"], &["a.flac"])]);
    assert_eq!(plan.smart_crates.len(), 1);
    assert_eq!(plan.smart_crates[0].name, "Fast");
    assert_eq!(plan.smart_crates[0].track_count, 1);
    assert!(plan.files.iter().all(|f| !f.filename.ends_with(".scrate")));
    assert!(smart_warning(&plan).is_none());
    apply(
        &plan,
        &ProtectedRoots::none(),
        &fx.dir.path().join("backups"),
    )
    .unwrap();
    let after = std::fs::read(fx.serato.join("SmartCrates/Fast.scrate")).unwrap();
    assert_eq!(before, after);
}

#[test]
fn a_new_crate_named_like_a_smart_crate_is_not_created() {
    let fx = Fixture::new(&[]);
    write_smart_crate(&fx, "overtone%%dubs.scrate");
    write_smart_crate(&fx, "Overtone\u{226b}\u{226b}Warmup.scrate");
    let plan = make_plan(
        &fx,
        &[
            want(&fx, &["Dubs", "Deep"], &["a.flac"]),
            want(&fx, &["Warmup"], &["b.flac"]),
            want(&fx, &["Other"], &["c.flac"]),
        ],
    );
    let names: Vec<_> = plan.files.iter().map(|f| f.filename.as_str()).collect();
    assert_eq!(names, ["Overtone.crate", "Overtone%%Other.crate"]);
    let warning = smart_warning(&plan).unwrap();
    assert!(warning.contains("Overtone / Dubs / Deep"), "{warning}");
    assert!(warning.contains("Overtone / Warmup"), "{warning}");
}

#[test]
fn a_smart_crate_named_like_the_root_blocks_every_new_crate() {
    let fx = Fixture::new(&[]);
    write_smart_crate(&fx, "Overtone.scrate");
    let plan = make_plan(&fx, &[want(&fx, &["Dubs"], &["a.flac"])]);
    assert!(plan.files.is_empty());
    assert!(!plan.has_changes());
    assert!(smart_warning(&plan).is_some());
}

#[test]
fn existing_managed_crates_are_kept_when_a_smart_crate_shares_the_name() {
    let fx = Fixture::new(&["Overtone", "Overtone%%Dubs"]);
    fx.write_crate("Overtone.crate", &[]);
    fx.write_crate("Overtone%%Dubs.crate", &[]);
    write_smart_crate(&fx, "Overtone%%Dubs.scrate");
    let plan = make_plan(&fx, &[want(&fx, &["Dubs"], &["a.flac"])]);
    let dubs = plan
        .files
        .iter()
        .find(|f| f.filename == "Overtone%%Dubs.crate")
        .unwrap();
    assert!(matches!(
        dubs.action,
        FileAction::Update {
            added: 1,
            removed: 0,
            reordered: false
        }
    ));
    assert!(smart_warning(&plan).is_none());
}

#[test]
fn an_unreadable_smart_crate_still_reserves_its_name() {
    let fx = Fixture::new(&[]);
    let dir = fx.serato.join("SmartCrates");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Overtone.scrate"), b"rurt\xff\xff\xff\xff").unwrap();
    let plan = make_plan(&fx, &[want(&fx, &["Dubs"], &["a.flac"])]);
    assert!(plan.files.is_empty());
    assert!(!plan.smart_crates[0].is_clean());
}
