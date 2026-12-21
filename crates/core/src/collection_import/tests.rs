use overtone_testkit::{Fixture, Signal, write_fixture};
use tempfile::TempDir;

use super::*;

fn materialize(folder: &Path, node: &serde_json::Value) {
    std::fs::create_dir_all(folder).expect("folder");
    for index in 0..node["audio_files"].as_u64().expect("counts") {
        write_fixture(
            &folder.join(format!("track-{index}.wav")),
            &Signal {
                seconds: 0.05,
                ..Signal::cd(18_000.0)
            },
            Fixture::Wav { bits: 16 },
        )
        .expect("audio fixture");
    }
    for child in node["folders"].as_array().expect("children") {
        materialize(&folder.join(child["label"].as_str().expect("label")), child);
    }
}

fn source(base: &TempDir) -> std::path::PathBuf {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../scripts/tests/fixtures/collection-import/repeated-tiers.json"
    ))
    .expect("fixture JSON");
    let source = base.path().join("library");
    materialize(&source, &fixture["root"]);
    source
}

fn rules() -> CollectionRules {
    let mut rules = CollectionRules {
        mirror: true,
        ..CollectionRules::default()
    };
    for (folder, action) in [
        (
            "Bass/My Favourite",
            FolderAction::Flatten {
                assign_direct: true,
            },
        ),
        (
            "DnB/My Favourite",
            FolderAction::Flatten {
                assign_direct: true,
            },
        ),
        ("Bass/Everything Else", FolderAction::IndexOnly),
        ("DnB/Everything Else", FolderAction::IndexOnly),
        ("Techno", FolderAction::Skip),
        ("folder-0001", FolderAction::IndexOnly),
    ] {
        rules
            .folders
            .insert(folder.to_owned(), FolderRule { action, also: None });
    }
    rules
}

#[test]
fn repeated_tiers_are_reviewed_then_applied_in_place() {
    let dir = TempDir::new().expect("tempdir");
    let root = source(&dir);
    let library = Library::open_in_memory().expect("library");
    let plan = plan_collection(&library, &root, Some(rules())).expect("preview");
    assert_eq!(plan.preview.patterns.len(), 1);
    assert_eq!(plan.preview.patterns[0].matches.len(), 2);
    assert_eq!(plan.preview.patterns[0].partial, ["Techno"]);
    assert_eq!(plan.preview.assignments, 6);
    assert_eq!(plan.preview.index_only, 6);
    assert_eq!(plan.preview.skipped, 1);
    assert!(library.tracks().expect("read").is_empty());
    assert!(library.vibes().expect("vibes").is_empty());
    let outcome = apply_collection(&library, &plan, dir.path(), |_, _, _| Ok(())).expect("apply");
    assert_eq!(outcome.indexed, 12);
    assert_eq!(outcome.assigned, 6);
    assert!(Path::new(outcome.backup.as_deref().expect("backup")).is_file());
    assert!(library.roots().expect("roots").is_empty());

    let dnb = library
        .vibe_by_path(&VibePath::parse("DnB").expect("path"))
        .expect("lookup")
        .expect("DnB");
    let rollers = library
        .vibe_by_path(&dnb.path.join("Rollers").expect("path"))
        .expect("lookup")
        .expect("leaf");
    assert_eq!(library.tracks_in_vibe(dnb.id).expect("direct").len(), 1);
    assert_eq!(
        library.tracks_in_vibe_branch(dnb.id).expect("branch").len(),
        4
    );
    let bass = library
        .vibe_by_path(&VibePath::parse("Bass").expect("path"))
        .expect("lookup")
        .expect("Bass");
    assert!(
        library.move_vibe(rollers.id, Some(bass.id)).is_err(),
        "same sibling name"
    );
    library
        .rename_vibe(
            rollers.id,
            &VibePath::parse("Relocated/Rollers").expect("path"),
        )
        .expect("move");
    let repeat = plan_collection(&library, &root, None).expect("re-import");
    assert_eq!(
        repeat
            .preview
            .folders
            .iter()
            .find(|folder| folder.relative == "DnB/My Favourite/Rollers")
            .expect("folder")
            .existing,
        Some(rollers.id)
    );
    let repeat =
        apply_collection(&library, &repeat, dir.path(), |_, _, _| Ok(())).expect("apply repeat");
    assert_eq!(
        (repeat.indexed, repeat.assigned, repeat.backup),
        (0, 0, None)
    );

    let track = library.tracks_in_vibe(rollers.id).expect("tracks")[0];
    library
        .unassign_vibe(&[track], rollers.id)
        .expect("manual edit");
    let repeat = plan_collection(&library, &root, None).expect("re-import");
    assert_eq!(repeat.preview.assignments, 0);
    apply_collection(&library, &repeat, dir.path(), |_, _, _| Ok(())).expect("apply");
    assert_eq!(library.tracks_in_vibe(rollers.id).expect("tracks").len(), 2);
}

#[test]
fn stale_and_failed_import_leave_no_catalog_changes() {
    let dir = TempDir::new().expect("tempdir");
    let root = source(&dir);
    let library = Library::open_in_memory().expect("library");
    let plan = plan_collection(&library, &root, Some(rules())).expect("preview");
    std::fs::remove_file(root.join("Bass/My Favourite/Rollers/track-0.wav")).expect("change");
    assert!(matches!(
        apply_collection(&library, &plan, dir.path(), |_, _, _| Ok(())),
        Err(CoreError::CollectionChanged)
    ));
    let plan = plan_collection(&library, &root, Some(rules())).expect("preview");
    assert!(
        apply_collection(&library, &plan, dir.path(), |_, _, _| Err(fail(
            "test rollback"
        )))
        .is_err()
    );
    assert!(library.tracks().expect("tracks").is_empty());
    assert!(library.vibes().expect("vibes").is_empty());
    assert!(
        !plan_collection(&library, &root, None)
            .expect("preview")
            .preview
            .previously_imported
    );
}
