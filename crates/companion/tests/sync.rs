//! Sync between a desktop library served over localhost and a phone library,
//! covering what each side may have changed since the last sync.
#![cfg(feature = "server")]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use overtone_companion::server::{CompanionServerHandle, start_server};
use overtone_companion::token::MAX_PAIRING_ATTEMPTS;
use overtone_companion::{
    CompanionClient, CompanionError, CompanionOp, CompanionServerConfig, PairRequest, SyncSummary,
    ensure_track_cached, pinned_tracks_to_download, sync_with_host,
};
use overtone_library::{CompanionAudioQuality, CompanionHost, Library, ScannedTrack};
use overtone_model::{
    AudioFormat, AudioProperties, DeckSide, DoubleStretchMode, DoubleTransitionConfig,
    EmbeddedKeyBpm, EnergyLevel, HostId, KeyBpmSource, MetadataField, MixPoint, OpId,
    QualityReport, QualityVerdict, RemoteTrackId, ReviewStatus, SaveTarget, Secret, SetSheet,
    TrackId, TrackTags, TransitionSettings, Vibe, VibePath, now_millis,
};

static HOST: LazyLock<HostId> = LazyLock::new(|| HostId::new("mac"));
const MEGABYTE: usize = 1024 * 1024;

struct Pair {
    dir: tempfile::TempDir,
    server: CompanionServerHandle,
    desktop: Library,
    phone: Library,
    runtime: tokio::runtime::Runtime,
}

impl Pair {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let desktop = Library::open(&dir.path().join("desktop.sqlite")).expect("desktop");
        let phone = Library::open(&dir.path().join("phone.sqlite")).expect("phone");
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let server = runtime
            .block_on(start_server(CompanionServerConfig {
                library_path: dir.path().join("desktop.sqlite"),
                host_id: HOST.clone(),
                host_name: "Mac".to_string(),
                transcode_cache_dir: dir.path().join("transcodes"),
                transcode_cache_limit_bytes: 1 << 30,
                bind_addr: "127.0.0.1:0".parse().expect("address"),
                max_concurrent_transcodes: 2,
                epoch_marker: None,
            }))
            .expect("server");
        let url = format!("http://127.0.0.1:{}", server.port());
        let code = server.create_pairing().expect("pairing").code;
        let token = CompanionClient::pair(&url, &code, "Phone")
            .expect("pair")
            .token;
        phone
            .companion_client()
            .upsert_companion_host(&HOST, "Mac", &url, &token)
            .expect("host");
        Self {
            dir,
            server,
            desktop,
            phone,
            runtime,
        }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.server.port())
    }

    fn cache_dir(&self) -> PathBuf {
        self.dir.path().join("cache")
    }

    /// Writes a file and adds it to the desktop library.
    fn add_file(&mut self, name: &str, content: &[u8], hash: Option<&str>) -> TrackId {
        let path = self.dir.path().join(name);
        std::fs::write(&path, content).expect("write");
        self.desktop
            .upsert_scanned(&scanned(&path, content.len(), hash))
            .expect("scan")
            .0
    }

    fn host(&self) -> CompanionHost {
        self.phone
            .companion_client()
            .companion_host(&HOST)
            .expect("query")
            .expect("host")
    }

    fn try_sync(&mut self) -> Result<SyncSummary, CompanionError> {
        let host = self.host();
        sync_with_host(&mut self.phone, &host)
    }

    fn sync(&mut self) -> SyncSummary {
        self.try_sync().expect("sync")
    }

    /// The planned sets the phone keeps from the desktop.
    fn sheets(&self) -> Vec<SetSheet> {
        let mut hosts = self
            .phone
            .companion_client()
            .companion_set_sheets()
            .expect("read");
        assert_eq!(hosts.len(), 1);
        hosts.remove(0).sheets
    }

    fn phone_id(&self, desktop: TrackId) -> TrackId {
        self.phone
            .companion_client()
            .companion_track_by_remote_id(&HOST, RemoteTrackId(desktop.0))
            .expect("query")
            .expect("mapped")
            .track_id
    }

    fn download(&self, phone_track: TrackId) -> PathBuf {
        ensure_track_cached(&self.phone, &self.host(), phone_track, &self.cache_dir())
            .expect("download")
    }

    fn queue(&self, op: &CompanionOp) {
        let id = OpId::new(format!("op-{}", uuid::Uuid::new_v4()));
        let payload = serde_json::to_string(op).expect("json");
        self.phone
            .companion_client()
            .enqueue_companion_op(&id, &HOST, op.kind(), op.remote_track_id(), &payload)
            .expect("queue");
    }

    fn queue_at(&self, op: &CompanionOp, created_at: i64) {
        let id = OpId::new(format!("op-{}", uuid::Uuid::new_v4()));
        let payload = serde_json::to_string(op).expect("json");
        self.phone
            .companion_client()
            .enqueue_companion_op_at(
                &id,
                &HOST,
                op.kind(),
                op.remote_track_id(),
                &payload,
                created_at,
            )
            .expect("queue");
    }

    fn pending(&self) -> u64 {
        self.phone
            .companion_client()
            .companion_outbox_count(&HOST)
            .expect("count")
    }

    fn limit_cache_to_mb(&self, limit: u64) {
        self.phone
            .companion_client()
            .update_companion_host_prefs(&HOST, CompanionAudioQuality::Original, limit)
            .expect("prefs");
    }
}

/// When the file was changed, as a scan stores it, or now if a test made up
/// its path.
fn modified_millis(path: &Path) -> i64 {
    let Ok(modified) = std::fs::metadata(path).and_then(|meta| meta.modified()) else {
        return now_millis();
    };
    let since_epoch = modified
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970");
    i64::try_from(since_epoch.as_millis()).expect("millis")
}

fn scanned(path: &Path, size: usize, hash: Option<&str>) -> ScannedTrack {
    ScannedTrack {
        path: path.to_string_lossy().into_owned(),
        file_size: size as u64,
        modified_at: modified_millis(path),
        audio_hash: hash.map(str::to_string),
        properties: AudioProperties {
            format: Some(AudioFormat::Flac),
            sample_rate_hz: Some(44_100),
            bit_depth: Some(16),
            channels: Some(2),
            bitrate_kbps: None,
            duration_ms: Some(180_000),
        },
        tags: TrackTags::default(),
        embedded: EmbeddedKeyBpm::default(),
    }
}

fn path(input: &str) -> VibePath {
    input.parse().expect("vibe path")
}

fn names(library: &Library) -> Vec<String> {
    let vibes: Vec<Vibe> = library.vibes().expect("vibes");
    vibes.iter().map(|v| v.path.to_string()).collect()
}

fn pins(library: &Library) -> Vec<String> {
    library
        .companion_client()
        .list_pinned_companion_vibes(&HOST)
        .expect("pins")
        .into_iter()
        .map(|p| p.vibe_slug)
        .collect()
}

#[test]
fn guessing_pairing_codes_withdraws_the_code() {
    let pair = Pair::new();
    let code = pair.server.create_pairing().expect("pairing").code;
    for _ in 0..MAX_PAIRING_ATTEMPTS {
        let guess = CompanionClient::pair(&pair.url(), "not-it", "Stranger");
        assert!(matches!(guess, Err(CompanionError::InvalidPairingCode)));
    }
    let late = CompanionClient::pair(&pair.url(), &code, "Stranger");
    assert!(matches!(late, Err(CompanionError::InvalidPairingCode)));
}

fn pair_request(code: &str, host_id: &HostId) -> PairRequest {
    PairRequest {
        code: code.to_string(),
        device_name: "Phone".to_string(),
        host_id: Some(host_id.clone()),
        previous_token: None,
    }
}

#[test]
fn pairing_moves_on_from_an_address_that_does_not_answer() {
    let pair = Pair::new();
    let code = pair.server.create_pairing().expect("pairing").code;
    // Port 9 refuses the connection, like a LAN address away from home.
    let urls = ["http://127.0.0.1:9".to_string(), pair.url()];
    let (url, response) =
        CompanionClient::pair_at_any(&urls, &pair_request(&code, &HOST)).expect("pair");
    assert_eq!(url, pair.url());
    assert_eq!(response.host_id, *HOST);

    let wrong = CompanionClient::pair_at_any(&urls, &pair_request("not-it", &HOST));
    assert!(matches!(wrong, Err(CompanionError::InvalidPairingCode)));
}

#[test]
fn another_desktop_refuses_without_using_up_its_code() {
    let pair = Pair::new();
    let code = pair.server.create_pairing().expect("pairing").code;
    let urls = [pair.url()];
    let refused =
        CompanionClient::pair_at_any(&urls, &pair_request(&code, &HostId::new("another-mac")));
    assert!(matches!(refused, Err(CompanionError::OtherDesktop(_))));
    // The desktop refuses too, for a client that doesn't ask first.
    let refused =
        CompanionClient::pair_with(&urls[0], &pair_request(&code, &HostId::new("another-mac")));
    assert!(matches!(
        refused,
        Err(CompanionError::HttpStatus { status: 409, .. })
    ));
    CompanionClient::pair_at_any(&urls, &pair_request(&code, &HOST)).expect("code still works");
}

/// A web server that answers every request with a 404, like a router at the
/// Mac's home address on another network. Returns everything it is sent.
fn stranger() -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    let (sender, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            while let Ok(count @ 1..) = stream.read(&mut buffer) {
                request.extend_from_slice(&buffer[..count]);
                if request.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            if sender
                .send(String::from_utf8_lossy(&request).into_owned())
                .is_err()
            {
                return;
            }
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    (url, received)
}

#[test]
fn a_stranger_at_the_first_address_gets_no_secrets_and_does_not_hide_the_answer() {
    let pair = Pair::new();
    let code = pair.server.create_pairing().expect("pairing").code;
    let (url, received) = stranger();
    let urls = [url, pair.url()];
    let mut request = pair_request("not-it", &HOST);
    request.previous_token = Some(Secret::new("earlier-token"));

    let wrong = CompanionClient::pair_at_any(&urls, &request);
    assert!(
        matches!(wrong, Err(CompanionError::InvalidPairingCode)),
        "the Mac's answer, not the stranger's 404: {wrong:?}"
    );
    request.code = code;
    CompanionClient::pair_at_any(&urls, &request).expect("pair at the second address");

    let seen = [
        received
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("first stranger request"),
        received
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("second stranger request"),
    ];
    assert!(
        received.try_recv().is_err(),
        "expected exactly 2 stranger requests"
    );
    for request in seen {
        assert!(request.starts_with("GET /v1/identity "), "{request}");
        assert!(!request.contains("earlier-token"), "{request}");
    }
}

#[test]
fn a_wrong_code_costs_one_guess_however_many_addresses_there_are() {
    let pair = Pair::new();
    let code = pair.server.create_pairing().expect("pairing").code;
    let urls = [pair.url(), pair.url()];
    for _ in 1..MAX_PAIRING_ATTEMPTS {
        let wrong = CompanionClient::pair_at_any(&urls, &pair_request("not-it", &HOST));
        assert!(matches!(wrong, Err(CompanionError::InvalidPairingCode)));
    }
    CompanionClient::pair_at_any(&urls, &pair_request(&code, &HOST)).expect("one guess is left");
}

#[test]
fn pairing_again_replaces_the_phone_on_the_desktop() {
    let pair = Pair::new();
    let previous = pair
        .phone
        .companion_client()
        .companion_host(&HOST)
        .expect("host")
        .expect("paired");
    let code = pair.server.create_pairing().expect("pairing").code;
    let mut request = pair_request(&code, &HOST);
    request.device_name = "Renamed".to_string();
    request.previous_token = Some(previous.token);
    CompanionClient::pair_at_any(&[pair.url()], &request).expect("pair");
    let active: Vec<String> = pair
        .desktop
        .companion_server()
        .list_companion_devices()
        .expect("devices")
        .into_iter()
        .filter(|device| device.revoked_at.is_none())
        .map(|device| device.name)
        .collect();
    assert_eq!(active, ["Phone"], "under the name it had before");
}

#[test]
fn tracks_scanned_after_a_sync_reach_the_phone() {
    let mut pair = Pair::new();
    pair.add_file("a.flac", b"a", Some("a"));
    pair.sync();
    assert!(pair.sync().import.unchanged, "nothing changed in between");
    pair.add_file("b.flac", b"b", Some("b"));
    assert_eq!(pair.sync().import.tracks_imported, 2);
}

#[test]
fn a_catalog_over_ten_megabytes_syncs() {
    let mut pair = Pair::new();
    let long_comment = "x".repeat(20_000);
    let tracks: Vec<ScannedTrack> = (0..600)
        .map(|i| {
            let mut track = scanned(Path::new(&format!("/m/{i}.flac")), 1, None);
            track.tags.comment = Some(long_comment.clone());
            track
        })
        .collect();
    pair.desktop.upsert_scanned_batch(&tracks).expect("scan");
    assert_eq!(pair.sync().import.tracks_imported, 600);
}

#[test]
fn key_bpm_and_missing_files_show_on_the_phone() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"a", Some("a"));
    pair.desktop
        .replace_dj_key_bpm(
            KeyBpmSource::Rekordbox,
            &[overtone_library::DjKeyBpm {
                track_id: track,
                bpm: Some(174.0),
                key: Some("Am".to_string()),
            }],
        )
        .expect("import");
    pair.desktop
        .set_missing(&[track], Some(5))
        .expect("missing");
    pair.sync();

    let on_phone = pair.phone.track(pair.phone_id(track)).expect("track");
    let on_desktop = pair.desktop.track(track).expect("track");
    assert_eq!(on_phone.key_bpm, on_desktop.key_bpm);
    assert_eq!(on_phone.missing_since, Some(5));
}

#[test]
fn a_missing_track_stays_playable_when_its_audio_is_on_the_phone() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"a", Some("a"));
    pair.sync();
    let local = pair.phone_id(track);
    pair.download(local);
    pair.desktop
        .set_missing(&[track], Some(5))
        .expect("missing");
    pair.sync();
    assert_eq!(pair.phone.track(local).expect("track").missing_since, None);
}

#[test]
fn a_replaced_file_is_downloaded_again_but_a_retagged_one_is_not() {
    for hashes in [(Some("before"), Some("after")), (None, None)] {
        let mut pair = Pair::new();
        let track = pair.add_file("a.flac", b"before", hashes.0);
        pair.sync();
        let local = pair.phone_id(track);
        pair.download(local);

        std::thread::sleep(std::time::Duration::from_millis(5));
        pair.add_file("a.flac", b"after!!", hashes.1);
        pair.sync();
        let audio = std::fs::read(pair.download(local)).expect("read");
        assert_eq!(audio, b"after!!");
    }

    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"audio", Some("same"));
    pair.sync();
    let local = pair.phone_id(track);
    let cached = pair.download(local);
    pair.add_file("a.flac", b"audio and tags", Some("same"));
    pair.sync();
    assert!(cached.is_file(), "a tag edit keeps the cached audio");
}

/// As a rescan by a newer metadata reader does: the same file, read better.
#[test]
fn a_track_the_desktop_reads_again_is_updated_without_downloading_it_again() {
    for hash in [Some("same"), None] {
        let mut pair = Pair::new();
        let file = pair.dir.path().join("a.opus");
        std::fs::write(&file, b"audio").expect("write");
        let mut read = scanned(&file, 5, hash);
        read.properties.format = Some(AudioFormat::Other);
        let (track, _) = pair.desktop.upsert_scanned(&read).expect("scan");
        pair.sync();
        let local = pair.phone_id(track);
        let cached = pair.download(local);

        read.properties.format = Some(AudioFormat::Opus);
        read.tags.title = Some("Read at last".to_owned());
        pair.desktop
            .upsert_scanned_batch_with(&[read], true)
            .expect("rescan");
        pair.sync();
        let phone = pair.phone.track(local).expect("track");
        assert_eq!(phone.tags.title.as_deref(), Some("Read at last"));
        assert_eq!(phone.properties.format, Some(AudioFormat::Opus));
        assert!(cached.is_file(), "the audio is the same: {hash:?}");
        assert_eq!(pair.download(local), cached);
    }
}

#[test]
fn downloads_that_were_cut_off_long_ago_are_deleted() {
    let mut pair = Pair::new();
    let first = pair.add_file("a.flac", b"a", Some("a"));
    let second = pair.add_file("b.flac", b"b", Some("b"));
    pair.sync();
    let cached = pair.download(pair.phone_id(first));
    let folder = cached.parent().expect("folder");
    let old = folder.join("7-original.part-0123");
    let fresh = folder.join("8-original.part-4567");
    for path in [&old, &fresh, &cached] {
        std::fs::write(path, b"half").expect("write");
    }
    for path in [&old, &cached] {
        std::fs::File::options()
            .write(true)
            .open(path)
            .expect("open")
            .set_modified(std::time::SystemTime::now() - std::time::Duration::from_hours(25))
            .expect("age");
    }
    pair.download(pair.phone_id(second));
    assert!(!old.exists());
    assert!(fresh.exists(), "it may still be downloading");
    assert!(cached.exists());
}

/// Answers one request per item of `bodies`, running `before` first.
fn answers(
    bodies: Vec<&'static [u8]>,
    before: impl Fn(usize) + Send + 'static,
) -> (String, std::thread::JoinHandle<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    let served = std::thread::spawn(move || {
        for (index, body) in bodies.into_iter().enumerate() {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).expect("read");
                request.push(byte[0]);
            }
            // Closing with an unread body would reset the connection.
            let length = String::from_utf8_lossy(&request)
                .lines()
                .filter_map(|line| line.split_once(": "))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .map_or(0, |(_, value)| value.parse().expect("length"));
            stream
                .read_exact(&mut vec![0; length])
                .expect("request body");
            before(index);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .expect("head");
            stream.write_all(body).expect("body");
        }
    });
    (url, served)
}

#[test]
fn audio_replaced_while_it_downloads_is_downloaded_again() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"old", Some("old"));
    pair.sync();
    let local = pair.phone_id(track);
    let database = pair.dir.path().join("phone.sqlite");
    // What a sync that runs during the first download writes.
    let (url, served) = answers(vec![b"old", b"new"], move |index| {
        if index == 0 {
            Library::open(&database)
                .expect("phone")
                .companion_client()
                .upsert_companion_track(local, &HOST, RemoteTrackId(track.0), Some("new"))
                .expect("sync");
        }
    });
    let mut host = pair.host();
    host.base_url = url;
    let path = ensure_track_cached(&pair.phone, &host, local, &pair.cache_dir()).expect("download");
    assert_eq!(std::fs::read(path).expect("read"), b"new");
    served.join().expect("served");
}

#[test]
fn a_host_id_that_is_not_a_plain_name_is_refused() {
    for host_id in ["", ".", "..", "../x", "a/b", "/tmp/x", "a/"] {
        let body = serde_json::json!({
            "host_id": host_id, "host_name": "Mac", "token": "t", "device_id": "d"
        })
        .to_string();
        let (url, served) = answers(vec![body.leak().as_bytes()], |_| ());
        let answer = CompanionClient::pair(&url, "123456", "Phone");
        assert!(
            matches!(answer, Err(CompanionError::BadHostId)),
            "{host_id:?}: {answer:?}"
        );
        served.join().expect("served");
    }
}

#[test]
fn a_renamed_desktop_file_keeps_its_phone_track() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.wav", b"a", Some("a"));
    pair.sync();
    let local = pair.phone_id(track);

    // As a conversion does: the same track, at a new path.
    let database = rusqlite::Connection::open(pair.dir.path().join("desktop.sqlite")).expect("db");
    database
        .execute(
            "UPDATE tracks SET path = '/m/a.flac' WHERE id = ?1",
            [track.0],
        )
        .expect("move");
    pair.sync();
    assert_eq!(pair.phone_id(track), local);
    let tracks = pair.phone.tracks().expect("tracks");
    assert_eq!(tracks.len(), 1);
    assert!(tracks[0].path.ends_with("/a.flac"));
}

#[test]
fn a_recomputed_waveform_replaces_the_phones_copy() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"a", Some("a"));
    pair.desktop.save_waveform(track, 1, &[1]).expect("save");
    pair.sync();
    let local = pair.phone_id(track);
    pair.phone.save_waveform(local, 1, &[1]).expect("fetched");

    pair.desktop.create_vibe(&path("Other")).expect("vibe");
    pair.sync();
    assert!(
        pair.phone.waveform(local).expect("query").is_some(),
        "an unrelated change keeps it"
    );

    std::thread::sleep(std::time::Duration::from_millis(5));
    pair.desktop.save_waveform(track, 2, &[2]).expect("save");
    pair.sync();
    assert!(pair.phone.waveform(local).expect("query").is_none());
}

#[test]
fn a_new_download_survives_pins_that_fill_the_cache() {
    let mut pair = Pair::new();
    let pinned = pair.add_file("pinned.flac", &vec![0; 2 * MEGABYTE], Some("a"));
    let other = pair.add_file("other.flac", &vec![1; MEGABYTE], Some("b"));
    let third = pair.add_file("third.flac", &vec![2; MEGABYTE], Some("c"));
    let vibe = pair.desktop.create_vibe(&path("Peak")).expect("vibe");
    pair.desktop
        .assign_vibe(&[pinned], vibe.id)
        .expect("assign");
    pair.sync();
    pair.phone
        .companion_client()
        .pin_companion_vibe(&HOST, "peak")
        .expect("pin");
    pair.limit_cache_to_mb(1);

    let pinned = pair.download(pair.phone_id(pinned));
    let other = pair.download(pair.phone_id(other));
    assert!(other.is_file(), "the track about to play stays");
    let third = pair.download(pair.phone_id(third));
    assert!(third.is_file());
    assert!(!other.is_file(), "older unpinned tracks still make room");
    assert!(pinned.is_file());
}

#[test]
fn pinned_audio_deleted_from_disk_is_downloaded_again() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"a", Some("a"));
    let vibe = pair.desktop.create_vibe(&path("Peak")).expect("vibe");
    pair.desktop.assign_vibe(&[track], vibe.id).expect("assign");
    pair.sync();
    pair.phone
        .companion_client()
        .pin_companion_vibe(&HOST, "peak")
        .expect("pin");
    let local = pair.phone_id(track);
    let to_download =
        |pair: &Pair| pinned_tracks_to_download(&pair.phone, &pair.host()).expect("pending");

    assert_eq!(to_download(&pair), [local]);
    let cached = pair.download(local);
    assert_eq!(to_download(&pair), []);
    std::fs::remove_file(cached).expect("delete");
    assert_eq!(to_download(&pair), [local]);
}

#[test]
fn desktop_vibe_renames_and_deletes_reach_the_phone() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"a", Some("a"));
    let dubs = pair.desktop.create_vibe(&path("Dubs")).expect("vibe");
    let deep = pair.desktop.create_vibe(&path("Dubs/Deep")).expect("vibe");
    let gone = pair.desktop.create_vibe(&path("Gone")).expect("vibe");
    let used = pair.desktop.create_vibe(&path("Used here")).expect("vibe");
    pair.desktop.assign_vibe(&[track], deep.id).expect("assign");
    pair.sync();
    pair.phone
        .companion_client()
        .pin_companion_vibe(&HOST, "dubs/deep")
        .expect("pin");
    pair.phone
        .companion_client()
        .pin_companion_vibe(&HOST, "gone")
        .expect("pin");
    // A track in a folder on the phone uses one of the desktop's Vibes.
    let (local_file, _) = pair
        .phone
        .upsert_scanned(&scanned(Path::new("/sdcard/x.flac"), 1, None))
        .expect("scan");
    let used_on_phone = pair
        .phone
        .vibe_by_path(&path("Used here"))
        .expect("query")
        .expect("vibe");
    pair.phone
        .assign_vibe(&[local_file], used_on_phone.id)
        .expect("assign");

    pair.desktop
        .rename_vibe(dubs.id, &path("Rollers"))
        .expect("rename");
    pair.desktop.delete_vibe(gone.id).expect("delete");
    pair.desktop.delete_vibe(used.id).expect("delete");
    pair.sync();

    assert_eq!(names(&pair.phone), ["Rollers", "Rollers/Deep", "Used here"]);
    assert_eq!(pins(&pair.phone), ["rollers/deep"]);
    let on_phone = pair.phone.track(pair.phone_id(track)).expect("track");
    let deep = pair
        .phone
        .vibe_by_path(&path("Rollers/Deep"))
        .expect("query")
        .expect("vibe");
    assert_eq!(on_phone.vibes, [deep.id]);
}

#[test]
fn vibes_that_trade_or_reuse_names_end_up_like_the_desktop() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"a", Some("a"));
    let a = pair.desktop.create_vibe(&path("A")).expect("vibe");
    let b = pair.desktop.create_vibe(&path("B")).expect("vibe");
    pair.desktop.assign_vibe(&[track], a.id).expect("assign");
    pair.sync();
    pair.phone
        .companion_client()
        .pin_companion_vibe(&HOST, "a")
        .expect("pin");

    // B goes and A takes its name.
    pair.desktop.delete_vibe(b.id).expect("delete");
    pair.desktop.rename_vibe(a.id, &path("B")).expect("rename");
    pair.sync();
    assert_eq!(names(&pair.phone), ["B"]);
    assert_eq!(pins(&pair.phone), ["b"]);

    // B and C trade names.
    let c = pair.desktop.create_vibe(&path("C")).expect("vibe");
    pair.sync();
    for (id, name) in [(a.id, "Z"), (c.id, "B"), (a.id, "C")] {
        pair.desktop.rename_vibe(id, &path(name)).expect("rename");
    }
    pair.sync();
    assert_eq!(names(&pair.phone), ["B", "C"]);
    let on_phone = pair.phone.track(pair.phone_id(track)).expect("track");
    let c_on_phone = pair
        .phone
        .vibe_by_path(&path("C"))
        .expect("query")
        .expect("vibe");
    assert_eq!(on_phone.vibes, [c_on_phone.id]);
}

#[test]
fn a_locked_desktop_library_keeps_phone_edits_queued() {
    let mut pair = Pair::new();
    let database = rusqlite::Connection::open(pair.dir.path().join("desktop.sqlite")).expect("db");
    pair.queue(&CompanionOp::VibeCreate {
        path: "From phone".to_string(),
    });
    database.execute_batch("BEGIN IMMEDIATE").expect("lock");
    let blocked = pair.try_sync();
    database.execute_batch("ROLLBACK").expect("unlock");
    assert!(
        matches!(blocked, Err(CompanionError::HttpStatus { status: 503, .. })),
        "{blocked:?}"
    );
    assert_eq!(pair.pending(), 1);

    assert_eq!(pair.sync().ops_pushed, 1);
    assert_eq!(pair.pending(), 0);
    assert_eq!(names(&pair.desktop), ["From phone"]);
}

#[test]
fn the_newer_edit_wins() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"a", Some("a"));
    let report = QualityReport {
        verdict: QualityVerdict::Warning,
        cutoff_hz: None,
        confidence: None,
        reason: None,
        analyzer_version: 1,
        analyzed_at: 1,
        review: ReviewStatus::Unreviewed,
        reviewed_at: None,
        spectral_verdict: None,
        spectral_confidence: None,
        model: None,
        bit_depth_padded: false,
    };
    pair.desktop
        .save_quality_report(track, &report)
        .expect("report");
    pair.sync();
    let local = pair.phone_id(track);
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis(),
    )
    .expect("fits");
    let edit_on_phone_at = |pair: &Pair, value: &str, at: i64| {
        pair.phone
            .set_user_field_at(local, MetadataField::Label, Some(value), at)
            .expect("edit");
        pair.queue_at(
            &CompanionOp::SetFieldOverride {
                remote_track_id: RemoteTrackId(track.0),
                field: MetadataField::Label,
                value: Some(value.to_string()),
            },
            at,
        );
    };
    let label = |library: &Library, id: TrackId| {
        library
            .field_value(id, MetadataField::Label)
            .expect("field")
            .value
    };

    // The phone edits first (60 s ago), then the desktop (30 s ago). The phone
    // syncs last.
    edit_on_phone_at(&pair, "older", now - 60_000);
    pair.queue_at(
        &CompanionOp::SetReview {
            remote_track_id: RemoteTrackId(track.0),
            review: ReviewStatus::ReplaceWanted,
        },
        now - 60_000,
    );
    pair.desktop
        .set_user_field_at(track, MetadataField::Label, Some("newer"), now - 30_000)
        .expect("edit");
    pair.desktop
        .set_review_at(track, ReviewStatus::VerifiedOk, now - 30_000)
        .expect("review");
    let summary = pair.sync();
    assert_eq!((summary.ops_pushed, summary.ops_skipped), (0, 2));
    assert_eq!(label(&pair.desktop, track).as_deref(), Some("newer"));
    assert_eq!(label(&pair.phone, local).as_deref(), Some("newer"));
    let review = pair.desktop.track(track).expect("track").quality;
    assert_eq!(review.expect("report").review, ReviewStatus::VerifiedOk);

    // The phone edits last (now, 30 s after the desktop's edit).
    pair.phone
        .set_user_field(local, MetadataField::Label, Some("newest"))
        .expect("edit");
    pair.queue(&CompanionOp::SetFieldOverride {
        remote_track_id: RemoteTrackId(track.0),
        field: MetadataField::Label,
        value: Some("newest".to_string()),
    });
    assert_eq!(pair.sync().ops_pushed, 1);
    assert_eq!(label(&pair.desktop, track).as_deref(), Some("newest"));
}

#[test]
fn a_rejected_edit_is_undone_on_the_phone() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"a", Some("a"));
    pair.sync();
    let local = pair.phone_id(track);
    let vibe = pair.phone.create_vibe(&path("Nowhere")).expect("vibe");
    pair.phone.assign_vibe(&[local], vibe.id).expect("assign");
    pair.queue(&CompanionOp::VibeAssign {
        remote_track_id: RemoteTrackId(track.0),
        vibe_slug: "nowhere".to_string(),
        vibe_id: None,
    });
    // The desktop has no such Vibe and nothing else changed there.
    let summary = pair.sync();
    assert_eq!(summary.ops_skipped, 1);
    assert_eq!(pair.phone.track(local).expect("track").vibes, []);
}

#[test]
fn pairing_again_keeps_preferences_pins_and_queued_edits() {
    let mut pair = Pair::new();
    pair.sync();
    pair.limit_cache_to_mb(8192);
    pair.phone.create_vibe(&path("Peak")).expect("vibe");
    pair.phone
        .companion_client()
        .pin_companion_vibe(&HOST, "peak")
        .expect("pin");
    pair.queue(&CompanionOp::VibeCreate {
        path: "Peak".to_string(),
    });
    let host = pair
        .phone
        .companion_client()
        .upsert_companion_host(
            &HOST,
            "Mac",
            "http://10.0.0.2:4242",
            &Secret::new("new-token"),
        )
        .expect("pair again");
    assert_eq!(host.cache_limit_mb, 8192);
    assert_eq!(host.last_rev, 0, "the next sync asks for everything");
    assert_eq!(pins(&pair.phone), ["peak"]);
    assert_eq!(pair.pending(), 1);
}

/// Writes one second of 24-bit stereo silence.
fn write_wav(path: &Path, sample_rate: u32) {
    let data_len = sample_rate * 6;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + data_len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(sample_rate.to_le_bytes());
    wav.extend((sample_rate * 6).to_le_bytes());
    wav.extend(6u16.to_le_bytes());
    wav.extend(24u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(data_len.to_le_bytes());
    wav.resize(44 + data_len as usize, 0);
    std::fs::write(path, wav).expect("write wav");
}

#[test]
fn hi_res_files_transcode_to_compact_aac() {
    if overtone_ffmpeg::Ffmpeg::locate().is_err() {
        eprintln!("skipped: ffmpeg isn't installed");
        return;
    }
    let mut pair = Pair::new();
    let file = pair.dir.path().join("hires.wav");
    write_wav(&file, 96_000);
    let size = std::fs::read(&file).expect("read").len();
    let mut track = scanned(&file, size, Some("hires"));
    track.properties.format = Some(AudioFormat::Wav);
    track.properties.sample_rate_hz = Some(96_000);
    let (track, _) = pair.desktop.upsert_scanned(&track).expect("scan");
    pair.sync();
    pair.phone
        .companion_client()
        .update_companion_host_prefs(&HOST, CompanionAudioQuality::Aac256, 4096)
        .expect("prefs");
    let audio = std::fs::read(pair.download(pair.phone_id(track))).expect("read");
    assert_eq!(&audio[4..8], b"ftyp", "an MP4 file");
}

#[test]
fn hi_res_files_transcode_to_compact_opus() {
    let Ok(ffmpeg) = overtone_ffmpeg::Ffmpeg::locate() else {
        eprintln!("skipped: ffmpeg isn't installed");
        return;
    };
    if !ffmpeg.has_encoder("libopus").unwrap_or(false) {
        eprintln!("skipped: ffmpeg has no libopus encoder");
        return;
    }
    let mut pair = Pair::new();
    let file = pair.dir.path().join("hires.wav");
    write_wav(&file, 96_000);
    let size = std::fs::read(&file).expect("read").len();
    let mut track = scanned(&file, size, Some("hires-opus"));
    track.properties.format = Some(AudioFormat::Wav);
    track.properties.sample_rate_hz = Some(96_000);
    let (track, _) = pair.desktop.upsert_scanned(&track).expect("scan");
    pair.sync();
    pair.phone
        .companion_client()
        .update_companion_host_prefs(&HOST, CompanionAudioQuality::Opus160, 4096)
        .expect("prefs");
    let cached_path = pair.download(pair.phone_id(track));
    assert_eq!(
        cached_path.extension().and_then(|e| e.to_str()),
        Some("opus")
    );
    let audio = std::fs::read(&cached_path).expect("read");
    assert_eq!(&audio[..4], b"OggS", "an Ogg container");
    assert!(
        audio.windows(8).any(|w| w == b"OpusHead"),
        "contains an OpusHead header"
    );
}

/// A tool rewriting a file in place leaves half of it on disk for a moment.
#[test]
fn a_half_written_file_is_not_transcoded_in_place_of_the_whole_one() {
    if overtone_ffmpeg::Ffmpeg::locate().is_err() {
        eprintln!("skipped: ffmpeg isn't installed");
        return;
    }
    let mut pair = Pair::new();
    let file = pair.dir.path().join("a.wav");
    write_wav(&file, 48_000);
    let whole = std::fs::read(&file).expect("read");
    let mut track = scanned(&file, whole.len(), Some("a"));
    track.properties.format = Some(AudioFormat::Wav);
    let (track, _) = pair.desktop.upsert_scanned(&track).expect("scan");
    pair.sync();
    pair.phone
        .companion_client()
        .update_companion_host_prefs(&HOST, CompanionAudioQuality::Aac256, 4096)
        .expect("prefs");
    let local = pair.phone_id(track);
    let get =
        |pair: &Pair| ensure_track_cached(&pair.phone, &pair.host(), local, &pair.cache_dir());
    let modified = std::fs::metadata(&file)
        .and_then(|meta| meta.modified())
        .expect("mtime");

    std::fs::write(&file, &whole[..whole.len() / 10]).expect("truncate");
    let refused = get(&pair);
    assert!(
        matches!(refused, Err(CompanionError::HttpStatus { status: 503, .. })),
        "{refused:?}"
    );

    std::fs::write(&file, &whole).expect("restore");
    std::fs::File::options()
        .write(true)
        .open(&file)
        .and_then(|file| file.set_modified(modified))
        .expect("mtime");
    let audio = std::fs::read(get(&pair).expect("download")).expect("read");
    assert_eq!(&audio[4..8], b"ftyp", "an MP4 file");
}

/// Files changed since the scan, long enough ago to be whole, still play.
#[test]
fn a_file_changed_since_the_scan_is_not_kept_under_the_scanned_hash() {
    if overtone_ffmpeg::Ffmpeg::locate().is_err() {
        eprintln!("skipped: ffmpeg isn't installed");
        return;
    }
    let mut pair = Pair::new();
    let file = pair.dir.path().join("a.wav");
    write_wav(&file, 48_000);
    let mut track = scanned(&file, 1, Some("scanned"));
    track.properties.format = Some(AudioFormat::Wav);
    let (track, _) = pair.desktop.upsert_scanned(&track).expect("scan");
    std::fs::File::options()
        .write(true)
        .open(&file)
        .and_then(|file| {
            file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_hours(1))
        })
        .expect("mtime");
    pair.sync();
    pair.phone
        .companion_client()
        .update_companion_host_prefs(&HOST, CompanionAudioQuality::Aac256, 4096)
        .expect("prefs");
    pair.download(pair.phone_id(track));
    let kept: Vec<String> = std::fs::read_dir(pair.dir.path().join("transcodes"))
        .expect("cache")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(!kept[0].starts_with("scanned"), "{kept:?}");
}

/// One plain HTTP request, so the test sees the headers `ureq` hides: the
/// response's `Content-Encoding` and its raw body.
fn raw_get(port: u16, path: &str, token: &Secret, gzip: bool) -> (String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    let encoding = if gzip {
        "Accept-Encoding: gzip\r\n"
    } else {
        ""
    };
    write!(
        stream,
        "GET {path} HTTP/1.0\r\nAuthorization: Bearer {}\r\n{encoding}\r\n",
        token.expose()
    )
    .expect("send");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).expect("read");
    let split = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("headers end");
    let headers = String::from_utf8_lossy(&response[..split]).to_lowercase();
    (headers, response[split + 4..].to_vec())
}

#[test]
fn the_catalog_is_built_once_per_revision_and_compressed_on_request() {
    let mut pair = Pair::new();
    for name in ["a.flac", "b.flac", "c.flac"] {
        pair.add_file(name, name.as_bytes(), Some(name));
    }
    let token = pair.host().token;
    let port = pair.server.port();
    let get = |gzip: bool| raw_get(port, "/v1/catalog?since_rev=0", &token, gzip);

    let (headers, plain) = get(false);
    assert!(headers.starts_with("http/1.0 200") || headers.starts_with("http/1.1 200"));
    assert!(!headers.contains("content-encoding"), "{headers}");
    let (_, again) = get(false);
    assert_eq!(plain, again);
    assert_eq!(pair.server.catalog_builds(), 1, "same revision, same build");

    let (headers, compressed) = get(true);
    assert!(headers.contains("content-encoding: gzip"), "{headers}");
    assert!(compressed.len() < plain.len());
    let mut unzipped = Vec::new();
    flate2::read::GzDecoder::new(compressed.as_slice())
        .read_to_end(&mut unzipped)
        .expect("gunzip");
    assert_eq!(unzipped, plain, "compression changes nothing but size");
    assert_eq!(pair.server.catalog_builds(), 1);

    // A change raises the revision. Many phones asking at once share one build.
    pair.desktop.create_vibe(&path("Dubs")).expect("vibe");
    let readers: Vec<_> = (0..8)
        .map(|_| {
            let token = token.clone();
            std::thread::spawn(move || {
                raw_get(port, "/v1/catalog?since_rev=0", &token, true)
                    .1
                    .len()
            })
        })
        .collect();
    let sizes: Vec<usize> = readers
        .into_iter()
        .map(|t| t.join().expect("thread"))
        .collect();
    assert!(sizes.windows(2).all(|w| w[0] == w[1]));
    assert_eq!(pair.server.catalog_builds(), 2, "one more build, not eight");
    assert!(
        pair.sync().import.vibes_synced >= 1,
        "the phone reads the compressed catalog"
    );
}

#[test]
fn an_app_that_does_not_know_opus_still_reads_the_catalog() {
    let mut pair = Pair::new();
    let file = pair.dir.path().join("a.opus");
    let mut track = scanned(&file, 1, Some("opus"));
    track.properties.format = Some(AudioFormat::Opus);
    pair.desktop.upsert_scanned(&track).expect("scan");
    let token = pair.host().token;
    let port = pair.server.port();
    let body = |query: &str, gzip: bool| {
        let (headers, body) = raw_get(
            port,
            &format!("/v1/catalog?since_rev=0{query}"),
            &token,
            gzip,
        );
        assert!(headers.contains(" 200 "), "{headers}");
        if !gzip {
            return String::from_utf8(body).expect("json");
        }
        let mut json = String::new();
        flate2::read::GzDecoder::new(body.as_slice())
            .read_to_string(&mut json)
            .expect("gunzip");
        json
    };
    for gzip in [false, true] {
        let old = body("", gzip);
        assert!(old.contains(r#""format":"other""#), "{old}");
        assert!(!old.contains(r#""format":"opus""#), "{old}");
        let new = body("&formats=opus,vorbis", gzip);
        assert!(new.contains(r#""format":"opus""#), "{new}");
    }
    assert_eq!(pair.server.catalog_builds(), 1, "one build serves both");

    pair.sync();
    let synced = pair.phone.tracks().expect("tracks");
    assert_eq!(synced[0].properties.format, Some(AudioFormat::Opus));
}

#[test]
fn a_desktop_from_before_opus_sends_aac_instead() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"audio", Some("a"));
    pair.sync();
    // Answers as such a desktop does: 400 to a quality it can't name.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    let desktop = std::thread::spawn(move || {
        let mut asked = Vec::new();
        for answer in ["400 Bad Request", "200 OK"] {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).expect("read");
                request.push(byte[0]);
            }
            let request = String::from_utf8_lossy(&request).into_owned();
            asked.push(request.lines().next().unwrap_or_default().to_owned());
            write!(
                stream,
                "HTTP/1.1 {answer}\r\nContent-Length: 3\r\nConnection: close\r\n\r\naac"
            )
            .expect("answer");
        }
        asked
    });
    pair.phone
        .companion_client()
        .update_companion_host_prefs(&HOST, CompanionAudioQuality::Opus160, 4096)
        .expect("prefs");
    let mut host = pair.host();
    host.base_url = url;
    let phone_track = pair.phone_id(track);
    let get = || ensure_track_cached(&pair.phone, &host, phone_track, &pair.cache_dir());
    let path = get().expect("download");
    assert_eq!(path.extension().and_then(|e| e.to_str()), Some("m4a"));
    assert_eq!(std::fs::read(&path).expect("read"), b"aac");
    let asked = desktop.join().expect("desktop");
    assert!(asked[0].contains("quality=opus160"), "{asked:?}");
    assert!(asked[1].contains("quality=aac256"), "{asked:?}");
    // Kept: nothing listens there now, so another download would fail.
    assert_eq!(get().expect("cached"), path);
}

#[test]
fn a_new_catalog_epoch_makes_the_phone_take_a_full_catalog() {
    let mut pair = Pair::new();
    pair.add_file("a.flac", b"a", Some("a"));
    assert!(!pair.sync().import.unchanged);
    assert!(pair.sync().import.unchanged, "nothing changed");

    // The desktop's database was restored from a backup: revision numbers may
    // repeat, so equal numbers mean nothing.
    pair.desktop
        .companion_server()
        .rotate_companion_catalog_epoch()
        .expect("rotate");
    let summary = pair.sync();
    assert!(!summary.import.unchanged, "took everything again");
    assert!(
        pair.sync().import.unchanged,
        "and is settled on the new epoch"
    );
}

#[test]
fn a_turned_down_edit_is_kept_with_the_reason() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"a", Some("a"));
    pair.sync();
    let local = pair.phone_id(track);
    let vibe = pair.phone.create_vibe(&path("Nowhere")).expect("vibe");
    pair.phone.assign_vibe(&[local], vibe.id).expect("assign");
    pair.queue(&CompanionOp::VibeAssign {
        remote_track_id: RemoteTrackId(track.0),
        vibe_slug: "nowhere".to_string(),
        vibe_id: None,
    });
    assert_eq!(pair.sync().ops_skipped, 1);

    let kept = pair
        .phone
        .companion_client()
        .list_rejected_companion_ops()
        .expect("list");
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].kind.as_str(), "vibe_assign");
    assert!(kept[0].reason.contains("nowhere"), "{}", kept[0].reason);
    assert!(kept[0].payload.contains("\"nowhere\""));
    assert_eq!(pair.pending(), 0, "it is out of the queue");
}

#[test]
fn a_catalog_import_does_not_undo_an_edit_that_is_still_queued() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"a", Some("a"));
    let report = QualityReport {
        verdict: QualityVerdict::Warning,
        cutoff_hz: None,
        confidence: None,
        reason: None,
        analyzer_version: 1,
        analyzed_at: 1,
        review: ReviewStatus::Unreviewed,
        reviewed_at: None,
        spectral_verdict: None,
        spectral_confidence: None,
        model: None,
        bit_depth_padded: false,
    };
    pair.desktop
        .save_quality_report(track, &report)
        .expect("report");
    pair.desktop.create_vibe(&path("Dubs")).expect("vibe");
    pair.sync();
    let local = pair.phone_id(track);
    let dubs = pair.phone.vibes().expect("vibes")[0].id;

    // The user edits on the phone between the push and the import of a sync.
    pair.phone.assign_vibe(&[local], dubs).expect("assign");
    pair.queue(&CompanionOp::VibeAssign {
        remote_track_id: RemoteTrackId(track.0),
        vibe_slug: "dubs".to_string(),
        vibe_id: None,
    });
    pair.phone
        .set_user_field(local, MetadataField::Label, Some("Mine"))
        .expect("label");
    pair.queue(&CompanionOp::SetFieldOverride {
        remote_track_id: RemoteTrackId(track.0),
        field: MetadataField::Label,
        value: Some("Mine".to_string()),
    });
    pair.phone
        .set_review(local, ReviewStatus::VerifiedOk)
        .expect("review");
    pair.queue(&CompanionOp::SetReview {
        remote_track_id: RemoteTrackId(track.0),
        review: ReviewStatus::VerifiedOk,
    });

    // The host's catalog, which does not have those edits yet.
    pair.desktop
        .create_vibe(&path("Rollers"))
        .expect("bump the revision");
    let catalog = overtone_companion::export_catalog(&pair.desktop, &HOST, 0).expect("catalog");
    overtone_companion::import_catalog(&mut pair.phone, &HOST, &catalog).expect("import");
    let on_phone = pair.phone.track(local).expect("track");
    assert_eq!(on_phone.vibes, [dubs], "the assignment is still there");
    assert_eq!(
        on_phone.quality.expect("report").review,
        ReviewStatus::VerifiedOk
    );
    assert_eq!(
        pair.phone
            .field_value(local, MetadataField::Label)
            .expect("field")
            .value
            .as_deref(),
        Some("Mine")
    );

    // The next sync sends them, and both sides agree.
    assert_eq!(pair.sync().ops_pushed, 3);
    assert_eq!(pair.desktop.track(track).expect("track").vibes.len(), 1);
    assert_eq!(
        pair.desktop
            .track(track)
            .expect("track")
            .quality
            .expect("report")
            .review,
        ReviewStatus::VerifiedOk
    );
    assert_eq!(pair.phone.track(local).expect("track").vibes, [dubs]);
}

#[test]
fn an_edit_made_while_a_catalog_is_being_imported_is_not_undone() {
    let mut pair = Pair::new();
    let first = pair.add_file("a.flac", b"a", Some("a"));
    let second = pair.add_file("b.flac", b"b", Some("b"));
    pair.sync();
    let local = pair.phone_id(second);

    // Stands in for the user, who edits the second track while the import is
    // at the first.
    let payload = serde_json::to_string(&CompanionOp::SetFieldOverride {
        remote_track_id: RemoteTrackId(second.0),
        field: MetadataField::Label,
        value: Some("Mine".to_string()),
    })
    .expect("json");
    let user = rusqlite::Connection::open(pair.dir.path().join("phone.sqlite")).expect("open");
    user.execute_batch(&format!(
        "CREATE TRIGGER user_edits AFTER UPDATE ON companion_tracks
         WHEN NEW.remote_track_id = {first}
             AND NOT EXISTS (SELECT 1 FROM track_field_overrides WHERE track_id = {local})
         BEGIN
             INSERT INTO track_field_overrides (track_id, field, value, source, set_at)
             VALUES ({local}, 'label', 'Mine', 'user', 1);
             INSERT INTO companion_outbox (op_id, host_id, kind, remote_track_id, payload, created_at)
             VALUES ('mid-import', '{host}', 'set_field_override', {second}, '{payload}', 1);
         END;",
        host = *HOST,
        first = first.0,
        second = second.0,
        local = local.0,
    ))
    .expect("trigger");

    let catalog = overtone_companion::export_catalog(&pair.desktop, &HOST, 0).expect("catalog");
    overtone_companion::import_catalog(&mut pair.phone, &HOST, &catalog).expect("import");
    assert_eq!(pair.pending(), 1, "the edit was made");
    let label = pair
        .phone
        .field_value(local, MetadataField::Label)
        .expect("label");
    assert_eq!(label.value.as_deref(), Some("Mine"));
}

/// Queues, as the user would while a sync's import runs, an edit for `track`
/// that changes nothing on the host: clearing a label override the host does
/// not have only writes a removal time, which doesn't move the revision. The
/// edit is queued when the import reaches `during`'s row, once.
fn queue_a_no_op_edit_during_the_next_import(pair: &Pair, track: TrackId, during: TrackId) {
    let payload = serde_json::to_string(&CompanionOp::ClearFieldOverride {
        remote_track_id: RemoteTrackId(track.0),
        field: MetadataField::Label,
    })
    .expect("json");
    let user = rusqlite::Connection::open(pair.dir.path().join("phone.sqlite")).expect("open");
    user.execute_batch(&format!(
        "CREATE TRIGGER user_edits AFTER UPDATE ON companion_tracks
         WHEN NEW.remote_track_id = {during}
         BEGIN
             INSERT INTO companion_outbox (op_id, host_id, kind, remote_track_id, payload, created_at)
             VALUES ('mid-import', '{host}', 'clear_field_override', {track}, '{payload}', 1);
         END;",
        host = *HOST,
        during = during.0,
        track = track.0,
    ))
    .expect("trigger");
}

#[test]
fn an_edit_that_changes_nothing_on_the_host_does_not_hide_its_other_changes() {
    let mut pair = Pair::new();
    let first = pair.add_file("a.flac", b"a", Some("a"));
    let second = pair.add_file("b.flac", b"b", Some("b"));
    pair.sync();
    let local = pair.phone_id(second);

    // Another device puts the second track in a Vibe. The user edits that
    // track on the phone while the import of the next sync is at the first.
    let dubs = pair.desktop.create_vibe(&path("Dubs")).expect("vibe").id;
    pair.desktop.assign_vibe(&[second], dubs).expect("assign");
    queue_a_no_op_edit_during_the_next_import(&pair, second, first);
    pair.sync();
    assert_eq!(pair.pending(), 1, "the edit was made during the import");
    assert_eq!(
        pair.phone.track(local).expect("track").vibes,
        [],
        "the track is left as the user has it until its edit is sent"
    );
    rusqlite::Connection::open(pair.dir.path().join("phone.sqlite"))
        .expect("open")
        .execute_batch("DROP TRIGGER user_edits")
        .expect("drop");

    // The edit changes nothing on the host, so its revision stays where it is.
    let rev = pair
        .desktop
        .companion_server()
        .companion_server_rev()
        .expect("rev");
    assert_eq!(pair.sync().ops_pushed, 1);
    assert_eq!(
        pair.desktop
            .companion_server()
            .companion_server_rev()
            .expect("rev"),
        rev
    );
    let vibes = pair.phone.track(local).expect("track").vibes;
    assert_eq!(vibes.len(), 1, "the host's change reached the phone");
}

#[test]
fn a_refused_edit_is_undone_even_if_the_catalog_cannot_be_fetched_after_it() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"a", Some("a"));
    pair.sync();
    let local = pair.phone_id(track);
    let vibe = pair.phone.create_vibe(&path("Nowhere")).expect("vibe");
    pair.phone.assign_vibe(&[local], vibe.id).expect("assign");
    pair.queue(&CompanionOp::VibeAssign {
        remote_track_id: RemoteTrackId(track.0),
        vibe_slug: "nowhere".to_string(),
        vibe_id: None,
    });

    // The host refuses the edit (it has no such Vibe) and nothing else changes
    // there, but it can't build the catalog: the waveform table is out of the
    // way, and only the catalog reads it. A host just started has no catalog
    // built yet to answer from.
    let fresh = pair
        .runtime
        .block_on(start_server(CompanionServerConfig {
            library_path: pair.dir.path().join("desktop.sqlite"),
            host_id: HOST.clone(),
            host_name: "Mac".to_string(),
            transcode_cache_dir: pair.dir.path().join("transcodes"),
            transcode_cache_limit_bytes: 1 << 30,
            bind_addr: "127.0.0.1:0".parse().expect("address"),
            max_concurrent_transcodes: 2,
            epoch_marker: None,
        }))
        .expect("server");
    pair.phone
        .companion_client()
        .update_companion_host_address(&HOST, &format!("http://127.0.0.1:{}", fresh.port()))
        .expect("address");
    let host_db = rusqlite::Connection::open(pair.dir.path().join("desktop.sqlite")).expect("open");
    host_db
        .execute_batch("ALTER TABLE waveforms RENAME TO waveforms_away")
        .expect("rename");
    let failure = pair.try_sync().expect_err("no catalog");
    assert!(
        matches!(failure, CompanionError::HttpStatus { .. }),
        "{failure}"
    );
    assert_eq!(pair.pending(), 0, "the refused edit left the queue");
    host_db
        .execute_batch("ALTER TABLE waveforms_away RENAME TO waveforms")
        .expect("rename back");

    // Nothing moved on the host, yet the phone must not go on showing what it
    // refused.
    let summary = pair.sync();
    assert!(!summary.import.unchanged, "the phone asked for everything");
    assert_eq!(pair.phone.track(local).expect("track").vibes, []);
}

#[test]
fn a_client_of_another_epoch_is_never_told_nothing_changed() {
    let mut pair = Pair::new();
    pair.add_file("a.flac", b"a", Some("a"));
    pair.sync();
    let host = pair.host();
    let epoch = pair
        .phone
        .companion_client()
        .companion_host_epoch(&HOST)
        .expect("epoch")
        .expect("synced");
    let client = CompanionClient::new(pair.url(), &host.token);
    let same = client
        .fetch_catalog(host.last_rev, Some(&epoch))
        .expect("fetch");
    assert!(same.unchanged, "same epoch, same revision");
    let old_client = client.fetch_catalog(host.last_rev, None).expect("fetch");
    assert!(
        old_client.unchanged,
        "a client that names no epoch is as before"
    );

    // The host's history was replaced, and it has reached the same number
    // again with different data.
    let new_epoch = pair
        .desktop
        .companion_server()
        .rotate_companion_catalog_epoch()
        .expect("rotate");
    let other = client
        .fetch_catalog(host.last_rev, Some(&epoch))
        .expect("fetch");
    assert!(!other.unchanged);
    assert_eq!(other.catalog_epoch, new_epoch);
    assert_eq!(other.tracks.len(), 1, "with everything");
}

// Only where there is a clock that setting the time does not move.
#[cfg(target_os = "linux")]
#[test]
fn an_edit_keeps_its_age_when_the_phones_clock_is_corrected() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"audio", Some("a"));
    pair.sync();
    pair.queue(&CompanionOp::SetFieldOverride {
        remote_track_id: RemoteTrackId(track.0),
        field: MetadataField::Title,
        value: Some("From the phone".to_owned()),
    });
    // The clock was three hours slow when the edit was made.
    rusqlite::Connection::open(pair.dir.path().join("phone.sqlite"))
        .expect("open")
        .execute(
            "UPDATE companion_outbox SET created_at = created_at - 10800000",
            [],
        )
        .expect("clock");
    pair.sync();
    let set_at = pair
        .desktop
        .field_override_set_at(track, MetadataField::Title)
        .expect("query")
        .expect("set");
    assert!((now_millis() - set_at).abs() < 60_000, "{set_at}");
}

#[test]
fn absent_companion_tracks_and_vibes_share_one_backup_and_keep_caches_if_it_fails() {
    use overtone_library::BackupReason;

    let mut pair = Pair::new();
    let a = pair.add_file("a.flac", b"a", Some("a"));
    let b = pair.add_file("b.flac", b"b", Some("b"));
    let vibe = pair.desktop.create_vibe(&path("Warmup")).unwrap();
    pair.desktop.assign_vibe(&[a, b], vibe.id).unwrap();
    pair.sync();
    let first = pair.download(pair.phone_id(a));
    let second = pair.download(pair.phone_id(b));
    let store = pair.phone.backup_directory().unwrap();
    let parked_store = pair.dir.path().join("parked");
    std::fs::rename(&store, &parked_store).unwrap();
    std::fs::write(&store, "blocked").unwrap();
    pair.desktop.delete_vibe(vibe.id).unwrap();
    pair.desktop.forget_track(a).unwrap();
    pair.desktop.forget_track(b).unwrap();

    assert!(pair.try_sync().is_err());
    assert!(first.is_file() && second.is_file());
    assert_eq!(pair.phone.tracks().unwrap().len(), 2);
    assert_eq!(names(&pair.phone), ["Warmup"]);

    std::fs::remove_file(&store).unwrap();
    std::fs::rename(&parked_store, &store).unwrap();
    pair.sync();
    assert!(!first.exists() && !second.exists());
    assert!(pair.phone.tracks().unwrap().is_empty());
    assert!(names(&pair.phone).is_empty());
    let status = pair.phone.backup_status().unwrap();
    assert_eq!(
        status
            .snapshots
            .iter()
            .filter(|copy| copy.reason == BackupReason::BeforeBulkEdit)
            .count(),
        1
    );
}

#[test]
fn a_fresh_library_can_import_after_its_host_id_was_provisioned() {
    let dir = tempfile::tempdir().unwrap();
    let source = Library::open(&dir.path().join("source.sqlite")).unwrap();
    source.create_vibe(&path("Warmup")).unwrap();
    let archive = dir.path().join("portable.overtone-backup");
    source.export_archive(&archive).unwrap();
    let target = Library::open(&dir.path().join("target.sqlite")).unwrap();
    overtone_companion::ensure_host_id(&target).unwrap();
    target.import_archive(&archive).unwrap();
    assert_eq!(names(&target), ["Warmup"]);
}

/// Settings that line up `a` seconds in one track with `b` in the next.
fn lined_up(a: f32, b: f32) -> TransitionSettings {
    let point = |id: &str, position_sec| MixPoint {
        anchor_id: id.to_owned(),
        label: "Drop 1".to_owned(),
        position_sec,
    };
    TransitionSettings {
        point_a: point("drop-1", a),
        point_b: point("drop-1", b),
        transition: DoubleTransitionConfig::default(),
        bass_owner: DeckSide::A,
        stretch_mode: DoubleStretchMode::default(),
        bar_offset_b: 0,
        nudge_ms: 0.0,
        post_drop_bars: 32,
    }
}

#[test]
fn planned_sets_reach_the_phone_as_they_are_at_each_sync() {
    let mut pair = Pair::new();
    let [a, b, c] = ["a.flac", "b.flac", "c.flac"].map(|name| pair.add_file(name, b"x", None));
    pair.sync();
    assert_eq!(pair.sheets(), []);

    let desktop = &pair.desktop;
    let opening = desktop.create_block("Opening", &[a, b]).expect("block");
    let peak = desktop.create_block("Peak", &[c]).expect("block");
    desktop
        .set_track_energy(&[c], Some(EnergyLevel::try_from(5).expect("level")))
        .expect("energy");
    desktop
        .save_transition(b, c, &lined_up(60.0, 30.0), SaveTarget::SamePlaces)
        .expect("transition");
    desktop
        .note_transition(a, b, "slowly", true)
        .expect("notes");
    let plan = desktop
        .create_set_plan("Friday", &[opening.id, peak.id])
        .expect("plan");

    // The catalog has not changed, and the sets arrive anyway.
    assert!(pair.sync().import.unchanged);
    let sheets = pair.sheets();
    let [sheet] = sheets.as_slice() else {
        panic!("one set: {sheets:?}");
    };
    assert_eq!(sheet.name, "Friday");
    let blocks: Vec<&str> = sheet.blocks.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(blocks, ["Opening", "Peak"]);
    let [first, second] = sheet.blocks[0].tracks.as_slice() else {
        panic!("two tracks");
    };
    assert_eq!(first.title, "a.flac");
    let mix = first.mix.as_ref().expect("notes");
    assert_eq!((mix.notes.as_str(), mix.practiced), ("slowly", true));
    assert_eq!(mix.setup, None);
    // The mix out of a block leads into the next one.
    let setup = second
        .mix
        .as_ref()
        .and_then(|mix| mix.setup.as_ref())
        .expect("setup");
    assert_eq!(setup.preset, "double_drop");
    assert!((setup.point_b.position_sec - 30.0).abs() < f32::EPSILON);
    let last = &sheet.blocks[1].tracks[0];
    assert_eq!(last.energy.map(u8::from), Some(5));
    assert_eq!(last.mix, None);

    pair.desktop.delete_set_plan(plan.id).expect("delete");
    pair.sync();
    assert_eq!(pair.sheets(), []);

    pair.phone
        .companion_client()
        .delete_companion_host(&HOST)
        .expect("unpair");
    assert!(
        pair.phone
            .companion_client()
            .companion_set_sheets()
            .expect("read")
            .is_empty()
    );
}

/// A host that answers `catalog`, then `status` and `sheets` for the planned
/// sets.
fn host_with_sheets(catalog: Vec<u8>, status: &'static str, sheets: &'static str) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    std::thread::spawn(move || {
        for (status, body) in [("200 OK", catalog), (status, sheets.into())] {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).expect("read");
                request.push(byte[0]);
            }
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .expect("head");
            stream.write_all(&body).expect("body");
        }
    });
    url
}

#[test]
fn a_sync_stands_when_the_planned_sets_cannot_be_read() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"a", None);
    let block = pair
        .desktop
        .create_block("Opening", &[track])
        .expect("block");
    pair.desktop
        .create_set_plan("Friday", &[block.id])
        .expect("plan");
    pair.sync();
    let kept = pair.sheets();
    assert_eq!(kept.len(), 1);

    for (status, body, failed) in [
        ("500 Internal Server Error", "", true),
        ("200 OK", "{\"sheets\":7}", true),
        // A host from before planned sets were sent.
        ("404 Not Found", "", false),
    ] {
        pair.add_file(&format!("{failed}{}.flac", body.len()), b"b", None);
        let token = pair.host().token;
        let (_, catalog) = raw_get(pair.server.port(), "/v1/catalog?since_rev=0", &token, false);
        let mut host = pair.host();
        host.base_url = host_with_sheets(catalog, status, body);
        let summary = sync_with_host(&mut pair.phone, &host).expect("the rest stands");
        assert!(!summary.import.unchanged);
        assert_eq!(
            summary.set_sheets_error.is_some(),
            failed,
            "{status} {body}"
        );
        assert_eq!(pair.sheets(), kept, "{status} {body}");
    }
}

#[test]
fn a_section_of_an_unknown_kind_is_left_out_of_a_planned_set() {
    let section = |kind: &str| {
        serde_json::json!({
            "kind": kind, "start_sec": 0.0, "end_sec": 8.0, "energy": 0.5, "bars": 4
        })
    };
    let sheet: SetSheet = serde_json::from_value(serde_json::json!({
        "id": 1, "name": "Friday", "notes": "",
        "blocks": [{"name": "Opening", "notes": "", "tracks": [{
            "title": "a", "artist": null, "duration_ms": 8000, "bpm": null, "camelot": null,
            "energy": null, "sections": [section("drop"), section("bridge")], "mix": null
        }]}]
    }))
    .expect("read");
    assert_eq!(sheet.blocks[0].tracks[0].sections.len(), 1);
}

#[test]
fn planned_sets_need_a_token_and_stay_with_their_own_host() {
    let mut pair = Pair::new();
    let track = pair.add_file("a.flac", b"a", None);
    let block = pair
        .desktop
        .create_block("Opening", &[track])
        .expect("block");
    pair.desktop
        .create_set_plan("Friday", &[block.id])
        .expect("plan");
    let (headers, _) = raw_get(
        pair.server.port(),
        "/v1/set-sheets",
        &Secret::new("wrong"),
        false,
    );
    assert!(headers.contains("401"), "{headers}");

    let other = HostId::new("studio");
    let phone = pair.phone.companion_client();
    phone
        .upsert_companion_host(&other, "Studio", "http://127.0.0.1:9", &Secret::new("t"))
        .expect("host");
    phone
        .save_companion_set_sheets(&other, &[])
        .expect("another computer's");
    pair.sync();
    let client = pair.phone.companion_client();
    let sets = |client: &overtone_library::CompanionClientRepo<'_>| {
        client
            .companion_set_sheets()
            .expect("read")
            .into_iter()
            .map(|host| (host.host_id, host.sheets.len()))
            .collect::<Vec<_>>()
    };
    let mut found = sets(&client);
    found.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
    assert_eq!(found, [(HOST.clone(), 1), (other.clone(), 0)]);
    client.delete_companion_host(&HOST).expect("unpair");
    assert_eq!(sets(&client), [(other, 0)]);
}
