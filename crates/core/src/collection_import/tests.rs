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

    let added = root.join("DnB/My Favourite/Rollers/new.wav");
    write_fixture(
        &added,
        &Signal {
            seconds: 0.05,
            ..Signal::cd(18_000.0)
        },
        Fixture::Wav { bits: 16 },
    )
    .expect("new track");
    let plan = plan_collection(&library, &root, None).expect("preview new track");
    assert_eq!((plan.preview.new_tracks, plan.preview.assignments), (1, 1));
    apply_collection(&library, &plan, dir.path(), |_, _, _| Ok(())).expect("apply new track");
    let imported = library
        .track_by_path(
            added
                .canonicalize()
                .expect("canonical")
                .to_str()
                .expect("UTF-8"),
        )
        .expect("lookup")
        .expect("new track");
    assert_eq!(imported.vibes, [rollers.id]);
    assert!(
        !library
            .track(track)
            .expect("manual edit")
            .vibes
            .contains(&rollers.id)
    );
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

#[test]
fn known_genre_aliases_and_typos_require_distinct_review_choices() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("aliases");
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../scripts/tests/fixtures/collection-import/genre-aliases.json"
    ))
    .expect("fixture");
    materialize(&root, &fixture["root"]);
    let library = Library::open_in_memory().expect("library");
    let dnb = library
        .create_vibe(&VibePath::parse("DnB").expect("name"))
        .expect("DnB");
    let garage = library
        .create_vibe(&VibePath::parse("UK Garage").expect("name"))
        .expect("garage");
    let mut rules = CollectionRules {
        mirror: true,
        ..CollectionRules::default()
    };
    let plan = plan_collection(&library, &root, Some(rules.clone())).expect("preview");
    let row = |relative| {
        plan.preview
            .folders
            .iter()
            .find(|folder| folder.relative == relative)
            .expect("folder")
    };
    for label in ["D&B", "Drum n Bass", "Drum and Bass"] {
        assert_eq!(row(label).label_matches[0].target, Some(dnb.id));
        assert_eq!(row(label).label_matches[0].kind, LabelMatchKind::GenreAlias);
        assert_ne!(
            row(label).existing,
            Some(dnb.id),
            "suggestions never alter a rule"
        );
    }
    assert_eq!(
        row("Drmu and Bass").label_matches[0].kind,
        LabelMatchKind::PossibleTypo
    );
    for label in ["Garage", "Liquid DnB", "Garage/Rollers"] {
        assert!(row(label).label_matches.is_empty());
    }
    assert_eq!(row("UK Garage").existing, Some(garage.id));

    rules.folders.insert(
        "D&B".to_owned(),
        FolderRule {
            action: FolderAction::Existing { vibe_id: dnb.id },
            also: None,
        },
    );
    let plan = plan_collection(&library, &root, Some(rules)).expect("prepare merge");
    assert!(plan.preview.collisions.contains(&dnb.path));
    assert!(apply_collection(&library, &plan, dir.path(), |_, _, _| Ok(())).is_err());
    assert!(library.tracks().expect("catalog").is_empty());
}

#[derive(Deserialize)]
struct SnapshotFolder {
    label: Option<String>,
    audio_files: usize,
    folders: Vec<SnapshotFolder>,
}

fn describe_snapshot(discovery: &mut CollectionFiles, parent: &Path, folder: SnapshotFolder) {
    let directory = folder
        .label
        .map_or_else(|| parent.to_path_buf(), |label| parent.join(label));
    discovery.folders.push(directory.clone());
    for index in 0..folder.audio_files {
        discovery.files.push(FoundFile {
            path: directory
                .join(format!("{index}.wav"))
                .to_string_lossy()
                .into_owned(),
            file_size: 0,
            modified_at: 0,
        });
    }
    for child in folder.folders {
        describe_snapshot(discovery, &directory, child);
    }
}

#[test]
#[ignore = "set OVERTONE_COLLECTION_SNAPSHOT to a private structure-only snapshot"]
fn evaluates_local_snapshot_without_opening_audio() {
    #[derive(Deserialize)]
    struct Snapshot {
        schema_version: u32,
        root: SnapshotFolder,
    }

    let input = std::env::var_os("OVERTONE_COLLECTION_SNAPSHOT").expect("snapshot path");
    let snapshot: Snapshot = serde_json::from_reader(std::fs::File::open(input).expect("snapshot"))
        .expect("snapshot JSON");
    assert_eq!(snapshot.schema_version, 1);
    let scratch = TempDir::new().expect("tempdir");
    let root = scratch.path().canonicalize().expect("canonical");
    let mut discovery = CollectionFiles {
        root: root.to_string_lossy().into_owned(),
        folders: Vec::new(),
        files: Vec::new(),
        failures: Vec::new(),
    };
    describe_snapshot(&mut discovery, &root, snapshot.root);
    let count = discovery.files.len();
    let library = Library::open_in_memory().expect("catalog");
    let start = std::time::Instant::now();
    let plan = plan_from(&library, discovery, None).expect("plan");
    assert_eq!(plan.preview.new_tracks, count);
    assert!(library.tracks().expect("catalog").is_empty());
    let most_matches = plan
        .preview
        .patterns
        .iter()
        .map(|pattern| pattern.matches.len())
        .max()
        .unwrap_or(0);
    let matches = plan
        .preview
        .folders
        .iter()
        .map(|folder| folder.label_matches.len())
        .sum::<usize>();
    let disc_groups = plan
        .preview
        .folders
        .iter()
        .filter(|folder| folder.index_only_hint.is_some())
        .count();
    println!(
        "{} folders, {count} file candidates, {} repeated patterns (largest group {most_matches}), {matches} label suggestions, {disc_groups} album hints, {} ms to plan",
        plan.preview.folders.len().saturating_sub(1),
        plan.preview.patterns.len(),
        start.elapsed().as_millis()
    );
}

#[test]
fn flat_storage_stays_index_only_and_samples_can_be_skipped() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("flat");
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../scripts/tests/fixtures/collection-import/flat-downloads.json"
    ))
    .expect("fixture");
    materialize(&root, &fixture["root"]);
    let library = Library::open_in_memory().expect("catalog");
    let mut rules = CollectionRules::default();
    rules.folders.insert(
        "Samples".to_owned(),
        FolderRule {
            action: FolderAction::Skip,
            also: None,
        },
    );
    let plan = plan_collection(&library, &root, Some(rules)).expect("plan");
    assert_eq!(
        (
            plan.preview.new_tracks,
            plan.preview.assignments,
            plan.preview.skipped
        ),
        (8, 0, 2)
    );
    let imported = apply_collection(&library, &plan, dir.path(), |_, _, _| Ok(())).expect("import");
    assert_eq!((imported.indexed, imported.assigned), (8, 0));
    assert!(library.vibes().expect("vibes").is_empty());
}

#[test]
fn era_branches_stay_separate_and_an_event_can_add_a_second_assignment() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("mixed");
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../scripts/tests/fixtures/collection-import/era-and-gig.json"
    ))
    .expect("fixture");
    materialize(&root, &fixture["root"]);
    let library = Library::open_in_memory().expect("catalog");
    let ready = library
        .create_vibe(&VibePath::parse("Selection/Ready").expect("name"))
        .expect("ready");
    let mut rules = CollectionRules {
        mirror: true,
        ..CollectionRules::default()
    };
    rules.folders.insert(
        "Purchase Batches".to_owned(),
        FolderRule {
            action: FolderAction::IndexOnly,
            also: None,
        },
    );
    rules.folders.insert(
        "Gig History/Friday".to_owned(),
        FolderRule {
            action: FolderAction::Vibe { name: None },
            also: Some(ready.id),
        },
    );
    let plan = plan_collection(&library, &root, Some(rules)).expect("plan");
    assert_eq!(plan.preview.patterns[0].matches.len(), 2);
    assert!(plan.preview.collisions.is_empty());
    let outcome = apply_collection(&library, &plan, dir.path(), |_, _, _| Ok(())).expect("apply");
    assert_eq!((outcome.indexed, outcome.assigned), (8, 7));

    let members = |name: &str| {
        let vibe = library
            .vibe_by_path(&VibePath::parse(name).expect("name"))
            .expect("find")
            .expect("vibe");
        library.tracks_in_vibe_branch(vibe.id).expect("membership")
    };
    let ready = library.tracks_in_vibe(ready.id).expect("selection");
    assert_eq!(ready.len(), 1);
    assert_eq!(ready, members("Gig History/Friday"));
    assert_ne!(members("2010s/House"), members("2020s/House"));
    assert!(
        library
            .vibe_by_path(&VibePath::parse("Purchase Batches").expect("name"))
            .expect("find")
            .is_none()
    );
}

#[test]
fn album_hint_requires_indexed_agreement_and_a_matching_folder_label() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("source");
    let library = Library::open_in_memory().expect("catalog");
    for folder in ["Artist - Deep Cuts (2025)", "Deep Cuts Warmup", "House"] {
        let location = root.join(folder);
        std::fs::create_dir_all(&location).expect("folder");
        let mut scans = Vec::new();
        for index in 0..4 {
            let file = location.join(format!("{index}.wav"));
            std::fs::write(&file, []).expect("placeholder");
            let mut scan = overtone_library::ScannedTrack {
                path: file
                    .canonicalize()
                    .expect("canonical")
                    .to_string_lossy()
                    .into_owned(),
                ..overtone_library::ScannedTrack::default()
            };
            scan.tags.album = Some(if folder == "Deep Cuts Warmup" && index != 0 {
                "Other".to_owned()
            } else {
                "Deep Cuts".to_owned()
            });
            scan.tags.album_artist = Some("Artist".to_owned());
            scans.push(scan);
        }
        library
            .upsert_read_batch(&scans, false, overtone_audio::tags::READER_VERSION)
            .expect("indexed metadata");
    }
    let plan = plan_collection(&library, &root, None).expect("preview");
    let hinted: Vec<_> = plan
        .preview
        .folders
        .iter()
        .filter(|folder| folder.index_only_hint == Some(CollectionFolderHint::SameAlbum))
        .map(|folder| folder.label.as_str())
        .collect();
    assert_eq!(hinted, ["Artist - Deep Cuts (2025)"]);
}

#[test]
fn readable_candidates_with_bad_tags_are_indexed_with_warnings() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("source");
    std::fs::create_dir_all(root.join("Rollers")).expect("folder");
    std::fs::write(root.join("Rollers/unsupported.wav"), b"not a WAV stream").expect("bad fixture");
    let lib = Library::open_in_memory().expect("catalog");
    let rules = CollectionRules {
        mirror: true,
        ..CollectionRules::default()
    };
    let plan = plan_collection(&lib, &root, Some(rules)).expect("plan");
    let result =
        apply_collection(&lib, &plan, dir.path(), |_, _, _| Ok(())).expect("index candidate");
    assert_eq!(
        (result.indexed, result.assigned, result.warnings.len()),
        (1, 1, 1)
    );
}
