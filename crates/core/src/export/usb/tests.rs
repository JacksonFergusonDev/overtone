use overtone_library::ScannedTrack;
use overtone_model::{AudioFormat, AudioProperties, MetadataField, TrackTags, VibePath};
use overtone_testkit::{Fixture, Signal, TempLibrary};

use super::*;
use crate::players::Player;

fn fixture(library: &mut TempLibrary, name: &str) -> TrackId {
    let source = library.add_fixture(name, &Signal::cd(3200.0), Fixture::Flac { bits: 16 });
    let (id, _) = library
        .library
        .upsert_scanned(&ScannedTrack {
            path: source.to_string_lossy().into_owned(),
            file_size: fs::metadata(source).unwrap().len(),
            modified_at: 1,
            audio_hash: None,
            properties: AudioProperties {
                format: Some(AudioFormat::Flac),
                sample_rate_hz: Some(44_100),
                bit_depth: Some(16),
                channels: Some(2),
                bitrate_kbps: None,
                duration_ms: Some(2000),
            },
            tags: TrackTags::default(),
            embedded: overtone_model::EmbeddedKeyBpm::default(),
        })
        .unwrap();
    id
}

fn profile(dir: &Path) -> UsbProfile {
    UsbProfile {
        name: "Booth".into(),
        folder: dir.to_string_lossy().into_owned(),
        players: vec![Player::Cdj3000],
        layout: UsbLayout::Flat,
        recursive: false,
        playlist: false,
    }
}

fn direct(track_ids: Vec<TrackId>) -> UsbSelection {
    UsbSelection {
        track_ids,
        vibe_id: None,
    }
}

#[test]
fn saved_profiles_round_trip_between_library_connections() {
    let temp = TempLibrary::new();
    let mut booth = profile(temp.dir.path());
    booth.players.push(Player::Cdj3000);
    let booth = save_profile(&temp.library, booth).unwrap();
    assert_eq!(booth.players.len(), 1);
    let other = Library::open(&temp.library_path).unwrap();
    assert_eq!(profiles(&other).unwrap(), vec![booth.clone()]);
    let updated = UsbProfile {
        name: "booth".into(),
        recursive: true,
        ..booth
    };
    save_profile(&other, updated.clone()).unwrap();
    assert_eq!(profiles(&temp.library).unwrap(), vec![updated]);
    delete_profile(&temp.library, "Booth").unwrap();
    assert!(profiles(&other).unwrap().is_empty());
}

#[test]
fn nested_vibes_preview_missing_sources_and_keep_unrelated_names() {
    let mut temp = TempLibrary::new();
    let playable = fixture(&mut temp, "A Track");
    let missing = fixture(&mut temp, "Missing");
    fs::remove_file(temp.library.track(missing).unwrap().path).unwrap();
    let lib = &temp.library;
    let root = lib
        .create_vibe(&VibePath::parse("Parent").unwrap())
        .unwrap();
    let child = lib
        .create_vibe(&VibePath::parse("Parent/Child").unwrap())
        .unwrap();
    lib.assign_vibe(&[playable], root.id).unwrap();
    lib.assign_vibe(&[playable, missing], child.id).unwrap();
    let drive = tempfile::tempdir().unwrap();
    fs::create_dir(drive.path().join("Parent")).unwrap();
    fs::write(
        drive.path().join("Parent/A TRACK.FLAC"),
        b"someone else's file",
    )
    .unwrap();
    let mut profile = profile(drive.path());
    profile.layout = UsbLayout::VibeFolders;
    profile.playlist = true;
    let selection = UsbSelection {
        vibe_id: Some(root.id),
        track_ids: Vec::new(),
    };
    let direct = preview(lib, &profile, &selection).unwrap();
    assert_eq!(direct.entries.len(), 1);
    assert_eq!(
        direct.entries[0].path.as_deref(),
        Some("Parent/A Track (2).flac")
    );
    profile.recursive = true;
    let plan = preview(lib, &profile, &selection).unwrap();
    assert_eq!(plan.entries.len(), 3);
    assert!(
        plan.entries
            .iter()
            .any(|entry| entry.path.as_deref() == Some("Parent/Child/A Track.flac"))
    );
    assert!(
        plan.entries
            .iter()
            .any(|entry| entry.action == UsbAction::Missing && entry.track_id == Some(missing))
    );
    assert_eq!(plan.playlist.unwrap().path.as_deref(), Some("Parent.m3u8"));
    assert!(plan.estimated_bytes > direct.estimated_bytes);
    assert_eq!(
        fs::read_dir(drive.path()).unwrap().count(),
        1,
        "preview is read-only"
    );
}

#[test]
fn cancel_resumes_and_preserves_verified_copies_and_external_edits() {
    let mut temp = TempLibrary::new();
    let alpha = fixture(&mut temp, "Alpha");
    let beta = fixture(&mut temp, "Beta");
    let lib = &temp.library;
    let drive = tempfile::tempdir().unwrap();
    let mut profile = profile(drive.path());
    profile.players = vec![Player::Cdj2000Nxs];
    profile.playlist = true;
    let selection = direct(vec![alpha, beta]);
    let cancel = AtomicBool::new(false);
    let first_plan = preview(lib, &profile, &selection).unwrap();
    let partial = export(
        lib,
        &profile,
        &selection,
        Some(&first_plan.token),
        &cancel,
        &|_| {
            cancel.store(true, Ordering::Relaxed);
        },
    )
    .unwrap();
    assert!(partial.tracks.cancelled);
    assert_eq!(partial.tracks.exported.len(), 1, "{partial:?}");
    assert!(!partial.playlist_written);
    let first_copy = drive.path().join("Alpha.aiff");
    let initial_digest = digest(&first_copy).unwrap();
    let token = &first_plan.token;
    cancel.store(false, Ordering::Relaxed);
    assert!(export(lib, &profile, &selection, Some(token), &cancel, &|_| {}).is_err());

    let resumed = export(lib, &profile, &selection, None, &cancel, &|_| {}).unwrap();
    assert_eq!(resumed.unchanged, 1);
    assert_eq!(resumed.tracks.exported.len(), 1, "{resumed:?}");
    assert!(resumed.playlist_written);
    assert_eq!(digest(&first_copy).unwrap(), initial_digest);
    assert_eq!(
        fs::read_to_string(drive.path().join("Booth.m3u8")).unwrap(),
        "#EXTM3U\n./Alpha.aiff\n./Beta.aiff\n"
    );
    let no_op = preview(lib, &profile, &selection).unwrap();
    assert!(
        no_op
            .entries
            .iter()
            .all(|entry| entry.action == UsbAction::Unchanged)
    );
    assert_eq!(no_op.estimated_bytes, 0);

    lib.set_user_field(alpha, MetadataField::Title, Some("A new title"))
        .unwrap();
    let second_copy = drive.path().join("Beta.aiff");
    fs::write(&second_copy, b"external edit").unwrap();
    let update = preview(lib, &profile, &selection).unwrap();
    assert_eq!(update.entries[0].action, UsbAction::Update);
    assert_eq!(update.entries[1].action, UsbAction::Conflict);
    let applied = export(
        lib,
        &profile,
        &selection,
        Some(&update.token),
        &cancel,
        &|_| {},
    )
    .unwrap();
    assert_eq!(applied.tracks.exported.len(), 1, "{applied:?}");
    assert_eq!(fs::read(&second_copy).unwrap(), b"external edit");
    assert_eq!(
        overtone_audio::tags::read_metadata(&first_copy)
            .unwrap()
            .tags
            .title
            .as_deref(),
        Some("A new title")
    );
    assert_eq!(
        fs::read_to_string(drive.path().join("Booth.m3u8")).unwrap(),
        "#EXTM3U\n./Alpha.aiff\n"
    );

    fs::remove_file(&second_copy).unwrap();
    let restore = preview(lib, &profile, &selection).unwrap();
    assert_eq!(restore.entries[1].action, UsbAction::Update);
    assert!(restore.entries[1].message.contains("restored"));
}

#[test]
fn refuses_symlink_targets_and_writes_into_the_library() {
    let mut temp = TempLibrary::new();
    let track = fixture(&mut temp, "Track");
    let music = temp.music_dir().canonicalize().unwrap();
    temp.library.add_root(&music.to_string_lossy()).unwrap();
    let selection = direct(vec![track]);
    assert!(preview(&temp.library, &profile(&music), &selection).is_err());
    #[cfg(unix)]
    {
        let drive = tempfile::tempdir().unwrap();
        let mut profile = profile(drive.path());
        profile.layout = UsbLayout::VibeFolders;
        let vibe = temp
            .library
            .create_vibe(&VibePath::parse("Vibe").unwrap())
            .unwrap();
        temp.library.assign_vibe(&[track], vibe.id).unwrap();
        std::os::unix::fs::symlink(&music, drive.path().join("Vibe")).unwrap();
        let selection = UsbSelection {
            vibe_id: Some(vibe.id),
            track_ids: Vec::new(),
        };
        assert!(preview(&temp.library, &profile, &selection).is_err());
    }
}

#[test]
fn reserves_vibe_directories_before_allocating_copy_names() {
    let mut temp = TempLibrary::new();
    let parent_track = fixture(&mut temp, "Collide");
    let child_track = fixture(&mut temp, "Child");
    let lib = &temp.library;
    let root = lib
        .create_vibe(&VibePath::parse("Parent").unwrap())
        .unwrap();
    let child = lib
        .create_vibe(&VibePath::parse("Parent/Collide.flac").unwrap())
        .unwrap();
    lib.assign_vibe(&[parent_track], root.id).unwrap();
    lib.assign_vibe(&[child_track], child.id).unwrap();
    let drive = tempfile::tempdir().unwrap();
    let profile = UsbProfile {
        recursive: true,
        layout: UsbLayout::VibeFolders,
        ..profile(drive.path())
    };
    let selection = UsbSelection {
        vibe_id: Some(root.id),
        track_ids: Vec::new(),
    };
    let plan = preview(lib, &profile, &selection).unwrap();
    assert!(
        plan.entries
            .iter()
            .any(|entry| entry.path.as_deref() == Some("Parent/Collide (2).flac"))
    );
    assert!(
        plan.entries
            .iter()
            .any(|entry| entry.path.as_deref() == Some("Parent/Collide.flac/Child.flac"))
    );
}

#[test]
fn playlist_ownership_uses_profile_and_vibe_path() {
    let first = TempLibrary::new();
    let second = TempLibrary::new();
    let first_vibe = first
        .library
        .create_vibe(&VibePath::parse("First/Dubs").unwrap())
        .unwrap();
    let second_vibe = second
        .library
        .create_vibe(&VibePath::parse("Other/Dubs").unwrap())
        .unwrap();
    assert_eq!(first_vibe.id, second_vibe.id);
    let drive = tempfile::tempdir().unwrap();
    let profile = UsbProfile {
        playlist: true,
        ..profile(drive.path())
    };
    let selection = UsbSelection {
        vibe_id: Some(first_vibe.id),
        track_ids: Vec::new(),
    };
    assert!(
        export(
            &first.library,
            &profile,
            &selection,
            None,
            &AtomicBool::new(false),
            &|_| {}
        )
        .unwrap()
        .playlist_written
    );
    let existing = preview(&first.library, &profile, &selection)
        .unwrap()
        .playlist
        .unwrap();
    assert_eq!(existing.action, UsbAction::Unchanged);

    let another = UsbProfile {
        name: "Other booth".into(),
        ..profile.clone()
    };
    let separate = preview(&first.library, &another, &selection)
        .unwrap()
        .playlist
        .unwrap();
    assert_eq!(separate.action, UsbAction::Add);
    assert_eq!(separate.path.as_deref(), Some("Dubs (2).m3u8"));

    let selection = UsbSelection {
        vibe_id: Some(second_vibe.id),
        track_ids: Vec::new(),
    };
    let separate = preview(&second.library, &profile, &selection)
        .unwrap()
        .playlist
        .unwrap();
    assert_eq!(separate.action, UsbAction::Add);
    assert_eq!(separate.path.as_deref(), Some("Dubs (2).m3u8"));
}

#[test]
fn portable_folder_collisions_refuse_to_merge_vibes() {
    let temp = TempLibrary::new();
    let lib = &temp.library;
    let root = lib
        .create_vibe(&VibePath::parse("Parent").unwrap())
        .unwrap();
    lib.create_vibe(&VibePath::parse("Parent/A?").unwrap())
        .unwrap();
    lib.create_vibe(&VibePath::parse("Parent/A*").unwrap())
        .unwrap();
    let drive = tempfile::tempdir().unwrap();
    let mut profile = UsbProfile {
        recursive: true,
        layout: UsbLayout::VibeFolders,
        ..profile(drive.path())
    };
    let selection = UsbSelection {
        vibe_id: Some(root.id),
        track_ids: Vec::new(),
    };
    let err = preview(lib, &profile, &selection).unwrap_err();
    assert!(err.to_string().contains("both use the portable folder"));
    profile.layout = UsbLayout::Flat;
    assert!(preview(lib, &profile, &selection).is_ok());
}

#[test]
fn edited_manifest_cannot_adopt_an_unrelated_playlist() {
    let mut temp = TempLibrary::new();
    let track = fixture(&mut temp, "New track");
    let drive = tempfile::tempdir().unwrap();
    let profile = UsbProfile {
        playlist: true,
        ..profile(drive.path())
    };
    let vibe = temp
        .library
        .create_vibe(&VibePath::parse("Selection").unwrap())
        .unwrap();
    let selection = UsbSelection {
        vibe_id: Some(vibe.id),
        track_ids: Vec::new(),
    };
    assert!(
        export(
            &temp.library,
            &profile,
            &selection,
            None,
            &AtomicBool::new(false),
            &|_| {}
        )
        .unwrap()
        .playlist_written
    );
    let file = drive.path().join(".overtone-usb.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let records = manifest["records"].as_object_mut().unwrap();
    records.values_mut().next().unwrap()["path"] = "Someone else's list.m3u8".into();
    let unrelated = drive.path().join("Someone else's list.m3u8");
    fs::copy(drive.path().join("Selection.m3u8"), &unrelated).unwrap();
    fs::write(file, serde_json::to_vec(&manifest).unwrap()).unwrap();

    temp.library.assign_vibe(&[track], vibe.id).unwrap();
    let plan = preview(&temp.library, &profile, &selection).unwrap();
    assert_eq!(plan.playlist.unwrap().action, UsbAction::Conflict);
    assert_eq!(
        fs::read_to_string(unrelated).unwrap(),
        "#EXTM3U
"
    );
}
