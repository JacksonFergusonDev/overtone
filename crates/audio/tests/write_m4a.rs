//! M4A tag writes through the public API: every layout found in real files,
//! the edge cases around them, and the files the writer must refuse.

mod common;

use std::fs;
use std::path::PathBuf;

use common::m4a::{
    Contents, M4a, Meta, MetaKind, Udta, atom, data, hdlr, item_name, itunes_item, pair_item, read,
    serato_items, text_item, tmpo_item,
};
use overtone_audio::AudioError;
use overtone_audio::hash::hash_payload;
use overtone_audio::tags::{
    FieldEdit, FieldState, WRITABLE_FIELDS, WriteOutcome, capture_fields, read_metadata, reads_as,
    restore_originals, shown_value, write_comment, write_fields,
};
use overtone_fs::ProtectedRoots;
use overtone_model::MetadataField as F;
use tempfile::TempDir;

struct File {
    _dir: TempDir,
    path: PathBuf,
    original: Vec<u8>,
}

impl File {
    fn new(bytes: &[u8]) -> Self {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("track.m4a");
        fs::write(&path, bytes).unwrap();
        Self {
            _dir: dir,
            path,
            original: bytes.to_vec(),
        }
    }

    fn bytes(&self) -> Vec<u8> {
        fs::read(&self.path).unwrap()
    }

    fn contents(&self) -> Contents {
        read(&self.bytes())
    }

    fn comment(&self, text: Option<&str>) -> Result<WriteOutcome, AudioError> {
        write_comment(&ProtectedRoots::from_environment(), &self.path, text)
    }

    fn fields(&self, edits: &[(F, Option<&str>)]) -> Result<WriteOutcome, AudioError> {
        let edits: Vec<FieldEdit> = edits
            .iter()
            .map(|(field, value)| FieldEdit {
                field: *field,
                value: value.map(str::to_string),
            })
            .collect();
        write_fields(&ProtectedRoots::from_environment(), &self.path, &edits)
    }

    /// What the library records before a write, through its stored text.
    fn capture(&self, fields: &[F]) -> Vec<FieldState> {
        capture_fields(&self.path, fields).unwrap()
    }

    /// Records the writes made since `before`, then undoes them.
    fn restore(&self, before: &[FieldState]) -> WriteOutcome {
        let originals = common::recorded(&self.path, before);
        let done =
            restore_originals(&ProtectedRoots::from_environment(), &self.path, &originals).unwrap();
        assert_eq!((&done.kept[..], &done.by_value[..]), (&[][..], &[][..]));
        done.outcome
    }

    /// What a preview shows for `field` as the file is now.
    fn shown(&self, field: F) -> Option<String> {
        let tags = read_metadata(&self.path).unwrap().tags;
        let scanned = match field {
            F::Comment => tags.comment.clone(),
            _ => field.file_value(&tags),
        };
        shown_value(&self.path, field, scanned)
    }

    fn read_comment(&self) -> Option<String> {
        read_metadata(&self.path).unwrap().tags.comment
    }

    fn hash(&self) -> String {
        format!("{:?}", hash_payload(&self.path).unwrap())
    }
}

/// Everything but the Comment is as it was.
fn assert_only_comment_changed(before: &Contents, after: &Contents) {
    assert_eq!(
        before.top.iter().filter(|k| *k != b"free").count(),
        after.top.iter().filter(|k| *k != b"free").count()
    );
    assert_eq!(before.mdats, after.mdats, "audio");
    assert_eq!(before.chunks, after.chunks, "chunk offsets");
    let kinds = |c: &Contents| -> Vec<(String, usize)> {
        c.other
            .iter()
            .map(|a| (String::from_utf8_lossy(&a[4..8]).into_owned(), a.len()))
            .collect()
    };
    assert_eq!(kinds(before), kinds(after), "other moov atoms");
    assert_eq!(before.other, after.other, "other moov atoms");
    let rest = |c: &Contents| -> Vec<Vec<u8>> {
        c.items
            .iter()
            .filter(|i| item_name(i) != "©cmt")
            .cloned()
            .collect()
    };
    assert_eq!(rest(before), rest(after), "other items");
}

/// Writes a Comment into `spec`, checks everything else, then removes it.
/// Returns the file after the removal.
fn round_trip(spec: &M4a, text: &str) -> Vec<u8> {
    let file = File::new(&spec.build());
    let before = file.contents();
    let hash = file.hash();
    assert!(matches!(
        file.comment(Some(text)).unwrap(),
        WriteOutcome::Written(_)
    ));
    assert_eq!(file.read_comment().as_deref(), Some(text));
    assert_only_comment_changed(&before, &file.contents());
    assert_eq!(file.hash(), hash, "content hash");
    assert_eq!(file.comment(Some(text)).unwrap(), WriteOutcome::Unchanged);
    assert!(matches!(
        file.comment(None).unwrap(),
        WriteOutcome::Written(_)
    ));
    assert_eq!(file.read_comment(), None);
    assert_only_comment_changed(&before, &file.contents());
    assert_eq!(file.hash(), hash, "content hash");
    file.bytes()
}

/// Every layout the writer handles, by name.
fn layouts() -> Vec<(&'static str, M4a)> {
    let base = M4a::default;
    let meta = |change: fn(&mut Meta)| {
        let mut spec = M4a::default();
        change(spec.meta_mut());
        spec
    };
    vec![
        ("serato", base()),
        (
            "moov after mdat",
            M4a {
                moov_first: false,
                ..base()
            },
        ),
        (
            "moov after mdat, no padding",
            M4a {
                moov_first: false,
                top_padding: None,
                udta: Some(no_padding()),
                ..base()
            },
        ),
        (
            "no padding at all",
            M4a {
                top_padding: None,
                udta: Some(no_padding()),
                ..base()
            },
        ),
        (
            "only meta padding",
            M4a {
                top_padding: None,
                ..base()
            },
        ),
        ("only top padding", meta(|m| m.padding = None)),
        (
            "tiny paddings",
            M4a {
                top_padding: Some((8, 0)),
                udta: Some(Udta {
                    meta: Some(Meta {
                        padding: Some((8, 1)),
                        ..Meta::default()
                    }),
                    ..Udta::default()
                }),
                ..base()
            },
        ),
        (
            "co64",
            M4a {
                co64: true,
                top_padding: None,
                udta: Some(no_padding()),
                ..base()
            },
        ),
        (
            "64-bit moov and mdat",
            M4a {
                large_moov: true,
                large_mdat: true,
                ..base()
            },
        ),
        (
            "64-bit moov, no padding",
            M4a {
                large_moov: true,
                top_padding: None,
                udta: Some(no_padding()),
                ..base()
            },
        ),
        (
            "mdat to end",
            M4a {
                mdat_to_end: true,
                top_padding: None,
                udta: Some(no_padding()),
                ..base()
            },
        ),
        (
            "several mdats",
            M4a {
                mdats: vec![900, 1200, 300],
                top_padding: None,
                udta: Some(no_padding()),
                ..base()
            },
        ),
        (
            "several tracks",
            M4a {
                traks: 3,
                top_padding: None,
                udta: Some(no_padding()),
                ..base()
            },
        ),
        ("meta without version", meta(|m| m.kind = MetaKind::Plain)),
        (
            "no udta",
            M4a {
                udta: None,
                top_padding: None,
                ..base()
            },
        ),
        (
            "no udta, with padding",
            M4a {
                udta: None,
                ..base()
            },
        ),
        (
            "empty udta",
            M4a {
                udta: Some(Udta {
                    meta: None,
                    ..Udta::default()
                }),
                top_padding: None,
                ..base()
            },
        ),
        (
            "udta terminator",
            M4a {
                udta: Some(Udta {
                    meta: None,
                    others: atom(b"Xtra", b"abc"),
                    terminator: true,
                }),
                top_padding: None,
                ..base()
            },
        ),
        (
            "other udta atoms",
            M4a {
                udta: Some(Udta {
                    others: atom(b"chpl", &[0; 12]),
                    ..Udta::default()
                }),
                top_padding: None,
                ..base()
            },
        ),
        (
            "no ilst",
            meta(|m| {
                m.items = None;
                m.padding = None;
            }),
        ),
        ("no ilst, padded", meta(|m| m.items = None)),
        ("empty ilst", meta(|m| m.items = Some(Vec::new()))),
        (
            "unknown items",
            meta(|m| {
                m.items = Some(vec![
                    atom(b"zzzz", &data(0, &[1, 2, 3, 4])),
                    atom(b"abcd", &data(99, b"x")),
                    atom(b"covr", &[data(13, &[9; 500]), data(14, &[7; 60])].concat()),
                ]);
            }),
        ),
        (
            "atoms after moov",
            M4a {
                top_extra: [atom(b"wide", &[]), atom(b"uuid", &[5; 40])].concat(),
                top_padding: None,
                udta: Some(no_padding()),
                ..base()
            },
        ),
        (
            "atoms inside moov",
            M4a {
                moov_extra: atom(b"iods", &[0; 12]),
                ..base()
            },
        ),
    ]
}

fn no_padding() -> Udta {
    Udta {
        meta: Some(Meta {
            padding: None,
            ..Meta::default()
        }),
        ..Udta::default()
    }
}

#[test]
fn every_layout_takes_a_comment_and_gives_it_back() {
    for (name, spec) in layouts() {
        println!("{name}");
        round_trip(&spec, "warmup #vibe/deep 日本");
        round_trip(&spec, "x");
        round_trip(&spec, &"long ".repeat(2000));
    }
}

/// Removing an added Comment brings back the very same bytes, whether it fit
/// the padding, was too large for it, or there was none to fit.
#[test]
fn removing_an_added_comment_restores_the_bytes() {
    let fits = [
        "serato",
        "tiny paddings",
        "moov after mdat",
        "only meta padding",
        "only top padding",
        "meta without version",
        "other udta atoms",
        "atoms inside moov",
        "empty ilst",
        "unknown items",
    ];
    let unpadded = [
        "moov after mdat, no padding",
        "no padding at all",
        "co64",
        "64-bit moov, no padding",
        "mdat to end",
        "several mdats",
        "several tracks",
        "atoms after moov",
    ];
    let short = "#a".to_string();
    let long = "long ".repeat(2000);
    for (name, spec) in layouts() {
        if !fits.contains(&name) && !unpadded.contains(&name) {
            continue;
        }
        println!("{name}");
        for text in [&short, &long] {
            let restored = round_trip(&spec, text);
            assert_eq!(restored, spec.build(), "{name}, {} bytes", text.len());
        }
    }
}

#[test]
fn padding_absorbs_a_change_without_moving_the_audio() {
    let original = M4a::default().build();
    let file = File::new(&original);
    file.comment(Some("fits in the padding")).unwrap();
    let written = file.bytes();
    assert_eq!(written.len(), original.len());
    assert!(written.ends_with(&original[original.len() - 4000..]));
}

#[test]
fn audio_after_a_grown_moov_keeps_its_offsets() {
    for co64 in [false, true] {
        let spec = M4a {
            co64,
            top_padding: None,
            udta: Some(no_padding()),
            ..M4a::default()
        };
        let file = File::new(&spec.build());
        let before = file.contents();
        file.comment(Some(&"long ".repeat(5000))).unwrap();
        assert!(file.bytes().len() > file.original.len());
        let after = file.contents();
        assert_eq!(before.chunks, after.chunks);
        assert_eq!(before.mdats, after.mdats);
    }
}

#[test]
fn every_field_writes_reads_back_and_restores() {
    let file = File::new(&M4a::default().build());
    let tags = read_metadata(&file.path).unwrap().tags;
    let originals = file.capture(&WRITABLE_FIELDS);
    let edits: Vec<(F, Option<&str>)> = WRITABLE_FIELDS
        .iter()
        .map(|&f| {
            let value = match f {
                F::Year => "1987",
                F::Bpm => "173.5",
                F::Key => "8A",
                F::Isrc => "GBAAA0000001",
                F::ReleaseDate => "1987-02-03",
                F::TrackNumber => "3/12",
                F::DiscNumber => "2",
                other => other.as_str(),
            };
            (f, Some(value))
        })
        .collect();
    let before = file.contents();
    let hash = file.hash();
    assert!(matches!(
        file.fields(&edits).unwrap(),
        WriteOutcome::Written(_)
    ));
    let after = read_metadata(&file.path).unwrap().tags;
    for (field, value) in &edits {
        assert!(reads_as(*field, &after, *value), "{field:?}: {after:?}");
    }
    let contents = file.contents();
    assert_eq!(contents.mdats, before.mdats);
    assert_eq!(contents.other, before.other);
    for serato in serato_items() {
        assert!(contents.items.contains(&serato), "Serato data changed");
    }
    // The names Serato, Rekordbox, and Traktor read.
    let names: Vec<String> = contents.items.iter().map(|i| item_name(i)).collect();
    for name in [
        "©nam",
        "©ART",
        "©alb",
        "aART",
        "©gen",
        "©day",
        "tmpo",
        "©grp",
        "trkn",
        "disk",
        "----:REMIXER",
        "----:LABEL",
        "----:BPM",
        "----:initialkey",
        "----:CATALOGNUMBER",
        "----:ISRC",
        "----:RELEASEDATE",
    ] {
        assert_eq!(
            names.iter().filter(|n| *n == name).count(),
            1,
            "{name} in {names:?}"
        );
    }
    assert!(contents.items.contains(&tmpo_item(174)));
    assert!(contents.items.contains(&pair_item(b"trkn", 3, 12)));
    assert!(contents.items.contains(&pair_item(b"disk", 2, 0)));
    assert!(contents.items.contains(&itunes_item("initialkey", "8A")));
    assert_eq!(file.hash(), hash);

    assert!(matches!(file.restore(&originals), WriteOutcome::Written(_)));
    assert_eq!(read_metadata(&file.path).unwrap().tags, tags);
    assert_eq!(file.bytes(), file.original);
    assert_eq!(file.restore(&originals), WriteOutcome::Unchanged);
}

#[test]
fn blank_items_come_back_as_they_were() {
    let items = vec![
        text_item(b"\xa9cmt", ""),
        text_item(b"\xa9grp", ""),
        tmpo_item(0),
        pair_item(b"trkn", 0, 0),
    ];
    let file = File::new(&M4a::with_items(items).build());
    let tags = read_metadata(&file.path).unwrap().tags;
    assert_eq!(
        (
            tags.comment.as_deref(),
            tags.bpm,
            tags.track_number.as_deref()
        ),
        (None, None, None)
    );
    let fields = [F::Grouping, F::Bpm, F::TrackNumber, F::Comment];
    let originals = file.capture(&fields);
    // Clearing what already reads as nothing changes nothing.
    let cleared: Vec<(F, Option<&str>)> = fields[..3].iter().map(|&f| (f, None)).collect();
    assert_eq!(file.fields(&cleared).unwrap(), WriteOutcome::Unchanged);

    file.fields(&[
        (F::Grouping, Some("g")),
        (F::Bpm, Some("120")),
        (F::TrackNumber, Some("4")),
    ])
    .unwrap();
    file.comment(Some("hello")).unwrap();
    file.restore(&originals);
    assert_eq!(file.bytes(), file.original);
}

#[test]
fn spaces_the_scanner_trims_come_back() {
    let items = vec![
        text_item(b"\xa9alb", "Album "),
        text_item(b"\xa9grp", "  "),
        text_item(b"\xa9cmt", " "),
    ];
    let file = File::new(&M4a::with_items(items).build());
    let tags = read_metadata(&file.path).unwrap().tags;
    assert_eq!(tags.album.as_deref(), Some("Album"));
    let originals = file.capture(&[F::Album, F::Grouping, F::Comment]);
    file.fields(&[(F::Album, Some("New")), (F::Grouping, Some("g"))])
        .unwrap();
    file.comment(Some("hello")).unwrap();
    file.restore(&originals);
    assert_eq!(file.bytes(), file.original);
}

#[test]
fn a_full_date_comes_back_after_a_year_write() {
    let file =
        File::new(&M4a::with_items(vec![text_item(b"\xa9day", "2019-05-01T07:00:00Z")]).build());
    let originals = file.capture(&[F::Year]);
    file.fields(&[(F::Year, Some("1987"))]).unwrap();
    file.restore(&originals);
    assert_eq!(file.bytes(), file.original);
}

#[test]
fn a_numeric_genre_comes_back_without_a_text_one() {
    // 36 is House: the number counts from 1 into the ID3v1 list.
    let gnre = atom(b"gnre", &data(0, &36u16.to_be_bytes()));
    let file = File::new(&M4a::with_items(vec![gnre]).build());
    let tags = read_metadata(&file.path).unwrap().tags;
    assert_eq!(tags.genre.as_deref(), Some("House"));
    let originals = file.capture(&[F::Genre]);
    file.fields(&[(F::Genre, Some("Jungle"))]).unwrap();
    assert_eq!(
        read_metadata(&file.path).unwrap().tags.genre.as_deref(),
        Some("Jungle")
    );
    file.restore(&originals);
    assert_eq!(file.bytes(), file.original);
}

#[test]
fn clearing_a_field_that_was_not_there_leaves_no_tag() {
    let file = File::new(&M4a::default().build());
    let originals = file.capture(&[F::Isrc]);
    file.fields(&[(F::Isrc, Some("GBAAA0000001"))]).unwrap();
    file.restore(&originals);
    assert_eq!(file.bytes(), file.original);
}

#[test]
fn both_bpm_items_come_back_when_they_disagree() {
    for (tmpo, precise) in [(87, "174"), (174, "87.0"), (0, "174"), (120, "fast")] {
        let items = vec![tmpo_item(tmpo), itunes_item("BPM", precise)];
        let file = File::new(&M4a::with_items(items).build());
        let originals = file.capture(&[F::Bpm]);
        file.fields(&[(F::Bpm, Some("128"))]).unwrap();
        file.restore(&originals);
        assert_eq!(file.bytes(), file.original, "tmpo {tmpo}, BPM {precise}");
    }
}

#[test]
fn both_label_items_come_back_after_clearing_the_label() {
    let items = vec![
        itunes_item("LABEL", "Metalheadz"),
        text_item(b"\xa9nam", "Title"),
        itunes_item("publisher", "Metalheadz Ltd"),
    ];
    let file = File::new(&M4a::with_items(items).build());
    let originals = file.capture(&[F::Label]);
    file.fields(&[(F::Label, None)]).unwrap();
    assert_eq!(read_metadata(&file.path).unwrap().tags.label, None);
    file.restore(&originals);
    assert_eq!(file.bytes(), file.original);
}

/// Values the scanner reads nothing from still show in a preview, and come
/// back after they're overwritten.
#[test]
fn unreadable_values_show_and_come_back() {
    const UNREADABLE: &str = "(a value Overtone can't read)";
    let typed = |kind: &[u8; 4], type_code, bytes: &[u8]| atom(kind, &data(type_code, bytes));
    let cases = [
        (
            F::Year,
            text_item(b"\xa9day", "June 2015"),
            "1987",
            "June 2015",
        ),
        (F::TrackNumber, pair_item(b"trkn", 0, 12), "3", "0/12"),
        (
            F::Comment,
            typed(b"\xa9cmt", 0, b"binary"),
            "new",
            UNREADABLE,
        ),
        (
            F::Bpm,
            typed(b"tmpo", 21, &174u64.to_be_bytes()),
            "128",
            UNREADABLE,
        ),
    ];
    for (field, item, value, shown) in cases {
        let file = File::new(&M4a::with_items(vec![item]).build());
        assert_eq!(file.shown(field).as_deref(), Some(shown), "{field:?}");
        let originals = file.capture(&[field]);
        match field {
            F::Comment => file.comment(Some(value)).unwrap(),
            _ => file.fields(&[(field, Some(value))]).unwrap(),
        };
        assert_eq!(file.shown(field).as_deref(), Some(value));
        file.restore(&originals);
        assert_eq!(file.bytes(), file.original, "{field:?}");
    }
    // A blank item says nothing, so it shows as nothing.
    let file = File::new(&M4a::with_items(vec![tmpo_item(0)]).build());
    assert_eq!(file.shown(F::Bpm), None);
}

/// Text that isn't valid UTF-8 shows in a preview, and is either refused or
/// comes back exactly.
#[test]
fn invalid_utf8_is_never_lost() {
    let item = atom(b"\xa9grp", &data(1, b"Roll\xffers"));
    let file = File::new(&M4a::with_items(vec![item]).build());
    assert!(file.shown(F::Grouping).is_some());
    let originals = file.capture(&[F::Grouping]);
    match file.fields(&[(F::Grouping, Some("g"))]) {
        Ok(_) => {
            file.restore(&originals);
        }
        Err(AudioError::WriteRefused { .. }) => {}
        Err(other) => panic!("{other}"),
    }
    assert_eq!(file.bytes(), file.original);
}

#[test]
fn whole_and_fractional_bpm() {
    let file = File::new(&M4a::with_items(vec![tmpo_item(120)]).build());
    let bpm = |file: &File| {
        let items = file.contents().items;
        let named = |name: &str| items.iter().find(|i| item_name(i) == name).cloned();
        (named("tmpo"), named("----:BPM"))
    };
    file.fields(&[(F::Bpm, Some("128.5"))]).unwrap();
    assert_eq!(
        bpm(&file),
        (Some(tmpo_item(129)), Some(itunes_item("BPM", "128.5")))
    );
    assert_eq!(read_metadata(&file.path).unwrap().tags.bpm, Some(128.5));
    file.fields(&[(F::Bpm, Some("90"))]).unwrap();
    assert_eq!(bpm(&file), (Some(tmpo_item(90)), None));
    // Too large for tmpo's 16 bits: refused by the value check.
    assert!(file.fields(&[(F::Bpm, Some("70000"))]).is_err());
    file.fields(&[(F::Bpm, None)]).unwrap();
    assert_eq!(bpm(&file), (None, None));
}

#[test]
fn track_numbers_are_numbers() {
    let file = File::new(&M4a::default().build());
    file.fields(&[(F::TrackNumber, Some("03/12"))]).unwrap();
    let tags = read_metadata(&file.path).unwrap().tags;
    assert!(
        file.contents().items.contains(&pair_item(b"trkn", 3, 12)),
        "{tags:?}"
    );
    assert_eq!(
        file.fields(&[(F::TrackNumber, Some("3/12"))]).unwrap(),
        WriteOutcome::Unchanged
    );
    for bad in ["A1", "0", "70000", "1/70000", "1/2/3"] {
        let before = file.bytes();
        assert!(
            file.fields(&[(F::TrackNumber, Some(bad))]).is_err(),
            "{bad}"
        );
        assert_eq!(file.bytes(), before);
    }
}

#[test]
fn a_utf16_comment_stays_utf16() {
    let value: Vec<u8> = "old".encode_utf16().flat_map(u16::to_be_bytes).collect();
    let file = File::new(&M4a::with_items(vec![atom(b"\xa9cmt", &data(2, &value))]).build());
    assert_eq!(file.read_comment().as_deref(), Some("old"));
    file.comment(Some("new ☃")).unwrap();
    assert_eq!(file.read_comment().as_deref(), Some("new ☃"));
    assert!(
        file.bytes()
            .windows(2)
            .any(|w| w == 2u32.to_be_bytes()[2..].to_vec())
    );
}

/// Files the writer must refuse, and leave untouched.
#[test]
fn unsupported_layouts_are_refused() {
    let base = M4a::default;
    let spec_bytes = |spec: M4a| spec.build();
    let with_meta = |change: fn(&mut Meta)| {
        let mut spec = M4a::default();
        change(spec.meta_mut());
        spec.build()
    };
    let appended = |tail: &[u8]| [base().build(), tail.to_vec()].concat();
    // A `meta` atom with an `iloc` among the usual children.
    let located = || {
        let body = [
            vec![0; 4],
            hdlr(b"mdir"),
            atom(b"ilst", &[]),
            atom(b"iloc", &[0; 8]),
        ];
        atom(b"meta", &body.concat())
    };
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        ("moof", appended(&atom(b"moof", &[0; 8])), "fragmented"),
        ("mfra", appended(&atom(b"mfra", &[0; 8])), "fragmented"),
        (
            "sidx",
            spec_bytes(M4a {
                top_extra: atom(b"sidx", &[0; 24]),
                ..base()
            }),
            "fragmented",
        ),
        (
            "mvex",
            spec_bytes(M4a {
                moov_extra: atom(b"mvex", &[]),
                ..base()
            }),
            "fragmented",
        ),
        (
            "drms",
            spec_bytes(M4a {
                codec: *b"drms",
                ..base()
            }),
            "encrypted",
        ),
        (
            "enca",
            spec_bytes(M4a {
                codec: *b"enca",
                ..base()
            }),
            "encrypted",
        ),
        (
            "pssh",
            spec_bytes(M4a {
                moov_extra: atom(b"pssh", &[0; 24]),
                ..base()
            }),
            "encrypted",
        ),
        (
            "saio",
            spec_bytes(M4a {
                stbl_extra: atom(b"saio", &[0; 16]),
                ..base()
            }),
            "encrypted",
        ),
        (
            "iloc",
            spec_bytes(M4a {
                top_extra: atom(b"meta", &[&[0; 4][..], &atom(b"iloc", &[0; 8])].concat()),
                ..base()
            }),
            "",
        ),
        (
            "iloc in udta",
            spec_bytes(M4a {
                udta: Some(Udta {
                    meta: None,
                    others: located(),
                    terminator: false,
                }),
                ..base()
            }),
            "iloc",
        ),
        (
            "iloc in a track",
            spec_bytes(M4a {
                moov_extra: atom(b"trak", &located()),
                ..base()
            }),
            "iloc",
        ),
        (
            "iloc under a track's udta",
            spec_bytes(M4a {
                moov_extra: atom(b"trak", &atom(b"udta", &located())),
                ..base()
            }),
            "iloc",
        ),
        ("mdta keys", with_meta(|m| m.handler = *b"mdta"), ""),
        ("two moovs", appended(&atom(b"moov", &[])), ""),
        ("junk after the last atom", appended(&[1, 2, 3]), ""),
        (
            "truncated atom",
            appended(&[0, 0, 1, 0, b'f', b'r', b'e', b'e']),
            "",
        ),
        (
            "atom of size 4",
            appended(&[0, 0, 0, 4, b'f', b'r', b'e', b'e']),
            "",
        ),
        (
            "huge 64-bit size",
            appended(&[
                0, 0, 0, 1, b'f', b'r', b'e', b'e', 255, 255, 255, 255, 255, 255, 255, 255,
            ]),
            "",
        ),
        (
            "no mdat",
            spec_bytes(M4a {
                mdats: Vec::new(),
                chunks_per_trak: 0,
                ..base()
            }),
            "",
        ),
        (
            "two comments",
            spec_bytes(M4a::with_items(vec![
                text_item(b"\xa9cmt", "a"),
                text_item(b"\xa9cmt", "b"),
            ])),
            "",
        ),
        (
            "comment with two values",
            spec_bytes(M4a::with_items(vec![atom(
                b"\xa9cmt",
                &[data(1, b"a"), data(1, b"b")].concat(),
            )])),
            "",
        ),
        (
            "broken data atom",
            spec_bytes(M4a::with_items(vec![atom(
                b"\xa9cmt",
                &atom(b"data", &[0; 3]),
            )])),
            "",
        ),
        (
            "item overrunning ilst",
            spec_bytes(M4a::with_items(vec![
                [&500u32.to_be_bytes()[..], b"\xa9cmt"].concat(),
            ])),
            "",
        ),
    ];
    for (name, bytes, reason) in cases {
        let file = File::new(&bytes);
        let error = file.comment(Some("x")).expect_err(name).to_string();
        assert!(error.contains(reason), "{name}: {error}");
        assert_eq!(file.bytes(), bytes, "{name} was changed");
    }
}

#[test]
fn a_restore_leaves_what_another_program_did_to_an_m4a() {
    let title = |text: &str| text_item(b"\xa9nam", text);
    let file = File::new(&M4a::with_items(vec![title("Old")]).build());
    let before = file.capture(&[F::Label, F::Title]);
    file.fields(&[(F::Label, Some("Mine")), (F::Title, Some("Mine"))])
        .unwrap();
    let originals = common::recorded(&file.path, &before);

    // Another program adds a publisher and retitles.
    let mut items = file.contents().items;
    items.retain(|item| item_name(item) != "©nam");
    items.push(title("Theirs"));
    items.push(itunes_item("publisher", "Theirs"));
    fs::write(&file.path, M4a::with_items(items).build()).unwrap();

    let roots = ProtectedRoots::from_environment();
    let done = restore_originals(&roots, &file.path, &originals).unwrap();
    assert_eq!(
        done.kept.iter().map(|k| k.0).collect::<Vec<_>>(),
        [F::Title]
    );
    assert_eq!(
        file.contents().items,
        [title("Theirs"), itunes_item("publisher", "Theirs")]
    );
}

/// The offset tables after `udta` move within `moov` as it grows.
#[test]
fn tracks_after_udta_keep_their_offsets() {
    for co64 in [false, true] {
        let spec = M4a {
            udta_first: true,
            co64,
            traks: 2,
            top_padding: None,
            udta: Some(no_padding()),
            ..M4a::default()
        };
        let file = File::new(&spec.build());
        let before = file.contents();
        let originals = file.capture(&[F::Comment]);
        file.comment(Some(&"long ".repeat(5000))).unwrap();
        let after = file.contents();
        assert_eq!(before.chunks, after.chunks, "co64: {co64}");
        assert_eq!(before.mdats, after.mdats);
        file.restore(&originals);
        assert_eq!(file.bytes(), file.original);
    }
}

#[test]
fn a_replaced_value_keeps_its_items_locale() {
    let locale = [0x15, 0xC7, 0, 7];
    let mut body = 1u32.to_be_bytes().to_vec();
    body.extend(locale);
    body.extend_from_slice(b"Old");
    let item = atom(b"\xa9grp", &atom(b"data", &body));
    let file = File::new(&M4a::with_items(vec![item]).build());
    file.fields(&[(F::Grouping, Some("New"))]).unwrap();
    let mut wanted = 1u32.to_be_bytes().to_vec();
    wanted.extend(locale);
    wanted.extend_from_slice(b"New");
    assert!(
        file.contents()
            .items
            .contains(&atom(b"\xa9grp", &atom(b"data", &wanted)))
    );
}

/// The verifier looks each offset table up without searching them all,
/// which took half a minute for half this many.
#[test]
fn a_great_many_offset_tables_are_checked_quickly() {
    let table = atom(b"stco", &[0; 8]);
    let tables = table.repeat(60_000);
    let trak = atom(
        b"trak",
        &atom(b"mdia", &atom(b"minf", &atom(b"stbl", &tables))),
    );
    let spec = M4a {
        moov_extra: trak.repeat(8),
        ..M4a::default()
    };
    let file = File::new(&spec.build());
    let started = std::time::Instant::now();
    file.comment(Some("x")).unwrap();
    // Under a second with a binary search, two minutes searching them all.
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
}

/// An offset table that points outside the audio cannot be moved safely.
#[test]
fn offsets_outside_the_audio_are_refused() {
    let mut bytes = M4a::default().build();
    let at = bytes.windows(4).position(|w| w == b"stco").unwrap() + 12;
    bytes[at..at + 4].copy_from_slice(&7u32.to_be_bytes());
    let file = File::new(&bytes);
    assert!(file.comment(Some("x")).is_err());
    assert_eq!(file.bytes(), bytes);
}

/// Every truncation and every single damaged size field is refused or
/// written correctly, never a panic or a hang.
#[test]
fn damaged_files_never_panic() {
    let spec = M4a {
        mdats: vec![64],
        top_padding: Some((24, 0)),
        ..M4a::default()
    };
    let good = spec.build();
    for len in (0..good.len()).step_by(23) {
        let file = File::new(&good[..len]);
        let _ = file.comment(Some("x"));
    }
    let moov_end = good.len() - 72 - 24;
    for at in (0..moov_end).step_by(11) {
        for word in [0u32, 1, 9, u32::MAX] {
            let mut bytes = good.clone();
            bytes[at..at + 4].copy_from_slice(&word.to_be_bytes());
            let file = File::new(&bytes);
            if file.comment(Some("x")).is_err() {
                assert_eq!(file.bytes(), bytes);
            }
        }
    }
}
