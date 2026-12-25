//! Properties of the M4A writer over generated atom trees.
//!
//! For every generated file, a write must succeed, read back, leave the audio
//! and every other atom as it was, and be undone by writing the original
//! values. Damaged files must be refused or written, never crash the writer.

mod common;

use std::fs;

use common::m4a::{
    M4a, Meta, MetaKind, Udta, atom, data, item_name, itunes_item, pair_item, read, serato_items,
    text_item, tmpo_item,
};
use overtone_audio::hash::hash_payload;
use overtone_audio::tags::{
    FieldEdit, WRITABLE_FIELDS, original_value, read_metadata, reads_as, write_comment,
    write_fields,
};
use overtone_fs::ProtectedRoots;
use overtone_model::MetadataField as F;
use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;
use tempfile::TempDir;

/// `default` cases, or `PROPTEST_CASES` when set for a deeper run. A failing
/// input is saved in `proptest-regressions/`; commit that file.
fn config(default: u32) -> ProptestConfig {
    let mut config = ProptestConfig::default();
    if std::env::var_os("PROPTEST_CASES").is_none() {
        config.cases = default;
    }
    config.failure_persistence = Some(Box::new(FileFailurePersistence::WithSource(
        "proptest-regressions",
    )));
    config
}

/// Items as taggers write them, at most one of each.
fn items() -> impl Strategy<Value = Vec<Vec<u8>>> {
    let pool = [
        vec![
            text_item(b"\xa9cmt", "old comment"),
            text_item(b"\xa9cmt", ""),
        ],
        vec![text_item(b"\xa9nam", "Title"), text_item(b"\xa9nam", "")],
        vec![text_item(b"\xa9grp", "Group"), text_item(b"\xa9grp", "")],
        vec![
            text_item(b"\xa9day", "2019"),
            text_item(b"\xa9gen", "House"),
        ],
        vec![tmpo_item(128), tmpo_item(0)],
        vec![itunes_item("initialkey", "Am"), itunes_item("LABEL", "L")],
        vec![itunes_item("BPM", "127.95"), itunes_item("ISRC", "X")],
        vec![pair_item(b"trkn", 1, 9), pair_item(b"disk", 0, 0)],
        vec![
            atom(b"covr", &data(13, &[0xAB; 900])),
            atom(b"zzzz", &data(0, b"?")),
        ],
    ];
    let pool: Vec<_> = pool
        .into_iter()
        .map(|choices| prop::option::of(prop::sample::select(choices)))
        .collect();
    (pool, any::<bool>(), Just(serato_items()))
        .prop_map(|(chosen, serato, items)| {
            let mut out: Vec<Vec<u8>> = chosen.into_iter().flatten().collect();
            if serato {
                out.extend(items);
            }
            out
        })
        .prop_shuffle()
}

fn padding_size() -> impl Strategy<Value = Option<(usize, u8)>> {
    prop_oneof![
        Just(None),
        (8usize..80, 0u8..2).prop_map(Some),
        (200usize..3000, 0u8..2).prop_map(Some),
    ]
}

fn udta() -> impl Strategy<Value = Option<Udta>> {
    let meta = (
        prop_oneof![Just(MetaKind::Full), Just(MetaKind::Plain)],
        prop::option::weighted(0.9, items()),
        padding_size(),
    )
        .prop_map(|(kind, items, padding)| Meta {
            kind,
            handler: *b"mdir",
            items,
            padding,
        });
    let udta = (
        prop::option::weighted(0.9, meta),
        prop::bool::weighted(0.2),
        prop::bool::weighted(0.1),
    )
        .prop_map(|(meta, other, terminator)| Udta {
            meta,
            others: if other {
                atom(b"chpl", &[0; 9])
            } else {
                Vec::new()
            },
            terminator,
        });
    prop::option::weighted(0.9, udta)
}

fn spec() -> impl Strategy<Value = M4a> {
    let atoms = (
        any::<bool>(),
        prop::collection::vec(1usize..500, 1..4),
        1usize..4,
        1usize..5,
    );
    let sizes = (
        any::<bool>(),
        prop::bool::weighted(0.2),
        prop::bool::weighted(0.2),
        prop::bool::weighted(0.1),
    );
    (atoms, sizes, udta(), padding_size()).prop_map(
        |((moov_first, mdats, traks, chunks), (co64, moov64, mdat64, to_end), udta, padding)| M4a {
            // An atom that runs to the end has to be last.
            moov_first: moov_first || to_end,
            mdats,
            traks,
            chunks_per_trak: chunks,
            co64,
            udta,
            top_padding: padding,
            large_moov: moov64,
            large_mdat: mdat64,
            mdat_to_end: to_end,
            ..M4a::default()
        },
    )
}

fn text() -> impl Strategy<Value = String> {
    prop_oneof![
        "[a-zA-Z0-9 #/é日☃]{0,40}[a-z]",
        (100usize..4000).prop_map(|n| "x".repeat(n)),
    ]
}

fn field_value(field: F) -> BoxedStrategy<Option<String>> {
    let value = match field {
        F::Year => "(19|20)[0-9]{2}".boxed(),
        F::Bpm => prop_oneof![
            (1u32..300).prop_map(|n| n.to_string()),
            (10u32..3000).prop_map(|n| format!("{}.{}", n / 10, n % 10)),
        ]
        .boxed(),
        F::Key => "(1[0-2]|[1-9])[AB]".boxed(),
        F::Isrc => "[A-Z]{2}[A-Z0-9]{3}[0-9]{7}".boxed(),
        F::ReleaseDate => "20[0-9]{2}-0[1-9]-1[0-9]".boxed(),
        F::TrackNumber | F::DiscNumber => (1u16..99, prop::option::of(1u16..99))
            .prop_map(|(n, total)| total.map_or_else(|| n.to_string(), |t| format!("{n}/{t}")))
            .boxed(),
        _ => "[a-zA-Z0-9é日]{1,30}".boxed(),
    };
    prop::option::weighted(0.8, value).boxed()
}

fn edits() -> impl Strategy<Value = Vec<(F, Option<String>)>> {
    prop::sample::subsequence(WRITABLE_FIELDS.to_vec(), 1..WRITABLE_FIELDS.len()).prop_flat_map(
        |fields| {
            fields
                .into_iter()
                .map(|field| (Just(field), field_value(field)))
                .collect::<Vec<_>>()
        },
    )
}

fn sorted(mut items: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    items.sort();
    items
}

proptest! {
    #![proptest_config(config(96))]

    #[test]
    fn comment_writes_change_only_the_comment(spec in spec(), comment in text()) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.m4a");
        let original = spec.build();
        fs::write(&path, &original).unwrap();
        let roots = ProtectedRoots::from_environment();
        let before = read(&original);
        let hash = hash_payload(&path).unwrap();
        let old = original_value(&path, F::Comment, read_metadata(&path).unwrap().tags.comment);

        write_comment(&roots, &path, Some(&comment)).unwrap();
        let written = read(&fs::read(&path).unwrap());
        let got = read_metadata(&path).unwrap().tags.comment;
        prop_assert_eq!(got.as_deref(), Some(comment.as_str()));
        prop_assert_eq!(&written.mdats, &before.mdats);
        prop_assert_eq!(&written.chunks, &before.chunks);
        prop_assert_eq!(&written.other, &before.other);
        let rest = |items: &[Vec<u8>]| -> Vec<Vec<u8>> {
            items.iter().filter(|i| item_name(i) != "©cmt").cloned().collect()
        };
        prop_assert_eq!(rest(&written.items), rest(&before.items));
        prop_assert_eq!(&hash_payload(&path).unwrap(), &hash);

        write_comment(&roots, &path, old.as_deref()).unwrap();
        let restored = read(&fs::read(&path).unwrap());
        prop_assert_eq!(&restored.mdats, &before.mdats);
        prop_assert_eq!(&restored.chunks, &before.chunks);
        prop_assert_eq!(sorted(restored.items), sorted(before.items));
        prop_assert_eq!(&hash_payload(&path).unwrap(), &hash);
    }

    #[test]
    fn field_writes_read_back_and_restore(spec in spec(), edits in edits()) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.m4a");
        let original = spec.build();
        fs::write(&path, &original).unwrap();
        let roots = ProtectedRoots::from_environment();
        let before = read(&original);
        let tags = read_metadata(&path).unwrap().tags;
        let old: Vec<FieldEdit> = edits
            .iter()
            .map(|(field, _)| FieldEdit {
                field: *field,
                value: original_value(&path, *field, field.file_value(&tags)),
            })
            .collect();

        let wanted: Vec<FieldEdit> = edits
            .iter()
            .map(|(field, value)| FieldEdit { field: *field, value: value.clone() })
            .collect();
        write_fields(&roots, &path, &wanted).unwrap();
        let after = read_metadata(&path).unwrap().tags;
        for (field, value) in &edits {
            prop_assert!(reads_as(*field, &after, value.as_deref()), "{field:?} {value:?} {after:?}");
        }
        let written = read(&fs::read(&path).unwrap());
        prop_assert_eq!(&written.mdats, &before.mdats);
        prop_assert_eq!(&written.chunks, &before.chunks);
        prop_assert_eq!(&written.other, &before.other);
        for serato in serato_items() {
            prop_assert_eq!(written.items.contains(&serato), before.items.contains(&serato));
        }

        let restore: Vec<FieldEdit> = old
            .into_iter()
            .filter(|edit| !reads_as(edit.field, &after, edit.value.as_deref()))
            .collect();
        write_fields(&roots, &path, &restore).unwrap();
        prop_assert_eq!(read_metadata(&path).unwrap().tags, tags);
        prop_assert_eq!(read(&fs::read(&path).unwrap()).mdats, before.mdats);
    }

    /// Random damage is refused without touching the file, or written; the
    /// writer never panics or hangs.
    #[test]
    fn damaged_files_are_refused_or_written(
        spec in spec(),
        damage in prop::collection::vec((any::<prop::sample::Index>(), any::<u32>()), 1..6),
        cut in prop::option::of(any::<prop::sample::Index>()),
        comment in text(),
    ) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.m4a");
        let mut bytes = spec.build();
        for (at, word) in damage {
            let at = at.index(bytes.len() - 4);
            bytes[at..at + 4].copy_from_slice(&word.to_be_bytes());
        }
        if let Some(cut) = cut {
            bytes.truncate(cut.index(bytes.len()));
        }
        fs::write(&path, &bytes).unwrap();
        let roots = ProtectedRoots::from_environment();
        if write_comment(&roots, &path, Some(&comment)).is_err() {
            prop_assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }
}
