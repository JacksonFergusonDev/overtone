//! Tag layouts the writer used to refuse: unsynchronised and experimental
//! ID3v2 tags, WAV files with two ID3 chunks, and files lofty can't read
//! as a whole (a Beatport `UFID` frame, an empty `LIST` chunk).

mod common;

use std::path::Path;

use common::*;
use overtone_audio::AudioError;
use overtone_audio::tags::raw::{self, Container, RawFrame};
use overtone_audio::tags::{
    FieldEdit, WriteOutcome, check_writable, read_metadata, write_comment, write_fields,
};
use overtone_fs::ProtectedRoots;
use overtone_model::MetadataField;
use tempfile::TempDir;

fn roots() -> ProtectedRoots {
    ProtectedRoots::none()
}

fn comment(path: &Path) -> Option<String> {
    read_metadata(path).expect("read").tags.comment
}

/// A test-side copy of the unsynchronisation scheme, so the fixtures don't
/// depend on the code under test.
fn unsync(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, b) in bytes.iter().enumerate() {
        out.push(*b);
        if *b == 0xFF && bytes.get(i + 1).is_none_or(|n| *n == 0 || *n >= 0xE0) {
            out.push(0);
        }
    }
    out
}

/// Serato GEOB data with `FF` bytes that need unsynchronising.
fn serato_markers() -> Vec<u8> {
    geob("Serato Markers2", b"\x01\x01\xff\xe0\xff\x00\x10cue\xff")
}

fn traktor() -> Vec<u8> {
    priv_frame("TRAKTOR4", b"\xff\xfe\x00\x01qlist\xff")
}

/// A v2.4 frame stored unsynchronised with a data length indicator.
fn v24_unsync_frame(body: &[u8]) -> Vec<u8> {
    let mut out = synchsafe(body.len()).to_vec();
    out.extend_from_slice(&unsync(body));
    out
}

/// The frames of a v2.4 tag at the start of `bytes`, exactly as stored.
fn stored_v24_frames(bytes: &[u8]) -> Vec<(String, u16, Vec<u8>)> {
    let size = bytes[6..10]
        .iter()
        .fold(0usize, |acc, b| (acc << 7) | usize::from(*b));
    let mut pos = 10;
    let mut out = Vec::new();
    while pos + 10 <= 10 + size && bytes[pos] != 0 {
        let id = String::from_utf8_lossy(&bytes[pos..pos + 4]).into_owned();
        let len = bytes[pos + 4..pos + 8]
            .iter()
            .fold(0usize, |acc, b| (acc << 7) | usize::from(*b));
        let flags = u16::from_be_bytes([bytes[pos + 8], bytes[pos + 9]]);
        out.push((id, flags, bytes[pos + 10..pos + 10 + len].to_vec()));
        pos += 10 + len;
    }
    out
}

fn frames_except_comm(frames: &[RawFrame]) -> Vec<RawFrame> {
    frames.iter().filter(|f| f.id != "COMM").cloned().collect()
}

#[test]
fn unsynchronised_v24_tag_keeps_its_frames_byte_for_byte() {
    let dir = TempDir::new().expect("tempdir");
    let mut tag = id3_tag(
        4,
        &[
            ("TIT2", 0, text("Step Away")),
            ("COMM", 0, comm(*b"eng", "", "Speedy had it first!")),
            ("GEOB", 0x0003, v24_unsync_frame(&serato_markers())),
            ("PRIV", 0x0002, unsync(&traktor())),
            ("APIC", 0x0003, v24_unsync_frame(&apic())),
        ],
        256,
    );
    tag[5] = 0x80;
    let path = mp3(dir.path(), "unsync24.mp3", &tag);
    let before_stored = stored_v24_frames(&std::fs::read(&path).expect("read"));
    let before = raw::inspect(&path, Container::Mp3)
        .expect("walk")
        .id3v2
        .expect("tag");
    // The walker hands out decoded bodies.
    assert_eq!(before.frames[2].body, serato_markers());
    assert_eq!(before.frames[3].body, traktor());
    assert_eq!(before.frames[4].body, apic());
    let len = std::fs::metadata(&path).expect("stat").len();

    // Non-Latin-1 text becomes UTF-16 with an FF FE byte order mark, which
    // needs unsynchronising in this tag.
    write_comment(&roots(), &path, Some("Ünïcödé ✓ #warmup")).expect("write");
    assert_eq!(comment(&path).as_deref(), Some("Ünïcödé ✓ #warmup"));
    assert_eq!(std::fs::metadata(&path).expect("stat").len(), len);

    let bytes = std::fs::read(&path).expect("read");
    assert_eq!(bytes[5], 0x80, "the tag stays unsynchronised");
    let after_stored = stored_v24_frames(&bytes);
    let untouched = |frames: &[(String, u16, Vec<u8>)]| {
        frames
            .iter()
            .filter(|(id, _, _)| id != "COMM")
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(untouched(&after_stored), untouched(&before_stored));
    let (_, flags, body) = after_stored
        .iter()
        .find(|(id, _, _)| id == "COMM")
        .expect("comment");
    assert_eq!(*flags, 0x0002, "the new Comment is marked unsynchronised");
    assert!(body.windows(2).all(|w| !(w[0] == 0xFF && w[1] >= 0xE0)));

    let after = raw::inspect(&path, Container::Mp3)
        .expect("walk")
        .id3v2
        .expect("tag");
    assert_eq!(
        frames_except_comm(&after.frames),
        frames_except_comm(&before.frames)
    );
    // And back.
    write_comment(&roots(), &path, Some("Speedy had it first!")).expect("restore");
    assert_eq!(comment(&path).as_deref(), Some("Speedy had it first!"));
}

#[test]
fn unsynchronised_v24_field_write_updates_the_data_length() {
    let dir = TempDir::new().expect("tempdir");
    let mut album = vec![1, 0xFF, 0xFE];
    for unit in "Old Album".encode_utf16() {
        album.extend_from_slice(&unit.to_le_bytes());
    }
    let mut tag = id3_tag(
        4,
        &[
            ("TALB", 0x0003, v24_unsync_frame(&album)),
            ("GEOB", 0x0003, v24_unsync_frame(&serato_markers())),
        ],
        128,
    );
    tag[5] = 0x80;
    let path = mp3(dir.path(), "album.mp3", &tag);
    let edits = [FieldEdit {
        field: MetadataField::Album,
        value: Some("Nouvel Album ✓".into()),
    }];
    write_fields(&roots(), &path, &edits).expect("write");
    assert_eq!(
        read_metadata(&path).expect("read").tags.album.as_deref(),
        Some("Nouvel Album ✓")
    );
    let stored = stored_v24_frames(&std::fs::read(&path).expect("read"));
    let (_, flags, body) = stored.iter().find(|(id, _, _)| id == "TALB").expect("TALB");
    assert_eq!(*flags, 0x0003);
    let decoded_len = 1 + 2 + "Nouvel Album ✓".encode_utf16().count() * 2;
    assert_eq!(body[..4], synchsafe(decoded_len));
}

#[test]
fn unsynchronised_v23_tag_is_decoded_and_encoded_as_a_whole() {
    let dir = TempDir::new().expect("tempdir");
    let decoded = id3_tag(
        3,
        &[
            ("TIT2", 0, text("Title")),
            ("GEOB", 0, serato_markers()),
            ("PRIV", 0, traktor()),
            ("APIC", 0, apic()),
            ("COMM", 0, comm(*b"eng", "", "old")),
        ],
        64,
    );
    let mut tag = decoded[..10].to_vec();
    let body = unsync(&decoded[10..]);
    tag[5] = 0x80;
    tag[6..10].copy_from_slice(&synchsafe(body.len()));
    tag.extend_from_slice(&body);
    let path = mp3(dir.path(), "unsync23.mp3", &tag);
    let before = raw::inspect(&path, Container::Mp3)
        .expect("walk")
        .id3v2
        .expect("tag");
    assert_eq!(before.frames[1].body, serato_markers());

    write_comment(&roots(), &path, Some("new #vibe")).expect("write");
    assert_eq!(comment(&path).as_deref(), Some("new #vibe"));
    let bytes = std::fs::read(&path).expect("read");
    assert_eq!(bytes[3], 3);
    assert_eq!(bytes[5], 0x80);
    // The stored bytes of the frames before the Comment are unchanged.
    let comm_at = decoded[10..]
        .windows(4)
        .position(|w| w == b"COMM")
        .expect("COMM");
    let prefix_end = 10 + unsync(&decoded[10..10 + comm_at]).len();
    assert_eq!(bytes[10..prefix_end], tag[10..prefix_end]);
    let after = raw::inspect(&path, Container::Mp3)
        .expect("walk")
        .id3v2
        .expect("tag");
    assert_eq!(
        frames_except_comm(&after.frames),
        frames_except_comm(&before.frames)
    );
}

#[test]
fn experimental_tag_is_written_with_its_header_flag_kept() {
    let dir = TempDir::new().expect("tempdir");
    let mut tag = id3_tag(
        3,
        &[
            ("GEOB", 0, serato_markers()),
            ("PRIV", 0, traktor()),
            ("APIC", 0, apic()),
            ("COMM", 0, comm(*b"eng", "", " /* Piano / Energetic */")),
        ],
        64,
    );
    tag[5] = 0x20;
    let path = mp3(dir.path(), "experimental.mp3", &tag);
    write_comment(&roots(), &path, Some("Piano #warmup")).expect("write");
    assert_eq!(comment(&path).as_deref(), Some("Piano #warmup"));
    let bytes = std::fs::read(&path).expect("read");
    assert_eq!(bytes[5], 0x20);
    // Everything before the Comment frame is byte-identical.
    let comm_at = tag.windows(4).position(|w| w == b"COMM").expect("COMM");
    assert_eq!(bytes[..comm_at], tag[..comm_at]);
}

/// A WAV laid out like the ones Serato and Mixed In Key or SoundSwitch both
/// tagged: an `ID3 ` v2.4 chunk from the other tool, then Serato's `id3 `
/// v2.3 chunk with its GEOBs.
fn two_chunk_wav(dir: &Path, name: &str, first_comment: Option<&str>) -> std::path::PathBuf {
    let mut first_frames = vec![
        ("TIT2", 0, text("Backside Boys")),
        ("TKEY", 0, text("6A")),
        ("GEOB", 0, geob("CuePoints", b"eyJhbGdvcml0aG0iOjF9")),
    ];
    if let Some(text) = first_comment {
        first_frames.push(("COMM", 0, comm(*b"eng", "", text)));
    }
    let first = id3_tag(4, &first_frames, 100);
    let second = id3_tag(
        3,
        &[
            ("TIT2", 0, text("Backside Boys")),
            ("TKEY", 0, text("Gm")),
            ("GEOB", 0, serato_markers()),
            (
                "GEOB",
                0,
                geob("Serato BeatGrid", b"\x01\x00\x00\x00\x00\x01"),
            ),
            ("PRIV", 0, traktor()),
            ("APIC", 0, apic()),
            ("COMM", 0, comm(*b"eng", "", "old")),
        ],
        100,
    );
    iff_with_chunks(
        dir,
        name,
        false,
        &[
            (b"ID3 ", first),
            (b"id3 ", second),
            (b"cue ", vec![0, 0, 0, 0]),
        ],
    )
}

fn both_tags(path: &Path) -> (Vec<RawFrame>, Vec<RawFrame>) {
    let layout = raw::inspect(path, Container::Wav).expect("walk");
    (
        layout.id3v2.expect("first").frames,
        layout.second_id3v2.expect("second").frames,
    )
}

fn chunk_ids(path: &Path) -> Vec<String> {
    raw::inspect(path, Container::Wav)
        .expect("walk")
        .iff
        .expect("chunks")
        .chunks
        .iter()
        .map(raw::IffChunk::id_str)
        .collect()
}

#[test]
fn wav_with_two_id3_chunks_gets_the_comment_in_both() {
    let dir = TempDir::new().expect("tempdir");
    let path = two_chunk_wav(dir.path(), "two.wav", None);
    assert!(check_writable(&path).is_ok());
    let (first, second) = both_tags(&path);
    let ids = chunk_ids(&path);
    let len = std::fs::metadata(&path).expect("stat").len();

    write_comment(&roots(), &path, Some("8A #warmup")).expect("write");
    assert_eq!(comment(&path).as_deref(), Some("8A #warmup"));
    assert_eq!(chunk_ids(&path), ids);
    assert_eq!(std::fs::metadata(&path).expect("stat").len(), len);
    let (first_after, second_after) = both_tags(&path);
    assert_eq!(frames_except_comm(&first_after), frames_except_comm(&first));
    assert_eq!(
        frames_except_comm(&second_after),
        frames_except_comm(&second)
    );
    for frames in [&first_after, &second_after] {
        let texts: Vec<String> = frames
            .iter()
            .filter_map(RawFrame::comment)
            .map(|(_, text)| text)
            .collect();
        assert_eq!(texts, ["8A #warmup"]);
    }
    assert_eq!(
        write_comment(&roots(), &path, Some("8A #warmup")).expect("again"),
        WriteOutcome::Unchanged
    );

    write_comment(&roots(), &path, None).expect("remove");
    assert_eq!(comment(&path), None);
    let (first_after, second_after) = both_tags(&path);
    assert_eq!(first_after, first);
    assert_eq!(
        frames_except_comm(&second_after),
        frames_except_comm(&second)
    );
    assert!(second_after.iter().all(|f| f.id != "COMM"));
}

#[test]
fn wav_with_two_id3_chunks_gets_fields_in_both() {
    let dir = TempDir::new().expect("tempdir");
    let path = two_chunk_wav(dir.path(), "fields.wav", Some("mik"));
    let (first, second) = both_tags(&path);
    let edits = [
        FieldEdit {
            field: MetadataField::Key,
            value: Some("Gm".into()),
        },
        FieldEdit {
            field: MetadataField::Title,
            value: Some("Backside Boys 2024".into()),
        },
    ];
    write_fields(&roots(), &path, &edits).expect("write");
    let tags = read_metadata(&path).expect("read").tags;
    assert_eq!(tags.key.as_deref(), Some("Gm"));
    assert_eq!(tags.title.as_deref(), Some("Backside Boys 2024"));
    let keep = |frames: &[RawFrame]| {
        frames
            .iter()
            .filter(|f| !matches!(f.id.as_str(), "TKEY" | "TIT2"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let (first_after, second_after) = both_tags(&path);
    assert_eq!(keep(&first_after), keep(&first));
    assert_eq!(keep(&second_after), keep(&second));
    for frames in [&first_after, &second_after] {
        let title = frames.iter().find(|f| f.id == "TIT2").expect("title");
        assert_eq!(
            raw::decode_text_frame(title),
            Some(vec!["Backside Boys 2024".to_string()])
        );
    }
}

#[test]
fn wav_with_three_id3_chunks_is_still_refused() {
    let dir = TempDir::new().expect("tempdir");
    let tag = id3_tag(3, &[("TIT2", 0, text("a"))], 0);
    let path = iff_with_chunks(
        dir.path(),
        "three.wav",
        false,
        &[
            (b"ID3 ", tag.clone()),
            (b"id3 ", tag.clone()),
            (b"ID3 ", tag),
        ],
    );
    let before = std::fs::read(&path).expect("read");
    let err = write_comment(&roots(), &path, Some("#x")).expect_err("refuse");
    assert!(matches!(err, AudioError::WriteRefused { .. }), "{err}");
    assert!(err.to_string().contains("3 ID3 chunks"), "{err}");
    assert_eq!(std::fs::read(&path).expect("read"), before);
}

#[test]
fn mp3_with_an_empty_ufid_owner_is_read_and_written() {
    let dir = TempDir::new().expect("tempdir");
    let tag = id3_tag(
        4,
        &[
            ("TIT2", 0, text("Hard Goin")),
            ("GEOB", 0, serato_markers()),
            ("UFID", 0, b"\x00\x03track-4898618".to_vec()),
            ("COMM", 0, comm(*b"eng", "", "Purchased at Beatport.com")),
        ],
        64,
    );
    let path = mp3(dir.path(), "ufid.mp3", &tag);
    let tags = read_metadata(&path).expect("read").tags;
    assert_eq!(tags.title.as_deref(), Some("Hard Goin"));
    assert_eq!(tags.comment.as_deref(), Some("Purchased at Beatport.com"));

    write_comment(&roots(), &path, Some("#warmup")).expect("write");
    assert_eq!(comment(&path).as_deref(), Some("#warmup"));
    let bytes = std::fs::read(&path).expect("read");
    let comm_at = tag.windows(4).position(|w| w == b"COMM").expect("COMM");
    assert_eq!(bytes[..comm_at], tag[..comm_at], "UFID and GEOB untouched");
}

#[test]
fn wav_with_an_empty_list_chunk_is_read_and_written() {
    let dir = TempDir::new().expect("tempdir");
    let tag = id3_tag(
        3,
        &[
            ("TIT2", 0, text("Tokyo Drift")),
            ("GEOB", 0, serato_markers()),
            ("COMM", 0, comm(*b"eng", "", "old")),
        ],
        64,
    );
    let path = iff_with_chunks(
        dir.path(),
        "list.wav",
        false,
        &[(b"LIST", Vec::new()), (b"id3 ", tag)],
    );
    let tags = read_metadata(&path).expect("read").tags;
    assert_eq!(tags.title.as_deref(), Some("Tokyo Drift"));
    assert_eq!(tags.comment.as_deref(), Some("old"));
    let ids = chunk_ids(&path);

    write_comment(&roots(), &path, Some("new #vibe")).expect("write");
    assert_eq!(comment(&path).as_deref(), Some("new #vibe"));
    assert_eq!(chunk_ids(&path), ids);
    let after = raw::inspect(&path, Container::Wav)
        .expect("walk")
        .id3v2
        .expect("tag");
    assert!(after.frames.iter().any(|f| f.body == serato_markers()));
}
