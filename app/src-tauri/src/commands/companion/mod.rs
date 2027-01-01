//! Desktop-to-mobile companion sync commands (host server lifecycle on desktop
//! and pairing/sync/offline-pinning client on mobile).

use std::path::Path;

use overtone_companion::ensure_track_cached;
use overtone_core::CoreError;
use overtone_core::library::{CompanionAudioQuality, Library};
use overtone_core::model::{AudioFormat, Track, TrackId};

use crate::error::CommandError;

pub mod client;
pub mod host;

pub use client::*;
pub use host::*;

pub(crate) const DEFAULT_COMPANION_PORT: u16 = 4242;

/// Resolves a track's local audio path, downloading it into `companion_cache_dir`
/// on demand if it is an uncached companion track.
pub(crate) fn resolve_playable_path(
    library_path: &Path,
    cache_dir: &Path,
    track_id: TrackId,
    fallback_path: std::path::PathBuf,
) -> Result<std::path::PathBuf, CommandError> {
    let library = Library::open(library_path).map_err(CoreError::from)?;
    let Some(ct) = library
        .companion_client()
        .companion_track_by_local_id(track_id)
        .map_err(CoreError::from)?
    else {
        return Ok(fallback_path);
    };
    let Some(host) = library
        .companion_client()
        .companion_host(&ct.host_id)
        .map_err(CoreError::from)?
    else {
        return Ok(fallback_path);
    };
    ensure_track_cached(&library, &host, track_id, cache_dir)
        .map_err(|err| CommandError::io(err.to_string()))
}

/// The original audio of a track from a paired desktop, for showing its
/// spectrum, or `None` for a track on this device. Refuses a compact copy of a
/// lossless file, whose spectrum would show the AAC encoder instead.
pub(crate) fn original_audio(
    library_path: &Path,
    cache_dir: &Path,
    track: &Track,
) -> Result<Option<std::path::PathBuf>, CommandError> {
    let library = Library::open(library_path).map_err(CoreError::from)?;
    let Some(ct) = library
        .companion_client()
        .companion_track_by_local_id(track.id)
        .map_err(CoreError::from)?
    else {
        return Ok(None);
    };
    if track.quality.is_none() {
        return Err(CommandError::unavailable(
            "This track hasn't been analyzed yet. Audit it in Overtone on your Mac, then sync.",
        ));
    }
    let host = library
        .companion_client()
        .companion_host(&ct.host_id)
        .map_err(CoreError::from)?
        .ok_or_else(|| CommandError::internal("the track's paired desktop is gone"))?;
    let lossless = track
        .properties
        .format
        .is_some_and(AudioFormat::is_lossless);
    if lossless && host.audio_quality != CompanionAudioQuality::Original {
        return Err(CommandError::unavailable(
            "The spectrum needs the original file. Set Audio quality to Original in \
             Settings > Desktop companion.",
        ));
    }
    ensure_track_cached(&library, &host, track.id, cache_dir)
        .map(Some)
        .map_err(|err| CommandError::io(err.to_string()))
}

/// Cleans up a typed desktop address: `192.168.1.10` becomes
/// `http://192.168.1.10:4242`. An `https` address keeps its own default port.
pub(crate) fn normalize_address(input: &str) -> String {
    let trimmed = input.trim().trim_end_matches('/');
    let (scheme, rest) = trimmed.split_once("://").unwrap_or(("http", trimmed));
    if scheme.eq_ignore_ascii_case("http") && !rest.contains(':') && !rest.contains('/') {
        format!("http://{rest}:{DEFAULT_COMPANION_PORT}")
    } else {
        format!("{scheme}://{rest}")
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use overtone_companion::sync_with_host;
    use overtone_core::library::{MapVersion, ScannedTrack};
    use overtone_core::model::{
        AudioProperties, EmbeddedKeyBpm, ErrorCode, HostId, MetadataField, NewSuggestion, Secret,
        TrackTags, VibePath,
    };
    use overtone_core::music_map;
    use tauri::async_runtime::block_on;
    use tempfile::TempDir;

    use super::*;
    use crate::state::AppState;

    pub(crate) fn app(dir: &TempDir, name: &str) -> AppState {
        AppState::open(
            Some(&dir.path().join(name).join("library.sqlite")),
            dir.path().join(name).join("cache").join("spectrograms"),
        )
    }

    /// A desktop with one track in the `Peak` Vibe, hosting on a free port.
    #[cfg(desktop)]
    pub(crate) fn desktop(dir: &TempDir) -> AppState {
        let state = app(dir, "desktop");
        let file = dir.path().join("a.flac");
        std::fs::write(&file, b"audio").expect("write");
        state
            .with_library(|library| {
                let (track, _) = library.upsert_scanned(&ScannedTrack {
                    path: file.to_string_lossy().into_owned(),
                    file_size: 5,
                    modified_at: 1,
                    audio_hash: Some("a".into()),
                    properties: AudioProperties {
                        format: Some(AudioFormat::Flac),
                        ..AudioProperties::default()
                    },
                    tags: TrackTags::default(),
                    embedded: EmbeddedKeyBpm::default(),
                })?;
                let vibe = library.create_vibe(&VibePath::parse("Peak").expect("path"))?;
                library.assign_vibe(&[track], vibe.id)?;
                Ok(())
            })
            .expect("seed");
        block_on(start_host(&state, Some(0))).expect("start");
        state
    }

    #[cfg(desktop)]
    pub(crate) fn port(state: &AppState) -> u16 {
        let guard = state.companion_server().lock().expect("lock");
        guard.as_ref().expect("running").port()
    }

    /// A phone paired with `desktop`, and the desktop's ID.
    #[cfg(desktop)]
    fn paired_phone(dir: &TempDir, desktop: &AppState) -> (AppState, HostId) {
        let phone = app(dir, "phone");
        let code = {
            let guard = desktop.companion_server().lock().expect("lock");
            guard
                .as_ref()
                .expect("running")
                .create_pairing()
                .expect("pairing")
                .code
        };
        let address = format!("127.0.0.1:{}", port(desktop));
        let summary = client::pair(
            phone.library_path(),
            std::slice::from_ref(&address),
            &code,
            "Phone",
            None,
        )
        .expect("pair");
        assert_eq!(summary.import.tracks_imported, 1);
        (phone, summary.host_id)
    }

    fn only_track(state: &AppState) -> Track {
        let mut tracks = state
            .with_library(|library| Ok(library.tracks()?))
            .expect("tracks");
        assert_eq!(tracks.len(), 1);
        tracks.remove(0)
    }

    #[test]
    fn addresses_are_completed() {
        for (typed, full) in [
            (" 192.168.1.10 ", "http://192.168.1.10:4242"),
            ("192.168.1.10:5000", "http://192.168.1.10:5000"),
            ("http://mac.local/", "http://mac.local:4242"),
            ("http://mac.local:4242/", "http://mac.local:4242"),
            ("https://mac.example.ts.net", "https://mac.example.ts.net"),
        ] {
            assert_eq!(normalize_address(typed), full);
        }
    }

    #[cfg(desktop)]
    #[test]
    fn the_host_resumes_on_the_same_port_unless_it_was_stopped() {
        let dir = TempDir::new().expect("tempdir");
        let first = desktop(&dir);
        let used = port(&first);
        // Quitting drops the state without calling `stop_host`.
        let handle = first.companion_server().lock().expect("lock").take();
        handle.expect("running").shutdown();
        drop(first);

        let second = app(&dir, "desktop");
        block_on(resume_host(&second));
        // The old listener may take a moment to close; the host still runs.
        assert!(second.companion_server().lock().expect("lock").is_some());
        let saved = second
            .with_library(|library| Ok(library.setting::<u16>(host::HOST_PORT_SETTING_KEY)?))
            .expect("setting");
        assert_eq!(saved, Some(port(&second)));
        assert_ne!(used, 0);

        stop_host(&second).expect("stop");
        drop(second);
        let third = app(&dir, "desktop");
        block_on(resume_host(&third));
        assert!(third.companion_server().lock().expect("lock").is_none());
    }

    #[cfg(desktop)]
    fn catalog_epoch(state: &AppState) -> String {
        state
            .with_library(|library| Ok(library.companion_server().companion_catalog_epoch()?))
            .expect("epoch")
    }

    /// Quits the app the way the test above does, leaving the host's files.
    #[cfg(desktop)]
    fn quit(state: AppState) {
        let handle = state.companion_server().lock().expect("lock").take();
        handle.expect("running").shutdown();
    }

    #[cfg(desktop)]
    #[test]
    fn a_restored_library_starts_a_new_catalog_epoch() {
        let dir = TempDir::new().expect("tempdir");
        let first = desktop(&dir);
        let library_file = first.library_path().to_path_buf();
        let backup = dir.path().join("backup.sqlite");
        first
            .with_library(|library| Ok(library.backup_to(&backup)?))
            .expect("backup");

        // The library moves on and a phone is told about it.
        first
            .with_library(|library| {
                library.create_vibe(&VibePath::parse("Dubs").expect("path"))?;
                library.create_vibe(&VibePath::parse("Rollers").expect("path"))?;
                Ok(())
            })
            .expect("vibes");
        let (_phone, _) = paired_phone(&dir, &first);
        let marker = library_file.with_file_name("library.sqlite.catalog-epoch");
        assert!(marker.is_file(), "the marker is beside the library");
        let epoch = catalog_epoch(&first);
        quit(first);

        // An ordinary restart keeps the epoch.
        let second = app(&dir, "desktop");
        block_on(start_host(&second, Some(0))).expect("restart");
        assert_eq!(catalog_epoch(&second), epoch);
        quit(second);

        // Someone puts the older library back, and the app starts. The backup
        // is of the same library, so it has the same epoch, and a revision
        // from before the one the phone was told.
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(
                library_file.with_file_name(format!("library.sqlite{suffix}")),
            );
        }
        std::fs::copy(&backup, &library_file).expect("restore");
        let third = app(&dir, "desktop");
        assert_eq!(catalog_epoch(&third), epoch);
        block_on(start_host(&third, Some(0))).expect("start after the restore");
        assert_ne!(catalog_epoch(&third), epoch, "a new epoch");
        quit(third);
    }

    #[cfg(desktop)]
    #[test]
    fn an_accepted_suggestion_is_queued_for_the_desktop() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        let (phone, host_id) = paired_phone(&dir, &desktop);
        let track = only_track(&phone).id;
        let suggestion = phone
            .with_library(|library| {
                library.add_suggestions(
                    track,
                    &[NewSuggestion {
                        field: MetadataField::Year,
                        value: "2015".into(),
                        provider: overtone_core::model::Provider::Discogs,
                        provider_ref: None,
                        confidence: None,
                    }],
                )?;
                Ok(library.suggestions(Some(track), None)?[0].id)
            })
            .expect("suggest");
        crate::commands::metadata::accept(&phone, suggestion, true).expect("accept");

        let mut library = Library::open(phone.library_path()).expect("open");
        let host = client::paired_host(&library, &host_id).expect("host");
        assert_eq!(
            sync_with_host(&mut library, &host)
                .expect("sync")
                .ops_pushed,
            1
        );
        for (state, id) in [(&phone, track), (&desktop, only_track(&desktop).id)] {
            let year = state
                .with_library(|library| Ok(library.field_value(id, MetadataField::Year)?))
                .expect("field");
            assert_eq!(year.value.as_deref(), Some("2015"));
        }
    }

    #[cfg(desktop)]
    #[test]
    fn an_edit_that_cannot_be_queued_is_not_made() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        let (phone, _) = paired_phone(&dir, &desktop);
        let track = only_track(&phone).id;
        let vibe = crate::commands::vibes::create(&phone, "Dubs")
            .expect("vibe")
            .id;
        let before = only_track(&phone);
        let names = || -> Vec<String> {
            crate::commands::vibes::vibes(&phone)
                .expect("vibes")
                .iter()
                .map(|vibe| vibe.path.to_string())
                .collect()
        };
        let names_before = names();
        rusqlite::Connection::open(phone.library_path())
            .expect("open")
            .execute_batch(
                "CREATE TRIGGER no_queue BEFORE INSERT ON companion_outbox BEGIN
                     SELECT RAISE(ABORT, 'disk full');
                 END;",
            )
            .expect("trigger");
        crate::commands::vibes::assign(&phone, &[track], vibe).expect_err("assign");
        crate::commands::quality::mark_review(
            &phone,
            track,
            overtone_core::model::ReviewStatus::VerifiedOk,
        )
        .expect_err("review");
        crate::commands::vibes::rename(&phone, vibe, "Rollers").expect_err("rename");
        crate::commands::vibes::delete(&phone, vibe).expect_err("delete");
        crate::commands::vibes::create(&phone, "Other").expect_err("create");
        assert_eq!(only_track(&phone).vibes, before.vibes);
        assert_eq!(only_track(&phone).quality, before.quality);
        assert_eq!(names(), names_before);
    }

    #[cfg(desktop)]
    #[test]
    fn a_vibe_the_desktop_does_not_have_is_created_there_when_it_is_used() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        // The phone had a Vibe of its own before it was paired.
        let vibe = crate::commands::vibes::create(&app(&dir, "phone"), "Warmup/Deep")
            .expect("vibe")
            .id;
        let (phone, host_id) = paired_phone(&dir, &desktop);
        let track = only_track(&phone).id;
        crate::commands::vibes::assign(&phone, &[track], vibe).expect("assign");

        let mut library = Library::open(phone.library_path()).expect("open");
        let host = client::paired_host(&library, &host_id).expect("host");
        let summary = sync_with_host(&mut library, &host).expect("sync");
        assert_eq!((summary.ops_pushed, summary.ops_skipped), (2, 0));
        let on_desktop = only_track(&desktop);
        let made = desktop
            .with_library(|library| {
                let path = VibePath::parse("Warmup/Deep").expect("path");
                Ok(library.vibe_by_path(&path)?.expect("created").id)
            })
            .expect("vibe");
        assert!(on_desktop.vibes.contains(&made));
        assert!(only_track(&phone).vibes.contains(&vibe));
    }

    #[cfg(desktop)]
    #[test]
    fn a_new_address_must_answer_as_the_paired_desktop() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        let (phone, host_id) = paired_phone(&dir, &desktop);
        let path = phone.library_path();
        let before =
            client::paired_host(&Library::open(path).expect("open"), &host_id).expect("host");

        client::set_address(path, &host_id, "127.0.0.1:1").expect_err("nothing there");
        let same =
            client::paired_host(&Library::open(path).expect("open"), &host_id).expect("host");
        assert_eq!(same, before);

        let address = format!("localhost:{}", port(&desktop));
        let moved = client::set_address(path, &host_id, &address).expect("move");
        assert_eq!(moved.base_url, format!("http://{address}"));
    }

    #[test]
    fn unpairing_deletes_only_that_desktops_downloads() {
        let dir = TempDir::new().expect("tempdir");
        let phone = app(&dir, "phone");
        let elsewhere = dir.path().join("elsewhere");
        let cache = phone.companion_cache_dir().to_path_buf();
        let kept = [elsewhere.join("song"), cache.join("other-mac").join("song")];
        for file in &kept {
            std::fs::create_dir_all(file.parent().expect("folder")).expect("folder");
            std::fs::write(file, b"audio").expect("write");
        }
        let absolute = elsewhere.to_string_lossy().into_owned();
        for host_id in ["..", ".", "", absolute.as_str()].map(HostId::new) {
            phone
                .with_library(|library| {
                    Ok(library.companion_client().upsert_companion_host(
                        &host_id,
                        "Mac",
                        "http://127.0.0.1:9",
                        &Secret::new("t"),
                    )?)
                })
                .expect("host");
            assert!(
                client::unpair(&phone, &host_id).expect("unpair"),
                "{host_id:?}"
            );
            assert!(phone.library_path().is_file(), "{host_id:?}");
            assert!(kept.iter().all(|file| file.is_file()), "{host_id:?}");
        }
        assert!(!client::unpair(&phone, &HostId::new("other-mac")).expect("not paired"));
        assert!(kept[1].is_file());

        phone
            .with_library(|library| {
                Ok(library.companion_client().upsert_companion_host(
                    &HostId::new("other-mac"),
                    "Mac",
                    "http://127.0.0.1:9",
                    &Secret::new("t"),
                )?)
            })
            .expect("host");
        assert!(client::unpair(&phone, &HostId::new("other-mac")).expect("unpair"));
        assert!(!cache.join("other-mac").exists());
    }

    #[cfg(desktop)]
    #[test]
    fn a_waveform_that_cannot_be_fetched_is_an_error_not_a_missing_one() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        let (phone, host_id) = paired_phone(&dir, &desktop);
        let id = only_track(&phone).id;
        let peaks = || crate::commands::quality::waveform_peaks(&phone, id);
        assert!(peaks().expect("the desktop has none").is_none());
        phone
            .with_library(|library| {
                Ok(library
                    .companion_client()
                    .update_companion_host_address(&host_id, "http://127.0.0.1:1")?)
            })
            .expect("address");
        assert_eq!(peaks().expect_err("unreachable").code, ErrorCode::Io);
    }

    #[cfg(desktop)]
    #[test]
    fn pinned_downloads_live_beside_the_library_and_report_failures() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        let (phone, host_id) = paired_phone(&dir, &desktop);
        assert_eq!(
            phone.companion_cache_dir(),
            dir.path().join("phone").join("companion-cache")
        );
        phone
            .with_library(|library| {
                Ok(library
                    .companion_client()
                    .pin_companion_vibe(&host_id, "peak")?)
            })
            .expect("pin");
        let download = || {
            client::download_pinned(phone.library_path(), phone.companion_cache_dir(), &host_id)
                .map(|(summary, _)| summary)
        };

        let done = download().expect("download");
        assert_eq!((done.downloaded, done.failed, done.error), (1, 0, None));

        std::fs::remove_dir_all(phone.companion_cache_dir()).expect("clear");
        std::fs::remove_file(dir.path().join("a.flac")).expect("delete source");
        let failed = download().expect("download");
        assert_eq!((failed.downloaded, failed.failed), (0, 1));
        assert!(failed.error.is_some());
    }

    fn map(bpm: f32) -> overtone_core::model::MusicMap {
        overtone_core::model::MusicMap {
            duration_sec: 180.0,
            bpm: Some(bpm),
            beats: vec![0.5, 1.0],
            bars: vec![0.5],
            sections: Vec::new(),
            segment_starts: Vec::new(),
            phrase_starts: Vec::new(),
            curve_start_sec: 0.0,
            curve_interval_sec: 0.05,
            instruments: Vec::new(),
            loudness: Vec::new(),
            integrated_lufs: None,
        }
    }

    fn save_map(state: &AppState, version: MapVersion<'_>, bpm: f32) {
        let track = only_track(state);
        state
            .with_library(|library| {
                music_map::save_with_version(
                    library,
                    track.id,
                    version,
                    Some((&map(bpm), "27A1")),
                    track.audio_hash.as_deref(),
                )
            })
            .expect("save map");
    }

    fn stored_map(state: &AppState) -> Option<(String, Option<f32>)> {
        let track = only_track(state);
        state
            .with_library(|library| {
                let stored = library.music_map(track.id)?;
                let map = music_map::load_any(library, track.id, track.audio_hash.as_deref())?;
                Ok(stored.zip(map).map(|(s, m)| (s.algorithm, m.bpm)))
            })
            .expect("map")
    }

    fn sync(phone: &AppState, host_id: &HostId) {
        let mut library = Library::open(phone.library_path()).expect("open");
        let host = client::paired_host(&library, host_id).expect("host");
        sync_with_host(&mut library, &host).expect("sync");
    }

    #[cfg(desktop)]
    #[test]
    fn the_phone_takes_the_desktops_track_map_over_its_own() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        let (phone, host_id) = paired_phone(&dir, &desktop);
        let track = only_track(&phone);

        // Nothing to fetch before the desktop maps the track.
        fetch_desktop_music_map(&phone, track.id);
        assert_eq!(stored_map(&phone), None);

        // The phone mapped it itself, then the Mac's Music Understanding did.
        save_map(&phone, music_map::LOCAL_MAP_VERSION, 87.0);
        save_map(&desktop, music_map::MAP_VERSION, 174.0);
        sync(&phone, &host_id);
        fetch_desktop_music_map(&phone, track.id);
        assert_eq!(
            stored_map(&phone),
            Some((music_map::ALGORITHM.to_owned(), Some(174.0)))
        );
        // The frontend learns the map changed, so it reloads one it shows.
        assert_eq!(phone.take_changed_music_maps(), vec![track.id]);
        assert!(phone.take_changed_music_maps().is_empty());
        // Opening the track or loading it in Quick Double reads it from here.
        let loaded = phone
            .with_library(|library| music_map::load(library, track.id, track.audio_hash.as_deref()))
            .expect("load");
        assert_eq!(loaded.and_then(|m| m.bpm), Some(174.0));

        // A weaker map from the desktop doesn't replace it.
        save_map(&desktop, music_map::LOCAL_MAP_VERSION, 87.0);
        sync(&phone, &host_id);
        fetch_desktop_music_map(&phone, track.id);
        assert_eq!(
            stored_map(&phone),
            Some((music_map::ALGORITHM.to_owned(), Some(174.0)))
        );
        assert!(phone.take_changed_music_maps().is_empty());
        let fetched = phone
            .with_library(|library| {
                Ok(library
                    .companion_client()
                    .companion_track_by_local_id(track.id)?)
            })
            .expect("track")
            .expect("companion");
        assert_eq!(fetched.music_map_fetched_at, fetched.remote_music_map_at);
    }

    #[cfg(desktop)]
    #[test]
    fn pinned_downloads_bring_the_desktops_track_maps() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        save_map(&desktop, music_map::MAP_VERSION, 174.0);
        let (phone, host_id) = paired_phone(&dir, &desktop);
        phone
            .with_library(|library| {
                Ok(library
                    .companion_client()
                    .pin_companion_vibe(&host_id, "peak")?)
            })
            .expect("pin");
        let (summary, maps) =
            client::download_pinned(phone.library_path(), phone.companion_cache_dir(), &host_id)
                .expect("download");
        assert_eq!(summary.maps_fetched, 1);
        assert_eq!(maps, vec![only_track(&phone).id]);
        assert_eq!(
            stored_map(&phone),
            Some((music_map::ALGORITHM.to_owned(), Some(174.0)))
        );
    }

    #[cfg(desktop)]
    #[test]
    fn the_spectrum_is_never_drawn_from_a_compact_copy() {
        let dir = TempDir::new().expect("tempdir");
        let desktop = desktop(&dir);
        let (phone, host_id) = paired_phone(&dir, &desktop);
        let mut track = only_track(&phone);
        let original = |track: &Track| {
            original_audio(phone.library_path(), phone.companion_cache_dir(), track)
        };
        assert_eq!(
            original(&track).expect_err("not analyzed").code,
            ErrorCode::Unavailable
        );

        track.quality = Some(overtone_core::model::QualityReport {
            verdict: overtone_core::model::QualityVerdict::Pass,
            cutoff_hz: None,
            confidence: None,
            reason: None,
            analyzer_version: 1,
            analyzed_at: 1,
            review: overtone_core::model::ReviewStatus::Unreviewed,
            reviewed_at: None,
            spectral_verdict: None,
            spectral_confidence: None,
            model: None,
            bit_depth_padded: false,
        });
        let path = original(&track).expect("original").expect("companion");
        assert_eq!(std::fs::read(path).expect("read"), b"audio");

        phone
            .with_library(|library| {
                Ok(library.companion_client().update_companion_host_prefs(
                    &host_id,
                    CompanionAudioQuality::Aac256,
                    4096,
                )?)
            })
            .expect("prefs");
        assert_eq!(
            original(&track).expect_err("compact").code,
            ErrorCode::Unavailable
        );
    }
}
