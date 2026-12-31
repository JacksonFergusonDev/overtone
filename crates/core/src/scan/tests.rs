use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use overtone_library::Library;
use overtone_model::{AudioFormat, ErrorCode};
use overtone_testkit::{Fixture, Signal, write_fixture};
use tempfile::TempDir;

use super::{
    ScanOptions, ScanProgress, ScanReport, add_root, scan_library, scan_roots, scan_roots_with,
};

struct Setup {
    _dir: TempDir,
    music: PathBuf,
    outside: PathBuf,
    library: Library,
}

fn signal(seed: u64) -> Signal {
    Signal {
        seconds: 0.1,
        seed,
        ..Signal::cd(18_000.0)
    }
}

fn write(path: &Path, seed: u64, fixture: Fixture) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    write_fixture(path, &signal(seed), fixture).expect("fixture");
}

fn set_mtime(path: &Path, time: SystemTime) {
    File::options()
        .write(true)
        .open(path)
        .expect("open")
        .set_modified(time)
        .expect("set mtime");
}

/// A temp folder with a library, a `music` root holding three audio files
/// among things the scan must skip, and an `outside` folder.
fn setup() -> Setup {
    let dir = TempDir::new().expect("tempdir");
    // Canonical, so paths match what the scanner stores (on macOS the temp
    // dir sits behind the /var -> /private/var symlink).
    let base = std::fs::canonicalize(dir.path()).expect("canonical");
    let music = base.join("music");
    write(&music.join("a.flac"), 1, Fixture::Flac { bits: 16 });
    write(&music.join("sub/b.wav"), 2, Fixture::Wav { bits: 16 });
    write(
        &music.join("sub/deeper/c.aiff"),
        3,
        Fixture::Aiff { bits: 16 },
    );
    // Skipped: hidden folders, AppleDouble files, system folders, non-audio.
    write(&music.join(".hidden/d.flac"), 4, Fixture::Flac { bits: 16 });
    write(
        &music.join(".Trashes/501/e.wav"),
        5,
        Fixture::Wav { bits: 16 },
    );
    std::fs::write(music.join("._a.flac"), b"\x00\x05\x16\x07AppleDouble").expect("._");
    std::fs::write(music.join("sub/cover.jpg"), b"\xFF\xD8\xFF").expect("jpg");
    let outside = base.join("outside");
    std::fs::create_dir_all(&outside).expect("outside");
    let library = Library::open(&base.join("library.sqlite")).expect("library");
    Setup {
        _dir: dir,
        music,
        outside,
        library,
    }
}

fn scan(setup: &mut Setup) -> ScanReport {
    let roots = [setup.music.clone()];
    scan_roots(&mut setup.library, &roots, &|_| {}).expect("scan")
}

fn track(library: &Library, path: &Path) -> overtone_model::Track {
    library
        .track_by_path(path.to_str().expect("utf-8"))
        .expect("query")
        .unwrap_or_else(|| panic!("no track for {}", path.display()))
}

#[test]
fn first_scan_adds_audio_and_skips_hidden_and_other_files() {
    let mut setup = setup();
    let report = scan(&mut setup);
    assert_eq!(
        (
            report.added,
            report.updated,
            report.unchanged,
            report.missing
        ),
        (3, 0, 0, 0)
    );
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert!(report.unavailable_roots.is_empty());

    let tracks = setup.library.tracks().expect("tracks");
    let paths: Vec<&str> = tracks.iter().map(|t| t.path.as_str()).collect();
    let expected: Vec<String> = ["a.flac", "sub/b.wav", "sub/deeper/c.aiff"]
        .iter()
        .map(|rel| setup.music.join(rel).to_str().expect("utf-8").to_owned())
        .collect();
    assert_eq!(paths, expected);
    let formats: Vec<_> = tracks.iter().map(|t| t.properties.format).collect();
    assert_eq!(
        formats,
        [
            Some(AudioFormat::Flac),
            Some(AudioFormat::Wav),
            Some(AudioFormat::Aiff)
        ]
    );
    for track in &tracks {
        let hash = track.audio_hash.as_deref().expect("hashed");
        assert!(hash.starts_with("blake3-payload-v1:"), "{hash}");
        assert!(track.file_size > 0 && track.modified_at > 0);
    }
}

#[test]
fn rescans_are_incremental() {
    let mut setup = setup();
    scan(&mut setup);
    let report = scan(&mut setup);
    assert_eq!(
        (
            report.added,
            report.updated,
            report.unchanged,
            report.missing
        ),
        (0, 0, 3, 0)
    );

    // New audio, same size: only the modification time reveals the change.
    let b = setup.music.join("sub/b.wav");
    let before = track(&setup.library, &b);
    write(&b, 99, Fixture::Wav { bits: 16 });
    set_mtime(&b, SystemTime::now() + Duration::from_secs(5));
    // A touch without content changes is re-read too, and keeps its hash.
    let a = setup.music.join("a.flac");
    let a_before = track(&setup.library, &a);
    set_mtime(&a, SystemTime::now() + Duration::from_secs(7));

    let report = scan(&mut setup);
    assert_eq!((report.added, report.updated, report.unchanged), (0, 2, 1));
    let after = track(&setup.library, &b);
    assert_eq!(after.id, before.id);
    assert_eq!(after.file_size, before.file_size);
    assert_ne!(after.audio_hash, before.audio_hash);
    assert_eq!(track(&setup.library, &a).audio_hash, a_before.audio_hash);
}

#[test]
fn deleted_files_are_marked_missing_and_found_again() {
    let mut setup = setup();
    scan(&mut setup);
    let c = setup.music.join("sub/deeper/c.aiff");
    let parked = setup.outside.join("c.aiff");
    // Renaming keeps size and mtime, so coming back is "unchanged".
    std::fs::rename(&c, &parked).expect("move away");

    let report = scan(&mut setup);
    assert_eq!((report.unchanged, report.missing), (2, 1));
    let missing_since = track(&setup.library, &c).missing_since.expect("missing");
    assert_eq!(setup.library.summary().expect("summary").missing_count, 1);

    // Still gone: still counted, and the first-missing time is kept.
    let report = scan(&mut setup);
    assert_eq!(report.missing, 1);
    assert_eq!(track(&setup.library, &c).missing_since, Some(missing_since));

    std::fs::rename(&parked, &c).expect("move back");
    let report = scan(&mut setup);
    assert_eq!((report.unchanged, report.missing), (3, 0));
    assert_eq!(track(&setup.library, &c).missing_since, None);

    // Deleted and recreated with new content: updated, and found again.
    std::fs::remove_file(&c).expect("delete");
    scan(&mut setup);
    write(&c, 42, Fixture::Aiff { bits: 16 });
    set_mtime(&c, SystemTime::now() + Duration::from_secs(9));
    let report = scan(&mut setup);
    assert_eq!((report.updated, report.missing), (1, 0));
    assert_eq!(track(&setup.library, &c).missing_since, None);
}

#[test]
fn unplugged_roots_are_reported_and_their_tracks_kept() {
    let mut setup = setup();
    let drive = setup.outside.join("drive");
    write(&drive.join("x.wav"), 7, Fixture::Wav { bits: 16 });
    let roots = [setup.music.clone(), drive.clone()];
    let report = scan_roots(&mut setup.library, &roots, &|_| {}).expect("scan");
    assert_eq!(report.added, 4);

    let unplugged = setup.outside.join("unplugged");
    std::fs::rename(&drive, &unplugged).expect("unplug");
    let report = scan_roots(&mut setup.library, &roots, &|_| {}).expect("scan");
    assert_eq!(report.missing, 0);
    assert_eq!(
        report.unavailable_roots,
        [drive.to_str().expect("utf-8").to_owned()]
    );
    assert_eq!(
        track(&setup.library, &drive.join("x.wav")).missing_since,
        None
    );
}

#[test]
fn unreadable_audio_is_stored_and_reported() {
    let mut setup = setup();
    let broken = setup.music.join("broken.mp3");
    std::fs::write(&broken, b"this is not an mp3").expect("write");
    let report = scan(&mut setup);
    assert_eq!(report.added, 4);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].path, broken.to_str().expect("utf-8"));
    assert!(
        report.failed[0].reason.contains("audio hash"),
        "{:?}",
        report.failed
    );
    let stored = track(&setup.library, &broken);
    assert_eq!(stored.audio_hash, None);
    // No metadata and no recognizable stream: the extension decides.
    assert_eq!(stored.properties.format, Some(AudioFormat::Mp3));
}

#[test]
fn reports_progress_through_every_phase() {
    let mut setup = setup();
    let events = Mutex::new(Vec::new());
    let roots = [setup.music.clone()];
    scan_roots(&mut setup.library, &roots, &|event| {
        events.lock().expect("lock").push(event);
    })
    .expect("scan");
    let events = events.into_inner().expect("lock");
    assert_eq!(events.first(), Some(&ScanProgress::Walking { found: 3 }));
    assert!(events.contains(&ScanProgress::Processing { done: 3, total: 3 }));
    assert_eq!(
        events.last(),
        Some(&ScanProgress::Saving { done: 3, total: 3 })
    );
}

#[test]
fn add_root_stores_the_canonical_folder_and_scan_library_uses_it() {
    let mut setup = setup();
    let spelled = setup.music.join("sub/../");
    let root = add_root(&setup.library, &spelled).expect("add");
    assert_eq!(root.path, setup.music.to_str().expect("utf-8"));
    let report = scan_library(&mut setup.library, &|_| {}).expect("scan");
    assert_eq!(report.added, 3);

    let err = add_root(&setup.library, &setup.outside.join("nope")).expect_err("missing");
    assert_eq!(err.code(), ErrorCode::InvalidRoot);
    let err = add_root(&setup.library, &setup.music.join("a.flac")).expect_err("file");
    assert_eq!(err.code(), ErrorCode::InvalidRoot);
}

#[test]
fn scanning_never_modifies_audio_files() {
    let mut setup = setup();
    let a = setup.music.join("a.flac");
    let bytes = std::fs::read(&a).expect("read");
    let mtime = std::fs::metadata(&a)
        .and_then(|m| m.modified())
        .expect("mtime");
    scan(&mut setup);
    scan(&mut setup);
    assert_eq!(std::fs::read(&a).expect("read"), bytes);
    assert_eq!(
        std::fs::metadata(&a)
            .and_then(|m| m.modified())
            .expect("mtime"),
        mtime
    );
}

fn scan_settled(setup: &mut Setup, min_age: Duration) -> ScanReport {
    let roots = [setup.music.clone()];
    let options = ScanOptions {
        min_age,
        ..ScanOptions::default()
    };
    scan_roots_with(&mut setup.library, &roots, &options, &|_| {}).expect("scan")
}

#[test]
fn files_modified_within_min_age_wait_for_a_later_scan() {
    let mut setup = setup();
    let now = SystemTime::now();
    let old = now - Duration::from_hours(1);
    // a.flac and sub/b.wav have settled; the third file was just written.
    set_mtime(&setup.music.join("a.flac"), old);
    set_mtime(&setup.music.join("sub/b.wav"), old);
    let fresh = setup.music.join("sub/deeper/c.aiff");

    let report = scan_settled(&mut setup, Duration::from_secs(30));
    assert_eq!((report.added, report.deferred), (2, 1));
    assert!(
        setup
            .library
            .track_by_path(fresh.to_str().expect("utf-8"))
            .expect("query")
            .is_none(),
        "a file still being written must not be stored"
    );

    // It settles: the next scan reads it.
    set_mtime(&fresh, old);
    let report = scan_settled(&mut setup, Duration::from_secs(30));
    assert_eq!((report.added, report.deferred, report.unchanged), (1, 0, 2));
    assert_eq!(track(&setup.library, &fresh).missing_since, None);
}

#[test]
fn a_known_file_that_is_being_rewritten_is_deferred_not_missing() {
    let mut setup = setup();
    let old = SystemTime::now() - Duration::from_hours(1);
    for rel in ["a.flac", "sub/b.wav", "sub/deeper/c.aiff"] {
        set_mtime(&setup.music.join(rel), old);
    }
    scan(&mut setup);
    let b = setup.music.join("sub/b.wav");
    let before = track(&setup.library, &b);

    // Rewritten just now (a re-copy over the old file).
    write(&b, 77, Fixture::Wav { bits: 16 });
    let report = scan_settled(&mut setup, Duration::from_secs(30));
    assert_eq!((report.updated, report.deferred, report.missing), (0, 1, 0));
    let after = track(&setup.library, &b);
    assert_eq!(after.audio_hash, before.audio_hash, "old record kept");
    assert_eq!(after.missing_since, None);

    // Once it has settled the new content is read.
    set_mtime(&b, old + Duration::from_secs(60));
    let report = scan_settled(&mut setup, Duration::from_secs(30));
    assert_eq!((report.updated, report.deferred), (1, 0));
    assert_ne!(track(&setup.library, &b).audio_hash, before.audio_hash);
}

#[test]
fn zero_min_age_reads_fresh_files_and_far_future_dates_count_as_settled() {
    let mut setup = setup();
    let report = scan_settled(&mut setup, Duration::ZERO);
    assert_eq!((report.added, report.deferred), (3, 0));

    let c = setup.music.join("sub/deeper/c.aiff");
    write(&c, 5, Fixture::Aiff { bits: 16 });
    set_mtime(&c, SystemTime::now() + Duration::from_hours(10));
    let report = scan_settled(&mut setup, Duration::from_secs(30));
    assert_eq!((report.updated, report.deferred), (1, 0));
}

#[test]
fn an_emptied_folder_is_unavailable_only_when_asked() {
    let mut setup = setup();
    scan(&mut setup);
    // What an unmounted drive leaves on Linux: the folder, with nothing in it.
    std::fs::remove_dir_all(&setup.music).expect("unmount");
    std::fs::create_dir(&setup.music).expect("mount point");

    let roots = [setup.music.clone()];
    let guarded = ScanOptions {
        empty_root_is_unavailable: true,
        ..ScanOptions::default()
    };
    let report = scan_roots_with(&mut setup.library, &roots, &guarded, &|_| {}).expect("scan");
    assert_eq!(report.missing, 0);
    assert_eq!(
        report.unavailable_roots,
        [setup.music.to_str().expect("utf-8")]
    );
    assert_eq!(setup.library.summary().expect("summary").missing_count, 0);

    // The desktop app's default is as before: the files are gone.
    assert_eq!(scan(&mut setup).missing, 3);
    // Tracks already flagged missing do not make the folder unavailable.
    let report = scan_roots_with(&mut setup.library, &roots, &guarded, &|_| {}).expect("scan");
    assert!(report.unavailable_roots.is_empty());
}

#[test]
fn a_cancelled_scan_saves_what_it_read_and_marks_nothing_missing() {
    let mut setup = setup();
    scan(&mut setup);
    std::fs::remove_file(setup.music.join("a.flac")).expect("remove");
    for n in 0..64 {
        write(
            &setup.music.join(format!("new{n}.flac")),
            100 + n,
            Fixture::Flac { bits: 16 },
        );
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let options = ScanOptions {
        cancel: Some(Arc::clone(&cancel)),
        ..ScanOptions::default()
    };
    let roots = [setup.music.clone()];
    // Stops as soon as one file has been read.
    let report = scan_roots_with(&mut setup.library, &roots, &options, &|progress| {
        if matches!(progress, ScanProgress::Processing { .. }) {
            cancel.store(true, Ordering::Relaxed);
        }
    })
    .expect("scan");
    assert!(report.cancelled);
    assert!((1..64).contains(&report.added), "{report:?}");
    assert_eq!(
        report.missing, 0,
        "an unfinished scan can't tell what is gone"
    );

    let added = report.added;
    let report = scan(&mut setup);
    assert!(!report.cancelled);
    assert_eq!((report.added, report.missing), (64 - added, 1));
}

/// Pretends an older metadata reader read every file, leaving a wrong title.
fn read_by_an_older_reader(setup: &mut Setup) {
    let old: Vec<_> = setup
        .library
        .tracks()
        .expect("tracks")
        .into_iter()
        .map(|track| overtone_library::ScannedTrack {
            path: track.path,
            file_size: track.file_size,
            modified_at: track.modified_at,
            audio_hash: None,
            properties: track.properties,
            tags: track.tags,
            embedded: overtone_model::EmbeddedKeyBpm::default(),
        })
        .collect();
    setup
        .library
        .upsert_read_batch(&old, true, overtone_audio::tags::READER_VERSION - 1)
        .expect("old read");
}

#[test]
fn files_an_upgrade_could_not_reread_are_reread_once_they_can_be() {
    let mut setup = setup();
    for name in ["sub/b.wav", "sub/deeper/c.aiff"] {
        set_mtime(
            &setup.music.join(name),
            SystemTime::now() - Duration::from_hours(1),
        );
    }
    scan(&mut setup);
    read_by_an_older_reader(&mut setup);
    let a = setup.music.join("a.flac");
    let hash = |setup: &Setup, name: &str| {
        track(&setup.library, &setup.music.join(name))
            .audio_hash
            .is_some()
    };

    // The disk is not mounted when the new version first runs.
    let away = setup.music.with_file_name("away");
    std::fs::rename(&setup.music, &away).expect("unmount");
    assert_eq!(scan(&mut setup).unavailable_roots.len(), 1);
    std::fs::rename(&away, &setup.music).expect("mount");

    // Then one file is still being written while the others are read.
    set_mtime(&a, SystemTime::now());
    let report = scan_settled(&mut setup, Duration::from_secs(30));
    assert_eq!(
        (report.updated, report.deferred),
        (2, 1),
        "b and c: {report:?}"
    );
    assert!(hash(&setup, "sub/b.wav") && !hash(&setup, "a.flac"));

    let report = scan(&mut setup);
    assert_eq!((report.updated, report.unchanged), (1, 2), "only a");
    assert!(hash(&setup, "a.flac"));
    assert_eq!(scan(&mut setup).unchanged, 3, "and only once");
}

#[cfg(unix)]
#[test]
fn a_file_an_upgrade_could_not_open_is_reread_later() {
    use std::os::unix::fs::PermissionsExt;
    let mut setup = setup();
    scan(&mut setup);
    read_by_an_older_reader(&mut setup);
    let a = setup.music.join("a.flac");
    let mode = |mode| {
        std::fs::set_permissions(&a, std::fs::Permissions::from_mode(mode)).expect("chmod");
    };
    mode(0o000);
    if std::fs::File::open(&a).is_ok() {
        return; // Root reads everything, such as in a container.
    }
    let options = ScanOptions {
        skip_unreadable: true,
        ..ScanOptions::default()
    };
    let roots = [setup.music.clone()];
    let report = scan_roots_with(&mut setup.library, &roots, &options, &|_| {}).expect("scan");
    assert_eq!((report.updated, report.failed.len()), (2, 1), "{report:?}");
    mode(0o644);
    let report = scan_roots_with(&mut setup.library, &roots, &options, &|_| {}).expect("scan");
    assert_eq!((report.updated, report.unchanged), (1, 2), "{report:?}");
    assert!(track(&setup.library, &a).audio_hash.is_some());
}

#[test]
fn a_track_added_while_the_folders_are_walked_is_not_missing() {
    let mut setup = setup();
    scan(&mut setup);
    let late = setup.music.join("late.flac");
    let database = setup.music.with_file_name("library.sqlite");
    let added = AtomicBool::new(false);
    let roots = [setup.music.clone()];
    let report = scan_roots(&mut setup.library, &roots, &|progress| {
        // The walk is over, and what was stored has not been read yet.
        if matches!(progress, ScanProgress::Walking { .. }) && !added.swap(true, Ordering::Relaxed)
        {
            write(&late, 50, Fixture::Flac { bits: 16 });
            let mut other = Library::open(&database).expect("second connection");
            super::import_paths(&mut other, std::slice::from_ref(&late)).expect("import");
        }
    })
    .expect("scan");
    assert_eq!(report.missing, 0, "{report:?}");
    assert_eq!(track(&setup.library, &late).missing_since, None);
    // A file that is really gone is still noticed.
    std::fs::remove_file(&late).expect("remove");
    assert_eq!(scan(&mut setup).missing, 1);
}
