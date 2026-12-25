//! Restoring originals byte for byte in MP3, WAV, AIFF, and FLAC files.
//! M4A's are in `write_m4a.rs`.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::*;
use overtone_audio::tags::raw::{self, Container};
use overtone_audio::tags::{
    FieldEdit, FieldState, Original, Restored, WriteOutcome, capture_fields, read_metadata,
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

/// What the library looks at before a write.
fn capture(path: &Path) -> Vec<FieldState> {
    let fields: Vec<F> = WRITES
        .iter()
        .map(|(field, _)| *field)
        .chain([F::Comment])
        .collect();
    capture_fields(path, &fields).expect("capture")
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

/// Records the writes made since `before`, then undoes them.
fn restore(path: &Path, before: &[FieldState]) -> Restored {
    let done = restore_originals(&roots(), path, &recorded(path, before)).expect("restore");
    assert_eq!((&done.kept[..], &done.by_value[..]), (&[][..], &[][..]));
    done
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

/// Overtone's record of its writes to one file, kept as the library keeps it.
#[derive(Default)]
struct Record(Vec<Original>);

impl Record {
    fn write(&mut self, path: &Path, edits: &[(F, Option<&str>)]) {
        let fields: Vec<F> = edits.iter().map(|(field, _)| *field).collect();
        let before = capture_fields(path, &fields).expect("capture");
        let edits: Vec<FieldEdit> = edits
            .iter()
            .map(|(field, value)| FieldEdit {
                field: *field,
                value: value.map(str::to_string),
            })
            .collect();
        write_fields(&roots(), path, &edits).expect("write");
        let after = capture_fields(path, &fields).expect("capture");
        for (before, after) in before.iter().zip(&after) {
            let field = before.field();
            let at = self.0.iter().position(|o| o.field() == field);
            let mut original = at.map_or_else(|| Original::new(field), |at| self.0.remove(at));
            original.record(before, after);
            self.0
                .push(Original::decode(&original.encode()).expect("decode"));
        }
    }

    fn restore(&self, path: &Path) -> Restored {
        restore_originals(&roots(), path, &self.0).expect("restore")
    }
}

fn flac(dir: &Path, values: &[&str]) -> PathBuf {
    let block = vorbis_block("vendor", values);
    flac_with_blocks(dir, "a.flac", &[(4, block), (1, vec![0; 512])])
}

/// Another program rewriting the Vorbis comment.
fn retag(path: &Path, change: impl FnOnce(&mut Vec<String>)) {
    let mut values = entries(path);
    change(&mut values);
    let values: Vec<&str> = values.iter().map(String::as_str).collect();
    flac(path.parent().expect("folder"), &values);
}

type Frames = Vec<(String, u16, Vec<u8>)>;

/// Another program rewriting an MP3's ID3 tag as version `major`.
fn retag_mp3(path: &Path, major: u8, change: impl FnOnce(&mut Frames)) {
    let mut all = frames(path, Container::Mp3).remove(0);
    change(&mut all);
    let all: Vec<(&str, u16, Vec<u8>)> = all
        .iter()
        .map(|(id, flags, body)| (id.as_str(), *flags, body.clone()))
        .collect();
    let name = path.file_name().and_then(|n| n.to_str()).expect("name");
    mp3(
        path.parent().expect("folder"),
        name,
        &id3_tag(major, &all, 512),
    );
}

fn set_frame(frames: &mut Frames, id: &str, body: Vec<u8>) {
    match frames.iter_mut().find(|f| f.0 == id) {
        Some(frame) => frame.2 = body,
        None => frames.push((id.to_string(), 0, body)),
    }
}

fn kept(done: &Restored) -> Vec<(F, &str)> {
    done.kept
        .iter()
        .map(|(field, reason)| (*field, reason.as_str()))
        .collect()
}

#[test]
fn entries_overtone_never_wrote_are_left_alone() {
    let dir = TempDir::new().expect("tempdir");
    let path = flac(dir.path(), &["LABEL=Old", "DATE=2000", "ORIGINALDATE=1990"]);
    let mut record = Record::default();
    record.write(&path, &[(F::Label, Some("Mine")), (F::Year, Some("2015"))]);
    retag(&path, |values| {
        values.retain(|v| v != "ORIGINALDATE=1990");
        values.extend(["ORIGINALDATE=1991".into(), "ORGANIZATION=Theirs".into()]);
        values.push("YEAR=1992".into());
    });
    let done = record.restore(&path);
    assert_eq!(kept(&done), []);
    let mut now = entries(&path);
    now.sort();
    assert_eq!(
        now,
        [
            "DATE=2000",
            "LABEL=Old",
            "ORGANIZATION=Theirs",
            "ORIGINALDATE=1991",
            "YEAR=1992",
        ]
    );

    // MP3: a year written to TDRC, and another program's original date.
    let tag = id3_tag(
        4,
        &[("TDRC", 0, text("2000")), ("TDOR", 0, text("1990"))],
        512,
    );
    let path = mp3(dir.path(), "a.mp3", &tag);
    let mut record = Record::default();
    record.write(&path, &[(F::Year, Some("2015"))]);
    retag_mp3(&path, 4, |f| set_frame(f, "TDOR", text("1991")));
    assert_eq!(kept(&record.restore(&path)), []);
    assert_eq!(
        frames(&path, Container::Mp3),
        [vec![
            ("TDRC".to_string(), 0, text("2000")),
            ("TDOR".to_string(), 0, text("1991")),
        ]]
    );
}

#[test]
fn a_value_another_program_changed_since_is_kept() {
    let dir = TempDir::new().expect("tempdir");
    let path = flac(dir.path(), &["TITLE=Old", "LABEL=Old"]);
    let mut record = Record::default();
    record.write(&path, &[(F::Title, Some("Mine")), (F::Label, Some("Mine"))]);
    retag(&path, |values| {
        values.retain(|v| v != "TITLE=Mine");
        values.push("TITLE=Theirs".into());
    });
    let done = record.restore(&path);
    assert_eq!(done.kept.len(), 1);
    assert_eq!(done.kept[0].0, F::Title);
    assert!(done.kept[0].1.contains("changed it since"), "{done:?}");
    let mut now = entries(&path);
    now.sort();
    assert_eq!(now, ["LABEL=Old", "TITLE=Theirs"]);

    let tag = id3_tag(4, &[("TIT2", 0, text("Old")), ("TPE1", 0, text("A"))], 512);
    let path = mp3(dir.path(), "a.mp3", &tag);
    let mut record = Record::default();
    record.write(&path, &[(F::Title, Some("Mine")), (F::Artist, Some("Me"))]);
    retag_mp3(&path, 4, |f| {
        set_frame(f, "TIT2", text("Theirs"));
        f.retain(|f| f.0 != "TPE1");
    });
    let done = record.restore(&path);
    assert_eq!(done.outcome, WriteOutcome::Unchanged);
    assert_eq!(
        done.kept.iter().map(|k| k.0).collect::<Vec<_>>(),
        [F::Title, F::Artist]
    );
}

#[test]
fn a_value_another_program_re_encoded_is_still_restored() {
    let dir = TempDir::new().expect("tempdir");
    let tag = id3_tag(4, &[("TIT2", 0, text("Old"))], 512);
    let path = mp3(dir.path(), "a.mp3", &tag);
    let mut record = Record::default();
    record.write(&path, &[(F::Title, Some("Mine"))]);
    // The same text as UTF-16, with a terminator.
    let mut body = vec![1, 0xFF, 0xFE];
    body.extend("Mine\0".encode_utf16().flat_map(u16::to_le_bytes));
    retag_mp3(&path, 4, |f| set_frame(f, "TIT2", body));
    assert_eq!(kept(&record.restore(&path)), []);
    assert_eq!(
        frames(&path, Container::Mp3),
        [vec![("TIT2".to_string(), 0, text("Old"))]]
    );
}

#[test]
fn several_writes_restore_to_before_the_first() {
    let dir = TempDir::new().expect("tempdir");
    let path = flac(dir.path(), &["LABEL=Old", "TITLE=Old"]);
    let mut record = Record::default();
    record.write(&path, &[(F::Label, Some("First"))]);
    retag(&path, |values| values.push("ORGANIZATION=Theirs".into()));
    // Clearing the label takes the other program's entry with it.
    record.write(&path, &[(F::Label, None)]);
    record.write(&path, &[(F::Label, Some("Last")), (F::Title, Some("New"))]);
    assert_eq!(kept(&record.restore(&path)), []);
    let mut now = entries(&path);
    now.sort();
    assert_eq!(now, ["LABEL=Old", "ORGANIZATION=Theirs", "TITLE=Old"]);

    // A write over another program's change still restores the first value.
    let mut record = Record::default();
    record.write(&path, &[(F::Title, Some("First"))]);
    retag(&path, |values| {
        values.retain(|v| !v.starts_with("TITLE="));
        values.push("TITLE=Theirs".into());
    });
    record.write(&path, &[(F::Title, Some("Last"))]);
    assert_eq!(kept(&record.restore(&path)), []);
    assert!(entries(&path).contains(&"TITLE=Old".to_string()));
}

#[test]
fn an_unrecorded_write_is_not_undone() {
    let dir = TempDir::new().expect("tempdir");
    let path = flac(dir.path(), &["TITLE=Old"]);
    let original = Original::new(F::Title);
    assert_eq!(original.written_value(), None);
    let done = restore_originals(&roots(), &path, &[original]).expect("restore");
    assert!(done.kept[0].1.contains("didn't record"), "{done:?}");
}

#[test]
fn a_tag_converted_to_another_version_is_reported() {
    let dir = TempDir::new().expect("tempdir");
    let path = mp3(dir.path(), "a.mp3", &id3_tag(4, &awkward_v24(), 2048));
    let mut record = Record::default();
    record.write(&path, &[(F::Title, Some("Mine"))]);
    retag_mp3(&path, 3, |frames| {
        frames.retain(|f| f.0 == "TIT2");
        set_frame(frames, "TIT2", text("Mine"));
    });
    let done = record.restore(&path);
    assert_eq!(done.outcome, WriteOutcome::Unchanged);
    let [(field, reason)] = done.by_value.as_slice() else {
        panic!("{done:?}");
    };
    assert_eq!(*field, F::Title);
    assert!(reason.contains("ID3v2.4 to ID3v2.3"), "{reason}");
}

#[test]
fn a_removed_tag_is_reported_as_removed() {
    let dir = TempDir::new().expect("tempdir");
    let tag = id3_tag(3, &[("TPE1", 0, text("A")), ("TCON", 0, text("Old"))], 64);
    let path = mp3(dir.path(), "a.mp3", &tag);
    let mut record = Record::default();
    record.write(&path, &[(F::Artist, Some("Me")), (F::Genre, None)]);
    mp3(dir.path(), "a.mp3", &[]);
    let done = record.restore(&path);
    // Overtone's artist went with the tag; the genre it cleared can return.
    let [(field, reason)] = done.kept.as_slice() else {
        panic!("{done:?}");
    };
    assert_eq!(*field, F::Artist);
    assert!(reason.contains("removed its ID3 tag"), "{reason}");
    let [(field, reason)] = done.by_value.as_slice() else {
        panic!("{done:?}");
    };
    assert_eq!(*field, F::Genre);
    assert!(reason.contains("removed its ID3 tag"), "{reason}");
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
