//! Adversarial property tests for 11+ field tag writes (`write_fields`),
//! exact byte restoration (`restore_originals`), and malformed/deeply-nested
//! structural refusals across MP3, WAV, AIFF, FLAC, and M4A.

mod common;

use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use overtone_audio::hash::hash_payload;
use overtone_audio::tags::raw::{self, Container, Layout};
use overtone_audio::tags::{
    FieldEdit, WRITABLE_FIELDS, WriteOutcome, capture_fields, read_metadata, reads_as,
    restore_originals, write_comment, write_fields,
};
use overtone_fs::ProtectedRoots;
use overtone_model::MetadataField as F;
use overtone_testkit::{Fixture, Signal, write_fixture};
use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;
use tempfile::TempDir;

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

fn roots() -> ProtectedRoots {
    ProtectedRoots::none()
}

fn synchsafe(v: usize) -> [u8; 4] {
    [21, 14, 7, 0].map(|shift| u8::try_from((v >> shift) & 0x7F).unwrap())
}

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

fn len32(len: usize) -> u32 {
    u32::try_from(len).unwrap()
}

fn at(offset: u64) -> usize {
    usize::try_from(offset).unwrap()
}

/// Realistic, valid values for any writable `MetadataField`.
fn field_value(field: F) -> BoxedStrategy<Option<String>> {
    let value = match field {
        F::Year => "(19|20)[0-9]{2}".boxed(),
        F::Bpm => prop_oneof![
            (60u32..200).prop_map(|n| n.to_string()),
            (600u32..2000).prop_map(|n| format!("{}.{}", n / 10, n % 10)),
        ]
        .boxed(),
        F::Key => "(1[0-2]|[1-9])[AB]".boxed(),
        F::Isrc => "[A-Z]{2}[A-Z0-9]{3}[0-9]{7}".boxed(),
        F::ReleaseDate => prop_oneof![
            "20[0-9]{2}",
            "20[0-9]{2}-0[1-9]",
            "20[0-9]{2}-0[1-9]-[12][0-9]",
        ]
        .boxed(),
        F::TrackNumber | F::DiscNumber => (1u16..50, prop::option::of(1u16..50))
            .prop_map(|(n, total)| total.map_or_else(|| n.to_string(), |t| format!("{n}/{t}")))
            .boxed(),
        F::Genre => "[a-zA-ZéÉ日][a-zA-Z0-9 &éÉ日-]{1,20}[a-zA-ZéÉ日]"
            .prop_filter("not ID3v2 TCON shorthand", |g| g != "RX" && g != "CR")
            .boxed(),
        // Non-empty trimmed text covering ASCII, Latin-1 accents, CJK, and emoji.
        _ => "[a-zA-Z0-9éÉ日☃][a-zA-Z0-9 #/éÉ日☃]{0,24}[a-zA-Z0-9éÉ日]".boxed(),
    };
    prop::option::weighted(0.8, value).boxed()
}

fn field_edits() -> impl Strategy<Value = Vec<(F, Option<String>)>> {
    prop::sample::subsequence(WRITABLE_FIELDS.to_vec(), 1..=WRITABLE_FIELDS.len()).prop_flat_map(
        |fields| {
            fields
                .into_iter()
                .map(|field| (Just(field), field_value(field)))
                .collect::<Vec<_>>()
        },
    )
}

/// Text body encoded in Latin-1 (0), UTF-16 LE with BOM (1), UTF-16 BE (2, v2.4), or UTF-8 (3, v2.4).
fn encode_text_frame(major: u8, encoding_choice: u8, text: &str) -> Vec<u8> {
    let is_latin1 = text.chars().all(|c| u32::from(c) <= 0xFF);
    let enc = match encoding_choice % 4 {
        0 if is_latin1 => 0,
        2 if major == 4 => 2,
        3 if major == 4 => 3,
        _ => 1,
    };
    let mut out = vec![enc];
    match enc {
        0 => out.extend(text.chars().map(|c| u8::try_from(u32::from(c)).unwrap())),
        1 => {
            out.extend_from_slice(&[0xFF, 0xFE]);
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_le_bytes());
            }
        }
        2 => {
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_be_bytes());
            }
        }
        _ => out.extend_from_slice(text.as_bytes()),
    }
    out
}

#[derive(Debug, Clone)]
struct RichTagSpec {
    major: u8,
    tag_unsync: bool,
    experimental: bool,
    encoding_choice: u8,
    include_existing_fields: bool,
    padding: usize,
}

fn rich_tag_strategy() -> impl Strategy<Value = RichTagSpec> {
    (
        prop_oneof![Just(3u8), Just(4u8)],
        any::<bool>(),
        any::<bool>(),
        0u8..4,
        any::<bool>(),
        prop_oneof![Just(0usize), Just(4096usize)],
    )
        .prop_map(
            |(
                major,
                tag_unsync,
                experimental,
                encoding_choice,
                include_existing_fields,
                padding,
            )| {
                RichTagSpec {
                    major,
                    tag_unsync: tag_unsync && major == 3,
                    experimental,
                    encoding_choice,
                    include_existing_fields,
                    padding,
                }
            },
        )
}

fn build_rich_id3(spec: &RichTagSpec) -> Vec<u8> {
    let mut frames: Vec<(&str, bool, Vec<u8>)> = vec![
        (
            "GEOB",
            spec.major == 4,
            common::geob("Serato Markers2", &[0x01, 0x01, 0xFF, 0xE0, 0x00, 0x42]),
        ),
        (
            "PRIV",
            false,
            common::priv_frame("TRAKTOR4", &[0xFF, 0x00, 0xAA, 0xBB]),
        ),
        ("APIC", spec.major == 4, common::apic()),
        (
            "COMM",
            false,
            common::comm(*b"eng", "iTunNORM", " 00000100"),
        ),
    ];
    if spec.include_existing_fields {
        let enc = |t: &str| encode_text_frame(spec.major, spec.encoding_choice, t);
        frames.push(("TIT2", false, enc("Original Title")));
        frames.push(("TPE1", false, enc("Original Artist")));
        frames.push(("TPUB", false, enc("Original Label")));
        frames.push(("TBPM", false, enc("126.5")));
        frames.push(("TKEY", false, enc("8A")));
        frames.push(("GRP1", false, enc("Original Group")));
        frames.push(("TRCK", false, enc("03/12")));
        frames.push((
            if spec.major == 4 { "TDRC" } else { "TYER" },
            false,
            enc("2020"),
        ));
    }

    let mut body = Vec::new();
    for (id, frame_unsync, data) in &frames {
        let (flags, stored) = if spec.major == 4 && *frame_unsync {
            let mut stored = synchsafe(data.len()).to_vec();
            stored.extend(unsync(data));
            (0x0003u16, stored)
        } else {
            (0u16, data.clone())
        };
        body.extend_from_slice(id.as_bytes());
        if spec.major == 4 {
            body.extend_from_slice(&synchsafe(stored.len()));
        } else {
            body.extend_from_slice(&len32(stored.len()).to_be_bytes());
        }
        body.extend_from_slice(&flags.to_be_bytes());
        body.extend_from_slice(&stored);
    }
    body.resize(body.len() + spec.padding, 0);
    let mut flags = if spec.experimental { 0x20 } else { 0 };
    if spec.tag_unsync {
        body = unsync(&body);
        flags |= 0x80;
    }
    let mut tag = b"ID3".to_vec();
    tag.extend_from_slice(&[spec.major, 0, flags]);
    tag.extend_from_slice(&synchsafe(body.len()));
    tag.extend(body);
    tag
}

/// Runs `write_fields`, verifies every invariant, then runs `restore_originals`
/// and verifies tags, frames, audio payload, and (when tag size did not grow)
/// exact byte-for-byte file equality.
fn write_fields_and_restore(
    path: &Path,
    container: Container,
    edits: &[(F, Option<String>)],
) -> Result<(Layout, Layout, Vec<u8>, Vec<u8>), TestCaseError> {
    let before_bytes = fs::read(path).unwrap();
    let before_layout = raw::inspect(path, container)
        .map_err(|e| TestCaseError::fail(format!("initial walk failed: {e}")))?;
    let before_tags = read_metadata(path).unwrap().tags;
    let before_hash = hash_payload(path).unwrap().hash;

    let fields: Vec<F> = edits.iter().map(|(f, _)| *f).collect();
    let captured = capture_fields(path, &fields)
        .map_err(|e| TestCaseError::fail(format!("capture_fields failed: {e}")))?;
    let wanted: Vec<FieldEdit> = edits
        .iter()
        .map(|(field, value)| FieldEdit {
            field: *field,
            value: value.clone(),
        })
        .collect();

    let outcome = write_fields(&roots(), path, &wanted)
        .map_err(|e| TestCaseError::fail(format!("write_fields failed: {e}")))?;
    let after_bytes = fs::read(path).unwrap();
    if matches!(outcome, WriteOutcome::Unchanged) {
        prop_assert_eq!(&before_bytes, &after_bytes, "Unchanged touched bytes");
    }

    let after_layout = raw::inspect(path, container)
        .map_err(|e| TestCaseError::fail(format!("post-write walk failed: {e}")))?;
    let after_tags = read_metadata(path).unwrap().tags;
    let after_hash = hash_payload(path).unwrap().hash;
    prop_assert_eq!(&before_hash, &after_hash, "payload hash changed on write");
    prop_assert_eq!(
        &before_bytes[at(before_layout.payload.start)..at(before_layout.payload.end)],
        &after_bytes[at(after_layout.payload.start)..at(after_layout.payload.end)],
        "payload bytes changed on write"
    );
    prop_assert_eq!(
        &before_bytes[at(before_layout.trailer.start)..],
        &after_bytes[at(after_layout.trailer.start)..],
        "trailer bytes changed on write"
    );
    for (field, value) in edits {
        prop_assert!(
            reads_as(*field, &after_tags, value.as_deref()),
            "field {field:?} did not read back as {value:?} (got {after_tags:?})"
        );
    }

    // Restore via recorded Original snapshots and assert exact restoration.
    let originals = common::recorded(path, &captured);
    let restored = restore_originals(&roots(), path, &originals)
        .map_err(|e| TestCaseError::fail(format!("restore_originals failed: {e}")))?;
    prop_assert_eq!(restored.kept, [], "restore unexpectedly kept fields");
    prop_assert_eq!(
        restored.by_value,
        [],
        "restore unexpectedly fell back to by_value"
    );

    let restored_bytes = fs::read(path).unwrap();
    let restored_layout = raw::inspect(path, container)
        .map_err(|e| TestCaseError::fail(format!("post-restore walk failed: {e}")))?;
    let restored_tags = read_metadata(path).unwrap().tags;
    let restored_hash = hash_payload(path).unwrap().hash;
    prop_assert_eq!(
        &before_hash,
        &restored_hash,
        "payload hash changed on restore"
    );
    prop_assert_eq!(restored_tags, before_tags, "tags differ after restore");

    // When the edit fit inside existing padding (so tag/metadata length stayed
    // constant), restoring must reproduce the original file byte for byte!
    if before_bytes.len() == after_bytes.len() {
        prop_assert_eq!(
            &restored_bytes,
            &before_bytes,
            "restore was not byte-for-byte identical even though padding absorbed the write"
        );
    }

    Ok((before_layout, restored_layout, before_bytes, restored_bytes))
}

fn base_flac() -> &'static Vec<u8> {
    static BASE: OnceLock<Vec<u8>> = OnceLock::new();
    BASE.get_or_init(|| {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("base.flac");
        let signal = Signal {
            seconds: 0.3,
            ..Signal::noise(18_000.0)
        };
        write_fixture(&path, &signal, Fixture::Flac { bits: 16 }).unwrap();
        fs::read(path).unwrap()
    })
}

fn build_rich_flac(padding: usize, include_existing: bool) -> Vec<u8> {
    let base = base_flac();
    let probe = TempDir::new().unwrap();
    let p = probe.path().join("p.flac");
    fs::write(&p, base).unwrap();
    let layout = raw::inspect(&p, Container::Flac).unwrap();
    let flac = layout.flac.unwrap();
    let audio = &base[at(flac.audio_start)..];

    // Mixed In Key JSON payload in KEY must never be overwritten or removed.
    let mik_tag = format!("KEY={}{}", "eyJhbGdvcml0aG0iOjk5", "LCJrZXkiOiI4QSJ9");
    let mut entries = vec![
        "SERATO_MARKERS_V2=QUJDREVGRw==",
        "SERATO_BEATGRID=SElKS0xNTg==",
        mik_tag.as_str(),
    ];
    if include_existing {
        entries.extend([
            "TITLE=Old Title",
            "ARTIST=Old Artist",
            "ORGANIZATION=Old Org",
            "BPM=124.25",
            "INITIALKEY=5A",
            "TRACKNUMBER=02",
            "TRACKTOTAL=10",
            "DATE=2018",
        ]);
    }

    let blocks: Vec<(u8, Vec<u8>)> = vec![
        (0, flac.blocks[0].body.clone()),
        (2, b"riff\x01\x02\x03\x04".to_vec()),
        (3, vec![0xFFu8; 36]),
        (4, common::vorbis_block("proptest-vendor", &entries)),
        (6, common::picture_block()),
        (1, vec![0u8; padding]),
    ];

    let mut out = b"fLaC".to_vec();
    let n = blocks.len();
    for (i, (kind, body)) in blocks.iter().enumerate() {
        let last = if i + 1 == n { 0x80 } else { 0 };
        out.push(kind | last);
        out.extend(&len32(body.len()).to_be_bytes()[1..]);
        out.extend(body);
    }
    out.extend(audio);
    out
}

proptest! {
    #![proptest_config(config(48))]

    #[test]
    fn mp3_multi_field_write_and_exact_restore(
        spec in rich_tag_strategy(),
        edits in field_edits(),
        has_id3v1 in any::<bool>(),
    ) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("track.mp3");
        let mut bytes = build_rich_id3(&spec);
        bytes.extend(common::mpeg_frames(32));
        if has_id3v1 {
            let mut v1 = b"TAG".to_vec();
            v1.resize(128, b' ');
            bytes.extend(v1);
        }
        fs::write(&path, &bytes).unwrap();
        let (before, restored, _, _) = write_fields_and_restore(&path, Container::Mp3, &edits)?;
        prop_assert_eq!(
            before.id3v2.unwrap().frames,
            restored.id3v2.unwrap().frames,
            "restored ID3 frames differ from original"
        );
    }

    #[test]
    fn flac_multi_field_write_and_exact_restore(
        padding in prop_oneof![Just(0usize), Just(4096usize)],
        include_existing in any::<bool>(),
        edits in field_edits(),
    ) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("track.flac");
        fs::write(&path, build_rich_flac(padding, include_existing)).unwrap();
        let (before, restored, _, _) = write_fields_and_restore(&path, Container::Flac, &edits)?;
        let before_vc = before.flac.as_ref().unwrap().vorbis_comment().unwrap().unwrap();
        let restored_vc = restored.flac.as_ref().unwrap().vorbis_comment().unwrap().unwrap();
        prop_assert_eq!(before_vc, restored_vc, "restored Vorbis comments differ");
    }

    #[test]
    fn wav_and_aiff_multi_field_write_and_exact_restore(
        aiff in any::<bool>(),
        dual_id3 in any::<bool>(),
        odd_extra in any::<bool>(),
        spec in rich_tag_strategy().prop_map(|mut s| {
            s.tag_unsync = false;
            s
        }),
        edits in field_edits(),
    ) {
        let dir = TempDir::new().unwrap();
        let name = if aiff { "track.aiff" } else { "track.wav" };
        let container = if aiff { Container::Aiff } else { Container::Wav };
        let tag1 = build_rich_id3(&spec);
        let mut chunks: Vec<(&[u8; 4], Vec<u8>)> = vec![
            (b"bext", if odd_extra { vec![1, 2, 3, 4, 5] } else { vec![1, 2, 3, 4] }),
            (b"ID3 ", tag1),
        ];
        if dual_id3 && !aiff {
            let second = RichTagSpec {
                major: if spec.major == 4 { 3 } else { 4 },
                tag_unsync: false,
                experimental: false,
                encoding_choice: 0,
                include_existing_fields: spec.include_existing_fields,
                padding: spec.padding,
            };
            chunks.push((b"id3 ", build_rich_id3(&second)));
        }
        let path = common::iff_with_chunks(dir.path(), name, aiff, &chunks);
        let (before, restored, _, _) = write_fields_and_restore(&path, container, &edits)?;
        prop_assert_eq!(
            before.id3v2.unwrap().frames,
            restored.id3v2.unwrap().frames,
            "first ID3 chunk frames differ after restore"
        );
        if let (Some(b2), Some(r2)) = (before.second_id3v2, restored.second_id3v2) {
            prop_assert_eq!(b2.frames, r2.frames, "second ID3 chunk frames differ after restore");
        }
    }
}

/// Adversarial regression tests for structural hazards that must be refused
/// cleanly without stack overflow, panic, or modifying the file.
#[test]
fn deeply_nested_mp4_atoms_are_refused_without_stack_overflow() {
    let dir = TempDir::new().unwrap();
    let ftyp = common::m4a::atom(b"ftyp", b"M4A \0\0\0\0M4A isom");
    let mdat = common::m4a::atom(b"mdat", &[0xAA; 64]);

    // 4,000 nested `udta` atoms inside `moov` would stack-overflow without a
    // depth bound in `refuse_nested_item_locations`.
    let mut nested_udta = Vec::new();
    for _ in 0..4_000 {
        nested_udta = common::m4a::atom(b"udta", &nested_udta);
    }
    let moov = common::m4a::atom(b"moov", &nested_udta);
    let bytes = [ftyp.clone(), mdat.clone(), moov].concat();
    let path = dir.path().join("deep_udta.m4a");
    fs::write(&path, &bytes).unwrap();
    assert!(raw::inspect(&path, Container::Mp4).is_err());
    assert!(write_comment(&roots(), &path, Some("x")).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes, "file must stay untouched");

    // 4,000 nested `trak` atoms inside `moov` would stack-overflow in `collect`.
    let mut nested_trak = Vec::new();
    for _ in 0..4_000 {
        nested_trak = common::m4a::atom(b"trak", &nested_trak);
    }
    let moov_trak = common::m4a::atom(b"moov", &nested_trak);
    let bytes_trak = [ftyp, mdat, moov_trak].concat();
    let path_trak = dir.path().join("deep_trak.m4a");
    fs::write(&path_trak, &bytes_trak).unwrap();
    assert!(write_comment(&roots(), &path_trak, Some("x")).is_err());
    assert_eq!(fs::read(&path_trak).unwrap(), bytes_trak);
}

#[test]
fn id3_hazards_extended_header_footer_and_bad_unsync_are_refused_untouched() {
    let dir = TempDir::new().unwrap();
    let mpeg = common::mpeg_frames(16);

    // Extended header (flag 0x40), v2.4 footer (flag 0x10), compressed frame,
    // encrypted frame, grouped frame, invalid unsync, non-synchsafe v2.4 size.
    let mut ext = common::id3_tag(4, &[("TIT2", 0, b"\x03T".to_vec())], 16);
    ext[5] = 0x40;
    let mut footer = common::id3_tag(4, &[("TIT2", 0, b"\x03T".to_vec())], 16);
    footer[5] = 0x10;
    let compressed = common::id3_tag(4, &[("TIT2", 0x0008, b"\x03T".to_vec())], 16);
    let encrypted = common::id3_tag(4, &[("TIT2", 0x0004, b"\x03T".to_vec())], 16);
    let grouped = common::id3_tag(4, &[("TIT2", 0x0040, b"\x03T".to_vec())], 16);
    let mut bad_unsync = common::id3_tag(3, &[("GEOB", 0, vec![0xFF, 0xE0, 0x01])], 0);
    bad_unsync[5] = 0x80; // Marked unsynced without actually inserting 0x00 after 0xFF.

    for (i, tag) in [ext, footer, compressed, encrypted, grouped, bad_unsync]
        .into_iter()
        .enumerate()
    {
        let mut bytes = tag;
        bytes.extend_from_slice(&mpeg);
        let path = dir.path().join(format!("hazard_{i}.mp3"));
        fs::write(&path, &bytes).unwrap();
        assert!(
            write_fields(
                &roots(),
                &path,
                &[FieldEdit {
                    field: F::Title,
                    value: Some("New".into()),
                }]
            )
            .is_err(),
            "hazard {i} should be refused"
        );
        assert_eq!(fs::read(&path).unwrap(), bytes, "hazard {i} modified file");
    }
}

#[test]
fn mp4_nonzero_meta_flags_does_not_fail_verification_when_clearing_last_item() {
    let dir = TempDir::new().unwrap();
    let mut spec = common::m4a::M4a::with_items(vec![common::m4a::text_item(b"\xa9cmt", "only")]);
    spec.meta_mut().padding = None;
    let mut bytes = spec.build();
    // Flip the `meta` flags byte to non-zero (1) so `meta` isn't a stock
    // Overtone-created atom. Clearing the last item must keep `meta` and
    // succeed instead of removing it and failing verification.
    let meta_pos = bytes
        .windows(4)
        .position(|w| w == b"meta")
        .expect("meta atom");
    bytes[meta_pos + 7] = 1;
    let path = dir.path().join("meta_flags.m4a");
    fs::write(&path, &bytes).unwrap();
    write_comment(&roots(), &path, None).expect("clearing comment succeeds");
    assert_eq!(read_metadata(&path).unwrap().tags.comment, None);
}

#[test]
fn mp4_64bit_largesize_meta_ilst_item_and_data_write_clear_and_restore() {
    fn atom64(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
        let len = (body.len() + 16) as u64;
        let mut out = Vec::with_capacity(body.len() + 16);
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(&kind);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    let dir = TempDir::new().unwrap();
    // 1. 64-bit `largesize` `meta`, `ilst`, and `©cmt` item (with standard
    // 32-bit `data`, which lofty 0.25.5 reads): full write, byte-exact
    // restore, and clearing the last item while preserving the 64-bit `meta`.
    let mut spec = common::m4a::M4a {
        udta: None,
        top_padding: None,
        ..common::m4a::M4a::default()
    };
    let data32 = common::m4a::data(1, b"old 64-bit comment");
    let item64 = atom64(*b"\xa9cmt", &data32);
    let ilst64 = atom64(*b"ilst", &item64);
    let hdlr = b"\0\0\0\x21hdlr\0\0\0\0\0\0\0\0mdirappl\0\0\0\0\0\0\0\0\0";
    let meta_body = [&[0u8; 4][..], &hdlr[..], &ilst64].concat();
    let meta64 = atom64(*b"meta", &meta_body);
    spec.udta = Some(common::m4a::Udta {
        meta: None,
        others: meta64,
        terminator: false,
    });
    let original = spec.build();
    let path = dir.path().join("wide64.m4a");
    fs::write(&path, &original).unwrap();

    let orig_hash = hash_payload(&path).unwrap().hash;
    assert_eq!(
        read_metadata(&path).unwrap().tags.comment.as_deref(),
        Some("old 64-bit comment")
    );

    // Capture -> overwrite comment -> verify -> restore original 64-bit item.
    let captured = capture_fields(&path, &[F::Comment]).expect("capture 64-bit comment");
    write_comment(&roots(), &path, Some("new comment")).expect("write comment");
    assert_eq!(
        read_metadata(&path).unwrap().tags.comment.as_deref(),
        Some("new comment")
    );
    assert_eq!(hash_payload(&path).unwrap().hash, orig_hash);

    let originals = common::recorded(&path, &captured);
    let restored = restore_originals(&roots(), &path, &originals).expect("restore 64-bit item");
    assert!(restored.kept.is_empty(), "kept: {:?}", restored.kept);
    assert!(
        restored.by_value.is_empty(),
        "by_value: {:?}",
        restored.by_value
    );
    assert_eq!(
        read_metadata(&path).unwrap().tags.comment.as_deref(),
        Some("old 64-bit comment")
    );
    assert_eq!(fs::read(&path).unwrap(), original, "exact byte restore");

    // Clearing the only item under a 64-bit `meta` atom must preserve the
    // 64-bit `meta` atom rather than deleting it and failing verification.
    write_comment(&roots(), &path, None).expect("clear comment under 64-bit meta");
    assert_eq!(read_metadata(&path).unwrap().tags.comment, None);
    let layout = raw::inspect(&path, Container::Mp4)
        .expect("inspect")
        .mp4
        .expect("mp4");
    assert_eq!(layout.meta.expect("64-bit meta preserved").atom.header, 16);
    assert_eq!(hash_payload(&path).unwrap().hash, orig_hash);

    // 2. A 64-bit `largesize` `data` child atom: Overtone's own MP4 walker
    // parses it cleanly, while lofty 0.25.5 cannot decode 64-bit `data` atoms,
    // so `write_comment` must refuse cleanly without touching the file.
    let data_body = [&1u32.to_be_bytes()[..], &[0u8; 4], b"wide data"].concat();
    let data64 = atom64(*b"data", &data_body);
    let item_with_data64 = atom64(*b"\xa9cmt", &data64);
    let ilst_data64 = atom64(*b"ilst", &item_with_data64);
    let meta_data64 = atom64(*b"meta", &[&[0u8; 4][..], &hdlr[..], &ilst_data64].concat());
    let spec_data64 = common::m4a::M4a {
        udta: Some(common::m4a::Udta {
            meta: None,
            others: meta_data64,
            terminator: false,
        }),
        top_padding: None,
        ..common::m4a::M4a::default()
    };
    let bytes_data64 = spec_data64.build();
    let path_data64 = dir.path().join("wide_data64.m4a");
    fs::write(&path_data64, &bytes_data64).unwrap();
    let walked = raw::inspect(&path_data64, Container::Mp4)
        .expect("raw walker handles 64-bit data atom")
        .mp4
        .expect("mp4");
    assert_eq!(walked.comment().as_deref(), Some("wide data"));
    assert!(write_comment(&roots(), &path_data64, Some("x")).is_err());
    assert_eq!(fs::read(&path_data64).unwrap(), bytes_data64);
}

#[test]
fn id3v2_numeric_genre_code_mismatch_is_caught_by_reread_leaving_file_untouched() {
    let dir = TempDir::new().unwrap();
    let mut bytes = common::id3_tag(3, &[("TIT2", 0, b"\x00Track".to_vec())], 64);
    bytes.extend_from_slice(&common::mpeg_frames(16));
    let path = dir.path().join("numeric_genre.mp3");
    fs::write(&path, &bytes).unwrap();
    // In ID3v2 TCON, bare "00" is decoded by lofty as ID3v1 genre "Blues".
    // The re-read verifier must catch the mismatch and keep the file intact.
    assert!(
        write_fields(
            &roots(),
            &path,
            &[FieldEdit {
                field: F::Genre,
                value: Some("00".into()),
            }]
        )
        .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

/// Real-world APFS clone (`cp -c`) verification over `local/music/` across
/// MP3, FLAC, M4A, WAV, and AIFF. Never modifies the source directory, uses
/// anonymized filenames inside a `TempDir`, and prints only aggregate counts.
#[test]
#[ignore = "real-world APFS clone verification over local/music"]
fn real_world_apfs_clone_write_and_restore_campaign() {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::process::Command;

    use sha2::{Digest, Sha256};

    #[derive(Default)]
    struct Counts {
        total: usize,
        written_and_restored: usize,
        exact_sha256_match: usize,
        padding_changed_but_tags_and_audio_exact: usize,
        refused_and_untouched: usize,
    }

    let music_dir = std::env::var_os("OVERTONE_LOCAL_MUSIC_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/music"),
        PathBuf::from,
    );
    assert!(
        music_dir.is_dir(),
        "local music folder not found; set OVERTONE_LOCAL_MUSIC_DIR"
    );

    let sha256 = |p: &Path| -> [u8; 32] {
        use std::io::Read;
        let mut file = fs::File::open(p).expect("open for sha256");
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 65_536];
        loop {
            let n = file.read(&mut buf).expect("read");
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        hasher.finalize().into()
    };

    let mut per_ext: BTreeMap<String, Counts> = BTreeMap::new();
    let scratch = TempDir::new().expect("tempdir");

    let fields = [
        F::Comment,
        F::Title,
        F::Label,
        F::Year,
        F::Grouping,
        F::Key,
        F::CatalogNumber,
    ];
    let edits = [
        FieldEdit {
            field: F::Title,
            value: Some("Campaign Title".into()),
        },
        FieldEdit {
            field: F::Label,
            value: Some("Overtöne Records".into()),
        },
        FieldEdit {
            field: F::Year,
            value: Some("2025".into()),
        },
        FieldEdit {
            field: F::Grouping,
            value: Some("Peak".into()),
        },
        FieldEdit {
            field: F::Key,
            value: Some("8A".into()),
        },
        FieldEdit {
            field: F::CatalogNumber,
            value: Some("CAT-001".into()),
        },
    ];

    let mut index = 0usize;
    for entry in walkdir::WalkDir::new(&music_dir)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
    {
        let src = entry.path();
        let Some(ext) = src
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
        else {
            continue;
        };
        let norm_ext = match ext.as_str() {
            "mp3" | "flac" | "m4a" | "wav" => ext,
            "aif" | "aiff" => "aiff".to_owned(),
            _ => continue,
        };
        index += 1;
        let counts = per_ext.entry(norm_ext.clone()).or_default();
        counts.total += 1;

        let clone = scratch.path().join(format!("{index:05}.{norm_ext}"));
        let cloned = if cfg!(target_os = "macos") {
            Command::new("cp")
                .arg("-c")
                .arg(src)
                .arg(&clone)
                .status()
                .is_ok_and(|s| s.success())
        } else {
            false
        };
        if !cloned {
            fs::copy(src, &clone).expect("copy");
        }

        let orig_sha = sha256(&clone);
        let orig_payload = hash_payload(&clone).expect("payload hash").hash;
        let Ok(captured) = capture_fields(&clone, &fields) else {
            assert_eq!(sha256(&clone), orig_sha, "refused capture mutated file");
            counts.refused_and_untouched += 1;
            let _ = fs::remove_file(&clone);
            continue;
        };
        let orig_tags = read_metadata(&clone).expect("read_metadata").tags;

        if write_fields(&roots(), &clone, &edits).is_err() {
            assert_eq!(
                sha256(&clone),
                orig_sha,
                "refused write_fields mutated file ({norm_ext} #{index})"
            );
            counts.refused_and_untouched += 1;
            let _ = fs::remove_file(&clone);
            continue;
        }
        if write_comment(&roots(), &clone, Some("#overtone-campaign")).is_err() {
            let originals = common::recorded(&clone, &captured);
            let _ = restore_originals(&roots(), &clone, &originals);
            assert_eq!(
                hash_payload(&clone).expect("payload").hash,
                orig_payload,
                "payload hash changed on refused write_comment ({norm_ext} #{index})"
            );
            counts.refused_and_untouched += 1;
            let _ = fs::remove_file(&clone);
            continue;
        }

        assert_eq!(
            hash_payload(&clone).expect("payload after write").hash,
            orig_payload,
            "audio payload changed after write ({norm_ext} #{index})"
        );
        let written_tags = read_metadata(&clone).expect("read after write").tags;
        assert_eq!(
            written_tags.comment.as_deref(),
            Some("#overtone-campaign"),
            "comment mismatch ({norm_ext} #{index})"
        );
        for edit in &edits {
            assert!(
                reads_as(edit.field, &written_tags, edit.value.as_deref()),
                "field {:?} mismatch ({norm_ext} #{index})",
                edit.field
            );
        }

        let originals = common::recorded(&clone, &captured);
        let restored = restore_originals(&roots(), &clone, &originals)
            .unwrap_or_else(|e| panic!("restore failed on {norm_ext} #{index}: {e}"));
        assert!(
            restored.kept.is_empty(),
            "restore kept fields on {norm_ext} #{index}: {:?}",
            restored.kept
        );
        assert!(
            restored.by_value.is_empty(),
            "restore fell back to by_value on {norm_ext} #{index}: {:?}",
            restored.by_value
        );
        assert_eq!(
            hash_payload(&clone).expect("payload after restore").hash,
            orig_payload,
            "audio payload changed after restore ({norm_ext} #{index})"
        );
        assert_eq!(
            read_metadata(&clone).expect("read after restore").tags,
            orig_tags,
            "tags differ after restore ({norm_ext} #{index})"
        );

        counts.written_and_restored += 1;
        if sha256(&clone) == orig_sha {
            counts.exact_sha256_match += 1;
        } else {
            counts.padding_changed_but_tags_and_audio_exact += 1;
        }
        let _ = fs::remove_file(&clone);
    }

    println!("=== Real-world APFS clone write+restore campaign ===");
    for (ext, c) in &per_ext {
        println!(
            "{ext}: total={} written_and_restored={} exact_sha256={} padding_diff={} refused_untouched={}",
            c.total,
            c.written_and_restored,
            c.exact_sha256_match,
            c.padding_changed_but_tags_and_audio_exact,
            c.refused_and_untouched
        );
    }
    assert!(index > 0, "no audio files found");
}
