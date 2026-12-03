//! Cues, loops, and beatgrids must read the same before and after Overtone
//! writes a Comment or other tag fields.

use std::path::{Path, PathBuf};

use overtone_audio::tags::{FieldEdit, WriteOutcome, write_comment, write_fields};
use overtone_fs::ProtectedRoots;
use overtone_model::MetadataField;
use overtone_sync_serato::{SeratoTags, read_serato_tags};
use overtone_testkit::{Fixture, Signal, write_fixture};
use tempfile::TempDir;

fn fixture_tag() -> Vec<u8> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/tags/geob_serato.id3");
    std::fs::read(path).expect("geob_serato fixture")
}

fn mpeg_frames(count: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..count {
        let mut frame = vec![0u8; 417];
        frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x64]);
        frame[200] = u8::try_from(i % 251).expect("byte");
        out.extend_from_slice(&frame);
    }
    out
}

fn mp3_with_serato(dir: &Path) -> PathBuf {
    let mut bytes = fixture_tag();
    bytes.extend_from_slice(&mpeg_frames(60));
    let path = dir.join("serato.mp3");
    std::fs::write(&path, bytes).expect("write");
    path
}

fn roots() -> ProtectedRoots {
    ProtectedRoots::none()
}

fn assert_same(before: &SeratoTags, after: &SeratoTags) {
    assert_eq!(before, after);
}

#[test]
fn the_id3_fixture_parses_into_cues_and_a_beatgrid() {
    let dir = TempDir::new().expect("tempdir");
    let tags = read_serato_tags(&mp3_with_serato(dir.path())).expect("read");
    assert!(tags.issues.is_empty(), "{:?}", tags.issues);
    assert!(tags.markers2.is_some(), "Markers2");
    assert!(tags.beatgrid.is_some(), "BeatGrid");
    assert!(tags.legacy_markers.is_some(), "Markers_");
}

#[test]
fn a_comment_write_leaves_serato_cues_and_beatgrid_identical() {
    let dir = TempDir::new().expect("tempdir");
    let path = mp3_with_serato(dir.path());
    let before = read_serato_tags(&path).expect("read");
    assert!(before.has_serato_data());

    let outcome = write_comment(&roots(), &path, Some("8A - Energy 6 #warmup")).expect("write");
    assert!(matches!(outcome, WriteOutcome::Written(_)));
    assert_same(&before, &read_serato_tags(&path).expect("read after"));

    let outcome = write_comment(&roots(), &path, None).expect("remove");
    assert!(matches!(outcome, WriteOutcome::Written(_)));
    assert_same(
        &before,
        &read_serato_tags(&path).expect("read after removal"),
    );
}

#[test]
fn a_field_write_leaves_serato_cues_and_beatgrid_identical() {
    let dir = TempDir::new().expect("tempdir");
    let path = mp3_with_serato(dir.path());
    let before = read_serato_tags(&path).expect("read");
    let edits = [
        FieldEdit {
            field: MetadataField::Title,
            value: Some("A longer title than before".into()),
        },
        FieldEdit {
            field: MetadataField::Label,
            value: Some("Rhythm Section".into()),
        },
        FieldEdit {
            field: MetadataField::Year,
            value: Some("2024".into()),
        },
    ];
    let outcome = write_fields(&roots(), &path, &edits).expect("write fields");
    assert!(matches!(outcome, WriteOutcome::Written(_)));
    assert_same(&before, &read_serato_tags(&path).expect("read after"));
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let mut acc = 0u32;
        for (i, b) in chunk.iter().enumerate() {
            acc |= u32::from(*b) << (16 - 8 * i);
        }
        for i in 0..=chunk.len() {
            out.push(char::from(ALPHABET[((acc >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

fn be24(n: usize) -> [u8; 3] {
    let bytes = u32::try_from(n).expect("small").to_be_bytes();
    [bytes[1], bytes[2], bytes[3]]
}

/// A FLAC with Serato's base64 Vorbis fields, as Serato writes them.
fn flac_with_serato(dir: &Path) -> PathBuf {
    let path = dir.join("serato.flac");
    let signal = Signal {
        seconds: 0.25,
        ..Signal::cd(16_000.0)
    };
    write_fixture(&path, &signal, Fixture::Flac { bits: 16 }).expect("fixture");
    let bytes = std::fs::read(&path).expect("read");
    let streaminfo_len =
        usize::from(bytes[5]) << 16 | usize::from(bytes[6]) << 8 | usize::from(bytes[7]);
    let streaminfo = bytes[8..8 + streaminfo_len].to_vec();
    // Skip the generated metadata blocks to reach the audio frames.
    let mut pos = 4;
    loop {
        let last = bytes[pos] & 0x80 != 0;
        let len = usize::from(bytes[pos + 1]) << 16
            | usize::from(bytes[pos + 2]) << 8
            | usize::from(bytes[pos + 3]);
        pos += 4 + len;
        if last {
            break;
        }
    }

    let mut cue = vec![0u8, 2];
    cue.extend_from_slice(&90_500u32.to_be_bytes());
    cue.extend_from_slice(&[0, 0xcc, 0x88, 0, 0, 0]);
    cue.extend_from_slice(b"Drop\0");
    let mut inner = vec![1u8, 1];
    inner.extend_from_slice(b"CUE\0");
    inner.extend_from_slice(&u32::try_from(cue.len()).expect("small").to_be_bytes());
    inner.extend_from_slice(&cue);
    inner.push(0);
    let mut markers2 = vec![1u8, 1];
    markers2.extend_from_slice(base64(&inner).as_bytes());
    let mut grid = vec![1u8, 0, 0, 0, 0, 1];
    grid.extend_from_slice(&0.25f32.to_be_bytes());
    grid.extend_from_slice(&126.0f32.to_be_bytes());
    grid.push(0x37);
    let wrap = |name: &str, data: &[u8]| {
        let mut raw = b"application/octet-stream\0\0".to_vec();
        raw.extend_from_slice(name.as_bytes());
        raw.push(0);
        raw.extend_from_slice(data);
        base64(&raw)
    };
    let entries = [
        "TITLE=Before".to_string(),
        "COMMENT=old".to_string(),
        format!("SERATO_MARKERS_V2={}", wrap("Serato Markers2", &markers2)),
        format!("SERATO_BEATGRID={}", wrap("Serato BeatGrid", &grid)),
    ];
    let mut vorbis = Vec::new();
    vorbis.extend_from_slice(&6u32.to_le_bytes());
    vorbis.extend_from_slice(b"vendor");
    vorbis.extend_from_slice(&u32::try_from(entries.len()).expect("small").to_le_bytes());
    for entry in &entries {
        vorbis.extend_from_slice(&u32::try_from(entry.len()).expect("small").to_le_bytes());
        vorbis.extend_from_slice(entry.as_bytes());
    }
    let mut out = b"fLaC".to_vec();
    out.push(0);
    out.extend_from_slice(&be24(streaminfo.len()));
    out.extend_from_slice(&streaminfo);
    out.push(0x80 | 4);
    out.extend_from_slice(&be24(vorbis.len()));
    out.extend_from_slice(&vorbis);
    out.extend_from_slice(&bytes[pos..]);
    std::fs::write(&path, out).expect("write");
    path
}

#[test]
fn a_flac_comment_write_leaves_serato_data_identical() {
    let dir = TempDir::new().expect("tempdir");
    let path = flac_with_serato(dir.path());
    let before = read_serato_tags(&path).expect("read");
    assert!(before.issues.is_empty(), "{:?}", before.issues);
    let markers2 = before.markers2.as_ref().expect("Markers2");
    assert_eq!(markers2.cues[0].name, "Drop");
    assert_eq!(markers2.cues[0].position_ms, 90_500);
    assert_eq!(
        before.beatgrid.as_ref().expect("BeatGrid").first_bpm(),
        Some(126.0)
    );

    let outcome = write_comment(
        &roots(),
        &path,
        Some("a much longer comment than the old one #peak"),
    )
    .expect("write");
    assert!(matches!(outcome, WriteOutcome::Written(_)));
    assert_same(&before, &read_serato_tags(&path).expect("read after"));
}
