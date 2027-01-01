use std::collections::HashSet;
use std::path::Path;

use overtone_model::{
    AudioFormat, AudioProperties, Secret, TrackId, TrackTags, UnixMillis, VibePath,
};

use super::*;
use crate::ScannedTrack;

fn insert_dummy_track(lib: &mut Library, path: &str) -> TrackId {
    let scanned = ScannedTrack {
        path: path.to_string(),
        file_size: 1024,
        modified_at: 1000,
        audio_hash: Some("blake3-payload-v1:abc".to_string()),
        properties: AudioProperties {
            format: Some(AudioFormat::Flac),
            sample_rate_hz: Some(44_100),
            bit_depth: Some(16),
            channels: Some(2),
            bitrate_kbps: None,
            duration_ms: Some(180_000),
        },
        tags: TrackTags::default(),
        embedded: overtone_model::EmbeddedKeyBpm::default(),
    };
    lib.tracks_repo()
        .upsert_scanned(&scanned)
        .expect("upsert")
        .0
}

fn host_1() -> HostId {
    HostId::new("host-1")
}

#[test]
fn a_host_keeps_its_token_out_of_debug_and_json() {
    let lib = Library::open_in_memory().expect("open");
    let host = lib
        .companion_client()
        .upsert_companion_host(&host_1(), "Mac", "http://mac", &Secret::new("hunter2"))
        .expect("host");
    assert_eq!(host.token.expose(), "hunter2");
    let shown = format!("{host:?} {}", serde_json::to_string(&host).expect("json"));
    assert!(!shown.contains("hunter2"), "{shown}");
}

#[test]
fn host_device_outbox_and_eviction_roundtrip() {
    let mut lib = Library::open_in_memory().expect("open");

    let host = lib
        .companion_client()
        .upsert_companion_host(
            &host_1(),
            "MacBook Air",
            "http://192.168.1.10:4242",
            &Secret::new("tok"),
        )
        .expect("upsert host");
    assert_eq!(host.audio_quality, CompanionAudioQuality::Original);
    assert_eq!(host.cache_limit_mb, 4096);

    lib.companion_client()
        .update_companion_host_prefs(&host_1(), CompanionAudioQuality::Aac256, 2048)
        .expect("prefs");
    lib.companion_client()
        .update_companion_host_sync(&host_1(), 42)
        .expect("sync");
    let updated = lib
        .companion_client()
        .companion_host(&host_1())
        .expect("get")
        .expect("some");
    assert_eq!(updated.last_rev, 42);
    assert_eq!(updated.audio_quality, CompanionAudioQuality::Aac256);
    assert_eq!(updated.cache_limit_mb, 2048);

    let dev = lib
        .companion_server()
        .insert_companion_device(&DeviceId::new("dev-1"), "Galaxy S25", "sha256:deadbeef")
        .expect("insert dev");
    assert!(dev.revoked_at.is_none());
    assert!(
        lib.companion_server()
            .find_active_companion_device_by_token_hash("sha256:deadbeef")
            .expect("find")
            .is_some()
    );
    assert!(
        lib.companion_server()
            .revoke_companion_device(&DeviceId::new("dev-1"))
            .expect("revoke")
    );
    assert!(
        lib.companion_server()
            .find_active_companion_device_by_token_hash("sha256:deadbeef")
            .expect("find revoked")
            .is_none()
    );

    let t1 = insert_dummy_track(&mut lib, "companion://host-1/10");
    let t2 = insert_dummy_track(&mut lib, "companion://host-1/20");
    lib.companion_client()
        .upsert_companion_track(t1, &host_1(), RemoteTrackId(10), Some("hash-10"))
        .expect("map t1");
    lib.companion_client()
        .upsert_companion_track(t2, &host_1(), RemoteTrackId(20), Some("hash-20"))
        .expect("map t2");
    lib.companion_client()
        .update_companion_track_cache(
            t1,
            Some(Path::new("/cache/10.m4a")),
            Some(CompanionAudioQuality::Aac256),
            5_000,
        )
        .expect("cache t1");
    lib.companion_client()
        .update_companion_track_cache(
            t2,
            Some(Path::new("/cache/20.m4a")),
            Some(CompanionAudioQuality::Aac256),
            7_000,
        )
        .expect("cache t2");
    assert_eq!(
        lib.companion_client()
            .companion_cache_total_bytes(&host_1())
            .expect("sum"),
        12_000
    );

    let vibe = lib
        .vibes_repo()
        .create_vibe(&VibePath::parse("Peak Time").expect("path"))
        .expect("vibe");
    lib.vibes_repo()
        .assign_vibe(&[t1], vibe.id)
        .expect("assign");
    lib.companion_client()
        .pin_companion_vibe(&host_1(), &vibe.path.slug())
        .expect("pin");

    // t1 is pinned, so only t2 should appear as an eviction candidate.
    let candidates = lib
        .companion_client()
        .companion_cache_eviction_candidates(&host_1())
        .expect("candidates");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].track_id, t2);

    // Outbox + applied ops dedup.
    lib.companion_client()
        .enqueue_companion_op(
            &OpId::new("op-1"),
            &host_1(),
            CompanionOpKind::SetReview,
            Some(RemoteTrackId(10)),
            "{}",
        )
        .expect("enqueue");
    lib.companion_client()
        .enqueue_companion_op(
            &OpId::new("op-2"),
            &host_1(),
            CompanionOpKind::VibeCreate,
            None,
            "{}",
        )
        .expect("enqueue global");
    assert_eq!(
        lib.companion_client()
            .companion_outbox_count(&host_1())
            .expect("count"),
        2
    );
    assert_eq!(
        lib.companion_client()
            .companion_pending_track_ids(&host_1())
            .expect("pending"),
        HashSet::from([RemoteTrackId(10)])
    );
    let ops = lib
        .companion_client()
        .list_companion_outbox(&host_1())
        .expect("list");
    assert_eq!(ops[0].op_id, OpId::new("op-1"));
    assert_eq!(
        lib.companion_client()
            .delete_companion_outbox_ops(&[OpId::new("op-1"), OpId::new("op-2")])
            .expect("delete"),
        2
    );
    assert!(
        !lib.companion_server()
            .has_applied_companion_op(&OpId::new("op-1"))
            .expect("not applied")
    );
    lib.companion_server()
        .record_applied_companion_op(&OpId::new("op-1"), &DeviceId::new("dev-1"))
        .expect("record");
    assert!(
        lib.companion_server()
            .has_applied_companion_op(&OpId::new("op-1"))
            .expect("applied")
    );
}

/// Runs `write` and asserts the catalog revision went up.
fn assert_bumps(lib: &mut Library, what: &str, write: impl FnOnce(&mut Library)) {
    let before = lib.companion_server().companion_server_rev().expect("rev");
    write(lib);
    assert!(
        lib.companion_server().companion_server_rev().expect("rev") > before,
        "{what} must raise the catalog revision"
    );
}

#[test]
fn every_kind_of_catalog_change_raises_the_revision() {
    let mut lib = Library::open_in_memory().expect("open");
    let mut track = TrackId(0);
    assert_bumps(&mut lib, "a scanned track", |lib| {
        track = insert_dummy_track(lib, "/m/a.flac");
    });
    assert_bumps(&mut lib, "a missing file", |lib| {
        lib.set_missing(&[track], Some(5)).expect("missing");
    });
    assert_bumps(&mut lib, "an analyzed key", |lib| {
        let analyzer = crate::Analyzer {
            algorithm: "test",
            version: 1,
        };
        let row = crate::Analyzed {
            track_id: track,
            value: Some("Am".to_string()),
            audio_hash: None,
        };
        lib.save_analyzed_keys(analyzer, &[row]).expect("key");
    });
    assert_bumps(&mut lib, "a waveform", |lib| {
        lib.save_waveform(track, 1, &[1, 2, 3]).expect("waveform");
    });
    assert_bumps(&mut lib, "a track map", |lib| {
        let map = crate::StoredMusicMap {
            algorithm: "apple-music-understanding".into(),
            version: 1,
            os_build: String::new(),
            audio_hash: None,
            data: b"{}".to_vec(),
            summary: None,
            analyzed_at: 0,
        };
        lib.save_music_map(track, &map).expect("map");
    });
    assert_bumps(&mut lib, "an accepted suggestion", |lib| {
        let suggestion = overtone_model::NewSuggestion {
            field: overtone_model::MetadataField::Year,
            value: "2015".to_string(),
            provider: overtone_model::Provider::Discogs,
            provider_ref: None,
            confidence: None,
        };
        lib.add_suggestions(track, &[suggestion]).expect("add");
        let id = lib.suggestions(Some(track), None).expect("list")[0].id;
        lib.accept_suggestion(id, true).expect("accept");
    });
    assert_bumps(&mut lib, "a Vibe", |lib| {
        let vibe = lib
            .create_vibe(&"Dubs".parse().expect("path"))
            .expect("vibe");
        lib.assign_vibe(&[track], vibe.id).expect("assign");
    });
    assert_bumps(&mut lib, "a forgotten track", |lib| {
        lib.forget_track(track).expect("forget");
    });

    let before = lib.companion_server().companion_server_rev().expect("rev");
    lib.set_setting("theme", &"dark").expect("setting");
    assert_eq!(
        lib.companion_server().companion_server_rev().expect("rev"),
        before
    );
}

#[test]
fn pending_work_leaves_out_tracks_whose_files_are_on_the_desktop() {
    let mut lib = Library::open_in_memory().expect("open");
    lib.companion_client()
        .upsert_companion_host(&HostId::new("h"), "Mac", "http://mac", &Secret::new("tok"))
        .expect("host");
    let local = insert_dummy_track(&mut lib, "/m/a.flac");
    let remote = insert_dummy_track(&mut lib, "companion://h/1/b.flac");
    lib.companion_client()
        .upsert_companion_track(remote, &HostId::new("h"), RemoteTrackId(1), None)
        .expect("map");
    let analyzer = crate::Analyzer {
        algorithm: "test",
        version: 1,
    };
    let map = crate::MapVersion {
        algorithm: "test",
        version: 1,
    };
    for pending in [
        lib.tracks_needing_analysis(1),
        lib.tracks_needing_key_analysis(analyzer),
        lib.tracks_needing_integrity_check(),
        lib.tracks_needing_import_check(1),
        lib.tracks_needing_music_map(map),
        lib.tracks_needing_lookup(overtone_model::Provider::Discogs),
    ] {
        assert_eq!(pending.expect("query"), [local]);
    }
}

#[test]
fn pins_follow_renames_and_deletes() {
    let lib = Library::open_in_memory().expect("open");
    lib.companion_client()
        .upsert_companion_host(&HostId::new("h"), "Mac", "http://mac", &Secret::new("tok"))
        .expect("host");
    let dubs = lib.create_vibe(&"Dubs".parse().expect("path")).expect("a");
    lib.create_vibe(&"Dubs/Deep".parse().expect("path"))
        .expect("b");
    lib.companion_client()
        .pin_companion_vibe(&HostId::new("h"), "dubs")
        .expect("pin");
    lib.companion_client()
        .pin_companion_vibe(&HostId::new("h"), "dubs/deep")
        .expect("pin");

    lib.rename_vibe(dubs.id, &"Rollers".parse().expect("path"))
        .expect("rename");
    let pins = |lib: &Library| -> Vec<String> {
        lib.companion_client()
            .list_pinned_companion_vibes(&HostId::new("h"))
            .expect("pins")
            .into_iter()
            .map(|p| p.vibe_slug)
            .collect()
    };
    assert_eq!(pins(&lib), ["rollers", "rollers/deep"]);

    lib.delete_vibe(dubs.id).expect("delete");
    assert!(pins(&lib).is_empty());
}

const NOW: UnixMillis = 1_000_000;

#[test]
fn a_pairing_code_works_once() {
    let lib = Library::open_in_memory().expect("open");
    assert!(
        !lib.companion_server()
            .redeem_companion_pairing("123456", NOW, 5)
            .expect("none")
    );
    lib.companion_server()
        .start_companion_pairing("123456", NOW + 1000)
        .expect("start");
    assert!(
        lib.companion_server()
            .redeem_companion_pairing(" 123456 ", NOW, 5)
            .expect("ok")
    );
    assert!(
        !lib.companion_server()
            .redeem_companion_pairing("123456", NOW, 5)
            .expect("used")
    );
}

#[test]
fn five_wrong_guesses_withdraw_the_code() {
    let lib = Library::open_in_memory().expect("open");
    lib.companion_server()
        .start_companion_pairing("123456", NOW + 1000)
        .expect("start");
    for _ in 0..4 {
        assert!(
            !lib.companion_server()
                .redeem_companion_pairing("000000", NOW, 5)
                .expect("wrong")
        );
    }
    assert!(
        lib.companion_server()
            .redeem_companion_pairing("123456", NOW, 5)
            .expect("4 wrong, then right")
    );

    lib.companion_server()
        .start_companion_pairing("123456", NOW + 1000)
        .expect("start");
    for _ in 0..5 {
        assert!(
            !lib.companion_server()
                .redeem_companion_pairing("000000", NOW, 5)
                .expect("wrong")
        );
    }
    assert!(
        !lib.companion_server()
            .redeem_companion_pairing("123456", NOW, 5)
            .expect("locked out"),
        "the right code no longer works after five wrong guesses"
    );
}

#[test]
fn an_expired_code_fails_and_a_new_session_starts_fresh() {
    let lib = Library::open_in_memory().expect("open");
    lib.companion_server()
        .start_companion_pairing("123456", NOW)
        .expect("start");
    assert!(
        !lib.companion_server()
            .redeem_companion_pairing("123456", NOW + 1, 5)
            .expect("expired")
    );
    assert!(
        !lib.companion_server()
            .redeem_companion_pairing("123456", NOW, 5)
            .expect("removed")
    );

    lib.companion_server()
        .start_companion_pairing("111111", NOW + 1000)
        .expect("start");
    for _ in 0..3 {
        lib.companion_server()
            .redeem_companion_pairing("000000", NOW, 5)
            .expect("wrong");
    }
    // Starting again replaces the code and resets the count.
    lib.companion_server()
        .start_companion_pairing("222222", NOW + 1000)
        .expect("restart");
    assert!(
        !lib.companion_server()
            .redeem_companion_pairing("111111", NOW, 5)
            .expect("old code")
    );
    assert!(
        lib.companion_server()
            .redeem_companion_pairing("222222", NOW, 5)
            .expect("new code")
    );
}

#[test]
fn two_connections_share_one_pairing_session_and_one_guess_count() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let path = dir.path().join("library.sqlite");
    let cli = Library::open(&path).expect("cli");
    let server = Library::open(&path).expect("server");
    cli.companion_server()
        .start_companion_pairing("123456", NOW + 1000)
        .expect("start");

    // Guesses made through either connection count against the same five.
    for attempt in 0..5 {
        let lib = if attempt % 2 == 0 { &server } else { &cli };
        assert!(
            !lib.companion_server()
                .redeem_companion_pairing("000000", NOW, 5)
                .expect("wrong")
        );
    }
    assert!(
        !server
            .companion_server()
            .redeem_companion_pairing("123456", NOW, 5)
            .expect("locked")
    );

    cli.companion_server()
        .start_companion_pairing("654321", NOW + 1000)
        .expect("start");
    assert!(
        server
            .companion_server()
            .redeem_companion_pairing("654321", NOW, 5)
            .expect("seen by the server")
    );
    assert!(
        !cli.companion_server()
            .redeem_companion_pairing("654321", NOW, 5)
            .expect("single use")
    );
}

/// A version that knows more edits may have queued one before a downgrade.
/// The others still list, and the text of the unknown one is kept.
#[test]
fn an_edit_of_an_unknown_kind_is_listed_and_kept() {
    let lib = Library::open_in_memory().expect("open");
    let client = lib.companion_client();
    client
        .upsert_companion_host(&host_1(), "Desktop", "http://mac:4242", &Secret::new("t"))
        .expect("host");
    for op in ["op-1", "op-2"] {
        client
            .enqueue_companion_op(
                &OpId::new(op),
                &host_1(),
                CompanionOpKind::SetReview,
                None,
                "{}",
            )
            .expect("enqueue");
    }
    lib.conn
        .execute(
            "UPDATE companion_outbox SET kind = 'set_rating' WHERE op_id = 'op-1'",
            [],
        )
        .expect("newer version");

    let queued = client.list_companion_outbox(&host_1()).expect("outbox");
    let kinds: Vec<_> = queued.iter().map(|entry| entry.kind.clone()).collect();
    assert_eq!(
        kinds,
        [
            MaybeKnown::Unknown("set_rating".into()),
            CompanionOpKind::SetReview.into()
        ]
    );

    for entry in &queued {
        client
            .record_rejected_companion_op(&host_1(), entry, "no")
            .expect("reject");
    }
    let rejected = client.list_rejected_companion_ops().expect("rejected");
    let kinds: Vec<_> = rejected.iter().map(|op| op.kind.as_str()).collect();
    assert_eq!(kinds, ["set_review", "set_rating"]);
    let json = serde_json::to_value(&rejected[1]).expect("json");
    assert_eq!(json["kind"], "set_rating");
}
