use overtone_testkit::{Fixture, Signal, write_fixture};
use tempfile::TempDir;

use super::*;

fn plan_folder(
    library: &Library,
    root: &Path,
    rules: Option<CollectionRules>,
) -> Result<CollectionBatchPlan, CoreError> {
    let path = root.to_string_lossy().into_owned();
    plan_collection_batch(
        library,
        vec![CollectionSource::Folder { path, rules }],
        Vec::new(),
    )
}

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
    let plan = plan_folder(&library, &root, Some(rules())).expect("preview");
    assert_eq!(plan.preview.folders[0].patterns.len(), 1);
    assert_eq!(plan.preview.folders[0].patterns[0].matches.len(), 2);
    assert_eq!(plan.preview.folders[0].patterns[0].partial, ["Techno"]);
    assert_eq!(plan.preview.assignments, 6);
    assert_eq!(plan.preview.index_only, 6);
    assert_eq!(plan.preview.folders[0].skipped, 1);
    assert!(library.tracks().expect("read").is_empty());
    assert!(library.vibes().expect("vibes").is_empty());
    let outcome =
        apply_collection_batch(&library, &plan, dir.path(), |_, _, _| Ok(())).expect("apply");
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
    let repeat = plan_folder(&library, &root, None).expect("re-import");
    assert_eq!(
        repeat.preview.folders[0]
            .folders
            .iter()
            .find(|folder| folder.relative == "DnB/My Favourite/Rollers")
            .expect("folder")
            .existing,
        Some(rollers.id)
    );
    let repeat = apply_collection_batch(&library, &repeat, dir.path(), |_, _, _| Ok(()))
        .expect("apply repeat");
    assert_eq!(
        (repeat.indexed, repeat.assigned, repeat.backup),
        (0, 0, None)
    );

    let track = library.tracks_in_vibe(rollers.id).expect("tracks")[0];
    library
        .unassign_vibe(&[track], rollers.id)
        .expect("manual edit");
    let repeat = plan_folder(&library, &root, None).expect("re-import");
    assert_eq!(repeat.preview.assignments, 0);
    apply_collection_batch(&library, &repeat, dir.path(), |_, _, _| Ok(())).expect("apply");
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
    let plan = plan_folder(&library, &root, None).expect("preview new track");
    assert_eq!((plan.preview.new_tracks, plan.preview.assignments), (1, 1));
    apply_collection_batch(&library, &plan, dir.path(), |_, _, _| Ok(())).expect("apply new track");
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
    let library = Library::open(&dir.path().join("test.sqlite")).expect("library");
    library
        .update_backup_policy(overtone_library::BackupPolicy {
            max_snapshots: 1,
            ..Default::default()
        })
        .expect("policy");
    let original = library.create_backup().expect("manual snapshot");
    let plan = plan_folder(&library, &root, Some(rules())).expect("preview");
    std::fs::remove_file(root.join("Bass/My Favourite/Rollers/track-0.wav")).expect("change");
    assert!(matches!(
        apply_collection_batch(&library, &plan, dir.path(), |_, _, _| Ok(())),
        Err(CoreError::CollectionChanged)
    ));
    let plan = plan_folder(&library, &root, Some(rules())).expect("preview");
    assert!(
        apply_collection_batch(&library, &plan, dir.path(), |_, _, _| Err(fail(
            "test rollback"
        )))
        .is_err()
    );
    assert_eq!(
        library.backup_status().expect("snapshots").snapshots,
        [original]
    );
    assert!(library.tracks().expect("tracks").is_empty());
    assert!(library.vibes().expect("vibes").is_empty());
    assert!(
        !plan_folder(&library, &root, None)
            .expect("preview")
            .preview
            .folders[0]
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
    let plan = plan_folder(&library, &root, Some(rules.clone())).expect("preview");
    let row = |relative| {
        plan.preview.folders[0]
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
    let plan = plan_folder(&library, &root, Some(rules)).expect("prepare merge");
    assert!(plan.preview.folders[0].collisions.contains(&dnb.path));
    assert!(apply_collection_batch(&library, &plan, dir.path(), |_, _, _| Ok(())).is_err());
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
    assert_eq!(plan.files.len(), count);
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
    let initial = plan_folder(&library, &root, None).expect("default preview");
    assert!(initial.preview.folders[0].rules.mirror);
    assert!(initial.preview.assignments > 0);
    let mut rules = CollectionRules::default();
    rules.folders.insert(
        "Samples".to_owned(),
        FolderRule {
            action: FolderAction::Skip,
            also: None,
        },
    );
    let plan = plan_folder(&library, &root, Some(rules)).expect("plan");
    assert_eq!(
        (
            plan.preview.new_tracks,
            plan.preview.assignments,
            plan.preview.folders[0].skipped
        ),
        (8, 0, 2)
    );
    let imported =
        apply_collection_batch(&library, &plan, dir.path(), |_, _, _| Ok(())).expect("import");
    assert_eq!((imported.indexed, imported.assigned), (8, 0));
    assert!(library.vibes().expect("vibes").is_empty());
    let repeat = plan_folder(&library, &root, None).expect("saved preview");
    assert!(!repeat.preview.folders[0].rules.mirror);
    assert_eq!(repeat.preview.folders[0].skipped, 2);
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
    let plan = plan_folder(&library, &root, Some(rules)).expect("plan");
    assert_eq!(plan.preview.folders[0].patterns[0].matches.len(), 2);
    assert!(plan.preview.folders[0].collisions.is_empty());
    let outcome =
        apply_collection_batch(&library, &plan, dir.path(), |_, _, _| Ok(())).expect("apply");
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
    let plan = plan_folder(&library, &root, None).expect("preview");
    let hinted: Vec<_> = plan.preview.folders[0]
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
    let plan = plan_folder(&lib, &root, Some(rules)).expect("plan");
    let result =
        apply_collection_batch(&lib, &plan, dir.path(), |_, _, _| Ok(())).expect("index candidate");
    assert_eq!(
        (result.indexed, result.assigned, result.warnings.len()),
        (1, 1, 1)
    );
}

#[cfg(feature = "dj-sync")]
mod multi_source {
    use overtone_sync_rekordbox::{PlaylistNode, RekordboxXml, XmlTrack, to_xml};
    use overtone_sync_serato::CrateFile;

    use super::*;

    fn audio(path: &Path) -> String {
        write_fixture(
            path,
            &Signal {
                seconds: 0.05,
                ..Signal::cd(4_000.0)
            },
            Fixture::Wav { bits: 16 },
        )
        .expect("audio fixture");
        path.canonicalize()
            .expect("path")
            .to_str()
            .expect("UTF-8")
            .to_owned()
    }

    fn crate_file(path: &Path, tracks: &[&str]) {
        let mut crate_file = CrateFile::new();
        crate_file.set_track_paths(tracks);
        std::fs::write(path, crate_file.to_bytes().expect("encode crate")).expect("write crate");
    }

    #[test]
    fn matched_and_additional_crates_survive_flattening_and_reimport() {
        let tmp = TempDir::new().expect("temp");
        let root = tmp.path().join("High Quality");
        let favourites = root.join("DnB/My Favourite");
        let rollers = favourites.join("Rollers");
        let skipped = root.join("DnB/Everything Else");
        let serato = tmp.path().join("_Serato_/Subcrates");
        for folder in [&rollers, &skipped, &serato] {
            std::fs::create_dir_all(folder).expect("folder");
        }
        let direct = audio(&favourites.join("A.wav"));
        let first = audio(&rollers.join("B.wav"));
        let second = audio(&rollers.join("C.wav"));
        let excluded = audio(&skipped.join("D.wav"));
        crate_file(
            &serato.join("Drum & Bass.crate"),
            &[&direct, &first, &second],
        );
        crate_file(&serato.join("D&B%%Rollers.crate"), &[&first, &second]);
        crate_file(&serato.join("DnB%%My Favourite%%Rollers.crate"), &[&first]);
        crate_file(&serato.join("Saturday Set.crate"), &[&first, &second]);
        crate_file(&serato.join("Late Night.crate"), &[&first]);
        crate_file(&serato.join("Skipped.crate"), &[&excluded]);
        crate_file(&serato.join("Liquid DnB.crate"), &[&direct]);
        let mut layout = CollectionRules {
            mirror: true,
            ..CollectionRules::default()
        };
        for (key, action) in [
            (
                "DnB/My Favourite",
                FolderAction::Flatten {
                    assign_direct: false,
                },
            ),
            ("DnB/Everything Else", FolderAction::Skip),
        ] {
            layout
                .folders
                .insert(key.to_owned(), FolderRule { action, also: None });
        }
        let library = Library::open_in_memory().expect("library");
        let sources = vec![
            CollectionSource::Folder {
                path: root.to_string_lossy().into_owned(),
                rules: Some(layout),
            },
            CollectionSource::Serato {
                path: serato.to_string_lossy().into_owned(),
                rules: None,
            },
        ];
        let initial =
            plan_collection_batch(&library, sources.clone(), Vec::new()).expect("preview");
        let groups = &initial.preview.playlists[1].as_ref().unwrap().groups;
        let group = |key: &str| groups.iter().find(|g| g.key == key).unwrap();
        let alias = group("Drum & Bass.crate").suggestion.as_ref().unwrap();
        assert_eq!(alias.basis, PlaylistMatchBasis::GenreAlias);
        assert_eq!((alias.shared, alias.vibe_tracks), (3, 3));
        assert_eq!(alias.destination.to_string(), "DnB");
        for key in ["D&B%%Rollers.crate", "DnB%%My Favourite%%Rollers.crate"] {
            assert_eq!(
                group(key)
                    .suggestion
                    .as_ref()
                    .unwrap()
                    .destination
                    .to_string(),
                "DnB/Rollers"
            );
        }
        let gig = group("Saturday Set.crate");
        assert_eq!(
            gig.suggestion.as_ref().unwrap().basis,
            PlaylistMatchBasis::Tracks
        );
        assert!(gig.can_create);
        assert!(group("Liquid DnB.crate").suggestion.is_none());
        assert_eq!(group("Skipped.crate").skipped, 1);
        assert!(!group("Skipped.crate").can_create);
        let mut approved = initial.preview.sources;
        let CollectionSource::Serato {
            rules: Some(rules), ..
        } = &mut approved[1]
        else {
            panic!("expected Serato rules")
        };
        for item in groups {
            let action = match &item.suggestion {
                Some(found) if found.basis != PlaylistMatchBasis::Tracks => found.action.clone(),
                _ if item.can_create && item.key != "Liquid DnB.crate" => PlaylistAction::New {
                    path: item.suggested_path.clone(),
                },
                _ => PlaylistAction::Ignore,
            };
            rules.groups.insert(item.key.clone(), action);
        }
        let plan = plan_collection_batch(&library, approved, Vec::new()).unwrap();
        let stats = plan.stats();
        assert_eq!((stats.tracks, stats.sampled, stats.unreadable), (3, 3, 0));
        assert_eq!(stats.formats.get("wav"), Some(&3));
        assert!(stats.bitrate_average_kbps.is_some());
        let result = apply_collection_batch(&library, &plan, tmp.path(), |_, _, _| Ok(())).unwrap();
        assert_eq!((result.indexed, result.assigned), (3, 8));
        let tracks = library.tracks().unwrap();
        assert_eq!(
            tracks.iter().find(|t| t.path == first).unwrap().vibes.len(),
            4
        );
        assert!(!tracks.iter().any(|t| t.path == excluded));
        let again = plan_collection_batch(&library, sources, Vec::new()).unwrap();
        assert_eq!(
            (again.preview.new_tracks, again.preview.assignments),
            (0, 0)
        );
        assert!(
            again.preview.playlists[1]
                .as_ref()
                .unwrap()
                .groups
                .iter()
                .all(|g| g.suggestion.is_none())
        );
    }

    #[test]
    fn reconciles_three_sources_in_one_additive_transaction() {
        let tmp = TempDir::new().expect("temp");
        let root = tmp.path().join("Music");
        let late_night = root.join("Late Night");
        let serato = tmp.path().join("_Serato_/Subcrates");
        for folder in [&late_night, &serato] {
            std::fs::create_dir_all(folder).expect("folder");
        }
        let folder_first = audio(&late_night.join("A.wav"));
        let folder_shared = audio(&late_night.join("B.wav"));
        let folder_third = audio(&late_night.join("C.wav"));
        let crate_only = audio(&tmp.path().join("D.wav"));
        let playlist_only = audio(&tmp.path().join("E.wav"));
        let ignored = audio(&tmp.path().join("set-only.wav"));
        let matched = serato.join("After Hours.crate");
        crate_file(
            &matched,
            &[&folder_first, &folder_shared, &folder_third, &crate_only],
        );
        crate_file(
            &serato.join("Saturday Set.crate"),
            &[&folder_first, &folder_shared, &folder_third, &ignored],
        );
        crate_file(&serato.join("Odd Set.crate"), &[&folder_first, &ignored]);
        let rekordbox = tmp.path().join("rekordbox.xml");
        let document = RekordboxXml {
            tracks: vec![
                XmlTrack {
                    track_id: 1,
                    location: folder_shared.clone().into(),
                    ..XmlTrack::default()
                },
                XmlTrack {
                    track_id: 2,
                    location: playlist_only.clone().into(),
                    ..XmlTrack::default()
                },
            ],
            playlists: vec![PlaylistNode::Folder {
                name: "Sets".into(),
                children: vec![PlaylistNode::Playlist {
                    name: "Warm Up".into(),
                    track_ids: vec![1, 1, 2, 3],
                }],
            }],
            ..RekordboxXml::default()
        };
        std::fs::write(&rekordbox, to_xml(&document)).expect("write XML");
        let library = Library::open_in_memory().expect("library");
        let folder = CollectionSource::Folder {
            path: root.to_string_lossy().into_owned(),
            rules: Some(CollectionRules {
                mirror: true,
                ..CollectionRules::default()
            }),
        };
        let serato_source = CollectionSource::Serato {
            path: serato.to_string_lossy().into_owned(),
            rules: None,
        };
        let rekordbox_source = CollectionSource::Rekordbox {
            path: rekordbox.to_string_lossy().into_owned(),
            rules: None,
            replaces: None,
        };
        let sources = vec![folder, serato_source.clone(), rekordbox_source.clone()];
        let guessed =
            plan_collection_batch(&library, sources.clone(), Vec::new()).expect("preview");
        assert_eq!(guessed.preview.new_tracks, 3);
        assert_eq!(guessed.preview.assignments, 3);
        let crates = &guessed.preview.playlists[1]
            .as_ref()
            .expect("crates")
            .groups;
        let suggestion = crates[0].suggestion.as_ref().expect("match");
        assert_eq!((suggestion.shared, suggestion.vibe_tracks), (3, 3));
        assert_eq!(suggestion.destination.to_string(), "Late Night");
        assert!(crates[1].suggestion.is_none());
        assert!(
            crates[2].suggestion.is_some(),
            "a gig crate can look like a vibe"
        );
        let warm = &guessed.preview.playlists[2]
            .as_ref()
            .expect("playlists")
            .groups[0];
        assert_eq!(warm.tracks, 3);
        assert_eq!(warm.unavailable.len(), 1);
        assert!(warm.suggestion.is_none());
        assert!(library.vibes().expect("vibes").is_empty());

        let mut approved = guessed.preview.sources.clone();
        if let CollectionSource::Serato { rules, .. } = &mut approved[1] {
            *rules = Some(PlaylistRules {
                groups: [
                    (crates[0].key.clone(), suggestion.action.clone()),
                    (crates[2].key.clone(), PlaylistAction::Ignore),
                ]
                .into(),
            });
        }
        if let CollectionSource::Rekordbox { rules, .. } = &mut approved[2] {
            *rules = Some(PlaylistRules {
                groups: [(
                    warm.key.clone(),
                    PlaylistAction::New {
                        path: "Warm Up".into(),
                    },
                )]
                .into(),
            });
        }
        let plan = plan_collection_batch(&library, approved, Vec::new()).expect("approved preview");
        assert_eq!(plan.preview.new_tracks, 5);
        assert_eq!(plan.preview.assignments, 6);
        assert!(
            plan.preview.playlists[1].as_ref().expect("crates").groups[2]
                .suggestion
                .is_none()
        );
        let failed = apply_collection_batch(&library, &plan, tmp.path(), |_, _, _| {
            Err(fail("test rollback"))
        });
        assert!(failed.is_err());
        assert!(library.tracks().expect("tracks").is_empty());
        assert!(library.vibes().expect("vibes").is_empty());
        let result =
            apply_collection_batch(&library, &plan, tmp.path(), |_, _, _| Ok(())).expect("apply");
        assert_eq!((result.indexed, result.assigned), (5, 6));
        let tracks = library.tracks().expect("tracks");
        assert_eq!(
            tracks
                .iter()
                .find(|track| track.path == folder_shared)
                .expect("track B")
                .vibes
                .len(),
            2
        );
        assert!(!tracks.iter().any(|track| track.path == ignored));

        let repeat =
            plan_collection_batch(&library, sources.clone(), Vec::new()).expect("saved rules");
        assert_eq!(
            (repeat.preview.new_tracks, repeat.preview.assignments),
            (0, 0)
        );
        let backup_file = tmp.path().join("not-a-directory");
        std::fs::write(&backup_file, "unchanged").expect("create an unusable backup path");
        let result = apply_collection_batch(&library, &repeat, &backup_file, |_, _, _| Ok(()))
            .expect("repeat must not need a backup");
        assert_eq!(
            (result.indexed, result.assigned, result.backup),
            (0, 0, None)
        );

        let late = library
            .vibe_by_path(&VibePath::parse("Late Night").expect("path"))
            .expect("lookup")
            .expect("vibe");
        library
            .rename_vibe(late.id, &VibePath::parse("Renamed").expect("path"))
            .expect("rename");
        let track_b = tracks
            .iter()
            .find(|track| track.path == folder_shared)
            .expect("track B");
        library
            .unassign_vibe(&[track_b.id], late.id)
            .expect("manual edit");
        let repeat = plan_collection_batch(&library, vec![serato_source], Vec::new())
            .expect("DJ-only repeat");
        assert_eq!(repeat.preview.assignments, 0);
        assert_eq!(
            repeat.preview.playlists[0]
                .as_ref()
                .expect("playlist")
                .groups[0]
                .destination
                .as_ref()
                .expect("vibe")
                .to_string(),
            "Renamed"
        );

        crate_file(&matched, &[&folder_first, &folder_shared, &folder_third]);
        assert!(matches!(
            apply_collection_batch(&library, &repeat, tmp.path(), |_, _, _| Ok(())),
            Err(CoreError::CollectionChanged)
        ));
        let changed = plan_collection_batch(&library, sources, Vec::new()).expect("refresh");
        assert_eq!(
            changed.preview.playlists[1]
                .as_ref()
                .expect("crates")
                .groups[0]
                .removed,
            [crate_only]
        );
        apply_collection_batch(&library, &changed, tmp.path(), |_, _, _| Ok(()))
            .expect("additive refresh");
        assert_eq!(library.tracks_in_vibe(late.id).expect("members").len(), 3);
    }

    fn folder_source(path: &Path) -> CollectionSource {
        CollectionSource::Folder {
            path: path.to_string_lossy().into_owned(),
            rules: None,
        }
    }

    fn serato_source(path: &Path) -> CollectionSource {
        CollectionSource::Serato {
            path: path.to_string_lossy().into_owned(),
            rules: None,
        }
    }

    fn rekordbox_source(path: &Path) -> CollectionSource {
        CollectionSource::Rekordbox {
            path: path.to_string_lossy().into_owned(),
            rules: None,
            replaces: None,
        }
    }

    fn write_playlists(path: &Path, playlists: &[(&str, &[&str])]) {
        let mut document = RekordboxXml::default();
        for (name, files) in playlists {
            let mut track_ids = Vec::new();
            for file in *files {
                let track_id = u32::try_from(document.tracks.len()).expect("id") + 1;
                document.tracks.push(XmlTrack {
                    track_id,
                    location: file.into(),
                    ..XmlTrack::default()
                });
                track_ids.push(track_id);
            }
            document.playlists.push(PlaylistNode::Playlist {
                name: (*name).to_owned(),
                track_ids,
            });
        }
        std::fs::write(path, to_xml(&document)).expect("write XML");
    }

    fn vibe(library: &Library, path: &str) -> Option<Vibe> {
        library
            .vibe_by_path(&VibePath::parse(path).expect("path"))
            .expect("lookup")
    }

    fn groups(plan: &CollectionBatchPlan, source: usize) -> &[PlaylistGroup] {
        &plan.preview.playlists[source]
            .as_ref()
            .expect("playlists")
            .groups
    }

    fn choose(source: &mut CollectionSource, key: &str, action: PlaylistAction) {
        let (CollectionSource::Serato { rules, .. } | CollectionSource::Rekordbox { rules, .. }) =
            source
        else {
            panic!("expected a DJ source");
        };
        rules
            .as_mut()
            .expect("planned rules")
            .groups
            .insert(key.to_owned(), action);
    }

    #[test]
    fn crates_match_existing_vibes_and_own_exports_stay_out() {
        let tmp = TempDir::new().expect("temp");
        let a = audio(&tmp.path().join("a.wav"));
        let b = audio(&tmp.path().join("b.wav"));
        let library = Library::open_in_memory().expect("library");
        // Put both tracks in vibes the way an earlier import would have.
        let xml = tmp.path().join("first.xml");
        write_playlists(&xml, &[("Warm Up", &[&a, &b])]);
        let mut sources = plan_collection_batch(&library, vec![rekordbox_source(&xml)], Vec::new())
            .expect("preview")
            .preview
            .sources;
        choose(
            &mut sources[0],
            r#"["Warm Up"]"#,
            PlaylistAction::New {
                path: "Sets/Warm Up".into(),
            },
        );
        let plan = plan_collection_batch(&library, sources, Vec::new()).expect("approved");
        apply_collection_batch(&library, &plan, tmp.path(), |_, _, _| Ok(())).expect("apply");
        let warm = vibe(&library, "Sets/Warm Up").expect("vibe");

        let crates = tmp.path().join("_Serato_/Subcrates");
        std::fs::create_dir_all(&crates).expect("folder");
        crate_file(&crates.join("Overtone%%Sets%%Warm Up.crate"), &[&a, &b]);
        crate_file(&crates.join("Warm Up.crate"), &[&a, &b]);
        crate_file(&crates.join("Friday.crate"), &[&a, &b]);
        let plan = plan_collection_batch(&library, vec![serato_source(&crates)], Vec::new())
            .expect("preview");
        let [friday, own, warm_up] = groups(&plan, 0) else {
            panic!("expected three crates");
        };
        assert!(own.exported && !own.can_create && own.suggestion.is_none());
        let found = warm_up.suggestion.as_ref().expect("existing vibe");
        assert_eq!(found.action, PlaylistAction::Existing { vibe_id: warm.id });
        assert_eq!(
            (found.basis, found.shared, found.vibe_tracks),
            (PlaylistMatchBasis::Name, 2, 2)
        );
        // Sharing every track isn't enough to merge a differently named crate.
        assert_eq!(
            friday.suggestion.as_ref().expect("overlap").basis,
            PlaylistMatchBasis::Tracks
        );
        assert!(friday.can_create);
    }

    #[test]
    fn the_last_level_is_enough_when_the_tracks_agree() {
        let tmp = TempDir::new().expect("temp");
        let root = tmp.path().join("Music");
        let crates = tmp.path().join("_Serato_/Subcrates");
        for folder in ["DnB/Favourites/Neuro", "DnB/Favourites/Dark"] {
            std::fs::create_dir_all(root.join(folder)).expect("folder");
        }
        std::fs::create_dir_all(&crates).expect("folder");
        let neuro = ["a", "b", "c"]
            .map(|name| audio(&root.join(format!("DnB/Favourites/Neuro/{name}.wav"))));
        let dark = ["d", "e", "f"]
            .map(|name| audio(&root.join(format!("DnB/Favourites/Dark/{name}.wav"))));
        crate_file(
            &crates.join("Drum & Bass%%Best Of%%Neuro.crate"),
            &neuro.each_ref().map(String::as_str),
        );
        // The same name with other tracks, and other names with the same tracks.
        crate_file(&crates.join("Gig%%Dark.crate"), &[&dark[0], &neuro[0]]);
        crate_file(
            &crates.join("Gig%%Closing.crate"),
            &dark.each_ref().map(String::as_str),
        );
        let library = Library::open_in_memory().expect("library");
        let plan = plan_collection_batch(
            &library,
            vec![folder_source(&root), serato_source(&crates)],
            Vec::new(),
        )
        .expect("preview");
        let basis = |key: &str| {
            groups(&plan, 1)
                .iter()
                .find(|group| group.key == key)
                .expect("crate")
                .suggestion
                .as_ref()
                .map(|found| (found.basis, found.destination.to_string()))
        };
        assert_eq!(
            basis("Drum & Bass%%Best Of%%Neuro.crate"),
            Some((PlaylistMatchBasis::Name, "DnB/Favourites/Neuro".to_owned()))
        );
        assert_eq!(basis("Gig%%Dark.crate"), None);
        assert_eq!(
            basis("Gig%%Closing.crate"),
            Some((PlaylistMatchBasis::Tracks, "DnB/Favourites/Dark".to_owned()))
        );
    }

    #[test]
    fn one_new_vibe_can_hold_the_same_group_from_two_apps() {
        let tmp = TempDir::new().expect("temp");
        let a = audio(&tmp.path().join("a.wav"));
        let b = audio(&tmp.path().join("b.wav"));
        let c = audio(&tmp.path().join("c.wav"));
        let crates = tmp.path().join("_Serato_/Subcrates");
        std::fs::create_dir_all(&crates).expect("folder");
        crate_file(&crates.join("Warm Up.crate"), &[&a, &b]);
        crate_file(&crates.join("Closing.crate"), &[&a]);
        let xml = tmp.path().join("rekordbox.xml");
        // Closing has the same name in both apps, but none of the same tracks.
        write_playlists(&xml, &[("Warm Up", &[&a, &b, &c]), ("Closing", &[&c])]);
        let library = Library::open_in_memory().expect("library");
        let plan = plan_collection_batch(
            &library,
            vec![serato_source(&crates), rekordbox_source(&xml)],
            Vec::new(),
        )
        .expect("preview");
        let mut sources = plan.preview.sources.clone();
        for (index, source) in sources.iter_mut().enumerate() {
            for group in groups(&plan, index) {
                if group.label == "Closing" {
                    assert!(group.suggestion.is_none() && !group.can_create);
                    continue;
                }
                let found = group.suggestion.as_ref().expect("same group");
                assert_eq!(
                    found.action,
                    PlaylistAction::New {
                        path: "Warm Up".into()
                    }
                );
                assert_eq!(found.shared, 2);
                choose(source, &group.key, found.action.clone());
            }
        }
        let plan = plan_collection_batch(&library, sources, Vec::new()).expect("approved");
        assert!(
            plan.preview
                .playlists
                .iter()
                .flatten()
                .all(|playlist| playlist.issues.is_empty())
        );
        assert_eq!(groups(&plan, 0)[1].shared_with, ["Rekordbox · Warm Up"]);
        assert_eq!(plan.preview.assignments, 3);
        apply_collection_batch(&library, &plan, tmp.path(), |_, _, _| Ok(())).expect("apply");
        let warm = vibe(&library, "Warm Up").expect("vibe");
        assert_eq!(library.tracks_in_vibe(warm.id).expect("members").len(), 3);

        // The stored choice is the vibe itself, so a rename needs no decision.
        library
            .rename_vibe(warm.id, &VibePath::parse("Openers").expect("path"))
            .expect("rename");
        let again = plan_collection_batch(
            &library,
            vec![serato_source(&crates), rekordbox_source(&xml)],
            Vec::new(),
        )
        .expect("repeat");
        let CollectionSource::Serato {
            rules: Some(rules), ..
        } = &again.preview.sources[0]
        else {
            panic!("expected saved rules");
        };
        assert_eq!(
            rules.groups["Warm Up.crate"],
            PlaylistAction::Existing { vibe_id: warm.id }
        );
        assert_eq!(again.preview.assignments, 0);
        let result = apply_collection_batch(&library, &again, tmp.path(), |_, _, _| Ok(()))
            .expect("unchanged");
        assert_eq!(result.backup, None);
    }

    #[test]
    fn a_match_follows_its_folder_until_the_import_is_applied() {
        let tmp = TempDir::new().expect("temp");
        let root = tmp.path().join("Music");
        std::fs::create_dir_all(root.join("DnB")).expect("folder");
        let a = audio(&root.join("DnB/a.wav"));
        let crates = tmp.path().join("_Serato_/Subcrates");
        std::fs::create_dir_all(&crates).expect("folder");
        crate_file(&crates.join("Drum & Bass.crate"), &[&a]);
        let library = Library::open_in_memory().expect("library");
        let plan = plan_collection_batch(
            &library,
            vec![folder_source(&root), serato_source(&crates)],
            Vec::new(),
        )
        .expect("preview");
        let action = groups(&plan, 1)[0]
            .suggestion
            .as_ref()
            .expect("match")
            .action
            .clone();
        let mut sources = plan.preview.sources;
        choose(&mut sources[1], "Drum & Bass.crate", action);
        let CollectionSource::Folder {
            rules: Some(rules), ..
        } = &mut sources[0]
        else {
            panic!("expected folder rules");
        };
        rules.folders.insert(
            "DnB".to_owned(),
            FolderRule {
                action: FolderAction::Vibe {
                    name: Some("Jungle".to_owned()),
                },
                also: None,
            },
        );
        let plan = plan_collection_batch(&library, sources, Vec::new()).expect("renamed");
        let destination = groups(&plan, 1)[0].destination.as_ref().expect("vibe");
        assert_eq!(destination.to_string(), "Jungle");
    }

    #[test]
    fn a_new_export_can_continue_from_an_earlier_one() {
        let tmp = TempDir::new().expect("temp");
        let a = audio(&tmp.path().join("a.wav"));
        let b = audio(&tmp.path().join("b.wav"));
        let old = tmp.path().join("november.xml");
        let new = tmp.path().join("december.xml");
        write_playlists(&old, &[("Warm Up", &[&a])]);
        let library = Library::open_in_memory().expect("library");
        let mut sources = plan_collection_batch(&library, vec![rekordbox_source(&old)], Vec::new())
            .expect("preview")
            .preview
            .sources;
        choose(
            &mut sources[0],
            r#"["Warm Up"]"#,
            PlaylistAction::New {
                path: "Openers".into(),
            },
        );
        let plan = plan_collection_batch(&library, sources, Vec::new()).expect("approved");
        apply_collection_batch(&library, &plan, tmp.path(), |_, _, _| Ok(())).expect("apply");
        let openers = vibe(&library, "Openers").expect("vibe");

        write_playlists(&new, &[("Warm Up", &[&a, &b])]);
        let fresh = plan_collection_batch(&library, vec![rekordbox_source(&new)], Vec::new())
            .expect("preview");
        let earlier = &fresh.preview.playlists[0]
            .as_ref()
            .expect("playlists")
            .earlier_exports;
        let old_path = old
            .canonicalize()
            .expect("canonical")
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            earlier.as_slice(),
            [EarlierExport {
                path: old_path.clone(),
                playlists: 1
            }]
        );
        assert_eq!(fresh.preview.assignments, 0, "nothing carries over unasked");

        let mut source = rekordbox_source(&new);
        let CollectionSource::Rekordbox { replaces, .. } = &mut source else {
            unreachable!()
        };
        *replaces = Some(old_path);
        let plan =
            plan_collection_batch(&library, vec![source.clone()], Vec::new()).expect("continued");
        assert_eq!(plan.preview.assignments, 1);
        let failed = apply_collection_batch(&library, &plan, tmp.path(), |_, _, _| {
            Err(fail("test rollback"))
        });
        assert!(failed.is_err());
        assert_eq!(
            library
                .collection_profiles_like("rekordbox:")
                .expect("sources")
                .len(),
            1
        );
        apply_collection_batch(&library, &plan, tmp.path(), |_, _, _| Ok(())).expect("apply");
        assert_eq!(
            library.tracks_in_vibe(openers.id).expect("members").len(),
            2
        );
        let saved = library
            .collection_profiles_like("rekordbox:")
            .expect("sources");
        assert_eq!(saved.len(), 1);
        assert!(saved[0].0.ends_with("december.xml"));
        // Its own rules win from now on, even if the choice is sent again.
        let again = plan_collection_batch(&library, vec![source], Vec::new()).expect("repeat");
        assert!(matches!(
            &again.preview.sources[0],
            CollectionSource::Rekordbox { replaces: None, .. }
        ));
        assert_eq!(again.preview.assignments, 0);
    }

    #[test]
    fn only_one_export_can_continue_from_an_earlier_one() {
        let tmp = TempDir::new().expect("temp");
        let a = audio(&tmp.path().join("a.wav"));
        let [old, first, second] = ["november", "december", "january"].map(|name| {
            let path = tmp.path().join(format!("{name}.xml"));
            write_playlists(&path, &[("Warm Up", &[&a])]);
            path
        });
        let library = Library::open_in_memory().expect("library");
        let mut sources = plan_collection_batch(&library, vec![rekordbox_source(&old)], Vec::new())
            .expect("preview")
            .preview
            .sources;
        choose(
            &mut sources[0],
            r#"["Warm Up"]"#,
            PlaylistAction::New {
                path: "Openers".into(),
            },
        );
        let plan = plan_collection_batch(&library, sources, Vec::new()).expect("approved");
        apply_collection_batch(&library, &plan, tmp.path(), |_, _, _| Ok(())).expect("apply");

        let old_path = old
            .canonicalize()
            .expect("canonical")
            .to_string_lossy()
            .into_owned();
        let continuing = |path: &Path| {
            let mut source = rekordbox_source(path);
            let CollectionSource::Rekordbox { replaces, .. } = &mut source else {
                unreachable!()
            };
            *replaces = Some(old_path.clone());
            source
        };
        // Whichever order they were added in, a taken export isn't offered again.
        let plan = plan_collection_batch(
            &library,
            vec![rekordbox_source(&first), continuing(&second)],
            Vec::new(),
        )
        .expect("one successor");
        for playlists in &plan.preview.playlists {
            let playlists = playlists.as_ref().expect("playlists");
            assert!(playlists.earlier_exports.is_empty());
        }
        let refused = plan_collection_batch(
            &library,
            vec![continuing(&first), continuing(&second)],
            Vec::new(),
        )
        .expect_err("two successors");
        assert!(
            refused.to_string().contains("Only one Rekordbox export"),
            "{refused}"
        );
    }

    #[test]
    fn hidden_companions_of_crates_are_left_out() {
        let tmp = TempDir::new().expect("temp");
        let a = audio(&tmp.path().join("a.wav"));
        let crates = tmp.path().join("_Serato_/Subcrates");
        std::fs::create_dir_all(&crates).expect("folder");
        crate_file(&crates.join("Gig.crate"), &[&a]);
        std::fs::write(crates.join("._Gig.crate"), b"\0\x05\x16\x07Mac OS X").expect("companion");
        let library = Library::open_in_memory().expect("library");
        let plan = plan_collection_batch(&library, vec![serato_source(&crates)], Vec::new())
            .expect("preview");
        let [gig] = groups(&plan, 0) else {
            panic!("expected one crate");
        };
        assert_eq!((gig.key.as_str(), gig.tracks), ("Gig.crate", 1));
    }

    #[test]
    fn sets_folders_are_excluded_from_batch_import() {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path().join("Music");
        let house = root.join("House");
        let sets_dir = root.join("Recorded Sets");
        let subcrates = tmp.path().join("_Serato_/Subcrates");
        for folder in [&house, &sets_dir, &subcrates] {
            std::fs::create_dir_all(folder).expect("folder");
        }
        let track = audio(&house.join("track.wav"));
        let recording = audio(&sets_dir.join("mix.wav"));
        crate_file(&subcrates.join("Club.crate"), &[&track, &recording]);

        let library = Library::open_in_memory().expect("library");
        let canonical_sets = sets_dir
            .canonicalize()
            .expect("canonical")
            .to_str()
            .expect("UTF-8")
            .to_owned();
        library
            .save_set_folders(&[canonical_sets])
            .expect("set folder");

        let folder_rules = CollectionRules {
            mirror: true,
            ..CollectionRules::default()
        };
        let mut crate_rules = PlaylistRules::default();
        crate_rules.groups.insert(
            "Club.crate".to_owned(),
            PlaylistAction::New {
                path: "Club".to_owned(),
            },
        );
        let sources = vec![
            CollectionSource::Folder {
                path: root.to_string_lossy().into_owned(),
                rules: Some(folder_rules),
            },
            CollectionSource::Serato {
                path: subcrates.to_string_lossy().into_owned(),
                rules: Some(crate_rules),
            },
        ];

        let plan = plan_collection_batch(&library, sources, Vec::new()).expect("preview");
        assert_eq!(plan.preview.new_tracks, 1);
        assert!(
            plan.preview.folders[0]
                .folders
                .iter()
                .all(|folder| folder.relative != "Recorded Sets"),
            "Sets folder should be excluded from folder discovery"
        );
        let playlist = plan.preview.playlists[1].as_ref().expect("playlist");
        assert_eq!(playlist.groups[0].unavailable.len(), 1);
        assert!(
            playlist.groups[0].unavailable[0]
                .reason
                .contains("Sets folder")
        );

        apply_collection_batch(&library, &plan, tmp.path(), |_, _, _| Ok(())).expect("apply");
        let tracks = library.tracks().expect("tracks");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].path, track);
    }
}

#[test]
fn inferred_vibes_normalize_folder_names_and_review_collisions() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("music");
    for name in ["Jungle:Breaks", "Jungle Breaks"] {
        let folder = root.join(name);
        std::fs::create_dir_all(&folder).expect("folder");
        write_fixture(
            &folder.join("track.wav"),
            &Signal {
                seconds: 0.05,
                ..Signal::cd(18_000.0)
            },
            Fixture::Wav { bits: 16 },
        )
        .expect("audio fixture");
    }
    let library = Library::open_in_memory().expect("catalog");
    let preview = plan_folder(&library, &root, None)
        .expect("preview")
        .preview
        .folders
        .remove(0);
    assert!(preview.issues.is_empty());
    let destination = VibePath::parse("Jungle Breaks").unwrap();
    assert_eq!(
        preview.collisions.as_slice(),
        std::slice::from_ref(&destination)
    );
    let folder = preview
        .folders
        .iter()
        .find(|folder| folder.relative == "Jungle:Breaks")
        .unwrap();
    assert_eq!(folder.destination.as_ref(), Some(&destination));

    let mut rules = preview.rules;
    rules.folders.insert(
        "Jungle:Breaks".to_owned(),
        FolderRule {
            action: FolderAction::Vibe {
                name: Some("Jungle Breaks Archive".to_owned()),
            },
            also: None,
        },
    );
    let preview = plan_folder(&library, &root, Some(rules))
        .expect("revised preview")
        .preview
        .folders
        .remove(0);
    assert!(preview.issues.is_empty());
    assert!(preview.collisions.is_empty());
}

#[test]
fn an_approved_combination_is_remembered_until_a_new_folder_joins() {
    let dir = TempDir::new().expect("tempdir");
    let tone = Signal {
        seconds: 0.05,
        ..Signal::cd(18_000.0)
    };
    let add = |folder: &str| {
        let folder = dir.path().join(folder);
        std::fs::create_dir_all(&folder).expect("folder");
        write_fixture(&folder.join("track.wav"), &tone, Fixture::Wav { bits: 16 })
            .expect("audio fixture");
    };
    add("one/House");
    add("one/Deep:House");
    add("one/Deep House");
    add("two/House");
    let sources = |names: &[&str]| -> Vec<_> {
        names
            .iter()
            .map(|name| CollectionSource::Folder {
                path: dir.path().join(name).to_string_lossy().into_owned(),
                rules: None,
            })
            .collect()
    };
    let house = VibePath::parse("House").expect("path");
    let deep = VibePath::parse("Deep House").expect("path");
    let library = Library::open_in_memory().expect("catalog");
    let plan = plan_collection_batch(&library, sources(&["one", "two"]), Vec::new()).expect("plan");
    assert_eq!(
        plan.preview.folder_collisions.as_slice(),
        std::slice::from_ref(&house)
    );
    assert_eq!(
        plan.preview.folders[0].collisions.as_slice(),
        std::slice::from_ref(&deep)
    );
    let mut approved = plan.preview.sources;
    let CollectionSource::Folder {
        rules: Some(rules), ..
    } = &mut approved[0]
    else {
        panic!("expected folder rules");
    };
    rules.combine.push(deep.clone());
    let plan = plan_collection_batch(&library, approved, vec![house.clone()]).expect("approved");
    apply_collection_batch(&library, &plan, dir.path(), |_, _, _| Ok(())).expect("apply");

    // Renaming the vibes doesn't reopen either decision.
    for path in [&house, &deep] {
        let vibe = library.vibe_by_path(path).expect("lookup").expect("vibe");
        let renamed = VibePath::parse(&format!("{path} Music")).expect("path");
        library.rename_vibe(vibe.id, &renamed).expect("rename");
    }
    let again =
        plan_collection_batch(&library, sources(&["one", "two"]), Vec::new()).expect("repeat");
    assert!(again.preview.folder_collisions.is_empty());
    assert!(again.preview.folders[0].collisions.is_empty());
    apply_collection_batch(&library, &again, dir.path(), |_, _, _| Ok(())).expect("unchanged");

    add("three/House Music");
    let joined = plan_collection_batch(&library, sources(&["one", "two", "three"]), Vec::new())
        .expect("new source");
    assert_eq!(joined.preview.folder_collisions.len(), 1);
}

#[test]
fn a_review_reads_each_source_once_until_asked_to_rescan() {
    let dir = TempDir::new().expect("tempdir");
    let root = source(&dir);
    let library = Library::open_in_memory().expect("library");
    let sources = vec![CollectionSource::Folder {
        path: root.to_string_lossy().into_owned(),
        rules: Some(rules()),
    }];
    let mut scan = CollectionScan::default();
    let first = scan
        .plan(&library, sources.clone(), Vec::new(), false)
        .expect("preview");
    std::fs::remove_file(root.join("Bass/My Favourite/Rollers/track-0.wav")).expect("change");
    let cached = scan
        .plan(&library, sources.clone(), Vec::new(), false)
        .expect("edit");
    assert_eq!(cached, first);
    assert!(
        matches!(
            apply_collection_batch(&library, &cached, dir.path(), |_, _, _| Ok(())),
            Err(CoreError::CollectionChanged)
        ),
        "applying always checks the disk"
    );
    let fresh = scan
        .plan(&library, sources, Vec::new(), true)
        .expect("rescan");
    assert_eq!(fresh.preview.new_tracks, first.preview.new_tracks - 1);
}
