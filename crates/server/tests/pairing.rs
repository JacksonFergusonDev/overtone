//! Pairing from the terminal and the device list, against a running server.
//! The commands are separate processes in real use; here they are separate
//! library connections, which is what they share.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use overtone_companion::{CompanionClient, CompanionError, PairRequest};
use overtone_library::Library;
use overtone_model::HostId;
use overtone_server::pairing::{begin_pairing, list_devices, phone_urls, render_qr, revoke_device};
use overtone_server::{RunningServer, ServerConfig, ServerError};
use tempfile::TempDir;

struct Env {
    _dir: TempDir,
    state: PathBuf,
    music: PathBuf,
    runtime: tokio::runtime::Runtime,
    server: RunningServer,
    url: String,
}

fn config(state: &Path, music: &Path) -> ServerConfig {
    ServerConfig {
        state_dir: state.to_path_buf(),
        music_roots: vec![music.to_path_buf()],
        bind: "127.0.0.1:0".parse().expect("address"),
        host_name: "Pi".to_owned(),
        scan_interval: Duration::ZERO,
        settle: Duration::from_secs(30),
        audit_threads: 1,
        transcode_cache_limit_bytes: 1 << 20,
        max_concurrent_transcodes: 1,
    }
}

fn env() -> Env {
    let dir = TempDir::new().expect("tempdir");
    let base = std::fs::canonicalize(dir.path()).expect("canonical");
    let music = base.join("music");
    std::fs::create_dir_all(&music).expect("mkdir");
    let state = base.join("state");
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let server = runtime
        .block_on(RunningServer::start(config(&state, &music)))
        .expect("start");
    let url = format!("http://{}", server.addr());
    Env {
        _dir: dir,
        state,
        music,
        runtime,
        server,
        url,
    }
}

fn pair_request(code: &str, name: &str) -> PairRequest {
    PairRequest {
        code: code.to_owned(),
        device_name: name.to_owned(),
        host_id: None,
        previous_token: None,
    }
}

fn pair(env: &Env, code: &str, name: &str) -> Result<String, CompanionError> {
    CompanionClient::pair_at_any(std::slice::from_ref(&env.url), &pair_request(code, name))
        .map(|(_, response)| response.token)
}

/// What `overtone-server pair --public-url ...` does, for the test server.
fn terminal_pairing(env: &Env) -> overtone_server::PairingPayload {
    begin_pairing(
        &env.state,
        "Pi",
        Some(env.server.addr()),
        std::slice::from_ref(&env.url),
    )
    .expect("pairing")
}

#[test]
fn a_code_from_the_terminal_pairs_a_phone_once() {
    let env = env();
    let payload = terminal_pairing(&env);
    assert_eq!(payload.host_id, env.server.prepared().host_id);
    assert_eq!(payload.urls, std::slice::from_ref(&env.url));

    let token = pair(&env, &payload.code, "Pixel").expect("pair");
    let client = CompanionClient::new(&env.url, token);
    assert_eq!(client.health().expect("health").host_name, "Pi");
    assert!(matches!(
        pair(&env, &payload.code, "Second"),
        Err(CompanionError::InvalidPairingCode)
    ));
    env.runtime.block_on(env.server.shutdown());
}

#[test]
fn five_wrong_guesses_lock_the_code_even_across_the_terminal_and_the_server() {
    let env = env();
    let payload = terminal_pairing(&env);
    for _ in 0..5 {
        assert!(matches!(
            pair(&env, "000000", "Guesser"),
            Err(CompanionError::InvalidPairingCode)
        ));
    }
    assert!(
        matches!(
            pair(&env, &payload.code, "Pixel"),
            Err(CompanionError::InvalidPairingCode)
        ),
        "the right code is withdrawn after five wrong ones"
    );
    // A new code from the terminal starts over.
    let again = terminal_pairing(&env);
    pair(&env, &again.code, "Pixel").expect("fresh code works");
    env.runtime.block_on(env.server.shutdown());
}

#[test]
fn a_code_for_another_server_is_refused_without_using_it_up() {
    let env = env();
    let payload = terminal_pairing(&env);
    let mut wrong_host = pair_request(&payload.code, "Pixel");
    wrong_host.host_id = Some(HostId::new("some-other-host"));
    let err = CompanionClient::pair_with(&env.url, &wrong_host).expect_err("refused");
    assert!(
        matches!(err, CompanionError::HttpStatus { status: 409, .. }),
        "{err}"
    );
    pair(&env, &payload.code, "Pixel").expect("the code was not used up");
    env.runtime.block_on(env.server.shutdown());
}

#[test]
fn devices_are_listed_and_revoked_by_name_or_id() {
    let env = env();
    assert!(list_devices(&env.state).expect("list").is_empty());
    let token = pair(&env, &terminal_pairing(&env).code, "Pixel 9").expect("pair");
    let other = pair(&env, &terminal_pairing(&env).code, "Tablet").expect("pair");

    let devices = list_devices(&env.state).expect("list");
    assert_eq!(devices.len(), 2);
    assert!(devices.iter().all(|d| !d.revoked));

    assert!(matches!(
        revoke_device(&env.state, "Laptop"),
        Err(ServerError::NoSuchDevice(_))
    ));
    let revoked = revoke_device(&env.state, "pixel 9").expect("by name");
    assert_eq!(revoked.name, "Pixel 9");
    assert!(
        list_devices(&env.state)
            .expect("list")
            .iter()
            .any(|d| d.revoked)
    );

    // The revoked phone is locked out at once; the other still works.
    let client = CompanionClient::new(&env.url, token);
    assert!(matches!(client.health(), Err(CompanionError::Unauthorized)));
    assert!(
        CompanionClient::new(&env.url, other.clone())
            .health()
            .is_ok()
    );

    // By ID too, and a second revoke finds nothing active.
    let tablet = devices.iter().find(|d| d.name == "Tablet").expect("tablet");
    revoke_device(&env.state, tablet.device_id.as_str()).expect("by id");
    assert!(CompanionClient::new(&env.url, other).health().is_err());
    assert!(matches!(
        revoke_device(&env.state, tablet.device_id.as_str()),
        Err(ServerError::NoSuchDevice(_))
    ));
    env.runtime.block_on(env.server.shutdown());
}

#[test]
fn two_phones_with_one_name_must_be_revoked_by_id() {
    let env = env();
    pair(&env, &terminal_pairing(&env).code, "Pixel").expect("pair");
    pair(&env, &terminal_pairing(&env).code, "Pixel").expect("pair");
    let err = revoke_device(&env.state, "Pixel").expect_err("ambiguous");
    assert!(matches!(err, ServerError::AmbiguousDevice { ref ids, .. } if ids.len() == 2));
    assert!(
        list_devices(&env.state)
            .expect("list")
            .iter()
            .all(|d| !d.revoked)
    );
    env.runtime.block_on(env.server.shutdown());
}

#[test]
fn pairing_needs_an_existing_server_and_a_reachable_address() {
    let dir = TempDir::new().expect("tempdir");
    let missing = dir.path().join("not-a-server");
    let bind: SocketAddr = "0.0.0.0:4242".parse().expect("address");
    assert!(matches!(
        begin_pairing(&missing, "Pi", Some(bind), &[]),
        Err(ServerError::NoServerData(_))
    ));
    assert!(!missing.exists(), "nothing was created");
    assert!(matches!(
        list_devices(&missing),
        Err(ServerError::NoServerData(_))
    ));
}

#[test]
fn a_code_does_not_outlive_the_server_it_was_shown_for() {
    let env = env();
    let code = env.server.create_pairing().expect("pairing").code;
    let again = env
        .runtime
        .block_on(async {
            env.server.shutdown().await;
            RunningServer::start(config(&env.state, &env.music)).await
        })
        .expect("restart");
    let url = format!("http://{}", again.addr());
    let late = CompanionClient::pair_at_any(&[url], &pair_request(&code, "Phone"));
    assert!(
        matches!(late, Err(CompanionError::InvalidPairingCode)),
        "{late:?}"
    );
}

#[test]
fn pairing_uses_the_address_the_server_listens_on() {
    let env = env();
    let setting = |bind: &str| {
        Library::open(&env.state.join("library.sqlite"))
            .expect("library")
            .set_setting("server_bind_address", &bind)
            .expect("setting");
    };
    // The running server recorded its real address, with the port it got.
    let refused = begin_pairing(&env.state, "Pi", None, &[]).expect_err("loopback");
    assert!(
        refused.to_string().contains(&env.server.addr().to_string()),
        "{refused}"
    );
    // As if it had been started with --bind 100.101.102.103:4242.
    setting("100.101.102.103:4242");
    let payload = begin_pairing(&env.state, "Pi", None, &[]).expect("pair");
    assert_eq!(payload.urls, ["http://100.101.102.103:4242"]);
    // An address given to `pair` still wins.
    let other = "100.64.0.9:80".parse().expect("address");
    let payload = begin_pairing(&env.state, "Pi", Some(other), &[]).expect("pair");
    assert_eq!(payload.urls, ["http://100.64.0.9:80"]);
}

#[test]
fn phone_addresses_come_from_public_urls_or_a_real_bind_address() {
    let loopback: SocketAddr = "127.0.0.1:4242".parse().expect("address");
    assert!(matches!(
        phone_urls(loopback, &[]),
        Err(ServerError::NeedsPublicUrl(_))
    ));
    assert_eq!(
        phone_urls(loopback, &["https://pi.tail1234.ts.net/".to_owned()]).expect("public"),
        ["https://pi.tail1234.ts.net"]
    );
    assert!(matches!(
        phone_urls(loopback, &["pi.local".to_owned()]),
        Err(ServerError::BadPublicUrl(_))
    ));
    let tailscale: SocketAddr = "100.101.102.103:4242".parse().expect("address");
    assert_eq!(
        phone_urls(tailscale, &[]).expect("bound"),
        ["http://100.101.102.103:4242"]
    );
    let v6: SocketAddr = "[fd7a::1]:4242".parse().expect("address");
    assert_eq!(phone_urls(v6, &[]).expect("v6"), ["http://[fd7a::1]:4242"]);
    // Listening on everything: whatever this machine's addresses are.
    let any: SocketAddr = "0.0.0.0:4242".parse().expect("address");
    assert!(
        phone_urls(any, &[])
            .expect("detected")
            .iter()
            .all(|url| url.ends_with(":4242"))
    );
}

#[test]
fn the_terminal_qr_code_has_a_quiet_zone_and_inverts_for_light_terminals() {
    let link = "overtone://pair?host=3f9c2a1e-7b44-4d0e-9a51-0c2e6d7a8b19&code=654321&url=https://pi.tail1234.ts.net";
    let dark = render_qr(link, false).expect("render");
    let light = render_qr(link, true).expect("render");
    let rows: Vec<&str> = dark.lines().collect();
    // Version 5 is 37 modules, plus a quiet zone of 4 on each side, drawn two
    // modules per row and one per column.
    let width = rows[0].chars().count();
    assert!((40..=70).contains(&width), "{width} columns");
    assert!(rows.iter().all(|row| row.chars().count() == width));
    assert_ne!(dark, light);
    // The quiet zone is light: on a dark terminal that is solid blocks.
    assert!(rows[0].chars().all(|c| c == '\u{2588}'), "{:?}", rows[0]);
    assert!(light.lines().next().expect("row").chars().all(|c| c == ' '));
}
