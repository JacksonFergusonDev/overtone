//! Restoring originals byte for byte in MP3, WAV, AIFF, and FLAC files.
//! M4A's are in `write_m4a.rs`.

mod common;

use std::fs;
use std::path::Path;

use common::*;
use overtone_audio::tags::raw::{self, Container};
use overtone_audio::tags::{
    FieldEdit, Original, Restored, WriteOutcome, capture_original, read_metadata,
    restore_originals, shown_value, write_comment, write_fields,
};
use overtone_fs::ProtectedRoots;
use overtone_model::MetadataField as F;
use tempfile::TempDir;

/// What each test writes over, clearing what has no value.
const WRITES: [(F, Option<&str>); 10] = [
    (F::Title, Some("New title")),
    (F::Artist, Some("New artist")),
    (F::Year, Some("1987")),
    (F::Bpm, Some("128")),
    (F::Label, None),
    (F::Genre, Some("Jungle")),
    (F::ReleaseDate, Some("1987-02-03")),
    (F::TrackNumber, Some("5")),
    (F::Grouping, Some("Rollers")),
    (F::Key, None),
];

fn roots() -> ProtectedRoots {
    ProtectedRoots::none()
}

/// What the library records before a write, through its stored text.
fn capture(path: &Path) -> Vec<Original> {
    WRITES
        .iter()
        .map(|(field, _)| *field)
        .chain([F::Comment])
        .map(|field| {
            let original = capture_original(path, field).expect("capture");
            Original::decode(&original.encode()).expect("decode")
        })
        .collect()
}

fn write_over(path: &Path) {
    let edits: Vec<FieldEdit> = WRITES
        .iter()
        .map(|(field, value)| FieldEdit {
            field: *field,
            value: value.map(str::to_string),
        })
        .collect();
    let outcome = write_fields(&roots(), path, &edits).expect("write");
    assert!(matches!(outcome, WriteOutcome::Written(_)));
    write_comment(&roots(), path, Some("new comment")).expect("comment");
}

fn restore(path: &Path, originals: &[Original]) -> Restored {
    restore_originals(&roots(), path, originals).expect("restore")
}

/// The first and second ID3 tags' frames, as `(id, flags, body)`.
fn frames(path: &Path, container: Container) -> Vec<Vec<(String, u16, Vec<u8>)>> {
    let layout = raw::inspect(path, container).expect("walk");
    [layout.id3v2, layout.second_id3v2]
        .into_iter()
        .flatten()
        .map(|tag| {
            tag.frames
                .into_iter()
                .map(|f| (f.id, f.flags, f.body))
                .collect()
        })
        .collect()
}

fn entries(path: &Path) -> Vec<String> {
    raw::inspect(path, Container::Flac)
        .expect("walk")
        .flac
        .expect("flac")
        .vorbis_comment()
        .expect("parse")
        .expect("block")
        .entries
        .iter()
        .map(|e| String::from_utf8_lossy(e).into_owned())
        .collect()
}

fn utf8(value: &str) -> Vec<u8> {
    let mut body = vec![3];
    body.extend_from_slice(value.as_bytes());
    body
}

fn txxx(description: &str, value: &str) -> Vec<u8> {
    let mut body = text(description);
    body.push(0);
    body.extend_from_slice(value.as_bytes());
    body
}

/// Values the scanner reads as something shorter, or as several joined.
fn awkward_v24() -> Vec<(&'static str, u16, Vec<u8>)> {
    vec![
        ("TIT2", 0, utf8("  Spaced  ")),
        ("TPE1", 0, utf8("One\0Two")),
        ("TDRC", 0, utf8("2015-06-04T07:00:00")),
        ("TBPM", 0, text(" 174.00 ")),
        ("TPUB", 0, text("Metalheadz")),
        ("TCON", 0, text("")),
        ("TXXX", 0, txxx("releasedate", "2015-06-04T07:00:00Z")),
        ("TRCK", 0, text("03/12")),
        ("TIT1", 0, text("Work ")),
        ("COMM", 0, comm(*b"eng", "iTunNORM", " 000")),
        ("COMM", 0, comm(*b"XXX", "", "  ")),
        ("GEOB", 0, geob("Serato Markers2", b"\x01\x02")),
        ("TKEY", 0, text("8A ")),
    ]
}

fn awkward_v23() -> Vec<(&'static str, u16, Vec<u8>)> {
    vec![
        ("TYER", 0, text("2015 ")),
        ("TORY", 0, text("1999")),
        ("TIT2", 0, text("  Spaced  ")),
        ("TPE1", 0, text("One / Two")),
        ("TBPM", 0, text("174.00")),
        ("TXXX", 0, txxx("RELEASEDATE", "2015-06-04T07:00:00Z")),
        ("COMM", 0, comm(*b"eng", "", "8A - 6 ")),
    ]
}

#[test]
fn mp3_originals_come_back_byte_for_byte() {
    for (major, awkward) in [(4, awkward_v24()), (3, awkward_v23())] {
        let dir = TempDir::new().expect("tempdir");
        let path = mp3(dir.path(), "a.mp3", &id3_tag(major, &awkward, 2048));
        let original = fs::read(&path).expect("read");
        let originals = capture(&path);
        write_over(&path);
        let done = restore(&path, &originals);
        assert!(matches!(done.outcome, WriteOutcome::Written(_)));
        assert_eq!(done.skipped, []);
        assert_eq!(fs::read(&path).expect("read"), original, "ID3v2.{major}");
        assert_eq!(
            restore(&path, &originals).outcome,
            WriteOutcome::Unchanged,
            "nothing left to put back"
        );
    }
}

#[test]
fn wav_and_aiff_originals_come_back() {
    for aiff in [false, true] {
        let dir = TempDir::new().expect("tempdir");
        let id: &[u8; 4] = b"ID3 ";
        let path = iff_with_chunks(
            dir.path(),
            if aiff { "a.aiff" } else { "a.wav" },
            aiff,
            &[(id, id3_tag(4, &awkward_v24(), 2048))],
        );
        let container = if aiff {
            Container::Aiff
        } else {
            Container::Wav
        };
        let original = fs::read(&path).expect("read");
        let before = frames(&path, container);
        let originals = capture(&path);
        write_over(&path);
        assert_ne!(frames(&path, container), before);
        restore(&path, &originals);
        assert_eq!(frames(&path, container), before);
        assert_eq!(fs::read(&path).expect("read"), original);
    }
}

#[test]
fn a_wav_with_two_tags_gets_both_back() {
    let dir = TempDir::new().expect("tempdir");
    let second = vec![
        ("TIT2", 0, text("Serato's title ")),
        ("TBPM", 0, text("87.00")),
    ];
    let path = iff_with_chunks(
        dir.path(),
        "two.wav",
        false,
        &[
            (b"ID3 ", id3_tag(4, &awkward_v24(), 2048)),
            (b"id3 ", id3_tag(3, &second, 2048)),
        ],
    );
    let original = fs::read(&path).expect("read");
    let originals = capture(&path);
    write_over(&path);
    restore(&path, &originals);
    assert_eq!(fs::read(&path).expect("read"), original);
}

#[test]
fn flac_originals_come_back_byte_for_byte() {
    let dir = TempDir::new().expect("tempdir");
    let block = vorbis_block(
        "vendor",
        &[
            "title=  Spaced  ",
            "DATE=2015-06-04T07:00:00Z",
            "ARTIST=One",
            "SERATO_MARKERS_V2=keep",
            "ARTIST=Two",
            "BPM= 174.00 ",
            "LABEL=A",
            "Publisher=B",
            "ORGANIZATION=C",
            "GENRE=",
            "RELEASEDATE=2015-06-04T07:00:00Z",
            "TRACKNUMBER=3",
            "TRACKTOTAL=12",
            "YEAR=1999",
            "COMMENT=  ",
            "KEY=8A ",
        ],
    );
    let path = flac_with_blocks(dir.path(), "a.flac", &[(4, block), (1, vec![0; 512])]);
    let original = fs::read(&path).expect("read");
    let before = entries(&path);
    let originals = capture(&path);
    write_over(&path);
    assert_ne!(entries(&path), before);
    restore(&path, &originals);
    assert_eq!(entries(&path), before);
    assert_eq!(fs::read(&path).expect("read"), original);
}

#[test]
fn fields_that_were_absent_are_removed() {
    let dir = TempDir::new().expect("tempdir");
    let block = vorbis_block("vendor", &["SERATO_MARKERS_V2=keep"]);
    let flac = flac_with_blocks(dir.path(), "a.flac", &[(4, block), (1, vec![0; 512])]);
    let original = fs::read(&flac).expect("read");
    let originals = capture(&flac);
    write_over(&flac);
    restore(&flac, &originals);
    assert_eq!(fs::read(&flac).expect("read"), original);

    // A file without an ID3 tag keeps the empty one the write added.
    let mp3 = write(dir.path(), "a.mp3", &mpeg_frames(60));
    let originals = capture(&mp3);
    write_over(&mp3);
    restore(&mp3, &originals);
    assert_eq!(frames(&mp3, Container::Mp3), [Vec::new()]);
    let tags = read_metadata(&mp3).expect("read").tags;
    assert_eq!(tags, overtone_model::TrackTags::default());
}

#[test]
fn a_tag_converted_to_another_version_is_reported() {
    let dir = TempDir::new().expect("tempdir");
    let path = mp3(dir.path(), "a.mp3", &id3_tag(4, &awkward_v24(), 2048));
    let originals = [
        capture_original(&path, F::Title).expect("title"),
        capture_original(&path, F::Isrc).expect("isrc"),
    ];
    let converted = id3_tag(3, &[("TIT2", 0, text("New")), ("TSRC", 0, text("X"))], 64);
    let path = mp3(dir.path(), "a.mp3", &converted);
    let done = restore(&path, &originals);
    // There was no ISRC, which any tag version can hold.
    assert!(matches!(done.outcome, WriteOutcome::Written(_)));
    let [(field, reason)] = done.skipped.as_slice() else {
        panic!("{:?}", done.skipped);
    };
    assert_eq!(*field, F::Title);
    assert!(reason.contains("ID3v2.4 to ID3v2.3"), "{reason}");
    let tags = read_metadata(&path).expect("read").tags;
    assert_eq!((tags.title.as_deref(), tags.isrc), (Some("New"), None));
}

#[test]
fn values_the_scanner_reads_nothing_from_still_show() {
    let dir = TempDir::new().expect("tempdir");
    let block = vorbis_block("vendor", &["DATE=June 2015", "BPM=0", "GENRE=  "]);
    let flac = flac_with_blocks(dir.path(), "a.flac", &[(4, block)]);
    let tag = id3_tag(
        3,
        &[("TYER", 0, text("June")), ("TBPM", 0, text("fast"))],
        64,
    );
    let mp3 = mp3(dir.path(), "a.mp3", &tag);
    for (path, year, bpm) in [(&flac, "June 2015", "0"), (&mp3, "June", "fast")] {
        assert_eq!(read_metadata(path).expect("read").tags.year, None);
        assert_eq!(shown_value(path, F::Year, None).as_deref(), Some(year));
        assert_eq!(shown_value(path, F::Bpm, None).as_deref(), Some(bpm));
        assert_eq!(shown_value(path, F::Genre, None), None);
        assert_eq!(shown_value(path, F::Isrc, None), None);
        assert_eq!(
            shown_value(path, F::Year, Some("2000".into())).as_deref(),
            Some("2000")
        );
    }
}
