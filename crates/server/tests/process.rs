//! The real `overtone-server` process: signals and exit. Unix only, because
//! that is where the server runs.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use overtone_companion::CompanionClient;
use overtone_companion::token::hash_token;
use overtone_library::{CompanionAudioQuality, Library};
use overtone_testkit::{Fixture, Signal, write_fixture};
use tempfile::TempDir;

const TOKEN: &str = "test-token";

/// How long the stand-in ffmpeg takes for one encode.
const ENCODE: Duration = Duration::from_secs(3);

fn write_track(path: &Path, seed: u64) {
    let signal = Signal {
        seconds: 0.2,
        seed,
        ..Signal::cd(18_000.0)
    };
    write_fixture(path, &signal, Fixture::Flac { bits: 16 }).expect("fixture");
    std::fs::File::options()
        .write(true)
        .open(path)
        .expect("open")
        .set_modified(SystemTime::now() - Duration::from_hours(1))
        .expect("mtime");
}

/// An "ffmpeg" that answers `-version`, and otherwise notes that it started,
/// takes `ENCODE` seconds, and writes its last argument.
fn slow_ffmpeg(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("ffmpeg");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *-version*) echo 'ffmpeg version 7.1'; exit 0;; esac\n\
         echo started >> '{log}'\nsleep {secs}\nfor out; do :; done\necho aac > \"$out\"\n",
        log = dir.join("encodes").display(),
        secs = ENCODE.as_secs(),
    );
    std::fs::write(&path, script).expect("script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port()
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..600 {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

fn terminate(child: &mut Child) -> (std::process::ExitStatus, Duration) {
    let asked = Instant::now();
    let sent = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .expect("kill");
    assert!(sent.success());
    (child.wait().expect("wait"), asked.elapsed())
}

#[test]
fn stopping_does_not_wait_for_every_queued_transcode() {
    let dir = TempDir::new().expect("tempdir");
    let base = std::fs::canonicalize(dir.path()).expect("canonical");
    let (music, state, out) = (base.join("music"), base.join("state"), base.join("out"));
    for folder in [&music, &out] {
        std::fs::create_dir_all(folder).expect("mkdir");
    }
    let tracks = 6;
    for n in 0..tracks {
        write_track(&music.join(format!("{n}.flac")), n);
    }
    let port = free_port();
    let mut server = Command::new(env!("CARGO_BIN_EXE_overtone-server"))
        .arg("run")
        .arg("--state-dir")
        .arg(&state)
        .arg("--music")
        .arg(&music)
        .args(["--bind", &format!("127.0.0.1:{port}")])
        .env("OVERTONE_FFMPEG", slow_ffmpeg(&base))
        // Whatever the stand-in writes stays out of the source tree.
        .current_dir(&base)
        .stderr(Stdio::null())
        .spawn()
        .expect("start");

    // The first scan and audit must be over, so that only encodes are left to
    // wait for. A device is added directly: pairing is not what is tested.
    let library_path = state.join("library.sqlite");
    wait_until("the audit", || {
        library_path.exists()
            && Library::open(&library_path)
                .and_then(|lib| lib.tracks())
                .is_ok_and(|all| {
                    all.len() as u64 == tracks && all.iter().all(|t| t.quality.is_some())
                })
    });
    let library = Library::open(&library_path).expect("library");
    library
        .insert_companion_device("phone", "Phone", &hash_token(TOKEN))
        .expect("device");

    let requests: Vec<_> = library
        .tracks()
        .expect("tracks")
        .into_iter()
        .map(|track| {
            let dest = out.join(track.id.0.to_string());
            std::thread::spawn(move || {
                CompanionClient::new(format!("http://127.0.0.1:{port}"), TOKEN).download_audio(
                    track.id.0,
                    CompanionAudioQuality::Aac256,
                    &dest,
                )
            })
        })
        .collect();
    let encodes = || {
        std::fs::read_to_string(base.join("encodes"))
            .unwrap_or_default()
            .lines()
            .count()
    };
    wait_until("the first encode", || encodes() >= 1);
    // Let the others reach the queue.
    std::thread::sleep(Duration::from_millis(500));

    let (status, took) = terminate(&mut server);
    assert!(status.success(), "{status}");
    assert!(
        took < ENCODE * 2,
        "stopping waited for queued encodes: {took:?}"
    );
    assert_eq!(encodes(), 1, "no encode was started after the signal");
    for request in requests {
        let _ = request.join().expect("thread");
    }
}
