use std::path::{Path, PathBuf};

use overtone_fs::ProtectedRoots;
use overtone_model::ImportIssue;
use overtone_testkit::{Fixture, Signal, write_fixture};
use tempfile::TempDir;

use super::check_file;
use super::repair::{plan_repair, write_repair};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

fn issues(path: &Path) -> Vec<ImportIssue> {
    check_file(path)
        .expect("check")
        .into_iter()
        .map(|f| f.issue)
        .collect()
}

fn signal(seconds: f32) -> Signal {
    Signal {
        seconds,
        ..Signal::cd(16_000.0)
    }
}

fn fixture(dir: &TempDir, name: &str, seconds: f32, kind: Fixture) -> PathBuf {
    let path = dir.path().join(name);
    write_fixture(&path, &signal(seconds), kind).expect("write fixture");
    path
}

fn write(dir: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).expect("write");
    path
}

fn synchsafe(value: usize) -> [u8; 4] {
    let byte = |shift: usize| u8::try_from((value >> shift) & 0x7F).expect("7 bits");
    [byte(21), byte(14), byte(7), byte(0)]
}

/// An ID3v2.3 or v2.4 tag from `(id, body)` frames.
fn id3(major: u8, frames: &[(&str, Vec<u8>)], padding: usize) -> Vec<u8> {
    let mut body = Vec::new();
    for (id, data) in frames {
        body.extend_from_slice(id.as_bytes());
        if major == 4 {
            body.extend_from_slice(&synchsafe(data.len()));
        } else {
            body.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
        }
        body.extend_from_slice(&[0, 0]);
        body.extend_from_slice(data);
    }
    body.resize(body.len() + padding, 0);
    let mut tag = vec![b'I', b'D', b'3', major, 0, 0];
    tag.extend_from_slice(&synchsafe(body.len()));
    tag.extend_from_slice(&body);
    tag
}

fn title() -> (&'static str, Vec<u8>) {
    ("TIT2", b"\0A title".to_vec())
}

fn geob(description: &str, data: &[u8]) -> Vec<u8> {
    let mut body = vec![0];
    body.extend_from_slice(b"application/octet-stream\0\0");
    body.extend_from_slice(description.as_bytes());
    body.push(0);
    body.extend_from_slice(data);
    body
}

/// MPEG-1 Layer III, 128 kbps, 44.1 kHz, stereo, no CRC: 417 bytes.
const HEADER_44K: [u8; 4] = [0xFF, 0xFB, 0x90, 0x00];
/// The same at 48 kHz: 384 bytes.
const HEADER_48K: [u8; 4] = [0xFF, 0xFB, 0x94, 0x00];

fn frames(header: [u8; 4], count: usize) -> Vec<u8> {
    let len = if header == HEADER_48K { 384 } else { 417 };
    let mut out = Vec::with_capacity(len * count);
    for i in 0..count {
        out.extend_from_slice(&header);
        out.extend((4..len).map(|j| u8::try_from((i * 31 + j * 7) % 127).expect("7 bits")));
    }
    out
}

/// A 44.1 kHz Info frame stating `stated` frames.
fn info_frame(stated: u32) -> Vec<u8> {
    let mut frame = vec![0u8; 417];
    frame[..4].copy_from_slice(&HEADER_44K);
    let at = 4 + 32;
    frame[at..at + 4].copy_from_slice(b"Info");
    frame[at + 4..at + 8].copy_from_slice(&1u32.to_be_bytes());
    frame[at + 8..at + 12].copy_from_slice(&stated.to_be_bytes());
    frame
}

fn mp3(dir: &TempDir, name: &str, parts: &[&[u8]]) -> PathBuf {
    write(dir, name, &parts.concat())
}

#[test]
fn clean_files_have_no_findings() {
    let dir = TempDir::new().expect("dir");
    for (name, kind) in [
        ("a.flac", Fixture::Flac { bits: 16 }),
        ("b.flac", Fixture::Flac { bits: 24 }),
        ("c.wav", Fixture::Wav { bits: 16 }),
        ("d.aiff", Fixture::Aiff { bits: 24 }),
    ] {
        let path = fixture(&dir, name, 2.0, kind);
        assert_eq!(issues(&path), [], "{name}");
    }
    let tagged = mp3(
        &dir,
        "e.mp3",
        &[
            &id3(3, &[title()], 64),
            &info_frame(40),
            &frames(HEADER_44K, 40),
        ],
    );
    assert_eq!(issues(&tagged), []);
    for name in ["noise-128k.mp3", "noise-aac-128k.m4a"] {
        assert_eq!(issues(&Path::new(FIXTURES).join(name)), [], "{name}");
    }
}

#[test]
fn finds_contents_that_dont_match_the_extension() {
    let dir = TempDir::new().expect("dir");
    let flac = fixture(&dir, "a.flac", 1.0, Fixture::Flac { bits: 16 });
    let as_mp3 = dir.path().join("a.mp3");
    std::fs::rename(&flac, &as_mp3).expect("rename");
    let findings = check_file(&as_mp3).expect("check");
    assert_eq!(findings[0].issue, ImportIssue::WrongExtension);
    assert!(findings[0].repairable);
    assert!(
        findings[0].detail.contains(".flac"),
        "{}",
        findings[0].detail
    );

    let m4a = dir.path().join("b.mp3");
    std::fs::copy(Path::new(FIXTURES).join("noise-aac-128k.m4a"), &m4a).expect("copy");
    assert_eq!(issues(&m4a), [ImportIssue::WrongExtension]);
}

#[test]
fn finds_failed_downloads() {
    let dir = TempDir::new().expect("dir");
    let html = write(
        &dir,
        "a.mp3",
        b"<!DOCTYPE html><html><body>Rate limited</body></html>",
    );
    assert_eq!(issues(&html), [ImportIssue::Unreadable]);
    let zeros = write(&dir, "b.flac", &vec![0u8; 100_000]);
    assert_eq!(issues(&zeros), [ImportIssue::Unreadable]);
}

#[test]
fn finds_and_repairs_a_tag_in_front_of_a_flac_stream() {
    let dir = TempDir::new().expect("dir");
    let clean = fixture(&dir, "src.flac", 1.0, Fixture::Flac { bits: 16 });
    let bytes = std::fs::read(&clean).expect("read");
    let tagged = write(
        &dir,
        "a.flac",
        &[id3(3, &[title()], 16), bytes.clone()].concat(),
    );
    assert_eq!(issues(&tagged), [ImportIssue::TagBeforeFlac]);

    let plan = plan_repair(&tagged).expect("plan").expect("repairable");
    assert_eq!(plan.fixes, [ImportIssue::TagBeforeFlac]);
    assert_eq!(plan.dropped, ["TIT2"]);
    assert!(
        plan.output.ends_with("a (repaired).flac"),
        "{}",
        plan.output
    );
    write_repair(&ProtectedRoots::none(), &plan).expect("repair");
    assert_eq!(std::fs::read(&plan.output).expect("output"), bytes);
    assert_eq!(issues(Path::new(&plan.output)), []);
    // The original is untouched.
    assert_eq!(issues(&tagged), [ImportIssue::TagBeforeFlac]);
    // A second repair finds the name taken and refuses to replace it.
    assert!(write_repair(&ProtectedRoots::none(), &plan).is_err());
}

#[test]
fn repairs_a_wrong_extension_by_renaming_a_copy() {
    let dir = TempDir::new().expect("dir");
    let m4a = dir.path().join("song.mp3");
    std::fs::copy(Path::new(FIXTURES).join("noise-aac-128k.m4a"), &m4a).expect("copy");
    let plan = plan_repair(&m4a).expect("plan").expect("repairable");
    assert!(plan.output.ends_with("song.m4a"), "{}", plan.output);
    write_repair(&ProtectedRoots::none(), &plan).expect("repair");
    assert_eq!(issues(Path::new(&plan.output)), []);
    assert!(m4a.exists());
}

#[test]
fn finds_truncated_flac_and_a_missing_length() {
    let dir = TempDir::new().expect("dir");
    let path = fixture(&dir, "a.flac", 4.0, Fixture::Flac { bits: 16 });
    let bytes = std::fs::read(&path).expect("read");
    let cut = write(&dir, "cut.flac", &bytes[..bytes.len() * 6 / 10]);
    let findings = check_file(&cut).expect("check");
    assert_eq!(
        findings.iter().map(|f| f.issue).collect::<Vec<_>>(),
        [ImportIssue::Truncated]
    );
    assert!(
        findings[0].detail.contains("0:04"),
        "{}",
        findings[0].detail
    );

    // STREAMINFO total samples live in bytes 21..26 of the file.
    let mut unknown = bytes.clone();
    unknown[21] &= 0xF0;
    unknown[22..26].fill(0);
    let unknown = write(&dir, "unknown.flac", &unknown);
    assert_eq!(issues(&unknown), [ImportIssue::UnknownLength]);
}

#[test]
fn finds_mp3_frames_that_disagree_with_the_info_header() {
    let dir = TempDir::new().expect("dir");
    let short = mp3(
        &dir,
        "short.mp3",
        &[&info_frame(400), &frames(HEADER_44K, 100)],
    );
    assert_eq!(issues(&short), [ImportIssue::Truncated]);
    let long = mp3(
        &dir,
        "long.mp3",
        &[&info_frame(100), &frames(HEADER_44K, 400)],
    );
    assert_eq!(issues(&long), [ImportIssue::LengthMismatch]);
    let joined = mp3(
        &dir,
        "joined.mp3",
        &[&frames(HEADER_44K, 50), &frames(HEADER_48K, 50)],
    );
    assert_eq!(issues(&joined), [ImportIssue::StreamChanges]);
}

#[test]
fn damage_inside_an_mp3_is_not_mistaken_for_truncation() {
    let dir = TempDir::new().expect("dir");
    let mut audio = frames(HEADER_44K, 100);
    audio[417 * 50..417 * 50 + 300].fill(0x11);
    let path = mp3(&dir, "damaged.mp3", &[&info_frame(100), &audio]);
    assert_eq!(issues(&path), []);
}

#[test]
fn finds_and_repairs_junk_and_an_ape_tag_in_an_mp3() {
    let dir = TempDir::new().expect("dir");
    let mut ape = b"APETAGEX".to_vec();
    ape.extend_from_slice(&2000u32.to_le_bytes());
    ape.extend_from_slice(&32u32.to_le_bytes());
    ape.extend_from_slice(&0u32.to_le_bytes());
    ape.extend_from_slice(&0u32.to_le_bytes());
    ape.extend_from_slice(&[0; 8]);
    let tag = id3(3, &[title()], 0);
    let audio = frames(HEADER_44K, 40);
    let path = mp3(&dir, "a.mp3", &[&tag, b"junk junk junk", &audio, &ape]);
    let found = issues(&path);
    assert!(found.contains(&ImportIssue::JunkBeforeAudio), "{found:?}");
    assert!(found.contains(&ImportIssue::ApeTag), "{found:?}");

    let plan = plan_repair(&path).expect("plan").expect("repairable");
    write_repair(&ProtectedRoots::none(), &plan).expect("repair");
    assert_eq!(
        std::fs::read(&plan.output).expect("output"),
        [tag, audio].concat()
    );
}

#[test]
fn finds_repeated_damaged_and_unusual_tags() {
    let dir = TempDir::new().expect("dir");
    let audio = frames(HEADER_44K, 20);
    let tag = id3(3, &[title()], 0);
    let repeated = mp3(&dir, "repeated.mp3", &[&tag, &tag, &audio]);
    assert_eq!(issues(&repeated), [ImportIssue::RepeatedTags]);

    let mut broken = id3(3, &[title()], 32);
    // The frame now claims more bytes than the tag holds.
    broken[17] = 0x7F;
    let damaged = mp3(&dir, "damaged.mp3", &[&broken, &audio]);
    assert_eq!(issues(&damaged), [ImportIssue::DamagedTag]);

    // An ID3v2.4 tag whose frame sizes are plain integers (iTunes' bug):
    // a 200-byte frame reads as 0xC8, which isn't synchsafe.
    let mut itunes = id3(3, &[("TIT2", vec![b'x'; 200])], 0);
    itunes[3] = 4;
    let itunes = mp3(&dir, "itunes.mp3", &[&itunes, &audio]);
    assert_eq!(issues(&itunes), [ImportIssue::UnusualTag]);
}

#[test]
fn checks_serato_data() {
    let dir = TempDir::new().expect("dir");
    let audio = frames(HEADER_44K, 20);
    let mut grid = vec![0x01, 0x00, 0, 0, 0, 1];
    grid.extend_from_slice(&[0; 8]);
    grid.push(0);
    let good = id3(3, &[("GEOB", geob("Serato BeatGrid", &grid))], 0);
    let good = mp3(&dir, "good.mp3", &[&good, &audio]);
    assert_eq!(issues(&good), []);

    grid.truncate(10);
    let bad = id3(3, &[("GEOB", geob("Serato BeatGrid", &grid))], 0);
    let bad = mp3(&dir, "bad.mp3", &[&bad, &audio]);
    assert_eq!(issues(&bad), [ImportIssue::DamagedSeratoData]);
}

#[test]
fn checks_wav_and_aiff_structure() {
    let dir = TempDir::new().expect("dir");
    let wav = fixture(&dir, "a.wav", 2.0, Fixture::Wav { bits: 16 });
    let bytes = std::fs::read(&wav).expect("read");
    let cut = write(&dir, "cut.wav", &bytes[..bytes.len() / 2]);
    assert_eq!(issues(&cut), [ImportIssue::Truncated]);

    let float = fixture(&dir, "float.wav", 0.5, Fixture::Wav { bits: 32 });
    assert_eq!(issues(&float), [ImportIssue::UnusualFormat]);

    let mut mp3_in_wav = bytes.clone();
    // The fmt chunk's format tag (after RIFF, WAVE, "fmt ", and its size).
    mp3_in_wav[20..22].copy_from_slice(&0x55u16.to_le_bytes());
    let mp3_in_wav = write(&dir, "mp3.wav", &mp3_in_wav);
    assert_eq!(issues(&mp3_in_wav), [ImportIssue::WrongExtension]);

    let mut empty_list = bytes.clone();
    empty_list.extend_from_slice(b"LIST\0\0\0\0");
    let empty_list = write(&dir, "list.wav", &empty_list);
    assert_eq!(issues(&empty_list), [ImportIssue::DamagedTag]);

    let aiff = fixture(&dir, "a.aiff", 2.0, Fixture::Aiff { bits: 16 });
    let bytes = std::fs::read(&aiff).expect("read");
    let cut = write(&dir, "cut.aiff", &bytes[..bytes.len() / 2]);
    assert_eq!(issues(&cut), [ImportIssue::Truncated]);
}

#[test]
fn finds_a_truncated_m4a() {
    let dir = TempDir::new().expect("dir");
    let bytes = std::fs::read(Path::new(FIXTURES).join("noise-aac-128k.m4a")).expect("read");
    let cut = write(&dir, "cut.m4a", &bytes[..bytes.len() / 2]);
    let found = issues(&cut);
    assert!(
        found.contains(&ImportIssue::Truncated) || found.contains(&ImportIssue::Unreadable),
        "{found:?}"
    );
}
