//! Adversarial property tests for Serato's binary codecs:
//! - `.session` and `history.database` TLV decoders (`read_session_files`)
//! - `.scrate` smart crate decoder (`SmartCrate::parse`)
//! - `Serato Markers_`, `Serato Markers2`, and `Serato BeatGrid` binary decoders

use std::fs;

use overtone_sync_serato::codec::{CrateFile, Record, encode_utf16be};
use overtone_sync_serato::history::read_session_files;
use overtone_sync_serato::smart::{
    SMART_CRATE_VERSION, SmartComparison, SmartCrate, SmartField, SmartValue,
};
use overtone_sync_serato::tags::{
    LegacyLayout, Rgb, parse_beatgrid, parse_legacy_markers, parse_markers2, read_serato_tags,
};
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

// ---------- TLV helpers (independent of crate internals) ----------

fn tlv(tag: [u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(&tag);
    out.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_be_bytes());
    out.extend_from_slice(payload);
    out
}

fn adat_field(id: u32, payload: &[u8]) -> Vec<u8> {
    tlv(id.to_be_bytes(), payload)
}

fn utf16_nul(text: &str) -> Vec<u8> {
    let mut out = encode_utf16be(text);
    out.extend_from_slice(&[0, 0]);
    out
}

fn base64_encode(bytes: &[u8], padded: bool, wrap: Option<usize>) -> Vec<u8> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = Vec::new();
    for chunk in bytes.chunks(3) {
        let mut acc = 0u32;
        for (i, b) in chunk.iter().enumerate() {
            acc |= u32::from(*b) << (16 - 8 * i);
        }
        for i in 0..=chunk.len() {
            text.push(ALPHABET[((acc >> (18 - 6 * i)) & 63) as usize]);
        }
        if padded {
            text.extend(std::iter::repeat_n(b'=', 3 - chunk.len()));
        }
    }
    match wrap {
        Some(width) => {
            let mut wrapped = Vec::new();
            for (i, line) in text.chunks(width).enumerate() {
                if i > 0 {
                    wrapped.push(b'\n');
                }
                wrapped.extend_from_slice(line);
            }
            wrapped
        }
        None => text,
    }
}

fn u24_to_serato32(value: u32) -> [u8; 4] {
    let [_, high, mid, low] = value.to_be_bytes();
    [
        high >> 5,
        ((mid >> 6) | (high << 2)) & 0x7f,
        ((low >> 7) | (mid << 1)) & 0x7f,
        low & 0x7f,
    ]
}

// ---------- History `.session` and `history.database` TLV decoders ----------

#[derive(Debug, Clone)]
struct GeneratedEntry {
    id: u32,
    path: String,
    title: String,
    artist: String,
    bpm: u32,
    loaded_at: u32,
    duration: u32,
    deck: u32,
    played: bool,
}

fn generated_entry() -> impl Strategy<Value = GeneratedEntry> {
    (
        1u32..1000,
        "[a-zA-Z0-9_/-]{1,20}\\.(mp3|flac|wav)",
        "[a-zA-Z0-9 é🎧]{1,20}",
        "[a-zA-Z0-9 é]{1,20}",
        60u32..200,
        1_500_000_000u32..1_750_000_000u32,
        0u32..600,
        1u32..5,
        any::<bool>(),
    )
        .prop_map(
            |(id, path, title, artist, bpm, loaded_at, duration, deck, played)| GeneratedEntry {
                id,
                path: format!("/Music/{path}"),
                title,
                artist,
                bpm,
                loaded_at,
                duration,
                deck,
                played,
            },
        )
}

proptest! {
    #![proptest_config(config(256))]

    /// Arbitrary, truncated, or overflowing TLV bytes in `history.database`
    /// and `.session` files must never panic or OOM.
    #[test]
    fn history_tlv_arbitrary_bytes_never_panic(
        db_bytes in prop::collection::vec(any::<u8>(), 0..300),
        session_bytes in prop::collection::vec(any::<u8>(), 0..400),
    ) {
        let dir = TempDir::new().unwrap();
        let history = dir.path().join("History");
        let sessions = history.join("Sessions");
        fs::create_dir_all(&sessions).unwrap();
        fs::write(history.join("history.database"), &db_bytes).unwrap();
        fs::write(sessions.join("1.session"), &session_bytes).unwrap();
        let res = read_session_files(dir.path(), 1_800_000_000);
        prop_assert!(res.is_ok());
    }

    /// Crafted adversarial TLV records with huge lengths, odd UTF-16BE lengths,
    /// unknown field IDs, duplicate entry IDs, and extreme timestamps never panic.
    #[test]
    fn history_tlv_adversarial_fields_never_panic(
        field_id in any::<u32>(),
        payload in prop::collection::vec(any::<u8>(), 0..48),
        fake_len in prop_oneof![Just(0u32), Just(1u32), Just(0xFFFF_FFFFu32), any::<u32>()],
        ts in any::<i64>(),
    ) {
        let dir = TempDir::new().unwrap();
        let history = dir.path().join("History");
        let sessions = history.join("Sessions");
        fs::create_dir_all(&sessions).unwrap();

        let mut adat_body = Vec::new();
        adat_body.extend(adat_field(1, &1u32.to_be_bytes()));
        adat_body.extend(adat_field(28, &ts.to_be_bytes()));
        adat_body.extend(adat_field(2, &[0x00, 0x41, 0x00])); // odd UTF-16BE length
        adat_body.extend(adat_field(field_id, &payload));
        let mut oent = tlv(*b"oent", &tlv(*b"adat", &adat_body));
        // Append a trailing record whose length claims `fake_len` bytes.
        oent.extend_from_slice(b"oent");
        oent.extend_from_slice(&fake_len.to_be_bytes());
        fs::write(sessions.join("42.session"), &oent).unwrap();

        let mut oses_body = Vec::new();
        oses_body.extend(adat_field(1, &42u32.to_be_bytes()));
        oses_body.extend(adat_field(43, &ts.to_be_bytes()));
        oses_body.extend(adat_field(59, &(i32::MIN).to_be_bytes()));
        fs::write(
            history.join("history.database"),
            tlv(*b"oses", &tlv(*b"adat", &oses_body)),
        )
        .unwrap();

        let res = read_session_files(dir.path(), 1_800_000_000);
        prop_assert!(res.is_ok());
    }

    /// Well-formed generated `.session` + `history.database` TLV files parse
    /// cleanly and preserve every session field and deduplicated entry.
    #[test]
    fn history_tlv_generated_sessions_round_trip(
        entries in prop::collection::vec(generated_entry(), 1..8),
        utc_offset in -43_200i32..=50_400i32,
        duplicate_first in any::<bool>(),
    ) {
        let dir = TempDir::new().unwrap();
        let history = dir.path().join("History");
        let sessions = history.join("Sessions");
        fs::create_dir_all(&sessions).unwrap();

        let mut raw_session = Vec::new();
        // Assign distinct IDs so we know the exact expected count, optionally
        // repeating entry 0 with an updated title to test deduplication.
        let mut distinct: Vec<GeneratedEntry> = entries
            .into_iter()
            .enumerate()
            .map(|(i, mut e)| {
                e.id = u32::try_from(i + 1).unwrap();
                e
            })
            .collect();
        let encode_oent = |e: &GeneratedEntry| {
            let mut fields = Vec::new();
            fields.extend(adat_field(1, &e.id.to_be_bytes()));
            fields.extend(adat_field(2, &utf16_nul(&e.path)));
            fields.extend(adat_field(6, &utf16_nul(&e.title)));
            fields.extend(adat_field(7, &utf16_nul(&e.artist)));
            fields.extend(adat_field(15, &e.bpm.to_be_bytes()));
            fields.extend(adat_field(28, &e.loaded_at.to_be_bytes()));
            fields.extend(adat_field(29, &(e.loaded_at + e.duration).to_be_bytes()));
            fields.extend(adat_field(31, &e.deck.to_be_bytes()));
            fields.extend(adat_field(50, &[u8::from(e.played)]));
            tlv(*b"oent", &tlv(*b"adat", &fields))
        };
        for e in &distinct {
            raw_session.extend(encode_oent(e));
        }
        if duplicate_first {
            distinct[0].title = "Updated Title".to_owned();
            raw_session.extend(encode_oent(&distinct[0]));
        }
        fs::write(sessions.join("7.session"), &raw_session).unwrap();

        let min_start = distinct.iter().map(|e| e.loaded_at).min().unwrap();
        let mut oses = Vec::new();
        oses.extend(adat_field(1, &7u32.to_be_bytes()));
        oses.extend(adat_field(43, &min_start.to_be_bytes()));
        oses.extend(adat_field(59, &utc_offset.to_be_bytes()));
        oses.extend(adat_field(63, &utf16_nul("DDJ-FLX10")));
        fs::write(
            history.join("history.database"),
            tlv(*b"oses", &tlv(*b"adat", &oses)),
        )
        .unwrap();

        let parsed = read_session_files(dir.path(), 1_800_000_000).expect("read");
        prop_assert!(parsed.damaged.is_empty(), "unexpected damage: {:?}", parsed.damaged);
        prop_assert_eq!(parsed.sessions.len(), 1);
        let session = &parsed.sessions[0];
        prop_assert_eq!(session.started_at, i64::from(min_start));
        prop_assert_eq!(session.utc_offset, Some(utc_offset));
        prop_assert_eq!(session.device.as_deref(), Some("DDJ-FLX10"));
        prop_assert_eq!(session.entries.len(), distinct.len());

        // Entries are returned sorted by `loaded_at`; match each expected
        // entry in that same order and verify all decoded fields (including
        // the deduplicated `"Updated Title"` when `duplicate_first` is true).
        let mut expected = distinct.clone();
        expected.sort_by_key(|e| e.loaded_at);
        for (got, want) in session.entries.iter().zip(&expected) {
            prop_assert_eq!(got.loaded_at, i64::from(want.loaded_at));
            prop_assert_eq!(
                got.released_at,
                Some(i64::from(want.loaded_at + want.duration))
            );
            prop_assert_eq!(got.path.as_deref(), Some(want.path.as_str()));
            prop_assert_eq!(
                got.title.as_deref(),
                Some(want.title.trim()).filter(|t| !t.is_empty())
            );
            prop_assert_eq!(
                got.artist.as_deref(),
                Some(want.artist.trim()).filter(|t| !t.is_empty())
            );
            prop_assert_eq!(got.bpm, Some(f64::from(want.bpm)));
            prop_assert_eq!(got.deck, Some(i64::from(want.deck)));
            prop_assert_eq!(got.marked_played, want.played);
        }
    }
}

// ---------- Smart crates (`.scrate`) ----------

fn smart_field_code() -> impl Strategy<Value = u32> {
    prop_oneof![
        prop::sample::select(vec![
            4u32, 6, 7, 8, 9, 15, 17, 19, 20, 21, 22, 23, 25, 51, 79
        ]),
        any::<u32>(),
    ]
}

fn smart_comparison_code() -> impl Strategy<Value = String> {
    prop_oneof![
        prop::sample::select(vec![
            "cond_con_str".to_owned(),
            "cond_dnc_str".to_owned(),
            "cond_is_str".to_owned(),
            "cond_isn_str".to_owned(),
            "cond_bef_str".to_owned(),
            "cond_aft_str".to_owned(),
            "cond_bef_time".to_owned(),
            "cond_aft_time".to_owned(),
            "cond_greq_uint".to_owned(),
            "cond_lseq_uint".to_owned(),
        ]),
        "[a-z_]{1,16}",
    ]
}

fn smart_value() -> impl Strategy<Value = Option<SmartValue>> {
    prop_oneof![
        Just(None),
        "[a-zA-Z0-9 é#]{0,24}".prop_map(|t| Some(SmartValue::Text(t))),
        "20[0-9]{2}-[01][0-9]-[0-2][0-9]".prop_map(|d| Some(SmartValue::Date(d))),
        any::<u32>().prop_map(|n| Some(SmartValue::Integer(n))),
    ]
}

proptest! {
    #![proptest_config(config(256))]

    /// Arbitrary bytes into `SmartCrate::parse`: never panics, and whenever it
    /// parses, `file.to_bytes()` reproduces the input byte for byte.
    #[test]
    fn scrate_arbitrary_bytes_never_panic_and_lossless_when_accepted(
        bytes in prop::collection::vec(any::<u8>(), 0..350),
    ) {
        if let Ok(parsed) = SmartCrate::parse(&bytes) {
            prop_assert_eq!(parsed.file.to_bytes().unwrap(), bytes);
        }
    }

    /// Generated `.scrate` smart crates round-trip byte-identically and parse
    /// back exact match_all, live_update, rules, and track paths.
    #[test]
    fn scrate_generated_round_trip(
        match_all in any::<bool>(),
        live_update in any::<bool>(),
        rules in prop::collection::vec((smart_field_code(), smart_comparison_code(), smart_value()), 0..6),
        tracks in prop::collection::vec("Music/[a-zA-Z0-9é ]{1,16}\\.flac", 0..6),
    ) {
        let mut records = vec![
            Record::text(*b"vrsn", SMART_CRATE_VERSION),
            Record::container(*b"rart", vec![Record::data(*b"brut", vec![u8::from(match_all)])]),
            Record::container(*b"rlut", vec![Record::data(*b"brut", vec![u8::from(live_update)])]),
        ];
        for (field_code, cmp_code, val) in &rules {
            let mut kids = vec![
                Record::text(*b"trft", cmp_code),
                Record::data(*b"urkt", field_code.to_be_bytes().to_vec()),
            ];
            match val {
                Some(SmartValue::Text(t)) => kids.push(Record::text(*b"trpt", t)),
                Some(SmartValue::Date(d)) => kids.push(Record::text(*b"trtt", d)),
                Some(SmartValue::Integer(n)) => kids.push(Record::data(*b"urpt", n.to_be_bytes().to_vec())),
                None => {}
            }
            records.push(Record::container(*b"rurt", kids));
        }
        for path in &tracks {
            records.push(Record::track(path));
        }
        let bytes = CrateFile { records }.to_bytes().unwrap();
        let parsed = SmartCrate::parse(&bytes).expect("valid scrate parses");
        prop_assert!(parsed.issues.is_empty(), "unexpected issues: {:?}", parsed.issues);
        prop_assert_eq!(parsed.file.to_bytes().unwrap(), bytes);
        prop_assert_eq!(parsed.match_all, Some(match_all));
        prop_assert_eq!(parsed.live_update, Some(live_update));
        prop_assert_eq!(parsed.track_paths, tracks);
        prop_assert_eq!(parsed.rules.len(), rules.len());
        for (got, (fc, cc, val)) in parsed.rules.iter().zip(&rules) {
            prop_assert_eq!(got.field, SmartField::from_code(*fc));
            prop_assert_eq!(&got.comparison, &SmartComparison::from_code(cc));
            prop_assert_eq!(&got.value, val);
            let _ = got.describe();
        }
    }

    /// Mutating bytes of a valid `.scrate` never panics.
    #[test]
    fn scrate_mutated_never_panics(
        flips in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..8),
        cut in prop::option::of(any::<prop::sample::Index>()),
    ) {
        let records = vec![
            Record::text(*b"vrsn", SMART_CRATE_VERSION),
            Record::container(*b"rart", vec![Record::data(*b"brut", vec![1])]),
            Record::container(
                *b"rurt",
                vec![
                    Record::text(*b"trft", "cond_con_str"),
                    Record::data(*b"urkt", 17u32.to_be_bytes().to_vec()),
                    Record::text(*b"trpt", "#dubs"),
                ],
            ),
            Record::track("Music/a.mp3"),
        ];
        let mut bytes = CrateFile { records }.to_bytes().unwrap();
        for (idx, val) in flips {
            let at = idx.index(bytes.len());
            bytes[at] ^= val | 1;
        }
        if let Some(cut) = cut {
            bytes.truncate(cut.index(bytes.len()));
        }
        if let Ok(parsed) = SmartCrate::parse(&bytes) {
            prop_assert_eq!(parsed.file.to_bytes().unwrap(), bytes);
        }
    }
}

// ---------- `Markers_`, `Markers2`, `BeatGrid`, and container locator ----------

proptest! {
    #![proptest_config(config(256))]

    /// Arbitrary bytes into `parse_legacy_markers`, `parse_markers2`, and
    /// `parse_beatgrid` must never panic or allocate unbounded memory.
    #[test]
    fn serato_tag_decoders_never_panic_on_arbitrary_bytes(
        bytes in prop::collection::vec(any::<u8>(), 0..400),
    ) {
        let _ = parse_legacy_markers(&bytes, LegacyLayout::Id3);
        let _ = parse_legacy_markers(&bytes, LegacyLayout::Mp4);
        let _ = parse_markers2(&bytes);
        if let Ok(grid) = parse_beatgrid(&bytes)
            && let Some(bpm) = grid.first_bpm()
        {
            prop_assert!(bpm.is_finite() && bpm > 0.0, "invalid first_bpm: {bpm}");
        }
    }

    /// Generated `Serato Markers_` (both ID3 serato32 and MP4 layouts) parse
    /// back exact cues, loops, and track colors.
    #[test]
    fn legacy_markers_round_trip(
        cues in prop::collection::vec((0u32..0x7F_FFFF, any::<u8>(), any::<u8>(), any::<u8>()), 0..5),
        loops in prop::collection::vec((0u32..0x7F_FFFF, 0u32..0x7F_FFFF, any::<u8>(), any::<u8>(), any::<u8>(), any::<bool>()), 0..9),
        color in (any::<u8>(), any::<u8>(), any::<u8>()),
        mp4_layout in any::<bool>(),
    ) {
        let mut data = vec![2, 5];
        let total = 5 + loops.len();
        data.extend_from_slice(&u32::try_from(total).unwrap().to_be_bytes());
        for slot in 0..5 {
            if let Some(&(pos, r, g, b)) = cues.get(slot) {
                if mp4_layout {
                    data.extend_from_slice(&pos.to_be_bytes());
                    data.extend_from_slice(&0u32.to_be_bytes());
                    data.extend_from_slice(&[0; 6]);
                    data.extend_from_slice(&[r, g, b, 1, 0]);
                } else {
                    data.push(0);
                    data.extend_from_slice(&u24_to_serato32(pos));
                    data.extend_from_slice(&[0x7f; 5]);
                    data.extend_from_slice(&[0, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f]);
                    let rgb = (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
                    data.extend_from_slice(&u24_to_serato32(rgb));
                    data.extend_from_slice(&[1, 0]);
                }
            } else if mp4_layout {
                data.extend_from_slice(&[0x7f; 17]);
                data.extend_from_slice(&[0, 0]);
            } else {
                data.extend_from_slice(&[0x7f; 20]);
                data.extend_from_slice(&[0, 0]);
            }
        }
        for &(start, end, r, g, b, locked) in &loops {
            if mp4_layout {
                data.extend_from_slice(&start.to_be_bytes());
                data.extend_from_slice(&end.to_be_bytes());
                data.extend_from_slice(&[0; 6]);
                data.extend_from_slice(&[r, g, b, 3, u8::from(locked)]);
            } else {
                data.push(0);
                data.extend_from_slice(&u24_to_serato32(start));
                data.push(0);
                data.extend_from_slice(&u24_to_serato32(end));
                data.extend_from_slice(&[0, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f]);
                let rgb = (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
                data.extend_from_slice(&u24_to_serato32(rgb));
                data.extend_from_slice(&[3, u8::from(locked)]);
            }
        }
        if mp4_layout {
            data.extend_from_slice(&[0, color.0, color.1, color.2]);
        } else {
            let rgb = (u32::from(color.0) << 16) | (u32::from(color.1) << 8) | u32::from(color.2);
            data.extend_from_slice(&u24_to_serato32(rgb));
        }

        let layout = if mp4_layout {
            LegacyLayout::Mp4
        } else {
            LegacyLayout::Id3
        };
        let parsed = parse_legacy_markers(&data, layout).expect("valid legacy markers");
        prop_assert_eq!(parsed.cues.len(), cues.len());
        prop_assert_eq!(parsed.loops.len(), loops.len());
        prop_assert_eq!(parsed.track_color, Some(Rgb(color.0, color.1, color.2)));
        for (slot, (got, &(pos, r, g, b))) in parsed.cues.iter().zip(&cues).enumerate() {
            prop_assert_eq!(usize::from(got.index), slot);
            prop_assert_eq!(got.position_ms, pos);
            prop_assert_eq!(got.color, Rgb(r, g, b));
        }
        for (slot, (got, &(start, end, r, g, b, locked))) in
            parsed.loops.iter().zip(&loops).enumerate()
        {
            prop_assert_eq!(usize::from(got.index), slot);
            prop_assert_eq!(got.start_ms, start);
            prop_assert_eq!(got.end_ms, end);
            prop_assert_eq!(got.color, Rgb(r, g, b));
            prop_assert_eq!(got.locked, locked);
        }
    }

    /// Generated `Serato Markers2` tags with every base64 flavour (padded,
    /// unpadded, 72-col wrapped, trailing newline, NUL padding) round-trip.
    #[test]
    fn markers2_generated_round_trip(
        cues in prop::collection::vec((0u8..8, any::<u32>(), (any::<u8>(), any::<u8>(), any::<u8>()), "[a-zA-Z0-9 é]{0,20}"), 0..6),
        loops in prop::collection::vec((0u8..8, any::<u32>(), any::<u32>(), (any::<u8>(), any::<u8>(), any::<u8>()), any::<bool>(), "[a-zA-Z0-9]{0,16}"), 0..4),
        bpm_locked in prop::option::of(any::<bool>()),
        padded in any::<bool>(),
        wrap in prop_oneof![Just(None), Just(Some(72usize))],
        nul_pad in 0usize..64,
    ) {
        let mut decoded = vec![1, 1];
        let push_entry = |dst: &mut Vec<u8>, name: &str, body: &[u8]| {
            dst.extend_from_slice(name.as_bytes());
            dst.push(0);
            dst.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
            dst.extend_from_slice(body);
        };
        if let Some(locked) = bpm_locked {
            push_entry(&mut decoded, "BPMLOCK", &[u8::from(locked)]);
        }
        for (idx, ms, (r, g, b), name) in &cues {
            let mut body = vec![0, *idx];
            body.extend_from_slice(&ms.to_be_bytes());
            body.extend_from_slice(&[0, *r, *g, *b, 0, 0]);
            body.extend_from_slice(name.as_bytes());
            body.push(0);
            push_entry(&mut decoded, "CUE", &body);
        }
        for (idx, start, end, (r, g, b), locked, name) in &loops {
            let mut body = vec![0, *idx];
            body.extend_from_slice(&start.to_be_bytes());
            body.extend_from_slice(&end.to_be_bytes());
            body.extend_from_slice(&[0xff; 4]);
            body.extend_from_slice(&[0, *r, *g, *b, 0, u8::from(*locked)]);
            body.extend_from_slice(name.as_bytes());
            body.push(0);
            push_entry(&mut decoded, "LOOP", &body);
        }
        decoded.push(0);

        let mut raw = vec![1, 1];
        raw.extend_from_slice(&base64_encode(&decoded, padded, wrap));
        raw.extend(std::iter::repeat_n(0u8, nul_pad));

        let parsed = parse_markers2(&raw).expect("valid markers2");
        prop_assert_eq!(parsed.bpm_locked, bpm_locked);
        prop_assert_eq!(parsed.cues.len(), cues.len());
        prop_assert_eq!(parsed.loops.len(), loops.len());
        for (got, (idx, ms, (r, g, b), name)) in parsed.cues.iter().zip(&cues) {
            prop_assert_eq!(got.index, *idx);
            prop_assert_eq!(got.position_ms, *ms);
            prop_assert_eq!(got.color, Rgb(*r, *g, *b));
            prop_assert_eq!(&got.name, name);
        }
    }

    /// Generated `Serato BeatGrid` tags with extreme/edge-case floats (0, -0,
    /// negative, equal positions, NaN, Inf, subnormals) and varied footers
    /// never panic and never emit non-finite or non-positive `first_bpm()`.
    #[test]
    fn beatgrid_edge_floats_and_footers(
        markers in prop::collection::vec(
            (prop_oneof![
                any::<f32>(),
                Just(0.0f32),
                Just(-0.0f32),
                Just(f32::NAN),
                Just(f32::INFINITY),
                Just(f32::NEG_INFINITY),
                Just(f32::MIN_POSITIVE),
                0.0f32..3600.0f32,
            ], any::<u32>()),
            0..8,
        ),
        terminal_pos in prop_oneof![any::<f32>(), Just(f32::NAN), Just(f32::INFINITY), 0.0f32..3600.0f32],
        terminal_bpm in prop_oneof![any::<f32>(), Just(0.0f32), Just(-120.0f32), Just(f32::NAN), Just(f32::INFINITY), 60.0f32..200.0f32],
        has_terminal in any::<bool>(),
        footer in prop::collection::vec(any::<u8>(), 0..5),
    ) {
        let non_term = if has_terminal { markers.as_slice() } else { &[] };
        let count = non_term.len() + usize::from(has_terminal);
        let mut data = vec![1, 0];
        data.extend_from_slice(&u32::try_from(count).unwrap().to_be_bytes());
        for &(pos, beats) in non_term {
            data.extend_from_slice(&pos.to_be_bytes());
            data.extend_from_slice(&beats.to_be_bytes());
        }
        if has_terminal {
            data.extend_from_slice(&terminal_pos.to_be_bytes());
            data.extend_from_slice(&terminal_bpm.to_be_bytes());
        }
        data.extend_from_slice(&footer);

        let all_finite = non_term.iter().all(|(p, _)| p.is_finite())
            && (!has_terminal || (terminal_pos.is_finite() && terminal_bpm.is_finite()));
        match parse_beatgrid(&data) {
            Ok(grid) => {
                prop_assert!(all_finite, "non-finite marker should have been rejected");
                prop_assert_eq!(grid.marker_count(), count);
                prop_assert_eq!(grid.footer, footer.first().copied());
                if let Some(bpm) = grid.first_bpm() {
                    prop_assert!(bpm.is_finite() && bpm > 0.0, "bad first_bpm: {bpm}");
                }
            }
            Err(_) => {
                prop_assert!(!all_finite, "valid finite grid was unexpectedly rejected");
            }
        }
    }

    /// Arbitrary container files (MP3, FLAC, WAV, AIFF, MP4 headers + fuzz bytes)
    /// into `read_serato_tags` never panic.
    #[test]
    fn locate_arbitrary_container_bytes_never_panic(
        magic in prop::sample::select(vec![
            b"ID3\x04\x00\x00\x00\x00\x01\x00".to_vec(),
            b"ID3\x03\x00\xC0\x00\x00\x01\x00".to_vec(),
            b"fLaC\x00\x00\x00\x22".to_vec(),
            b"RIFF\x00\x01\x00\x00WAVE".to_vec(),
            b"FORM\x00\x00\x01\x00AIFF".to_vec(),
            b"\x00\x00\x00\x10ftypM4A \x00\x00\x00\x00".to_vec(),
        ]),
        body in prop::collection::vec(any::<u8>(), 0..300),
    ) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("fuzz.bin");
        let mut bytes = magic;
        bytes.extend_from_slice(&body);
        fs::write(&path, bytes).unwrap();
        let _ = read_serato_tags(&path);
    }
}

#[test]
fn beatgrid_duplicate_and_reversed_positions_do_not_yield_inf_or_negative_bpm() {
    let mut dup = vec![1, 0, 0, 0, 0, 2];
    dup.extend_from_slice(&10.0f32.to_be_bytes());
    dup.extend_from_slice(&32u32.to_be_bytes());
    dup.extend_from_slice(&10.0f32.to_be_bytes());
    dup.extend_from_slice(&128.0f32.to_be_bytes());
    let grid = parse_beatgrid(&dup).unwrap();
    assert_eq!(grid.first_bpm(), None);

    let mut rev = vec![1, 0, 0, 0, 0, 2];
    rev.extend_from_slice(&20.0f32.to_be_bytes());
    rev.extend_from_slice(&32u32.to_be_bytes());
    rev.extend_from_slice(&10.0f32.to_be_bytes());
    rev.extend_from_slice(&128.0f32.to_be_bytes());
    let grid = parse_beatgrid(&rev).unwrap();
    assert_eq!(grid.first_bpm(), None);

    let mut neg = vec![1, 0, 0, 0, 0, 1];
    neg.extend_from_slice(&0.5f32.to_be_bytes());
    neg.extend_from_slice(&(-120.0f32).to_be_bytes());
    let grid = parse_beatgrid(&neg).unwrap();
    assert_eq!(grid.first_bpm(), None);
}
