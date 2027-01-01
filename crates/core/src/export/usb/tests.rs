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
        device_library: false,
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
    let roots = ProtectedRoots::none();
    let direct = preview(lib, &profile, &selection, &roots).unwrap();
    assert_eq!(direct.entries.len(), 1);
    assert_eq!(
        direct.entries[0].path.as_deref(),
        Some("Parent/A Track (2).flac")
    );
    profile.recursive = true;
    let plan = preview(lib, &profile, &selection, &roots).unwrap();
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
    let roots = ProtectedRoots::none();
    let cancel = AtomicBool::new(false);
    let first_plan = preview(lib, &profile, &selection, &roots).unwrap();
    let partial = export(
        lib,
        &profile,
        &selection,
        Some(&first_plan.token),
        &roots,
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
    assert!(
        export(
            lib,
            &profile,
            &selection,
            Some(token),
            &roots,
            &cancel,
            &|_| {}
        )
        .is_err()
    );

    let resumed = export(lib, &profile, &selection, None, &roots, &cancel, &|_| {}).unwrap();
    assert_eq!(resumed.unchanged, 1);
    assert_eq!(resumed.tracks.exported.len(), 1, "{resumed:?}");
    assert!(resumed.playlist_written);
    assert_eq!(digest(&first_copy).unwrap(), initial_digest);
    assert_eq!(
        fs::read_to_string(drive.path().join("Booth.m3u8")).unwrap(),
        "#EXTM3U\n./Alpha.aiff\n./Beta.aiff\n"
    );
    let no_op = preview(lib, &profile, &selection, &roots).unwrap();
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
    let update = preview(lib, &profile, &selection, &roots).unwrap();
    assert_eq!(update.entries[0].action, UsbAction::Update);
    assert_eq!(update.entries[1].action, UsbAction::Conflict);
    let applied = export(
        lib,
        &profile,
        &selection,
        Some(&update.token),
        &roots,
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
    let restore = preview(lib, &profile, &selection, &roots).unwrap();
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
    let roots = ProtectedRoots::none();
    assert!(preview(&temp.library, &profile(&music), &selection, &roots).is_err());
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
        assert!(preview(&temp.library, &profile, &selection, &roots).is_err());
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
    let plan = preview(lib, &profile, &selection, &ProtectedRoots::none()).unwrap();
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
    let roots = ProtectedRoots::none();
    assert!(
        export(
            &first.library,
            &profile,
            &selection,
            None,
            &roots,
            &AtomicBool::new(false),
            &|_| {}
        )
        .unwrap()
        .playlist_written
    );
    let existing = preview(&first.library, &profile, &selection, &roots)
        .unwrap()
        .playlist
        .unwrap();
    assert_eq!(existing.action, UsbAction::Unchanged);

    let another = UsbProfile {
        name: "Other booth".into(),
        ..profile.clone()
    };
    let separate = preview(&first.library, &another, &selection, &roots)
        .unwrap()
        .playlist
        .unwrap();
    assert_eq!(separate.action, UsbAction::Add);
    assert_eq!(separate.path.as_deref(), Some("Dubs (2).m3u8"));

    let selection = UsbSelection {
        vibe_id: Some(second_vibe.id),
        track_ids: Vec::new(),
    };
    let separate = preview(&second.library, &profile, &selection, &roots)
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
    let roots = ProtectedRoots::none();
    let err = preview(lib, &profile, &selection, &roots).unwrap_err();
    assert!(err.to_string().contains("both use the portable folder"));
    profile.layout = UsbLayout::Flat;
    assert!(preview(lib, &profile, &selection, &roots).is_ok());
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
    let roots = ProtectedRoots::none();
    assert!(
        export(
            &temp.library,
            &profile,
            &selection,
            None,
            &roots,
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
    let plan = preview(&temp.library, &profile, &selection, &roots).unwrap();
    assert_eq!(plan.playlist.unwrap().action, UsbAction::Conflict);
    assert_eq!(
        fs::read_to_string(unrelated).unwrap(),
        "#EXTM3U
"
    );
}

#[test]
fn saved_profile_without_device_library_deserializes_with_default_false() {
    let legacy = serde_json::json!({
        "name": "Old stick",
        "folder": "/Volumes/USB",
        "players": ["cdj-3000"],
        "recursive": true,
        "layout": "flat",
        "playlist": false
    });
    let parsed: UsbProfile = serde_json::from_value(legacy).unwrap();
    assert!(!parsed.device_library);
}

#[cfg(feature = "dj-sync")]
#[test]
fn device_library_export_writes_valid_pdb_and_anlz_and_tracks_updates_and_conflicts() {
    let mut temp = TempLibrary::new();
    let alpha = fixture(&mut temp, "Alpha");
    let beta = fixture(&mut temp, "Beta");
    let lib = &temp.library;
    lib.set_user_field(alpha, MetadataField::Title, Some("Alpha Tune"))
        .unwrap();
    lib.set_user_field(alpha, MetadataField::Artist, Some("DJ Alpha"))
        .unwrap();
    lib.set_user_field(alpha, MetadataField::Bpm, Some("128.5"))
        .unwrap();
    lib.set_user_field(alpha, MetadataField::Key, Some("8A"))
        .unwrap();
    lib.set_user_field(beta, MetadataField::Title, Some("Beta Tune"))
        .unwrap();
    lib.set_user_field(beta, MetadataField::Bpm, Some("174"))
        .unwrap();

    let root_vibe = lib.create_vibe(&VibePath::parse("Club").unwrap()).unwrap();
    let child_vibe = lib
        .create_vibe(&VibePath::parse("Club/Rollers").unwrap())
        .unwrap();
    lib.assign_vibe(&[alpha], root_vibe.id).unwrap();
    lib.assign_vibe(&[beta], child_vibe.id).unwrap();

    let drive = tempfile::tempdir().unwrap();
    let mut prof = profile(drive.path());
    prof.players = vec![Player::Cdj2000Nxs];
    prof.layout = UsbLayout::VibeFolders;
    prof.recursive = true;
    prof.device_library = true;
    let selection = UsbSelection {
        vibe_id: Some(root_vibe.id),
        track_ids: Vec::new(),
    };

    let roots = ProtectedRoots::none();
    let plan = preview(lib, &prof, &selection, &roots).unwrap();
    let dl_entry = plan.device_library.as_ref().expect("device library entry");
    assert_eq!(dl_entry.action, UsbAction::Add);
    assert_eq!(plan.anlz_count, 4); // 2 tracks * (.DAT + .EXT)
    assert!(plan.problems.is_empty(), "{:?}", plan.problems);

    let report = export(
        lib,
        &prof,
        &selection,
        Some(&plan.token),
        &roots,
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    assert!(report.device_library_written, "{report:?}");
    assert_eq!(report.anlz_written, 4);
    assert!(report.device_library_error.is_none());

    // Validate the written export.pdb and every referenced ANLZ0000.{DAT,EXT}.
    let pdb_path = drive.path().join("PIONEER/rekordbox/export.pdb");
    let pdb_bytes = fs::read(&pdb_path).unwrap();
    let parsed_pdb = overtone_sync_rekordbox::pdb::validate_pdb(&pdb_bytes).unwrap();
    assert_eq!(parsed_pdb.tracks.len(), 2);
    assert_eq!(parsed_pdb.playlist_tree.len(), 3); // Club folder + Club playlist + Rollers playlist
    assert_eq!(parsed_pdb.playlist_entries.len(), 2);

    for track in &parsed_pdb.tracks {
        assert!(track.file_path.starts_with('/'));
        assert!(
            drive
                .path()
                .join(track.file_path.trim_start_matches('/'))
                .is_file()
        );
        let dat_rel = track.analyze_path.trim_start_matches('/');
        let ext_rel = dat_rel.replace(".DAT", ".EXT");
        let dat_bytes = fs::read(drive.path().join(dat_rel)).unwrap();
        let ext_bytes = fs::read(drive.path().join(ext_rel)).unwrap();
        let dat = overtone_sync_rekordbox::anlz::validate_anlz(&dat_bytes).unwrap();
        let ext = overtone_sync_rekordbox::anlz::validate_anlz(&ext_bytes).unwrap();
        assert_eq!(dat.path.as_deref(), Some(track.file_path.as_str()));
        assert_eq!(ext.path.as_deref(), Some(track.file_path.as_str()));
        assert!(!dat.beats.is_empty());
        assert_eq!(dat.pwav_len, Some(400));
        assert_eq!(dat.pwv2_len, Some(100));
        assert_eq!(ext.pwv4_entries, Some(1200));
    }

    // Second preview should be a complete no-op.
    let no_op = preview(lib, &prof, &selection, &roots).unwrap();
    assert_eq!(no_op.device_library.unwrap().action, UsbAction::Unchanged);
    assert_eq!(no_op.anlz_count, 0);
    assert_eq!(no_op.estimated_bytes, 0);

    // Editing a track title updates export.pdb cleanly without rewriting ANLZ files.
    lib.set_user_field(alpha, MetadataField::Title, Some("Alpha VIP"))
        .unwrap();
    let update_plan = preview(lib, &prof, &selection, &roots).unwrap();
    assert_eq!(
        update_plan.device_library.as_ref().unwrap().action,
        UsbAction::Update
    );
    let updated = export(
        lib,
        &prof,
        &selection,
        Some(&update_plan.token),
        &roots,
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    assert!(updated.device_library_written);
    let updated_pdb =
        overtone_sync_rekordbox::pdb::validate_pdb(&fs::read(&pdb_path).unwrap()).unwrap();
    assert!(updated_pdb.tracks.iter().any(|t| t.title == "Alpha VIP"));

    // External modification of export.pdb is flagged as a conflict and preserved.
    fs::write(&pdb_path, b"external rekordbox db").unwrap();
    let conflict_plan = preview(lib, &prof, &selection, &roots).unwrap();
    assert_eq!(
        conflict_plan.device_library.unwrap().action,
        UsbAction::Conflict
    );
    let conflict_run = export(
        lib,
        &prof,
        &selection,
        None,
        &roots,
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    assert!(!conflict_run.device_library_written);
    assert!(conflict_run.device_library_error.is_some());
    assert_eq!(fs::read(&pdb_path).unwrap(), b"external rekordbox db");
}

#[cfg(feature = "dj-sync")]
#[test]
fn device_library_handles_oversized_unicode_comments_and_embedded_nuls() {
    let temp = TempLibrary::new();
    let source = temp.add_fixture("LongMeta", &Signal::cd(3200.0), Fixture::Flac { bits: 16 });
    let huge_comment = format!("\0{}", "日本語🎵é".repeat(1000));
    let (track, _) = temp
        .library
        .upsert_scanned(&ScannedTrack {
            path: source.to_string_lossy().into_owned(),
            file_size: fs::metadata(&source).unwrap().len(),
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
            tags: TrackTags {
                title: Some("Big\0Title".into()),
                artist: Some("DJ\0Zero".into()),
                comment: Some(huge_comment),
                bpm: Some(132.0),
                ..TrackTags::default()
            },
            embedded: overtone_model::EmbeddedKeyBpm::default(),
        })
        .unwrap();
    let lib = &temp.library;

    let drive = tempfile::tempdir().unwrap();
    let mut prof = profile(drive.path());
    prof.device_library = true;
    let selection = direct(vec![track]);

    let report = export(
        lib,
        &prof,
        &selection,
        None,
        &ProtectedRoots::none(),
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    assert!(report.device_library_written, "{report:?}");
    assert_eq!(report.anlz_written, 2);

    let pdb = overtone_sync_rekordbox::pdb::validate_pdb(
        &fs::read(drive.path().join("PIONEER/rekordbox/export.pdb")).unwrap(),
    )
    .unwrap();
    assert_eq!(pdb.tracks.len(), 1);
    assert_eq!(pdb.tracks[0].title, "BigTitle");
    assert_eq!(pdb.artists[&pdb.tracks[0].artist_id], "DJZero");
    assert!(!pdb.tracks[0].comment.contains('\0'));
    assert_eq!(pdb.tracks[0].comment.chars().count(), 512);
}

#[cfg(feature = "dj-sync")]
#[test]
fn device_library_retained_excludes_pioneer_and_warns_on_multi_selection_and_toggle_off() {
    let mut temp = TempLibrary::new();
    let alpha = fixture(&mut temp, "Alpha");
    let beta = fixture(&mut temp, "Beta");
    let lib = &temp.library;
    let vibe_a = lib.create_vibe(&VibePath::parse("VibeA").unwrap()).unwrap();
    let vibe_b = lib.create_vibe(&VibePath::parse("VibeB").unwrap()).unwrap();
    lib.assign_vibe(&[alpha], vibe_a.id).unwrap();
    lib.assign_vibe(&[beta], vibe_b.id).unwrap();

    let drive = tempfile::tempdir().unwrap();
    let mut prof = profile(drive.path());
    prof.device_library = true;

    let sel_a = UsbSelection {
        vibe_id: Some(vibe_a.id),
        track_ids: Vec::new(),
    };
    let sel_b = UsbSelection {
        vibe_id: Some(vibe_b.id),
        track_ids: Vec::new(),
    };

    let roots = ProtectedRoots::none();
    assert!(
        export(
            lib,
            &prof,
            &sel_a,
            None,
            &roots,
            &AtomicBool::new(false),
            &|_| {}
        )
        .unwrap()
        .device_library_written
    );

    // Switching to VibeB: retained must be 1 (only Alpha, NOT Alpha + export.pdb + 2 ANLZ = 4)
    // and both notes and device_library.message must warn about single-selection export.pdb.
    let plan_b = preview(lib, &prof, &sel_b, &roots).unwrap();
    assert_eq!(
        plan_b.retained, 1,
        "PIONEER/ records must not inflate retained"
    );
    assert!(
        plan_b
            .notes
            .iter()
            .any(|n| n.contains("only list tracks from this selection")),
        "expected multi-selection note: {:?}",
        plan_b.notes
    );
    assert!(
        plan_b
            .device_library
            .as_ref()
            .unwrap()
            .message
            .contains("Only this selection will appear in CDJ playlists"),
        "expected warning in device_library.message"
    );

    // Toggling device_library off on the same selection warns about stale export.pdb
    // and keeps retained == 0 (internal PIONEER/ files excluded).
    let mut plain_prof = prof.clone();
    plain_prof.device_library = false;
    let plan_off = preview(lib, &plain_prof, &sel_a, &roots).unwrap();
    assert_eq!(plan_off.retained, 0);
    assert!(plan_off.device_library.is_none());
    assert!(
        plan_off
            .notes
            .iter()
            .any(|n| n.contains("export.pdb") && n.contains("stale")),
        "expected stale export.pdb note: {:?}",
        plan_off.notes
    );
}

#[cfg(feature = "dj-sync")]
#[test]
fn install_pdb_with_backup_preserves_external_edits_and_token_detects_anlz_edits() {
    let mut temp = TempLibrary::new();
    let alpha = fixture(&mut temp, "Alpha");
    let lib = &temp.library;
    let drive = tempfile::tempdir().unwrap();
    let mut prof = profile(drive.path());
    prof.device_library = true;
    let selection = direct(vec![alpha]);

    let roots = ProtectedRoots::none();
    assert!(
        export(
            lib,
            &prof,
            &selection,
            None,
            &roots,
            &AtomicBool::new(false),
            &|_| {}
        )
        .unwrap()
        .device_library_written
    );

    // Test 1: install_pdb_with_backup refuses when destination changed externally
    // and leaves the externally written bytes intact.
    let pdb_rel = "PIONEER/rekordbox/export.pdb";
    let pdb_path = drive.path().join(pdb_rel);
    let old_digest = digest(&pdb_path).unwrap();
    let mut manifest = Manifest::read(drive.path()).unwrap();
    let pdb_record = manifest
        .records
        .values()
        .find(|r| r.path == pdb_rel)
        .unwrap()
        .clone();

    fs::write(&pdb_path, b"concurrent external rekordbox write").unwrap();
    let err = device_library::install_pdb_with_backup(
        drive.path(),
        &mut manifest,
        &roots,
        &pdb_record,
        Some(&old_digest),
        b"new overtone bytes",
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("changed") || err.to_string().contains("Changed"),
        "unexpected error: {err}"
    );
    assert_eq!(
        fs::read(&pdb_path).unwrap(),
        b"concurrent external rekordbox write",
        "external modification must never be overwritten"
    );

    // Test 2: preview token catches an ANLZ-only external edit between preview and export.
    let drive2 = tempfile::tempdir().unwrap();
    let mut prof2 = profile(drive2.path());
    prof2.device_library = true;
    assert!(
        export(
            lib,
            &prof2,
            &selection,
            None,
            &roots,
            &AtomicBool::new(false),
            &|_| {}
        )
        .unwrap()
        .device_library_written
    );
    lib.set_user_field(alpha, MetadataField::Title, Some("Updated"))
        .unwrap();
    let plan = preview(lib, &prof2, &selection, &roots).unwrap();
    let anlz_dat = overtone_sync_rekordbox::anlz::anlz_paths_for("/Alpha.flac").dat_relative;
    fs::write(drive2.path().join(&anlz_dat), b"tampered anlz").unwrap();
    let err = export(
        lib,
        &prof2,
        &selection,
        Some(&plan.token),
        &roots,
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("changed since the preview"),
        "expected stale token rejection, got: {err}"
    );
}
