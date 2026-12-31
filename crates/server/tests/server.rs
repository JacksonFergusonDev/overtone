//! End to end: the real server against a temporary music folder, with a phone
//! library syncing from it over HTTP. Only `tempfile` directories are used.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use overtone_companion::{
    CompanionClient, CompanionOp, CompanionOpEnvelope, OpsBatchRequest, ensure_track_cached,
    sync_with_host,
};
use overtone_library::Library;
use overtone_model::{
    CompanionOpKind, DeviceId, HostId, OpId, RemoteTrackId, RemoteVibeId, TrackId, VibeId,
};
use overtone_server::{RunningServer, ServerConfig, ServerError, run_pass};
use overtone_testkit::{Fixture, Signal, write_fixture};
use tempfile::TempDir;

struct Env {
    _dir: TempDir,
    music: PathBuf,
    state: PathBuf,
    scratch: PathBuf,
}

fn env() -> Env {
    let dir = TempDir::new().expect("tempdir");
    let base = std::fs::canonicalize(dir.path()).expect("canonical");
    let music = base.join("music");
    let state = base.join("state");
    let scratch = base.join("scratch");
    for folder in [&music, &scratch] {
        std::fs::create_dir_all(folder).expect("mkdir");
    }
    Env {
        _dir: dir,
        music,
        state,
        scratch,
    }
}

fn write_track(path: &Path, seed: u64, fixture: Fixture) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    let signal = Signal {
        seconds: 1.0,
        seed,
        ..Signal::cd(18_000.0)
    };
    write_fixture(path, &signal, fixture).expect("fixture");
}

fn set_mtime(path: &Path, time: SystemTime) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .expect("open")
        .set_modified(time)
        .expect("mtime");
}

/// Writes three tracks that look settled (modified an hour ago).
fn three_tracks(env: &Env) -> Vec<PathBuf> {
    let old = SystemTime::now() - Duration::from_hours(1);
    let files = [
        ("a.flac", 1, Fixture::Flac { bits: 16 }),
        ("sub/b.wav", 2, Fixture::Wav { bits: 16 }),
        ("sub/c.flac", 3, Fixture::Flac { bits: 16 }),
    ];
    files
        .into_iter()
        .map(|(name, seed, fixture)| {
            let path = env.music.join(name);
            write_track(&path, seed, fixture);
            set_mtime(&path, old);
            path
        })
        .collect()
}

fn config(env: &Env) -> ServerConfig {
    ServerConfig {
        state_dir: env.state.clone(),
        music_roots: vec![env.music.clone()],
        bind: "127.0.0.1:0".parse().expect("address"),
        host_name: "Test Server".to_owned(),
        scan_interval: Duration::ZERO,
        settle: Duration::from_secs(30),
        audit_threads: 2,
        transcode_cache_limit_bytes: 1 << 30,
        max_concurrent_transcodes: 1,
    }
}

/// Every file under `dir` with its bytes and modification time.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, (Vec<u8>, SystemTime)>) {
        for entry in std::fs::read_dir(dir).expect("read_dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(&path, out);
            } else {
                let mtime = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .expect("mtime");
                out.insert(path.clone(), (std::fs::read(&path).expect("read"), mtime));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, &mut out);
    out
}

/// Waits up to five minutes. The audit runs a trained model on each track, which
/// is slow on a busy CI machine (a one minute limit failed there).
fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..3000 {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

fn library(env: &Env) -> Library {
    Library::open(&env.state.join("library.sqlite")).expect("library")
}

/// Pairs a fresh phone library with `server` and returns it with the host id.
fn pair_phone(env: &Env, server: &RunningServer, name: &str) -> (Library, HostId) {
    let payload = server.create_pairing().expect("pairing");
    let url = format!("http://{}", server.addr());
    let paired = CompanionClient::pair(&url, &payload.code, "Test Phone").expect("pair");
    assert_eq!(paired.host_id, payload.host_id);
    let phone = Library::open(&env.scratch.join(format!("{name}.sqlite"))).expect("phone");
    phone
        .companion_client()
        .upsert_companion_host(&paired.host_id, &paired.host_name, &url, &paired.token)
        .expect("host");
    (phone, paired.host_id)
}

fn sync(phone: &mut Library, host_id: &HostId) {
    let host = phone
        .companion_client()
        .companion_host(host_id)
        .expect("query")
        .expect("host");
    sync_with_host(phone, &host).expect("sync");
}

#[test]
fn scans_audits_pairs_and_serves_a_phone() {
    let env = env();
    let files = three_tracks(&env);
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let server = runtime
        .block_on(RunningServer::start(config(&env)))
        .expect("start");

    // The first scan and audit run in the background; wait for them.
    wait_for("the first scan and audit", || {
        let lib = library(&env);
        let tracks = lib.tracks().expect("tracks");
        tracks.len() == 3 && tracks.iter().all(|t| t.quality.is_some())
    });

    let (mut phone, host_id) = pair_phone(&env, &server, "phone");
    sync(&mut phone, &host_id);
    let phone_tracks = phone.tracks().expect("phone tracks");
    assert_eq!(phone_tracks.len(), 3);
    assert!(phone_tracks.iter().all(|t| t.quality.is_some()));

    // The real audio comes down byte for byte.
    let host = phone
        .companion_client()
        .companion_host(&host_id)
        .expect("q")
        .expect("host");
    let cache = env.scratch.join("cache");
    let sources: Vec<Vec<u8>> = files
        .iter()
        .map(|f| std::fs::read(f).expect("read"))
        .collect();
    for track in &phone_tracks {
        let cached = ensure_track_cached(&phone, &host, track.id, &cache).expect("download");
        let served = std::fs::read(&cached).expect("cached");
        assert!(
            sources.contains(&served),
            "served bytes match no source file"
        );
    }
    assert_eq!(phone_tracks.len(), sources.len());
    runtime.block_on(server.shutdown());
}

#[test]
fn the_server_never_touches_audio_files() {
    let env = env();
    let files = three_tracks(&env);
    let before = snapshot(&env.music);
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let server = runtime
        .block_on(RunningServer::start(config(&env)))
        .expect("start");
    wait_for("the audit", || {
        let tracks = library(&env).tracks().expect("tracks");
        tracks.len() == 3 && tracks.iter().all(|t| t.quality.is_some())
    });

    // Serve every track, in every quality, so the transcode path runs too.
    let (mut phone, host_id) = pair_phone(&env, &server, "phone");
    sync(&mut phone, &host_id);
    let url = format!("http://{}", server.addr());
    let host = phone
        .companion_client()
        .companion_host(&host_id)
        .expect("q")
        .expect("host");
    let client = CompanionClient::new(&url, &host.token);
    for track in library(&env).tracks().expect("tracks") {
        for quality in [
            overtone_library::CompanionAudioQuality::Original,
            overtone_library::CompanionAudioQuality::Aac256,
        ] {
            let dest = env
                .scratch
                .join(format!("{}-{}", track.id.0, quality.as_str()));
            // Compact AAC needs ffmpeg; the request may fail without it, which
            // is fine here. What matters is that no audio file changes.
            let _ = client.download_audio(RemoteTrackId(track.id.0), quality, &dest);
        }
    }
    server.scan_now();
    std::thread::sleep(Duration::from_millis(300));
    runtime.block_on(server.shutdown());

    // Nothing was added, changed, moved or removed under the music folder.
    assert_eq!(snapshot(&env.music), before);
    // And the transcode cache is in the state folder, not beside the music.
    assert!(env.state.join("library.sqlite").exists());
    assert!(files.iter().all(|f| f.exists()));
}

#[test]
fn a_file_that_changes_on_disk_is_read_again_but_never_rewritten() {
    let env = env();
    let files = three_tracks(&env);
    let config = config(&env);
    let prepared = config.prepare().expect("prepare");
    let cancel = Arc::new(AtomicBool::new(false));
    run_pass(&prepared, config.settle, 2, &cancel).expect("first pass");
    let old_hash = library(&env)
        .track_by_path(files[0].to_str().expect("utf-8"))
        .expect("q")
        .expect("track")
        .audio_hash;

    // Someone replaces the audio over SMB, an hour ago by its timestamp.
    write_track(&files[0], 99, Fixture::Flac { bits: 16 });
    set_mtime(&files[0], SystemTime::now() - Duration::from_mins(30));
    let replaced = std::fs::read(&files[0]).expect("read");
    let mtime = std::fs::metadata(&files[0])
        .and_then(|m| m.modified())
        .expect("mtime");

    let report = run_pass(&prepared, config.settle, 2, &cancel).expect("second pass");
    assert_eq!(report.scan.updated, 1);
    let new_hash = library(&env)
        .track_by_path(files[0].to_str().expect("utf-8"))
        .expect("q")
        .expect("track")
        .audio_hash;
    assert_ne!(new_hash, old_hash, "the new audio is hashed");
    // The server's copy of the file is exactly what was written.
    assert_eq!(std::fs::read(&files[0]).expect("read"), replaced);
    assert_eq!(
        std::fs::metadata(&files[0])
            .and_then(|m| m.modified())
            .expect("mtime"),
        mtime
    );
}

#[test]
fn a_file_that_disappears_is_flagged_missing_and_nothing_else_is_deleted() {
    let env = env();
    let files = three_tracks(&env);
    let config = config(&env);
    let prepared = config.prepare().expect("prepare");
    let cancel = Arc::new(AtomicBool::new(false));
    run_pass(&prepared, config.settle, 2, &cancel).expect("first pass");

    let others_before: BTreeMap<_, _> = snapshot(&env.music)
        .into_iter()
        .filter(|(path, _)| *path != files[1])
        .collect();
    std::fs::remove_file(&files[1]).expect("remove");

    let report = run_pass(&prepared, config.settle, 2, &cancel).expect("second pass");
    assert_eq!(report.scan.missing, 1);
    let lib = library(&env);
    let track = lib
        .track_by_path(files[1].to_str().expect("utf-8"))
        .expect("q")
        .expect("the record is kept");
    assert!(track.missing_since.is_some());
    assert_eq!(lib.summary().expect("summary").missing_count, 1);
    // The other files are untouched, and the removed one was not recreated.
    assert_eq!(snapshot(&env.music), others_before);
    assert!(!files[1].exists());

    // The API refuses to serve it, and does not go looking elsewhere.
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let server = runtime
        .block_on(RunningServer::start(self::config(&env)))
        .expect("start");
    let (phone, host_id) = pair_phone(&env, &server, "phone");
    let host = phone
        .companion_client()
        .companion_host(&host_id)
        .expect("q")
        .expect("host");
    let client = CompanionClient::new(format!("http://{}", server.addr()), &host.token);
    let err = client
        .download_audio(
            RemoteTrackId(track.id.0),
            overtone_library::CompanionAudioQuality::Original,
            &env.scratch.join("gone"),
        )
        .expect_err("a missing file can't be served");
    assert!(
        matches!(err, overtone_companion::CompanionError::TrackNotFound(_)),
        "{err}"
    );
    runtime.block_on(server.shutdown());
    assert_eq!(snapshot(&env.music), others_before);
}

#[test]
fn an_unmounted_music_disk_marks_nothing_missing() {
    let env = env();
    three_tracks(&env);
    let config = config(&env);
    let prepared = config.prepare().expect("prepare");
    let cancel = Arc::new(AtomicBool::new(false));
    run_pass(&prepared, config.settle, 2, &cancel).expect("first pass");

    // Unmounting leaves the empty mount point, so the folder still exists.
    let unplugged = env.scratch.join("the disk");
    std::fs::rename(&env.music, &unplugged).expect("unmount");
    std::fs::create_dir(&env.music).expect("mount point");
    let report = run_pass(&prepared, config.settle, 2, &cancel).expect("pass without the disk");
    assert_eq!(report.scan.missing, 0);
    assert_eq!(report.scan.unavailable_roots.len(), 1);
    assert_eq!(library(&env).summary().expect("summary").missing_count, 0);

    std::fs::remove_dir(&env.music).expect("remove mount point");
    std::fs::rename(&unplugged, &env.music).expect("mount");
    let report = run_pass(&prepared, config.settle, 2, &cancel).expect("pass with the disk");
    assert_eq!((report.scan.unchanged, report.scan.added), (3, 0));
}

#[cfg(unix)]
#[test]
fn files_the_server_may_not_read_yet_are_read_once_it_may() {
    use std::os::unix::fs::PermissionsExt;
    let env = env();
    let files = three_tracks(&env);
    let config = config(&env);
    let prepared = config.prepare().expect("prepare");
    let cancel = Arc::new(AtomicBool::new(false));
    let allow = |path: &Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
    };
    for file in &files {
        allow(file, 0);
    }
    if std::fs::File::open(&files[0]).is_ok() {
        return; // root reads everything
    }
    let report = run_pass(&prepared, config.settle, 2, &cancel).expect("pass");
    assert_eq!((report.scan.added, report.scan.failed.len()), (0, 3));

    // The operator fixes the permissions, which changes no file's date. One
    // file can still only be found, not read, when the audit gets to it.
    for file in &files {
        allow(file, 0o644);
    }
    let mut lib = library(&env);
    overtone_core::scan::scan_library(&mut lib, &|_| {}).expect("scan");
    allow(&files[0], 0);
    let report = run_pass(&prepared, config.settle, 2, &cancel).expect("pass");
    let audit = report.audit.expect("audit");
    assert_eq!((audit.analyzed, audit.skipped), (2, 1));
    assert!(!audit.cancelled, "nobody stopped it");

    allow(&files[0], 0o644);
    run_pass(&prepared, config.settle, 2, &cancel).expect("pass");
    for track in lib.tracks().expect("tracks") {
        assert!(track.audio_hash.is_some(), "{}", track.path);
        let quality = track.quality.expect("audited");
        assert_ne!(quality.verdict, overtone_model::QualityVerdict::Unchecked);
    }
}

#[test]
fn files_still_copying_in_are_left_until_they_settle() {
    let env = env();
    three_tracks(&env);
    let fresh = env.music.join("incoming.flac");
    write_track(&fresh, 7, Fixture::Flac { bits: 16 });
    let config = config(&env);
    let prepared = config.prepare().expect("prepare");
    let cancel = Arc::new(AtomicBool::new(false));

    let report = run_pass(&prepared, config.settle, 2, &cancel).expect("pass");
    assert_eq!((report.scan.added, report.scan.deferred), (3, 1));
    assert!(
        library(&env)
            .track_by_path(fresh.to_str().expect("utf-8"))
            .expect("q")
            .is_none()
    );

    set_mtime(&fresh, SystemTime::now() - Duration::from_mins(2));
    let report = run_pass(&prepared, config.settle, 2, &cancel).expect("pass");
    assert_eq!((report.scan.added, report.scan.deferred), (1, 0));
}

#[test]
fn refuses_a_state_folder_that_overlaps_the_music() {
    let env = env();
    three_tracks(&env);
    let before = snapshot(&env.music);

    for state in [
        env.music.clone(),
        env.music.join("server-data"),
        env.music.parent().expect("parent").to_path_buf(),
    ] {
        let config = ServerConfig {
            state_dir: state.clone(),
            ..config(&env)
        };
        let err = config.prepare().expect_err("must refuse");
        assert!(
            matches!(err, ServerError::StateInsideMusic { .. }),
            "{state:?}: {err}"
        );
    }
    assert_eq!(
        snapshot(&env.music),
        before,
        "nothing was created or changed"
    );
    assert!(!env.music.join("server-data").exists());
}

#[test]
fn refuses_a_state_folder_that_reaches_the_music_through_parent_folders() {
    let env = env();
    let mut config = config(&env);
    // `nope` does not exist, so the path can't be resolved as it is written.
    config.state_dir = env.scratch.join("nope/../../music/data");
    let refused = config.prepare().expect_err("inside the music");
    assert!(
        matches!(refused, ServerError::StateInsideMusic { .. }),
        "{refused}"
    );
    assert!(!env.music.join("data").exists(), "nothing was created");
    assert!(!env.scratch.join("nope").exists(), "nothing was created");
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Runtime::new().expect("runtime")
}

/// `(path, missing)` of every track, by path.
fn tracks(env: &Env) -> Vec<(String, bool)> {
    let mut tracks: Vec<_> = library(env)
        .tracks()
        .expect("tracks")
        .into_iter()
        .map(|track| (track.path, track.missing_since.is_some()))
        .collect();
    tracks.sort();
    tracks
}

#[test]
fn a_music_folder_taken_out_of_the_settings_is_no_longer_served() {
    let env = env();
    let mut config = config(&env);
    let old = SystemTime::now() - Duration::from_hours(1);
    let other = env.scratch.join("other");
    for (path, seed) in [(env.music.join("a.flac"), 1), (other.join("b.flac"), 2)] {
        write_track(&path, seed, Fixture::Flac { bits: 16 });
        set_mtime(&path, old);
    }
    config.music_roots.push(other.clone());
    let cancel = Arc::new(AtomicBool::new(false));
    let prepared = config.prepare().expect("prepare");
    run_pass(&prepared, config.settle, 2, &cancel).expect("both folders");
    let b = other.join("b.flac").to_str().expect("utf-8").to_owned();
    let vibe = {
        let lib = library(&env);
        let vibe = lib
            .create_vibe(&"Dubs".parse().expect("path"))
            .expect("vibe");
        let id = lib.track_by_path(&b).expect("query").expect("track").id;
        lib.assign_vibe(&[id], vibe.id).expect("assign");
        vibe.id
    };

    // One `scan` of one folder leaves the other alone.
    config.music_roots.pop();
    let prepared = config.prepare().expect("prepare");
    run_pass(&prepared, config.settle, 2, &cancel).expect("one folder");
    assert!(tracks(&env).iter().all(|(_, missing)| !missing));

    // The server starting without it drops it, and does not read it again.
    let late = other.join("late.flac");
    write_track(&late, 3, Fixture::Flac { bits: 16 });
    set_mtime(&late, old);
    let runtime = runtime();
    let server = runtime
        .block_on(RunningServer::start(config.clone()))
        .expect("start");
    runtime.block_on(server.shutdown());
    run_pass(&prepared, config.settle, 2, &cancel).expect("pass");
    let a = env.music.join("a.flac").to_str().expect("utf-8").to_owned();
    let mut expected = vec![(a, false), (b.clone(), true)];
    expected.sort();
    assert_eq!(tracks(&env), expected);
    assert!(other.join("b.flac").is_file(), "the file is untouched");

    // Adding it back restores the track with its Vibe.
    config.music_roots.push(other);
    let prepared = config.prepare().expect("prepare");
    run_pass(&prepared, config.settle, 2, &cancel).expect("pass");
    assert!(tracks(&env).iter().all(|(_, missing)| !missing));
    let back = library(&env).track_by_path(&b).expect("query").expect("b");
    assert_eq!(back.vibes, [vibe]);
}

#[test]
fn replacing_a_music_folder_with_its_parent_keeps_its_tracks() {
    let env = env();
    three_tracks(&env);
    let mut config = config(&env);
    config.music_roots = vec![env.music.join("sub")];
    let cancel = Arc::new(AtomicBool::new(false));
    let prepared = config.prepare().expect("prepare");
    run_pass(&prepared, config.settle, 2, &cancel).expect("pass");
    assert_eq!(tracks(&env).len(), 2);

    config.music_roots = vec![env.music.clone()];
    let runtime = runtime();
    let server = runtime
        .block_on(RunningServer::start(config))
        .expect("start");
    assert!(
        tracks(&env).iter().all(|(_, missing)| !missing),
        "not even for a moment"
    );
    runtime.block_on(server.shutdown());
}

#[test]
fn a_scan_asked_for_during_an_audit_does_not_wait_for_it() {
    let env = env();
    let old = SystemTime::now() - Duration::from_hours(1);
    // Long enough that one thread needs seconds for all of them. Generating
    // the audio takes longer than that, so it is made once and copied.
    let signal = Signal {
        seconds: 30.0,
        ..Signal::cd(18_000.0)
    };
    let first = env.music.join("00.flac");
    write_fixture(&first, &signal, Fixture::Flac { bits: 16 }).expect("fixture");
    set_mtime(&first, old);
    // Auditing one takes about 0.6 s with Core ML, and 7 s in CI without it.
    let copies = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        12
    } else {
        4
    };
    for copy in 1..copies {
        let path = env.music.join(format!("{copy:02}.flac"));
        std::fs::copy(&first, &path).expect("copy");
        set_mtime(&path, old);
    }
    let mut config = config(&env);
    config.audit_threads = 1;
    let runtime = runtime();
    let server = runtime
        .block_on(RunningServer::start(config))
        .expect("start");
    let audited = || {
        library(&env)
            .tracks()
            .expect("tracks")
            .iter()
            .filter(|track| track.quality.is_some())
            .count()
    };
    wait_for("the first scan", || tracks(&env).len() == copies);
    let late = env.music.join("late.flac");
    write_track(&late, 99, Fixture::Flac { bits: 16 });
    set_mtime(&late, old);
    server.scan_now();
    wait_for("the new file", || tracks(&env).len() == copies + 1);
    assert!(audited() < copies, "the audit was still going");
    wait_for("the audit to go on and finish", || audited() == copies + 1);
    runtime.block_on(server.shutdown());
}

#[test]
fn refuses_a_missing_or_absent_music_folder() {
    let env = env();
    let none = ServerConfig {
        music_roots: vec![],
        ..config(&env)
    };
    assert!(matches!(none.prepare(), Err(ServerError::NoMusicRoot)));
    let gone = ServerConfig {
        music_roots: vec![env.scratch.join("nope")],
        ..config(&env)
    };
    assert!(matches!(
        gone.prepare(),
        Err(ServerError::MusicRootUnavailable(_))
    ));
}

#[test]
fn stopping_mid_audit_leaves_a_consistent_library_that_the_next_pass_finishes() {
    let env = env();
    let old = SystemTime::now() - Duration::from_hours(1);
    for seed in 0..12 {
        let path = env.music.join(format!("t{seed:02}.flac"));
        write_track(&path, seed, Fixture::Flac { bits: 16 });
        set_mtime(&path, old);
    }
    let config = config(&env);
    let prepared = config.prepare().expect("prepare");

    // Stopped before it began: nothing is read, and nothing is lost.
    let stopped = Arc::new(AtomicBool::new(true));
    let report = run_pass(&prepared, config.settle, 1, &stopped).expect("pass");
    assert!(report.scan.cancelled && report.audit.is_none());

    // Stopped while the audit runs: wait for its first result, then stop it.
    let cancel = Arc::new(AtomicBool::new(false));
    let worker = {
        let (prepared, cancel) = (prepared.clone(), Arc::clone(&cancel));
        std::thread::spawn(move || run_pass(&prepared, Duration::from_secs(30), 1, &cancel))
    };
    wait_for("the first audited track", || {
        let tracks = library(&env).tracks().expect("tracks");
        tracks.iter().any(|t| t.quality.is_some())
    });
    cancel.store(true, Ordering::Relaxed);
    let interrupted = worker.join().expect("thread").expect("pass");
    let audit = interrupted.audit.expect("audit started");
    assert!(audit.analyzed >= 1);
    assert_eq!(audit.analyzed + audit.skipped, 12);

    let check: String = rusqlite::Connection::open(env.state.join("library.sqlite"))
        .expect("open")
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .expect("integrity");
    assert_eq!(check, "ok");

    // The next pass does what was left.
    let cancel = Arc::new(AtomicBool::new(false));
    run_pass(&prepared, config.settle, 2, &cancel).expect("final pass");
    assert!(
        library(&env)
            .tracks()
            .expect("tracks")
            .iter()
            .all(|t| t.quality.is_some())
    );
}

#[test]
fn a_restart_keeps_the_host_identity_and_paired_phones() {
    let env = env();
    three_tracks(&env);
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let first = runtime
        .block_on(RunningServer::start(config(&env)))
        .expect("start");
    let host_id = first.prepared().host_id.clone();
    let (mut phone, paired_host) = pair_phone(&env, &first, "phone");
    assert_eq!(paired_host, host_id);
    // The audit is not needed here. Stopping the server mid-audit is part of it.
    wait_for("the first scan", || {
        library(&env).tracks().expect("tracks").len() == 3
    });
    runtime.block_on(first.shutdown());

    // Same folders, new process (new port). The phone's token still works.
    let second = runtime
        .block_on(RunningServer::start(config(&env)))
        .expect("restart");
    assert_eq!(second.prepared().host_id, host_id);
    let url = format!("http://{}", second.addr());
    phone
        .companion_client()
        .update_companion_host_address(&host_id, &url)
        .expect("new address");
    sync(&mut phone, &host_id);
    assert_eq!(phone.tracks().expect("tracks").len(), 3);
    runtime.block_on(second.shutdown());
}

#[test]
fn a_restored_database_starts_a_new_catalog_epoch_and_an_untouched_one_keeps_it() {
    let env = env();
    three_tracks(&env);
    let config = config(&env);
    config.prepare().expect("first start");
    let epoch = library(&env)
        .companion_server()
        .companion_catalog_epoch()
        .expect("epoch");
    config.prepare().expect("restart");
    assert_eq!(
        library(&env)
            .companion_server()
            .companion_catalog_epoch()
            .expect("epoch"),
        epoch,
        "a normal restart keeps it"
    );

    // Someone restores an older copy of the database over the current one.
    let backup = env.scratch.join("backup.sqlite");
    let old = Library::open(&backup).expect("backup");
    let old_epoch = old
        .companion_server()
        .companion_catalog_epoch()
        .expect("epoch");
    drop(old);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(env.state.join(format!("library.sqlite{suffix}")));
    }
    std::fs::copy(&backup, env.state.join("library.sqlite")).expect("restore");

    config.prepare().expect("start after the restore");
    let after = library(&env)
        .companion_server()
        .companion_catalog_epoch()
        .expect("epoch");
    assert_ne!(after, old_epoch, "the restored database got a new epoch");
    assert_ne!(after, epoch);
    config.prepare().expect("restart again");
    assert_eq!(
        library(&env)
            .companion_server()
            .companion_catalog_epoch()
            .expect("epoch"),
        after
    );
}

#[test]
fn restoring_an_older_backup_of_the_same_library_starts_a_new_catalog_epoch() {
    let env = env();
    three_tracks(&env);
    let config = config(&env);
    config.prepare().expect("first start");
    let backup = env.scratch.join("backup.sqlite");
    library(&env).backup_to(&backup).expect("backup");

    // The library moves on, and phones are told the new revisions.
    let lib = library(&env);
    let mut last_made = None;
    for name in ["Dubs", "Rollers", "Deep"] {
        last_made = Some(
            lib.create_vibe(&name.parse().expect("path"))
                .expect("vibe")
                .id,
        );
    }
    let last_made = last_made.expect("made");
    drop(lib);
    let epoch = config
        .prepare()
        .map(|_| library(&env).companion_server().companion_catalog_epoch());
    let epoch = epoch.expect("restart").expect("epoch");
    let told = library(&env)
        .companion_server()
        .companion_server_rev()
        .expect("rev");

    // Restore the backup over it: same epoch, but the revision went back.
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(env.state.join(format!("library.sqlite{suffix}")));
    }
    std::fs::copy(&backup, env.state.join("library.sqlite")).expect("restore");
    assert!(
        library(&env)
            .companion_server()
            .companion_server_rev()
            .expect("rev")
            < told
    );
    assert_eq!(
        library(&env)
            .companion_server()
            .companion_catalog_epoch()
            .expect("epoch"),
        epoch
    );

    config.prepare().expect("start after the restore");
    let restored = library(&env);
    assert_ne!(
        restored
            .companion_server()
            .companion_catalog_epoch()
            .expect("epoch"),
        epoch,
        "revision numbers may repeat now, so clients must start over"
    );
    // Nor may IDs: a phone can still hold an edit for a Vibe made after the
    // backup, and it must not land in another one.
    let new = restored
        .create_vibe(&"Garage".parse().expect("path"))
        .expect("vibe");
    assert!(new.id > last_made, "{:?} was handed out before", new.id);
}

/// Take the fixture back one version so server startup exercises migration.
fn downgrade(env: &Env) -> i64 {
    let raw = rusqlite::Connection::open(env.state.join("library.sqlite")).expect("raw");
    raw.execute_batch(
        "DROP INDEX companion_outbox_host_track_idx;
         ALTER TABLE companion_outbox DROP COLUMN remote_track_id;",
    )
    .expect("undo migration 33");
    raw.pragma_update(None, "user_version", 32).expect("older");
    32
}

#[test]
fn an_upgrade_keeps_a_copy_of_the_old_database_first() {
    let env = env();
    three_tracks(&env);
    let config = config(&env);
    config.prepare().expect("first start");
    library(&env)
        .create_vibe(&"Dubs".parse().expect("path"))
        .expect("vibe");
    let old = downgrade(&env);

    config.prepare().expect("upgrade");
    let library = library(&env);
    assert_eq!(
        library.summary().expect("summary").schema_version,
        overtone_library::SCHEMA_VERSION
    );
    let snapshots = library.backup_status().expect("backups").snapshots;
    let backup = snapshots
        .iter()
        .find(|copy| copy.reason == overtone_library::BackupReason::BeforeMigration)
        .expect("migration backup");
    assert_eq!(
        library
            .verify_backup(&backup.id)
            .expect("can restore")
            .schema_version,
        old
    );
    let path = library.backup_path(&backup.id).expect("locate backup");
    let vibes: i64 = rusqlite::Connection::open(&path)
        .expect("copy")
        .query_row("SELECT COUNT(*) FROM vibes", [], |row| row.get(0))
        .expect("vibes");
    assert_eq!(vibes, 1, "the copy has the data");
}

#[test]
fn an_upgrade_does_not_go_ahead_without_its_copy() {
    let env = env();
    let config = config(&env);
    config.prepare().expect("first start");
    let old = downgrade(&env);
    let backup_folder = env.state.join("library.sqlite.backups");
    if backup_folder.is_dir() {
        std::fs::remove_dir_all(&backup_folder).expect("remove empty backup store");
    }
    // The copy can't be made: a file is where its folder goes.
    std::fs::write(backup_folder, b"").expect("in the way");
    config.prepare().expect_err("no copy, no upgrade");
    assert_eq!(
        Library::schema_version_on_disk(&env.state.join("library.sqlite")).expect("version"),
        Some(old)
    );
}

#[test]
fn pairing_and_device_commands_leave_an_old_library_to_the_server() {
    let env = env();
    config(&env).prepare().expect("first start");
    let old = downgrade(&env);
    let refused = overtone_server::pairing::list_devices(&env.state).expect_err("old library");
    assert!(matches!(refused, ServerError::NeedsUpgrade(_)), "{refused}");
    assert_eq!(
        Library::schema_version_on_disk(&env.state.join("library.sqlite")).expect("version"),
        Some(old),
        "not upgraded behind the server's back"
    );
    config(&env).prepare().expect("the server upgrades it");
    overtone_server::pairing::list_devices(&env.state).expect("then it works");
}

/// Phones paired with a running server over a scanned library, and a copy of
/// the whole state folder (database and epoch marker) taken after that and
/// before anything else changes.
struct Restorable {
    env: Env,
    runtime: tokio::runtime::Runtime,
    server: Option<RunningServer>,
    host_id: HostId,
    phones: Vec<Library>,
    track: TrackId,
    folder_copy: PathBuf,
}

impl Restorable {
    fn new(phones: usize) -> Self {
        let env = env();
        three_tracks(&env);
        let config = config(&env);
        let prepared = config.prepare().expect("prepare");
        // Scanned and audited before the server starts, so nothing it does in
        // the background changes the library while the test counts revisions.
        let cancel = Arc::new(AtomicBool::new(false));
        run_pass(&prepared, config.settle, 2, &cancel).expect("pass");
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let server = runtime
            .block_on(RunningServer::start(config))
            .expect("start");
        let mut host_id = HostId::new("");
        let phones = (0..phones)
            .map(|n| {
                let (phone, id) = pair_phone(&env, &server, &format!("phone-{n}"));
                host_id = id;
                phone
            })
            .collect();
        let track = library(&env).tracks().expect("tracks")[0].id;

        let folder_copy = env.scratch.join("state-folder-copy");
        std::fs::create_dir_all(&folder_copy).expect("mkdir");
        library(&env)
            .backup_to(&folder_copy.join("library.sqlite"))
            .expect("backup");
        std::fs::copy(
            env.state.join("catalog-epoch"),
            folder_copy.join("catalog-epoch"),
        )
        .expect("marker");
        Self {
            env,
            runtime,
            server: Some(server),
            host_id,
            phones,
            track,
            folder_copy,
        }
    }

    /// The library goes on: five Vibes, which every phone is told about.
    /// Returns their IDs.
    fn life_goes_on(&mut self) -> Vec<VibeId> {
        let lib = library(&self.env);
        let ids = ["Dubs", "Rollers", "Deep", "Garage", "Peak"]
            .map(|name| {
                lib.create_vibe(&name.parse().expect("path"))
                    .expect("vibe")
                    .id
            })
            .to_vec();
        for n in 0..self.phones.len() {
            self.sync(n);
        }
        ids
    }

    fn sync(&mut self, phone: usize) {
        sync(&mut self.phones[phone], &self.host_id);
    }

    /// Stops the server, puts the copy of the whole state folder back, and
    /// starts the server again. The marker agrees with the database, so the
    /// check at start sees nothing wrong.
    fn restore_the_state_folder(&mut self) {
        let old = self.server.take().expect("running");
        self.runtime.block_on(old.shutdown());
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(self.env.state.join(format!("library.sqlite{suffix}")));
        }
        for file in ["library.sqlite", "catalog-epoch"] {
            std::fs::copy(self.folder_copy.join(file), self.env.state.join(file)).expect("restore");
        }
        let server = self
            .runtime
            .block_on(RunningServer::start(config(&self.env)))
            .expect("restart");
        let url = format!("http://{}", server.addr());
        for phone in &self.phones {
            phone
                .companion_client()
                .update_companion_host_address(&self.host_id, &url)
                .expect("new address");
        }
        self.server = Some(server);
    }

    fn epoch(&self) -> String {
        library(&self.env)
            .companion_server()
            .companion_catalog_epoch()
            .expect("epoch")
    }

    fn marker(&self) -> String {
        std::fs::read_to_string(self.env.state.join("catalog-epoch")).expect("marker")
    }

    fn phone_epoch(&self, phone: usize) -> Option<String> {
        self.phones[phone]
            .companion_client()
            .companion_host_epoch(&self.host_id)
            .expect("epoch")
    }

    fn phone_vibe_names(&self, phone: usize) -> Vec<String> {
        let vibes = self.phones[phone].vibes().expect("vibes");
        vibes.iter().map(|v| v.path.to_string()).collect()
    }

    fn finish(mut self) {
        let server = self.server.take().expect("running");
        self.runtime.block_on(server.shutdown());
    }
}

/// The queued form of an edit that puts `track` in the Vibe `dubs`, as the
/// phone names it with the host's ID.
fn assign_to_dubs(track: TrackId, dubs: VibeId) -> String {
    format!(
        r#"{{"kind":"vibe_assign","remote_track_id":{},"vibe_slug":"dubs","vibe_id":{}}}"#,
        track.0, dubs.0
    )
}

#[test]
fn a_restored_state_folder_is_noticed_by_a_phone_that_saw_later_data() {
    let mut host = Restorable::new(2);
    let made = host.life_goes_on();
    let before = host.epoch();
    let told = library(&host.env)
        .companion_server()
        .companion_server_rev()
        .expect("rev");

    host.restore_the_state_folder();
    // The marker came back with the database, so the check at start saw
    // nothing wrong, and the next Vibe gets an ID that was handed out before.
    assert_eq!(host.epoch(), before);
    let reused = library(&host.env)
        .create_vibe(&"Studio".parse().expect("path"))
        .expect("vibe")
        .id;
    assert_eq!(reused, made[0]);
    assert!(
        library(&host.env)
            .companion_server()
            .companion_server_rev()
            .expect("rev")
            < told
    );

    // A phone that had seen the later data asks. The host can tell.
    host.sync(0);
    let rotated = host.epoch();
    assert_ne!(rotated, before, "a new epoch");
    assert!(host.marker().starts_with(&rotated), "the marker has it too");
    assert_eq!(host.phone_epoch(0), Some(rotated.clone()));
    let names = host.phone_vibe_names(0);
    assert!(names.contains(&"Studio".to_owned()), "{names:?}");
    assert!(
        !names.contains(&"Rollers".to_owned()),
        "the phone took the full catalog, which lacks what the restore took back: {names:?}"
    );

    // IDs from the host's database now start well above any handed out before.
    let first_new = library(&host.env)
        .create_vibe(&"Late".parse().expect("path"))
        .expect("vibe")
        .id;
    let handed_out = made.iter().max().expect("made");
    assert!(first_new > *handed_out, "{first_new:?} was handed out");
    assert!(
        first_new.0 > 1_000_000 && first_new.0 < 2_000_000,
        "skipped ahead once: {first_new:?}"
    );

    // A second phone that saw the same later data, with the epoch from before
    // the restore, proves nothing more: the epoch it names is already gone.
    host.sync(1);
    assert_eq!(host.epoch(), rotated, "still one new epoch");
    assert_eq!(host.phone_epoch(1), Some(rotated));
    assert!(
        !host.phone_vibe_names(1).contains(&"Rollers".to_owned()),
        "and took the full catalog too"
    );
    let next = library(&host.env)
        .create_vibe(&"Later".parse().expect("path"))
        .expect("vibe")
        .id;
    assert_eq!(next.0, first_new.0 + 1, "IDs were skipped once");
    host.finish();
}

#[test]
fn a_queued_edit_for_a_vibe_whose_id_was_reused_after_a_restore_lands_nowhere() {
    let mut host = Restorable::new(1);
    let made = host.life_goes_on();
    // On the phone, the user puts a track in Dubs, the first Vibe made.
    let dubs = made[0];
    let payload = assign_to_dubs(host.track, dubs);
    host.phones[0]
        .companion_client()
        .enqueue_companion_op(
            &OpId::new("assign-dubs"),
            &host.host_id,
            CompanionOpKind::VibeAssign,
            Some(RemoteTrackId(host.track.0)),
            &payload,
        )
        .expect("queue");

    host.restore_the_state_folder();
    // Another Vibe now has Dubs's ID.
    let studio = library(&host.env)
        .create_vibe(&"Studio".parse().expect("path"))
        .expect("vibe")
        .id;
    assert_eq!(studio, dubs);

    host.sync(0);
    assert_eq!(
        library(&host.env).track(host.track).expect("track").vibes,
        [],
        "the edit did not land in Studio"
    );
    // It was for Dubs, which the restored host does not have: refused, and
    // kept in the list of edits the host turned down.
    let rejected = host.phones[0]
        .companion_client()
        .list_rejected_companion_ops()
        .expect("list");
    assert_eq!(rejected.len(), 1);
    assert!(
        rejected[0].reason.contains("dubs"),
        "{}",
        rejected[0].reason
    );
    assert_eq!(
        host.phones[0]
            .companion_client()
            .companion_outbox_count(&host.host_id)
            .expect("count"),
        0
    );
    host.finish();
}

#[test]
fn phones_that_find_a_restore_at_the_same_moment_start_one_new_epoch() {
    let mut host = Restorable::new(6);
    host.life_goes_on();
    let before = host.epoch();
    let told = host.phones[0]
        .companion_client()
        .companion_host(&host.host_id)
        .expect("query")
        .expect("host")
        .last_rev;

    // The race is a matter of microseconds, so the restore happens several
    // times, with every phone back at what it saw before it.
    for round in 0..12 {
        host.restore_the_state_folder();
        for phone in &host.phones {
            phone
                .companion_client()
                .update_companion_host_sync(&host.host_id, told)
                .expect("rev");
            phone
                .companion_client()
                .set_companion_host_epoch(&host.host_id, &before)
                .expect("epoch");
        }
        let hosts: Vec<_> = host
            .phones
            .iter()
            .map(|phone| {
                phone
                    .companion_client()
                    .companion_host(&host.host_id)
                    .expect("query")
                    .expect("host")
            })
            .collect();
        let start = std::sync::Barrier::new(host.phones.len());
        std::thread::scope(|scope| {
            for (phone, paired) in host.phones.iter_mut().zip(&hosts) {
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    sync_with_host(phone, paired).expect("sync");
                });
            }
        });

        let rotated = host.epoch();
        assert_ne!(rotated, before, "round {round}");
        let first_new = library(&host.env)
            .create_vibe(&"Late".parse().expect("path"))
            .expect("vibe")
            .id;
        assert!(
            first_new.0 > 1_000_000 && first_new.0 < 2_000_000,
            "round {round}: IDs were skipped once, not once per phone: {first_new:?}"
        );
        for phone in 0..host.phones.len() {
            assert_eq!(host.phone_epoch(phone), Some(rotated.clone()));
        }
    }
    host.finish();
}

#[test]
fn an_ordinary_phone_never_starts_a_new_catalog_epoch() {
    let mut host = Restorable::new(2);
    let made = host.life_goes_on();
    let epoch = host.epoch();

    // A phone behind the host, a phone level with it, edits sent in both
    // directions, and a host that has moved on since the phone's last sync.
    let lib = library(&host.env);
    lib.create_vibe(&"Newer".parse().expect("path"))
        .expect("vibe");
    host.sync(0);
    host.sync(0);
    let payload = assign_to_dubs(host.track, made[0]);
    host.phones[1]
        .companion_client()
        .enqueue_companion_op(
            &OpId::new("assign"),
            &host.host_id,
            CompanionOpKind::VibeAssign,
            Some(RemoteTrackId(host.track.0)),
            &payload,
        )
        .expect("queue");
    host.sync(1);
    host.sync(1);
    lib.unassign_vibe(&[host.track], made[0]).expect("unassign");
    host.sync(1);
    host.sync(0);

    assert_eq!(host.epoch(), epoch);
    let next = lib
        .create_vibe(&"Next".parse().expect("path"))
        .expect("vibe")
        .id;
    assert!(next.0 < 1_000, "no IDs were skipped: {next:?}");
    assert_eq!(host.phone_epoch(0), Some(epoch));
    host.finish();
}

#[test]
fn a_removal_is_still_remembered_after_months_of_scheduled_passes() {
    const DAY: i64 = 24 * 60 * 60 * 1000;
    let env = env();
    let files = three_tracks(&env);
    let config = config(&env);
    let prepared = config.prepare().expect("prepare");
    let cancel = Arc::new(AtomicBool::new(false));
    run_pass(&prepared, config.settle, 1, &cancel).expect("first pass");

    let mut lib = library(&env);
    let track = lib
        .track_by_path(files[0].to_str().expect("utf-8"))
        .expect("query")
        .expect("track")
        .id;
    let vibe = lib
        .create_vibe(&"Dubs".parse().expect("path"))
        .expect("vibe")
        .id;
    let now = overtone_companion::token::now_millis();
    lib.unassign_vibe_at(&[track], vibe, now - 100 * DAY)
        .expect("removed 100 days ago");
    run_pass(&prepared, config.settle, 1, &cancel).expect("a later pass");

    // A phone that was offline since before the removal sends its queue.
    let response = overtone_companion::apply_ops(
        &mut lib,
        &DeviceId::new("phone"),
        &OpsBatchRequest {
            sent_at: now,
            ops: vec![CompanionOpEnvelope {
                op_id: OpId::new("old-assign"),
                created_at: now - 110 * DAY,
                op: CompanionOp::VibeAssign {
                    remote_track_id: RemoteTrackId(track.0),
                    vibe_slug: "dubs".to_owned(),
                    vibe_id: Some(RemoteVibeId(vibe.0)),
                },
            }],
            catalog_epoch: None,
            last_rev: None,
        },
    )
    .expect("ops");
    assert_eq!(response.skipped.len(), 1, "{response:?}");
    assert!(lib.track(track).expect("track").vibes.is_empty());
}
