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

/// A 44.1 kHz Info frame stating `stated` frames, from LAME.
fn info_frame(stated: u32) -> Vec<u8> {
    info_frame_with(HEADER_44K, 417, stated, None)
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
    for (name, extensions) in [
        ("opus.ogg", ["opus", "ogg", "oga"]),
        ("vorbis.ogg", ["ogg", "oga", "OGG"]),
    ] {
        let source = Path::new(FIXTURES)
            .join("../../../ffmpeg/tests/fixtures")
            .join(name);
        for extension in extensions {
            let path = dir.path().join(format!("{name}.{extension}"));
            std::fs::copy(&source, &path).expect("copy");
            assert_eq!(issues(&path), [], "{name} as .{extension}");
        }
        let as_mp3 = dir.path().join(format!("{name}.mp3"));
        std::fs::copy(&source, &as_mp3).expect("copy");
        assert_eq!(issues(&as_mp3), [ImportIssue::WrongExtension], "{name}");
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

/// An Info frame in `header`'s format that states `frames` and, when given,
/// `bytes`, from LAME.
fn info_frame_with(header: [u8; 4], len: usize, frames: u32, bytes: Option<u32>) -> Vec<u8> {
    info_frame_by(header, len, frames, bytes, b"LAME3.100")
}

/// The same from the encoder named `encoder` (empty for none).
fn info_frame_by(
    header: [u8; 4],
    len: usize,
    frames: u32,
    bytes: Option<u32>,
    encoder: &[u8],
) -> Vec<u8> {
    let mut frame = vec![0u8; len];
    frame[..4].copy_from_slice(&header);
    let at = 4 + 32;
    frame[at..at + 4].copy_from_slice(b"Info");
    let flags: u32 = if bytes.is_some() { 3 } else { 1 };
    frame[at + 4..at + 8].copy_from_slice(&flags.to_be_bytes());
    frame[at + 8..at + 12].copy_from_slice(&frames.to_be_bytes());
    let mut slot = at + 12;
    if let Some(bytes) = bytes {
        frame[at + 12..at + 16].copy_from_slice(&bytes.to_be_bytes());
        slot += 4;
    }
    frame[slot..slot + encoder.len()].copy_from_slice(encoder);
    if encoder.starts_with(b"LAME") || encoder.starts_with(b"Lav") {
        // The tag's own CRC, which sits 34 bytes into the LAME tag.
        let crc = super::mpeg::crc16(0, &frame[..slot + 34]);
        frame[slot + 34..slot + 36].copy_from_slice(&crc.to_be_bytes());
    }
    frame
}

fn detail(path: &Path, issue: ImportIssue) -> String {
    check_file(path)
        .expect("check")
        .into_iter()
        .find(|f| f.issue == issue)
        .unwrap_or_else(|| panic!("no {issue:?} finding"))
        .detail
}

#[test]
fn finds_bytes_after_the_audio_that_are_not_a_tag() {
    let dir = TempDir::new().expect("dir");
    let audio = frames(HEADER_44K, 40);
    let clean = mp3(&dir, "clean.mp3", &[&info_frame(40), &audio]);
    assert_eq!(issues(&clean), []);

    let junk = mp3(
        &dir,
        "junk.mp3",
        &[&info_frame(40), &audio, b"leftover bytes"],
    );
    assert_eq!(issues(&junk), [ImportIssue::TrailingJunk]);
    assert!(detail(&junk, ImportIssue::TrailingJunk).contains("14 bytes"));
    let zeros = mp3(&dir, "zeros.mp3", &[&info_frame(40), &audio, &[0; 300]]);
    assert!(detail(&zeros, ImportIssue::TrailingJunk).contains("300 bytes of zeros"));

    // A last frame that is cut short.
    let cut = mp3(
        &dir,
        "cut.mp3",
        &[&info_frame(40), &audio, &frames(HEADER_44K, 1)[..200]],
    );
    assert_eq!(issues(&cut), [ImportIssue::TrailingJunk]);
    assert!(detail(&cut, ImportIssue::TrailingJunk).contains("200 of its 417"));

    // Tags after the junk are still recognised as tags, and the junk is
    // not repairable: the payload hash counts it as audio, so removing it
    // would change the hash.
    let mut id3v1 = b"TAG".to_vec();
    id3v1.resize(128, 0);
    let both = mp3(
        &dir,
        "both.mp3",
        &[&info_frame(40), &audio, b"junk", &id3v1],
    );
    let findings = check_file(&both).expect("check");
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].issue, ImportIssue::TrailingJunk);
    assert!(!findings[0].repairable);
    assert!(plan_repair(&both).expect("plan").is_none());
}

#[test]
fn finds_a_second_mpeg_stream_after_the_first() {
    let dir = TempDir::new().expect("dir");
    let appended = mp3(
        &dir,
        "appended.mp3",
        &[
            &info_frame(40),
            &frames(HEADER_44K, 40),
            &[0x11; 90],
            &frames(HEADER_48K, 30),
        ],
    );
    assert_eq!(issues(&appended), [ImportIssue::StreamChanges]);
    assert!(detail(&appended, ImportIssue::StreamChanges).contains("second MPEG stream"));
}

#[test]
fn compares_the_info_header_with_the_stream() {
    let dir = TempDir::new().expect("dir");
    let audio = frames(HEADER_44K, 40);
    let total = 417 * 41;
    let exact = info_frame_with(HEADER_44K, 417, 40, Some(total));
    assert_eq!(issues(&mp3(&dir, "exact.mp3", &[&exact, &audio])), []);

    let wrong = info_frame_with(HEADER_44K, 417, 40, Some(total + 5000));
    let wrong = mp3(&dir, "bytes.mp3", &[&wrong, &audio]);
    assert_eq!(issues(&wrong), [ImportIssue::BadInfoHeader]);
    assert!(detail(&wrong, ImportIssue::BadInfoHeader).contains("frames add up to"));

    // An info frame that describes a different stream than the audio.
    let other = info_frame_with(HEADER_48K, 384, 40, None);
    let other = mp3(&dir, "format.mp3", &[&other, &audio]);
    assert_eq!(issues(&other), [ImportIssue::BadInfoHeader]);
    let found = detail(&other, ImportIssue::BadInfoHeader);
    assert!(
        found.contains("48 kHz") && found.contains("44.1 kHz"),
        "{found}"
    );

    // Two Info frames in a row.
    let twice = mp3(
        &dir,
        "twice.mp3",
        &[&info_frame(40), &info_frame(40), &frames(HEADER_44K, 38)],
    );
    assert_eq!(issues(&twice), [ImportIssue::BadInfoHeader]);
    assert!(detail(&twice, ImportIssue::BadInfoHeader).contains("second Info header"));

    // An Info frame that isn't the first.
    let late = mp3(
        &dir,
        "late.mp3",
        &[
            &frames(HEADER_44K, 2),
            &info_frame(40),
            &frames(HEADER_44K, 38),
        ],
    );
    assert_eq!(issues(&late), [ImportIssue::BadInfoHeader]);
    assert!(detail(&late, ImportIssue::BadInfoHeader).contains("instead of the first frame"));
}

/// A CRC-protected frame (44.1 kHz, 128 kbps, stereo) with a valid or a
/// wrong checksum.
fn protected_frame(valid: bool, seed: usize) -> Vec<u8> {
    let mut frame = vec![0xFF, 0xFA, 0x90, 0x00, 0, 0];
    frame.extend((0..411).map(|j| u8::try_from((seed * 13 + j * 5) % 251).expect("byte")));
    // The checksum covers header bytes 2 and 3 and the 32 bytes of side
    // information. CRC-16 with polynomial 0x8005, starting at 0xFFFF.
    let mut crc = 0xFFFF_u16;
    for &byte in frame[2..4].iter().chain(&frame[6..38]) {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    let stored = if valid { crc } else { !crc };
    frame[4..6].copy_from_slice(&stored.to_be_bytes());
    frame
}

#[test]
fn finds_frames_that_fail_their_own_crc() {
    let dir = TempDir::new().expect("dir");
    let good: Vec<u8> = (0..30).flat_map(|i| protected_frame(true, i)).collect();
    assert_eq!(issues(&mp3(&dir, "good.mp3", &[&good])), []);
    let mut damaged = good.clone();
    // Frame 5's side information, so its stored checksum no longer fits.
    damaged[417 * 5 + 10] ^= 0xFF;
    let damaged = mp3(&dir, "bad.mp3", &[&damaged]);
    assert_eq!(issues(&damaged), [ImportIssue::AudioChecksum]);
    assert!(detail(&damaged, ImportIssue::AudioChecksum).contains("1 of 30"));
}

#[test]
fn finds_several_ape_tags_and_lyrics_tags() {
    let dir = TempDir::new().expect("dir");
    let ape = |size: u32| {
        let mut tag = b"APETAGEX".to_vec();
        tag.extend_from_slice(&2000u32.to_le_bytes());
        tag.extend_from_slice(&size.to_le_bytes());
        tag.extend_from_slice(&0u32.to_le_bytes());
        tag.extend_from_slice(&0u32.to_le_bytes());
        tag.extend_from_slice(&[0; 8]);
        tag
    };
    let audio = frames(HEADER_44K, 40);
    let one = mp3(&dir, "one.mp3", &[&info_frame(40), &audio, &ape(32)]);
    assert!(detail(&one, ImportIssue::ApeTag).starts_with("a "));
    let two = mp3(
        &dir,
        "two.mp3",
        &[&info_frame(40), &audio, &ape(32), &ape(32)],
    );
    assert!(detail(&two, ImportIssue::ApeTag).starts_with("2 APE tags"));
    let plan = plan_repair(&two).expect("plan").expect("repairable");
    write_repair(&ProtectedRoots::none(), &plan).expect("repair");
    assert_eq!(
        std::fs::read(&plan.output).expect("output"),
        [info_frame(40), audio.clone()].concat()
    );

    // An APE tag whose footer promises a header that isn't there. The
    // footer's header flag is bit 31 of its flags.
    let mut headless = ape(32);
    headless[20..24].copy_from_slice(&0x8000_0000u32.to_le_bytes());
    let headless = mp3(
        &dir,
        "headless.mp3",
        &[&info_frame(40), &audio, &[0xAA; 32], &headless],
    );
    assert!(detail(&headless, ImportIssue::ApeTag).contains("header that isn't there"));

    // Lyrics3v2 is stripped like an APE tag and the payload hash agrees.
    let mut lyrics = b"LYRICSBEGIN".to_vec();
    lyrics.extend_from_slice(b"IND0000011\0".as_slice().get(..11).unwrap_or_default());
    let body = lyrics.len();
    lyrics.extend_from_slice(format!("{body:06}LYRICS200").as_bytes());
    let tagged = mp3(&dir, "lyrics.mp3", &[&info_frame(40), &audio, &lyrics]);
    assert_eq!(issues(&tagged), [ImportIssue::LyricsTag]);
    let plan = plan_repair(&tagged).expect("plan").expect("repairable");
    assert_eq!(plan.dropped, ["Lyrics3 tag"]);
    write_repair(&ProtectedRoots::none(), &plan).expect("repair");
    assert_eq!(issues(Path::new(&plan.output)), []);

    // Lyrics3 v1 has no length, so it can't be stripped by byte range.
    let v1 = mp3(
        &dir,
        "v1.mp3",
        &[&info_frame(40), &audio, b"LYRICSBEGINsome words LYRICSEND"],
    );
    let findings = check_file(&v1).expect("check");
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].issue, ImportIssue::LyricsTag);
    assert!(!findings[0].repairable);
}

#[test]
fn finds_an_id3v1_tag_before_the_audio() {
    let dir = TempDir::new().expect("dir");
    let mut v1 = b"TAG".to_vec();
    v1.extend_from_slice(b"A title");
    v1.resize(128, 0);
    let path = mp3(&dir, "a.mp3", &[&v1, &frames(HEADER_44K, 30)]);
    assert_eq!(issues(&path), [ImportIssue::JunkBeforeAudio]);
    assert!(detail(&path, ImportIssue::JunkBeforeAudio).contains("ID3v1 tag"));
}

#[test]
fn finds_too_few_frames_and_an_odd_first_frame() {
    let dir = TempDir::new().expect("dir");
    let short = mp3(&dir, "short.mp3", &[&frames(HEADER_44K, 6)]);
    assert_eq!(issues(&short), [ImportIssue::UnusualFormat]);
    assert!(detail(&short, ImportIssue::UnusualFormat).contains("only 6 audio frames"));

    // A 64 kbps frame (208 bytes) before frames that are all 128 kbps.
    let mut first = vec![0xFF, 0xFB, 0x50, 0x00];
    first.resize(208, 0x22);
    let odd = mp3(&dir, "odd.mp3", &[&first, &frames(HEADER_44K, 40)]);
    // With no Xing header, the odd bitrate also makes the length a guess.
    assert_eq!(
        issues(&odd),
        [ImportIssue::UnknownLength, ImportIssue::UnusualFormat]
    );
    assert!(detail(&odd, ImportIssue::UnusualFormat).contains("first frame is 64 kbps"));
}

#[test]
fn finds_id3_text_and_length_problems() {
    let dir = TempDir::new().expect("dir");
    let audio = frames(HEADER_44K, 30);
    // A v2.3 text frame marked as UTF-8 (encoding byte 3).
    let utf8 = id3(3, &[("TIT2", b"\x03A title".to_vec())], 0);
    let path = mp3(&dir, "utf8.mp3", &[&utf8, &audio]);
    assert_eq!(issues(&path), [ImportIssue::UnusualTag]);
    assert!(detail(&path, ImportIssue::UnusualTag).contains("UTF-8"));
    // The same frame in a v2.4 tag is fine.
    let v24 = id3(4, &[("TIT2", b"\x03A title".to_vec())], 0);
    assert_eq!(issues(&mp3(&dir, "v24.mp3", &[&v24, &audio])), []);

    // A v2.4 frame with a data length indicator that disagrees with its
    // size: flags 0x0001, and 7 bytes of data after a 4-byte indicator.
    let frame = |indicated: usize| {
        let mut body = synchsafe(indicated).to_vec();
        body.extend_from_slice(b"\x03A title");
        let mut frame = b"TIT2".to_vec();
        frame.extend_from_slice(&synchsafe(body.len()));
        frame.extend_from_slice(&[0, 1]);
        frame.extend_from_slice(&body);
        let mut tag = vec![b'I', b'D', b'3', 4, 0, 0];
        tag.extend_from_slice(&synchsafe(frame.len()));
        tag.extend_from_slice(&frame);
        tag
    };
    assert_eq!(issues(&mp3(&dir, "dli_ok.mp3", &[&frame(8), &audio])), []);
    let bad = mp3(&dir, "dli_bad.mp3", &[&frame(30), &audio]);
    assert_eq!(issues(&bad), [ImportIssue::UnusualTag]);
    assert!(detail(&bad, ImportIssue::UnusualTag).contains("data length indicator"));
}

/// A FLAC file with one extra metadata block inserted after STREAMINFO.
fn flac_with_block(dir: &TempDir, name: &str, kind: u8, body: &[u8]) -> PathBuf {
    let source = fixture(dir, &format!("src-{name}"), 1.0, Fixture::Flac { bits: 16 });
    let mut bytes = std::fs::read(source).expect("read");
    // The block after STREAMINFO (byte 4 is its header) takes over the
    // "last metadata block" flag if STREAMINFO had it.
    let was_last = bytes[4] & 0x80 != 0;
    bytes[4] &= 0x7F;
    let mut block = vec![kind | if was_last { 0x80 } else { 0 }];
    block.extend_from_slice(&u32::try_from(body.len()).expect("small").to_be_bytes()[1..]);
    block.extend_from_slice(body);
    bytes.splice(42..42, block);
    write(dir, name, &bytes)
}

fn picture(mime: &[u8], description: &[u8], data: &[u8]) -> Vec<u8> {
    let be = |n: usize| u32::try_from(n).expect("small").to_be_bytes();
    let mut body = be(3).to_vec();
    body.extend_from_slice(&be(mime.len()));
    body.extend_from_slice(mime);
    body.extend_from_slice(&be(description.len()));
    body.extend_from_slice(description);
    body.extend_from_slice(&[0; 16]);
    body.extend_from_slice(&be(data.len()));
    body.extend_from_slice(data);
    body
}

/// A cue sheet track: offset, number, and indices as (offset, number).
type CueTrack = (u64, u8, Vec<(u64, u8)>);

fn cuesheet(is_cd: bool, lead_in: u64, tracks: &[CueTrack]) -> Vec<u8> {
    let mut body = vec![0u8; 128];
    body.extend_from_slice(&lead_in.to_be_bytes());
    body.push(if is_cd { 0x80 } else { 0 });
    body.extend_from_slice(&[0; 258]);
    body.push(u8::try_from(tracks.len()).expect("few"));
    for (offset, number, indices) in tracks {
        body.extend_from_slice(&offset.to_be_bytes());
        body.push(*number);
        body.extend_from_slice(&[0; 12]);
        body.extend_from_slice(&[0; 14]);
        body.push(u8::try_from(indices.len()).expect("few"));
        for (index_offset, index_number) in indices {
            body.extend_from_slice(&index_offset.to_be_bytes());
            body.push(*index_number);
            body.extend_from_slice(&[0; 3]);
        }
    }
    body
}

#[test]
fn finds_illegal_flac_pictures() {
    let dir = TempDir::new().expect("dir");
    let ok = picture(b"image/png", "Cover \u{e9}".as_bytes(), b"data");
    let path = flac_with_block(&dir, "ok.flac", 6, &ok);
    assert_eq!(issues(&path), []);
    // A URL picture uses the MIME type "-->", which is printable ASCII.
    let url = flac_with_block(
        &dir,
        "url.flac",
        6,
        &picture(b"-->", b"", b"http://x/y.png"),
    );
    assert_eq!(issues(&url), []);

    let mime = flac_with_block(
        &dir,
        "mime.flac",
        6,
        &picture(b"image/\x01png", b"", b"data"),
    );
    assert_eq!(issues(&mime), [ImportIssue::BadFlacMetadata]);
    assert!(detail(&mime, ImportIssue::BadFlacMetadata).contains("MIME type"));
    let desc = flac_with_block(
        &dir,
        "desc.flac",
        6,
        &picture(b"image/png", &[0xFF, 0xFE], b"data"),
    );
    assert!(detail(&desc, ImportIssue::BadFlacMetadata).contains("description"));

    // The data length field disagrees with the block.
    let mut short = ok.clone();
    short.truncate(short.len() - 2);
    let short = flac_with_block(&dir, "short.flac", 6, &short);
    assert!(detail(&short, ImportIssue::BadFlacMetadata).contains("says its picture is 4 bytes"));
    let tiny = flac_with_block(&dir, "tiny.flac", 6, &[0, 0, 0, 3]);
    assert!(detail(&tiny, ImportIssue::BadFlacMetadata).contains("too short"));
}

#[test]
fn finds_illegal_flac_cue_sheets() {
    let dir = TempDir::new().expect("dir");
    let lead_in = 2 * 44_100;
    // A legal CD-DA sheet: lead-in of two seconds, track 1 with indices 0
    // and 1, and the lead-out as track 170 with none.
    let legal = cuesheet(
        true,
        lead_in,
        &[(0, 1, vec![(0, 0), (588, 1)]), (588 * 100, 170, vec![])],
    );
    assert_eq!(issues(&flac_with_block(&dir, "ok.flac", 5, &legal)), []);

    let cases: [(&str, Vec<u8>, &str); 7] = [
        (
            "short",
            cuesheet(true, 100, &[(0, 170, vec![])]),
            "lead-in shorter",
        ),
        (
            "lead",
            cuesheet(true, lead_in + 1, &[(0, 170, vec![])]),
            "588",
        ),
        ("none", cuesheet(false, 0, &[]), "no tracks"),
        (
            "leadout",
            cuesheet(true, lead_in, &[(0, 1, vec![(0, 1)])]),
            "lead-out isn't track 170",
        ),
        (
            "zero",
            cuesheet(false, 0, &[(0, 0, vec![(0, 1)]), (10, 255, vec![])]),
            "numbered 0",
        ),
        (
            "noindex",
            cuesheet(false, 0, &[(0, 1, vec![]), (10, 255, vec![])]),
            "without an index",
        ),
        (
            "count",
            cuesheet(false, 0, &[(0, 1, vec![(0, 1), (5, 3)]), (10, 255, vec![])]),
            "count up by 1",
        ),
    ];
    for (name, body, expect) in cases {
        let path = flac_with_block(&dir, &format!("{name}.flac"), 5, &body);
        let found = detail(&path, ImportIssue::BadFlacMetadata);
        assert!(found.contains(expect), "{name}: {found}");
    }
    // A block whose tracks don't fill it.
    let mut padded = legal.clone();
    padded.push(0);
    let padded = flac_with_block(&dir, "padded.flac", 5, &padded);
    assert!(detail(&padded, ImportIssue::BadFlacMetadata).contains("but the block is"));
}

#[test]
fn finds_illegal_vorbis_comment_fields() {
    let dir = TempDir::new().expect("dir");
    let block = |entries: &[&[u8]]| {
        let le = |n: usize| u32::try_from(n).expect("small").to_le_bytes();
        let mut body = le(3).to_vec();
        body.extend_from_slice(b"ref");
        body.extend_from_slice(&le(entries.len()));
        for entry in entries {
            body.extend_from_slice(&le(entry.len()));
            body.extend_from_slice(entry);
        }
        body
    };
    let fine = block(&["TITLE=Caf\u{e9}".as_bytes(), b"ARTIST=x", b"COMMENT="]);
    assert_eq!(issues(&flac_with_block(&dir, "fine.flac", 4, &fine)), []);

    let name = flac_with_block(&dir, "name.flac", 4, &block(&[b"TI\x01TLE=x"]));
    assert!(detail(&name, ImportIssue::BadFlacMetadata).contains("field name"));
    let tilde = flac_with_block(&dir, "tilde.flac", 4, &block(&[b"TI~TLE=x"]));
    assert!(detail(&tilde, ImportIssue::BadFlacMetadata).contains("field name"));
    // Latin-1 text written without conversion.
    let latin = flac_with_block(&dir, "latin.flac", 4, &block(&[b"TITLE=Caf\xe9"]));
    assert!(detail(&latin, ImportIssue::BadFlacMetadata).contains("isn't valid UTF-8"));
    // U+FFFF is well-formed UTF-8 that libFLAC refuses.
    let nonchar = flac_with_block(
        &dir,
        "nonchar.flac",
        4,
        &block(&["TITLE=\u{FFFF}".as_bytes()]),
    );
    assert_eq!(issues(&nonchar), [ImportIssue::BadFlacMetadata]);
}

/// Why trailing junk has no repair: the payload hash covers every byte up to
/// the first tag, so removing junk changes the hash, and a repair is only
/// kept when the hash is unchanged.
#[test]
fn the_payload_hash_covers_trailing_junk() {
    use crate::hash::hash_payload;

    let dir = TempDir::new().expect("dir");
    let audio = frames(HEADER_44K, 40);
    let clean = mp3(&dir, "clean.mp3", &[&info_frame(40), &audio]);
    let junk = mp3(
        &dir,
        "junk.mp3",
        &[&info_frame(40), &audio, b"leftover bytes"],
    );
    assert_ne!(
        hash_payload(&clean).expect("hash").hash,
        hash_payload(&junk).expect("hash").hash
    );
}

#[test]
fn flags_info_frames_that_traktor_and_rekordbox_read_differently() {
    let dir = TempDir::new().expect("dir");
    let audio = frames(HEADER_44K, 40);
    let lavf = info_frame_by(HEADER_44K, 417, 40, None, b"Lavf58.76.100");
    let path = mp3(&dir, "lavf.mp3", &[&lavf, &audio]);
    assert_eq!(issues(&path), [ImportIssue::AmbiguousFirstFrame]);
    let found = detail(&path, ImportIssue::AmbiguousFirstFrame);
    assert!(found.contains("Lavf") && found.contains("26 ms"), "{found}");
    assert!(found.contains("still import"), "{found}");
    // It isn't an import refusal, and nothing is offered to fix it.
    assert_eq!(
        ImportIssue::AmbiguousFirstFrame.severity(),
        overtone_model::ImportSeverity::Caution
    );
    assert!(plan_repair(&path).expect("plan").is_none());

    // No encoder named at all.
    let bare = info_frame_by(HEADER_44K, 417, 40, None, b"");
    let bare = mp3(&dir, "bare.mp3", &[&bare, &audio]);
    assert_eq!(issues(&bare), [ImportIssue::AmbiguousFirstFrame]);
    assert!(detail(&bare, ImportIssue::AmbiguousFirstFrame).contains("no encoder named"));

    // LAME's own frame, and a file with no Info frame, are fine.
    assert_eq!(
        issues(&mp3(&dir, "lame.mp3", &[&info_frame(40), &audio])),
        []
    );
    assert_eq!(issues(&mp3(&dir, "none.mp3", &[&audio])), []);
}

#[test]
fn finds_a_switch_between_mono_and_stereo() {
    let dir = TempDir::new().expect("dir");
    let with_mode = |mode: u8, count: usize| {
        let mut f = frames(HEADER_44K, count);
        for i in 0..count {
            f[i * 417 + 3] = mode;
        }
        f
    };
    // Joint stereo, stereo, and dual channel are all two channels.
    let two = mp3(
        &dir,
        "two.mp3",
        &[
            &with_mode(0x40, 10),
            &with_mode(0x00, 10),
            &with_mode(0x80, 10),
        ],
    );
    assert_eq!(issues(&two), []);
    let mono = mp3(
        &dir,
        "mono.mp3",
        &[&with_mode(0x00, 20), &with_mode(0xC0, 20)],
    );
    assert_eq!(issues(&mono), [ImportIssue::StreamChanges]);
    assert!(detail(&mono, ImportIssue::StreamChanges).contains("switches from stereo to mono"));
}

#[test]
fn finds_a_second_block_that_flac_allows_once() {
    let dir = TempDir::new().expect("dir");
    let comment = [0u8, 0, 0, 0, 0, 0, 0, 0];
    let one = flac_with_block(&dir, "one.flac", 4, &comment);
    assert_eq!(issues(&one), []);
    let mut bytes = std::fs::read(one).expect("read");
    let block: Vec<u8> = [4u8, 0, 0, 8].into_iter().chain(comment).collect();
    bytes.splice(42..42, block);
    let one = write(&dir, "two-comments.flac", &bytes);
    let found = detail(&one, ImportIssue::UnusualTag);
    assert!(found.contains("VORBIS_COMMENT blocks"), "{found}");
    assert_eq!(
        ImportIssue::UnusualTag.severity(),
        overtone_model::ImportSeverity::Caution
    );
    // A second STREAMINFO and a second seek table.
    let source = fixture(&dir, "src.flac", 1.0, Fixture::Flac { bits: 16 });
    let mut bytes = std::fs::read(source).expect("read");
    // A copy of STREAMINFO takes over the "last block" flag.
    let second = bytes[4..42].to_vec();
    bytes[4] &= 0x7F;
    bytes.splice(42..42, second);
    let twice = write(&dir, "twice.flac", &bytes);
    assert!(detail(&twice, ImportIssue::UnusualTag).starts_with("2 STREAMINFO blocks"));
    let table = [0xFF; 18];
    let first = flac_with_block(&dir, "t1.flac", 3, &table);
    let mut bytes = std::fs::read(first).expect("read");
    // Another seek table before the first, which keeps the "last block" flag.
    bytes.splice(42..42, [3u8, 0, 0, 18].into_iter().chain(table));
    let tables = write(&dir, "t2.flac", &bytes);
    assert!(detail(&tables, ImportIssue::UnusualTag).starts_with("2 SEEKTABLE blocks"));
}

/// Base64 for tests, with no line breaks.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

fn atom(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = u32::try_from(body.len() + 8)
        .expect("small")
        .to_be_bytes()
        .to_vec();
    out.extend_from_slice(&kind);
    out.extend_from_slice(body);
    out
}

/// The M4A fixture with Serato's `markers` tag added to its `moov` atom.
fn m4a_with_markers(dir: &TempDir, name: &str, payload: &[u8]) -> PathBuf {
    let mut value = b"application/octet-stream\0\0Serato Markers_\0".to_vec();
    value.extend_from_slice(payload);
    let item = atom(
        *b"----",
        &[
            atom(*b"mean", &[&[0u8; 4][..], b"com.serato.dj"].concat()),
            atom(*b"name", &[&[0u8; 4][..], b"markers"].concat()),
            atom(
                *b"data",
                &[&[0, 0, 0, 1, 0, 0, 0, 0][..], base64(&value).as_bytes()].concat(),
            ),
        ]
        .concat(),
    );
    let ilst = atom(*b"ilst", &item);
    let meta = atom(*b"meta", &[&[0u8; 4][..], &ilst].concat());
    let udta = atom(*b"udta", &meta);
    let mut bytes = std::fs::read(Path::new(FIXTURES).join("noise-aac-128k.m4a")).expect("read");
    // The fixture's moov atom follows its 28-byte ftyp atom.
    let size = u32::from_be_bytes(bytes[28..32].try_into().expect("size")) as usize;
    assert_eq!(&bytes[32..36], b"moov");
    let new_size = u32::try_from(size + udta.len()).expect("small");
    bytes[28..32].copy_from_slice(&new_size.to_be_bytes());
    bytes.splice(28 + size..28 + size, udta);
    write(dir, name, &bytes)
}

fn markers_payload(count: u32, entries: usize) -> Vec<u8> {
    let mut payload = vec![0x02, 0x05];
    payload.extend_from_slice(&count.to_be_bytes());
    payload.resize(6 + entries * 19 + 4, 0);
    payload
}

#[test]
fn checks_serato_markers_in_an_m4a() {
    let dir = TempDir::new().expect("dir");
    let good = m4a_with_markers(&dir, "good.m4a", &markers_payload(14, 14));
    assert_eq!(issues(&good), []);
    let short = m4a_with_markers(&dir, "short.m4a", &markers_payload(14, 10));
    assert_eq!(issues(&short), [ImportIssue::DamagedSeratoData]);
    assert!(detail(&short, ImportIssue::DamagedSeratoData).contains("marker count"));
    let mut wrong = markers_payload(14, 14);
    wrong[1] = 0x09;
    let wrong = m4a_with_markers(&dir, "wrong.m4a", &wrong);
    assert_eq!(issues(&wrong), [ImportIssue::DamagedSeratoData]);
}

/// An atom header that gives its size in 64 bits.
fn long_atom(kind: [u8; 4], size: u64) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 1];
    out.extend_from_slice(&kind);
    out.extend_from_slice(&size.to_be_bytes());
    out
}

#[test]
fn an_mp4_atom_size_that_overflows_is_truncated_not_endless() {
    let dir = TempDir::new().expect("tempdir");
    let mut bytes = b"\0\0\0\x10ftypM4A \0\0\0\0".to_vec();
    // From byte 16, this size ends at 2^64, which wraps to byte 0.
    bytes.extend(long_atom(*b"free", u64::MAX - 15));
    let path = write(&dir, "wrap.m4a", &bytes);
    assert!(issues(&path).contains(&ImportIssue::Truncated));

    // The same inside `moov`, where the walk reads the tags.
    let nested = long_atom(*b"udta", u64::MAX - 23);
    let mut bytes = b"\0\0\0\x10ftypM4A \0\0\0\0".to_vec();
    bytes.extend_from_slice(b"\0\0\0\x18moov");
    bytes.extend(nested);
    bytes.extend_from_slice(b"\0\0\0\x08mdat");
    let path = write(&dir, "nested.m4a", &bytes);
    assert!(!issues(&path).contains(&ImportIssue::Truncated));
}
