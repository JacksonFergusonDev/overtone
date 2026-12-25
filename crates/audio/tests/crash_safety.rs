//! Killing the process in the middle of Comment writes never damages the
//! original: the edit happens on a copy that only replaces it by rename.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::*;
use overtone_audio::tags::raw::{self, Container};
use overtone_audio::tags::{read_metadata, write_comment};
use overtone_fs::ProtectedRoots;
use tempfile::TempDir;

const CHILD_ENV: &str = "OVERTONE_CRASH_CHILD_FILE";

/// Kills the child when dropped, so a failed assertion never leaves
/// `crash_child` writing in a loop after the test ends.
struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs only inside the child process: writes Comments until killed.
#[test]
#[ignore = "helper for crash_mid_write_leaves_a_valid_file"]
fn crash_child() {
    let Some(path) = std::env::var_os(CHILD_ENV) else {
        return;
    };
    let path = Path::new(&path);
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "started");
    let _ = stdout.flush();
    let mut i = 0u64;
    loop {
        write_comment(&ProtectedRoots::none(), path, Some(&format!("#n{i}"))).expect("write");
        if i == 0 {
            let _ = writeln!(stdout, "wrote");
            let _ = stdout.flush();
        }
        i += 1;
    }
}

#[test]
fn crash_mid_write_leaves_a_valid_file() {
    let dir = TempDir::new().expect("tempdir");
    let mut bytes = serato_tag();
    bytes.extend_from_slice(&mpeg_frames(4000));
    let path = write(dir.path(), "big.mp3", &bytes);
    let layout = raw::inspect(&path, Container::Mp3).expect("walk");
    let audio = bytes[usize::try_from(layout.payload.start).expect("offset")..].to_vec();
    let geobs = layout.id3v2.expect("tag").frames;
    let geobs: Vec<_> = geobs.into_iter().filter(|f| f.id == "GEOB").collect();

    kill_mid_write(dir.path(), &path, |round| {
        let layout = raw::inspect(&path, Container::Mp3).expect("still walks");
        let now = std::fs::read(&path).expect("read");
        assert_eq!(
            &now[usize::try_from(layout.payload.start).expect("offset")..],
            audio.as_slice(),
            "audio intact after kill in round {round}"
        );
        let after: Vec<_> = layout
            .id3v2
            .expect("tag")
            .frames
            .into_iter()
            .filter(|f| f.id == "GEOB")
            .collect();
        assert_eq!(
            after, geobs,
            "GEOB frames intact after kill in round {round}"
        );
    });
}

/// The same for M4A, without padding, so every write moves the audio and
/// rewrites the chunk offsets.
#[test]
fn crash_mid_write_leaves_a_valid_m4a_file() {
    let dir = TempDir::new().expect("tempdir");
    let mut spec = m4a::M4a {
        mdats: vec![2_000_000],
        top_padding: None,
        ..m4a::M4a::default()
    };
    spec.meta_mut().padding = None;
    let bytes = spec.build();
    let path = write(dir.path(), "big.m4a", &bytes);
    let before = m4a::read(&bytes);

    kill_mid_write(dir.path(), &path, |round| {
        let now = m4a::read(&std::fs::read(&path).expect("read"));
        assert_eq!(now.mdats, before.mdats, "audio, round {round}");
        assert_eq!(now.chunks, before.chunks, "offsets, round {round}");
        for serato in m4a::serato_items() {
            assert!(now.items.contains(&serato), "Serato data, round {round}");
        }
    });
}

/// Kills a writing child eight times, running `check` on the file after each.
fn kill_mid_write(dir: &Path, path: &Path, check: impl Fn(u64)) {
    let name = path
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    let mut writes_seen = 0;
    for round in 0..8u64 {
        let mut child = KillOnDrop(
            Command::new(std::env::current_exe().expect("exe"))
                .args(["--exact", "crash_child", "--ignored", "--nocapture"])
                .env(CHILD_ENV, path)
                .stdout(Stdio::piped())
                .spawn()
                .expect("spawn"),
        );
        let stdout = child.0.stdout.take().expect("piped stdout");
        let mut reader = BufReader::new(stdout);
        // Wait for the child to start (and in round 0, complete at least one
        // write) so slow process startup on CI never kills every round before
        // `crash_child` has begun writing.
        let target = if round == 0 { "wrote" } else { "started" };
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut line = String::new();
        loop {
            line.clear();
            let read = reader.read_line(&mut line).expect("read child stdout");
            assert!(
                read > 0 && Instant::now() < deadline,
                "child exited or timed out before {target} in round {round}"
            );
            if line.trim() == target {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(40 + round * 37));
        child.0.kill().expect("kill");
        child.0.wait().expect("wait");

        check(round);
        let comment = read_metadata(path).expect("still readable").tags.comment;
        writes_seen += usize::from(comment.is_some_and(|c| c.starts_with("#n")));
        // A kill can leave the hidden temporary copy behind; it never
        // replaces the original and is not an audio file to the scanner.
        for entry in std::fs::read_dir(dir).expect("list") {
            let found = entry.expect("entry").file_name();
            let found = found.to_string_lossy();
            assert!(
                found == name.as_str() || found.starts_with(".overtone-"),
                "{found}"
            );
        }
    }
    assert!(writes_seen > 0, "the child never completed a write");
}
