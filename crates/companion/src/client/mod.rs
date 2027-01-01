//! `ureq`-based HTTP client for the mobile companion, plus high-level sync,
//! audio cache download, and LRU eviction helpers.

mod cache;
mod http;
mod sync;

pub use cache::{ensure_track_cached, evict_cache_if_needed, pinned_tracks_to_download};
pub use http::CompanionClient;
pub use sync::{SyncSummary, push_outbox, sync_with_host};

#[cfg(all(test, feature = "server"))]
mod integration_tests {
    use std::net::{Ipv4Addr, SocketAddr};

    use overtone_library::{Library, ScannedTrack};
    use overtone_model::{
        AudioFormat, AudioProperties, HostId, MetadataField, OpId, ReviewStatus, TrackTags,
        VibePath,
    };

    use super::*;
    use crate::CompanionError;
    use crate::protocol::CompanionOp;
    use crate::server::{CompanionServerConfig, start_server};

    #[tokio::test]
    async fn end_to_end_pair_sync_download_and_two_way_mutations() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let desktop_db_path = tmp.path().join("desktop.sqlite");
        let mobile_db_path = tmp.path().join("mobile.sqlite");
        let audio_file = tmp.path().join("dub-plate.flac");
        std::fs::write(&audio_file, b"FAKE_FLAC_PAYLOAD_BYTES_1234567890").expect("write audio");

        // 1. Seed desktop library with one track + one vibe.
        let desktop_track_id = {
            let desktop_lib = Library::open(&desktop_db_path).expect("open desktop");
            let (tid, _) = desktop_lib
                .upsert_scanned(&ScannedTrack {
                    path: audio_file.to_string_lossy().into_owned(),
                    file_size: 34,
                    modified_at: 1000,
                    audio_hash: Some("blake3-payload-v1:1234".to_string()),
                    properties: AudioProperties {
                        format: Some(AudioFormat::Flac),
                        sample_rate_hz: Some(44_100),
                        bit_depth: Some(16),
                        channels: Some(2),
                        bitrate_kbps: None,
                        duration_ms: Some(180_000),
                    },
                    tags: TrackTags {
                        title: Some("Dub Plate".to_string()),
                        artist: Some("Overtone".to_string()),
                        ..TrackTags::default()
                    },
                    embedded: overtone_model::EmbeddedKeyBpm::default(),
                })
                .expect("upsert");
            let vibe = desktop_lib
                .create_vibe(&VibePath::parse("Warmup").expect("vibe"))
                .expect("create vibe");
            desktop_lib.assign_vibe(&[tid], vibe.id).expect("assign");
            desktop_lib
                .save_quality_report(
                    tid,
                    &overtone_model::QualityReport {
                        verdict: overtone_model::QualityVerdict::Warning,
                        cutoff_hz: Some(16_000.0),
                        confidence: Some(0.85),
                        reason: Some("test".to_string()),
                        analyzer_version: 1,
                        analyzed_at: 1000,
                        review: ReviewStatus::Unreviewed,
                        reviewed_at: None,
                        spectral_verdict: None,
                        spectral_confidence: None,
                        model: None,
                        bit_depth_padded: false,
                    },
                )
                .expect("save quality");
            tid
        };

        // 2. Start desktop companion server on an ephemeral localhost port.
        let handle = start_server(CompanionServerConfig {
            library_path: desktop_db_path.clone(),
            host_id: HostId::new("mac-host-1"),
            host_name: "Jackson's MacBook Air".to_string(),
            transcode_cache_dir: tmp.path().join("transcode-cache"),
            transcode_cache_limit_bytes: crate::transcode::DEFAULT_CACHE_LIMIT_BYTES,
            bind_addr: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            max_concurrent_transcodes: 2,
            epoch_marker: None,
        })
        .await
        .expect("start server");

        let base_url = format!("http://127.0.0.1:{}", handle.port());
        let pairing = handle.create_pairing().expect("pairing");

        // 3. Pair mobile client using the 6-digit code.
        let pair_resp = tokio::task::spawn_blocking({
            let base_url = base_url.clone();
            let code = pairing.code.clone();
            move || CompanionClient::pair(&base_url, &code, "Galaxy S25")
        })
        .await
        .expect("join")
        .expect("pair");
        assert_eq!(pair_resp.host_id, HostId::new("mac-host-1"));

        // Reusing the single-use code must fail.
        let reuse = tokio::task::spawn_blocking({
            let base_url = base_url.clone();
            let code = pairing.code.clone();
            move || CompanionClient::pair(&base_url, &code, "Second Phone")
        })
        .await
        .expect("join");
        assert!(matches!(reuse, Err(CompanionError::InvalidPairingCode)));

        // 4. Sync catalog onto mobile + download audio into mobile cache.
        let cache_dir = tmp.path().join("mobile-cache");
        let (mobile_track_id, cached_path) = tokio::task::spawn_blocking({
            let mobile_db_path = mobile_db_path.clone();
            let base_url = base_url.clone();
            let token = pair_resp.token.clone();
            let cache_dir = cache_dir.clone();
            move || {
                let mut mobile_lib = Library::open(&mobile_db_path).expect("open mobile");
                let host = mobile_lib
                    .companion_client()
                    .upsert_companion_host(
                        &HostId::new("mac-host-1"),
                        "Jackson's MacBook Air",
                        &base_url,
                        &token,
                    )
                    .expect("save host");

                let summary = sync_with_host(&mut mobile_lib, &host).expect("sync");
                assert_eq!(summary.import.tracks_imported, 1);
                assert_eq!(summary.import.vibes_synced, 1);

                let tracks = mobile_lib.tracks().expect("tracks");
                assert_eq!(tracks.len(), 1);
                assert_eq!(tracks[0].tags.title.as_deref(), Some("Dub Plate"));
                assert_eq!(tracks[0].vibes.len(), 1);

                let local_tid = tracks[0].id;
                let cached =
                    ensure_track_cached(&mobile_lib, &host, local_tid, &cache_dir).expect("cache");
                (local_tid, cached)
            }
        })
        .await
        .expect("join");

        assert_eq!(
            std::fs::read(&cached_path).expect("read cached"),
            b"FAKE_FLAC_PAYLOAD_BYTES_1234567890"
        );

        // 5. Queue mobile mutations (new Vibe + assign + review + metadata override) and sync back.
        tokio::task::spawn_blocking({
            let mobile_db_path = mobile_db_path.clone();
            move || {
                let mut mobile_lib = Library::open(&mobile_db_path).expect("open mobile");
                let host = mobile_lib
                    .companion_client()
                    .companion_host(&HostId::new("mac-host-1"))
                    .expect("get host")
                    .expect("host");
                let ct = mobile_lib
                    .companion_client()
                    .companion_track_by_local_id(mobile_track_id)
                    .expect("ct")
                    .expect("some");

                let ops = [
                    CompanionOp::VibeCreate {
                        path: "Peak Time".to_string(),
                    },
                    CompanionOp::VibeAssign {
                        remote_track_id: ct.remote_track_id,
                        vibe_slug: "peak-time".to_string(),
                        vibe_id: None,
                    },
                    CompanionOp::SetReview {
                        remote_track_id: ct.remote_track_id,
                        review: ReviewStatus::VerifiedOk,
                    },
                    CompanionOp::SetFieldOverride {
                        remote_track_id: ct.remote_track_id,
                        field: MetadataField::Label,
                        value: Some("Overtone Records".to_string()),
                    },
                ];
                for (i, op) in ops.iter().enumerate() {
                    mobile_lib
                        .companion_client()
                        .enqueue_companion_op(
                            &OpId::new(format!("op-{i}")),
                            &host.host_id,
                            op.kind(),
                            op.remote_track_id(),
                            &serde_json::to_string(op).expect("json"),
                        )
                        .expect("enqueue");
                }

                let summary = sync_with_host(&mut mobile_lib, &host).expect("sync back");
                assert_eq!(summary.ops_pushed, 4);
                assert_eq!(summary.ops_skipped, 0);
                assert_eq!(
                    mobile_lib
                        .companion_client()
                        .companion_outbox_count(&host.host_id)
                        .expect("outbox"),
                    0
                );
            }
        })
        .await
        .expect("join");

        // 6. Verify all mobile edits landed in the desktop SQLite library!
        let desktop_lib = Library::open(&desktop_db_path).expect("open desktop");
        let desktop_track = desktop_lib.track(desktop_track_id).expect("track");
        assert_eq!(desktop_track.vibes.len(), 2);
        assert_eq!(
            desktop_track.quality.expect("quality").review,
            ReviewStatus::VerifiedOk
        );
        let label = desktop_lib
            .field_value(desktop_track_id, MetadataField::Label)
            .expect("label");
        assert_eq!(label.value.as_deref(), Some("Overtone Records"));

        handle.shutdown();
    }
}
