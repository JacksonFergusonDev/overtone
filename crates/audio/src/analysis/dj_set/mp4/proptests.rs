//! Adversarial property tests for QuickTime chapter track and Nero `chpl`
//! MP4 chapter parsers.

use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;
use tempfile::TempDir;

use super::chapters;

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

fn atom(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(body.len() + 8).expect("small atom");
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(body);
    out
}

fn atom64(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
    let len = (body.len() + 16) as u64;
    let mut out = Vec::with_capacity(body.len() + 16);
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(body);
    out
}

fn full_atom(kind: [u8; 4], version: u8, body: &[u8]) -> Vec<u8> {
    let mut full = vec![version, 0, 0, 0];
    full.extend_from_slice(body);
    atom(kind, &full)
}

fn run_chapters(bytes: &[u8]) -> std::io::Result<Vec<crate::analysis::dj_set::SetChapter>> {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("set.m4a");
    std::fs::write(&path, bytes).expect("write");
    chapters(&path)
}

fn build_nero_chpl(version: u8, direct_under_moov: bool, entries: &[(u64, String)]) -> Vec<u8> {
    let mut body = vec![version, 0, 0, 0];
    if version != 0 {
        body.extend_from_slice(&[0; 4]);
    }
    body.push(u8::try_from(entries.len()).expect("count <= 255"));
    for (ticks, title) in entries {
        body.extend_from_slice(&ticks.to_be_bytes());
        let encoded = title.as_bytes();
        body.push(u8::try_from(encoded.len()).expect("title <= 255 bytes"));
        body.extend_from_slice(encoded);
    }
    let chpl = atom(*b"chpl", &body);
    let moov_body = if direct_under_moov {
        chpl
    } else {
        atom(*b"udta", &chpl)
    };
    let mut file = atom(*b"ftyp", b"M4A \0\0\0\0M4A isom");
    file.extend_from_slice(&atom(*b"moov", &moov_body));
    file
}

fn build_quicktime_chapters(
    scale: u32,
    use_co64: bool,
    use_utf16: bool,
    entries: &[(u32, String)],
) -> Vec<u8> {
    // Place timed text samples right after ftyp in an mdat atom.
    let ftyp = atom(*b"ftyp", b"M4A \0\0\0\0M4A isom");
    let mut sample_payload = Vec::new();
    let mut sample_sizes = Vec::with_capacity(entries.len());
    for (_, title) in entries {
        let encoded: Vec<u8> = if use_utf16 {
            let mut buf = vec![0xfe, 0xff];
            for unit in title.encode_utf16() {
                buf.extend_from_slice(&unit.to_be_bytes());
            }
            buf
        } else {
            title.as_bytes().to_vec()
        };
        let text_len = u16::try_from(encoded.len()).expect("short title");
        let sample_len = u32::from(text_len) + 2;
        sample_payload.extend_from_slice(&text_len.to_be_bytes());
        sample_payload.extend_from_slice(&encoded);
        sample_sizes.push(sample_len);
    }
    let mdat_body_offset = (ftyp.len() + 8) as u64;
    let mdat = atom(*b"mdat", &sample_payload);

    // Track 1: audio track referencing track 2 as chapter track via tref/chap.
    let chap = atom(*b"chap", &2u32.to_be_bytes());
    let tref = atom(*b"tref", &chap);
    let mut tkhd1_body = vec![0u8; 20];
    tkhd1_body[12..16].copy_from_slice(&1u32.to_be_bytes());
    let trak1 = atom(*b"trak", &[atom(*b"tkhd", &tkhd1_body), tref].concat());

    // Track 2: timed text chapter track.
    let mut tkhd2_body = vec![0u8; 20];
    tkhd2_body[12..16].copy_from_slice(&2u32.to_be_bytes());
    let mut mdhd_body = vec![0u8; 20];
    mdhd_body[12..16].copy_from_slice(&scale.to_be_bytes());

    let mut stts_body = u32::try_from(entries.len()).unwrap().to_be_bytes().to_vec();
    for (duration, _) in entries {
        stts_body.extend_from_slice(&1u32.to_be_bytes());
        stts_body.extend_from_slice(&duration.to_be_bytes());
    }
    let stts = full_atom(*b"stts", 0, &stts_body);

    // Put all samples in chunk 1.
    let mut stsc_body = 1u32.to_be_bytes().to_vec();
    stsc_body.extend_from_slice(&1u32.to_be_bytes());
    stsc_body.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_be_bytes());
    stsc_body.extend_from_slice(&1u32.to_be_bytes());
    let stsc = full_atom(*b"stsc", 0, &stsc_body);

    let offsets_atom = if use_co64 {
        let mut body = 1u32.to_be_bytes().to_vec();
        body.extend_from_slice(&mdat_body_offset.to_be_bytes());
        full_atom(*b"co64", 0, &body)
    } else {
        let mut body = 1u32.to_be_bytes().to_vec();
        body.extend_from_slice(&u32::try_from(mdat_body_offset).unwrap().to_be_bytes());
        full_atom(*b"stco", 0, &body)
    };

    let mut stsz_body = 0u32.to_be_bytes().to_vec();
    stsz_body.extend_from_slice(&u32::try_from(sample_sizes.len()).unwrap().to_be_bytes());
    for size in sample_sizes {
        stsz_body.extend_from_slice(&size.to_be_bytes());
    }
    let stsz = full_atom(*b"stsz", 0, &stsz_body);

    let stbl = atom(*b"stbl", &[stts, stsc, offsets_atom, stsz].concat());
    let minf = atom(*b"minf", &stbl);
    let mdia = atom(*b"mdia", &[atom(*b"mdhd", &mdhd_body), minf].concat());
    let trak2 = atom(*b"trak", &[atom(*b"tkhd", &tkhd2_body), mdia].concat());

    let moov = atom(*b"moov", &[trak1, trak2].concat());
    [ftyp, mdat, moov].concat()
}

/// Generates adversarial atom blobs with pathological sizes (`0`, `1` with
/// arbitrary 64-bit `largesize`, `2..8`, huge sizes) and chapter-relevant fourccs.
fn adversarial_atom(depth: u32) -> BoxedStrategy<Vec<u8>> {
    let kind = prop_oneof![
        Just(*b"moov"),
        Just(*b"udta"),
        Just(*b"chpl"),
        Just(*b"trak"),
        Just(*b"tref"),
        Just(*b"chap"),
        Just(*b"tkhd"),
        Just(*b"mdia"),
        Just(*b"mdhd"),
        Just(*b"minf"),
        Just(*b"stbl"),
        Just(*b"stts"),
        Just(*b"stsc"),
        Just(*b"stco"),
        Just(*b"co64"),
        Just(*b"stsz"),
        prop::array::uniform4(any::<u8>()),
    ];
    let payload = if depth == 0 {
        prop::collection::vec(any::<u8>(), 0..64).boxed()
    } else {
        prop_oneof![
            2 => prop::collection::vec(any::<u8>(), 0..64),
            2 => prop::collection::vec(adversarial_atom(depth - 1), 0..4)
                .prop_map(|kids| kids.concat()),
        ]
        .boxed()
    };
    let size_mode = prop_oneof![
        4 => Just(0u8), // normal valid size
        1 => Just(1u8), // size == 0 (to end)
        1 => Just(2u8), // size == 1, valid 64-bit largesize
        1 => Just(3u8), // size == 1, largesize == 0 (pathological!)
        1 => Just(4u8), // size == 1, largesize == u64::MAX
        1 => Just(5u8), // size == 1, truncated before 8-byte largesize
        1 => Just(6u8), // size in 2..8
    ];
    (kind, payload, size_mode, 2u32..8)
        .prop_map(|(kind, body, mode, tiny)| match mode {
            0 => atom(kind, &body),
            1 => {
                let mut out = 0u32.to_be_bytes().to_vec();
                out.extend_from_slice(&kind);
                out.extend_from_slice(&body);
                out
            }
            2 => atom64(kind, &body),
            3 => {
                let mut out = 1u32.to_be_bytes().to_vec();
                out.extend_from_slice(&kind);
                out.extend_from_slice(&0u64.to_be_bytes());
                out.extend_from_slice(&body);
                out
            }
            4 => {
                let mut out = 1u32.to_be_bytes().to_vec();
                out.extend_from_slice(&kind);
                out.extend_from_slice(&u64::MAX.to_be_bytes());
                out.extend_from_slice(&body);
                out
            }
            5 => {
                let mut out = 1u32.to_be_bytes().to_vec();
                out.extend_from_slice(&kind);
                out.extend_from_slice(&body[..body.len().min(4)]);
                out
            }
            _ => {
                let mut out = tiny.to_be_bytes().to_vec();
                out.extend_from_slice(&kind);
                out.extend_from_slice(&body);
                out
            }
        })
        .boxed()
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        let _ = run_chapters(&bytes);
    }

    #[test]
    fn adversarial_atom_trees_never_panic(atoms in prop::collection::vec(adversarial_atom(3), 0..6)) {
        let bytes = atoms.concat();
        let _ = run_chapters(&bytes);
    }

    #[test]
    fn nero_chpl_round_trips(
        version in 0u8..3,
        direct in any::<bool>(),
        entries in prop::collection::vec((0u64..100_000_000_000, "[a-zA-Z0-9 é🎧-]{0,40}"), 0..16),
    ) {
        let bytes = build_nero_chpl(version, direct, &entries);
        let parsed = run_chapters(&bytes).expect("valid chpl parses");
        prop_assert_eq!(parsed.len(), entries.len());
        for (got, (ticks, title)) in parsed.iter().zip(&entries) {
            prop_assert_eq!(&got.title, title.trim());
            let expected_sec = *ticks as f64 / 10_000_000.0;
            prop_assert!((got.start_sec - expected_sec).abs() < 1e-9);
        }
    }

    #[test]
    fn quicktime_chapters_round_trip(
        scale in 1u32..96_000,
        use_co64 in any::<bool>(),
        use_utf16 in any::<bool>(),
        entries in prop::collection::vec((1u32..100_000, "[a-zA-Z0-9 é日🎧]{1,30}"), 1..12),
    ) {
        let bytes = build_quicktime_chapters(scale, use_co64, use_utf16, &entries);
        let parsed = run_chapters(&bytes).expect("valid quicktime track parses");
        prop_assert_eq!(parsed.len(), entries.len());
        let mut expected_ticks = 0u64;
        for (got, (duration, title)) in parsed.iter().zip(&entries) {
            prop_assert_eq!(&got.title, title.trim());
            let expected_sec = expected_ticks as f64 / f64::from(scale);
            prop_assert!((got.start_sec - expected_sec).abs() < 1e-6);
            expected_ticks += u64::from(*duration);
        }
    }

    #[test]
    fn truncated_or_mutated_chapter_files_never_panic(
        entries in prop::collection::vec((1u32..5000, "[a-zA-Z0-9]{1,16}"), 1..5),
        cut in any::<prop::sample::Index>(),
        flips in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..6),
        quicktime in any::<bool>(),
    ) {
        let mut bytes = if quicktime {
            build_quicktime_chapters(1000, false, false, &entries)
        } else {
            let nero: Vec<(u64, String)> = entries
                .iter()
                .enumerate()
                .map(|(i, (_, t))| ((i as u64) * 10_000_000, t.clone()))
                .collect();
            build_nero_chpl(1, false, &nero)
        };
        for (idx, val) in flips {
            let at = idx.index(bytes.len());
            bytes[at] ^= val | 1;
        }
        bytes.truncate(cut.index(bytes.len() + 1));
        let _ = run_chapters(&bytes);
    }
}

#[test]
fn largesize_zero_and_truncated_largesize_do_not_misparse() {
    // An 8-byte atom inside moov with size == 1 followed by trailing bytes
    // in the file (not inside moov) must not read past moov.end.
    let mut inner = 1u32.to_be_bytes().to_vec();
    inner.extend_from_slice(b"chpl");
    let mut file = atom(*b"moov", &inner);
    file.extend_from_slice(&[0; 32]);
    assert!(run_chapters(&file).unwrap().is_empty());

    // A 64-bit atom whose largesize is 0 must not silently extend to end.
    let mut bad64 = 1u32.to_be_bytes().to_vec();
    bad64.extend_from_slice(b"chpl");
    bad64.extend_from_slice(&0u64.to_be_bytes());
    bad64.extend_from_slice(&[0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, b'A']);
    let file = atom(*b"moov", &bad64);
    assert!(run_chapters(&file).unwrap().is_empty());
}

#[test]
fn quicktime_stsc_skips_invalid_zero_and_duplicate_first_chunk() {
    // Build a 2-chunk QuickTime chapter track whose `stsc` table starts with
    // an invalid `first = 0` entry and repeats `first = 1`, followed by a
    // valid `first = 2` entry. Both chunks must still decode cleanly.
    let ftyp = atom(*b"ftyp", b"M4A \0\0\0\0M4A isom");
    let mut payload = Vec::new();
    for title in ["Intro", "Drop"] {
        let len = u16::try_from(title.len()).unwrap();
        payload.extend_from_slice(&len.to_be_bytes());
        payload.extend_from_slice(title.as_bytes());
    }
    let chunk1_off = u32::try_from(ftyp.len() + 8).unwrap();
    let chunk2_off = chunk1_off + 2 + 5;
    let mdat = atom(*b"mdat", &payload);

    let chap = atom(*b"chap", &2u32.to_be_bytes());
    let tref = atom(*b"tref", &chap);
    let mut tkhd1 = vec![0u8; 20];
    tkhd1[12..16].copy_from_slice(&1u32.to_be_bytes());
    let trak1 = atom(*b"trak", &[atom(*b"tkhd", &tkhd1), tref].concat());

    let mut tkhd2 = vec![0u8; 20];
    tkhd2[12..16].copy_from_slice(&2u32.to_be_bytes());
    let mut mdhd = vec![0u8; 20];
    mdhd[12..16].copy_from_slice(&1000u32.to_be_bytes());

    let stts = full_atom(
        *b"stts",
        0,
        &[
            2u32.to_be_bytes(),
            1u32.to_be_bytes(),
            5000u32.to_be_bytes(),
            1u32.to_be_bytes(),
            5000u32.to_be_bytes(),
        ]
        .concat(),
    );
    // 4 stsc entries: invalid first=0, valid first=1, duplicate first=1, valid first=2.
    let stsc = full_atom(
        *b"stsc",
        0,
        &[
            4u32.to_be_bytes(),
            0u32.to_be_bytes(),
            99u32.to_be_bytes(),
            1u32.to_be_bytes(),
            1u32.to_be_bytes(),
            1u32.to_be_bytes(),
            1u32.to_be_bytes(),
            1u32.to_be_bytes(),
            50u32.to_be_bytes(),
            1u32.to_be_bytes(),
            2u32.to_be_bytes(),
            1u32.to_be_bytes(),
            1u32.to_be_bytes(),
        ]
        .concat(),
    );
    let stco = full_atom(
        *b"stco",
        0,
        &[
            2u32.to_be_bytes(),
            chunk1_off.to_be_bytes(),
            chunk2_off.to_be_bytes(),
        ]
        .concat(),
    );
    let stsz = full_atom(
        *b"stsz",
        0,
        &[
            0u32.to_be_bytes(),
            2u32.to_be_bytes(),
            7u32.to_be_bytes(),
            6u32.to_be_bytes(),
        ]
        .concat(),
    );
    let stbl = atom(*b"stbl", &[stts, stsc, stco, stsz].concat());
    let minf = atom(*b"minf", &stbl);
    let mdia = atom(*b"mdia", &[atom(*b"mdhd", &mdhd), minf].concat());
    let trak2 = atom(*b"trak", &[atom(*b"tkhd", &tkhd2), mdia].concat());
    let moov = atom(*b"moov", &[trak1, trak2].concat());

    let parsed = run_chapters(&[ftyp, mdat, moov].concat()).expect("stsc recovers");
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].title, "Intro");
    assert!((parsed[0].start_sec - 0.0).abs() < 1e-6);
    assert_eq!(parsed[1].title, "Drop");
    assert!((parsed[1].start_sec - 5.0).abs() < 1e-6);
}
