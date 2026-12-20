//! Properties of the Serato `.crate` codec and name helpers.

use overtone_sync_serato::codec::{CrateFile, encode_utf16be};
use overtone_sync_serato::names::{crate_filename, parse_crate_filename};
use overtone_sync_serato::neworder::NewOrder;
use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;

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

fn tag() -> impl Strategy<Value = [u8; 4]> {
    prop_oneof![
        Just(*b"vrsn"),
        Just(*b"ptrk"),
        Just(*b"tvcn"),
        Just(*b"zzzz"),
        prop::array::uniform4(any::<u8>())
            .prop_filter("not a container tag", |t| ![*b"osrt", *b"ovct", *b"otrk"]
                .contains(t)),
    ]
}

fn record(depth: u32) -> BoxedStrategy<Vec<u8>> {
    let leaf = (tag(), prop::collection::vec(any::<u8>(), 0..40)).prop_map(|(t, p)| frame(t, &p));
    if depth == 0 {
        return leaf.boxed();
    }
    prop_oneof![
        3 => leaf,
        1 => (prop_oneof![Just(*b"osrt"), Just(*b"ovct"), Just(*b"otrk")],
              prop::collection::vec(record(depth - 1), 0..4))
            .prop_map(|(t, kids)| frame(t, &kids.concat())),
    ]
    .boxed()
}

fn frame(tag: [u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = tag.to_vec();
    out.extend(u32::try_from(payload.len()).unwrap().to_be_bytes());
    out.extend(payload);
    out
}

proptest! {
    #![proptest_config(config(256))]

    /// Any well-formed TLV stream parses and serializes back to the same bytes.
    #[test]
    fn structured_crates_round_trip_exactly(records in prop::collection::vec(record(3), 0..8)) {
        let bytes = records.concat();
        let parsed = CrateFile::parse(&bytes).expect("well-formed stream parses");
        prop_assert_eq!(parsed.to_bytes().unwrap(), bytes);
    }

    /// Arbitrary bytes: never panic, and when they parse they round trip.
    #[test]
    fn arbitrary_bytes_never_panic_and_round_trip_when_accepted(bytes in prop::collection::vec(any::<u8>(), 0..300)) {
        if let Ok(parsed) = CrateFile::parse(&bytes) {
            prop_assert_eq!(parsed.to_bytes().unwrap(), bytes);
        }
    }

    /// Mutating one byte of a real-looking crate never panics.
    #[test]
    fn mutated_crates_never_panic(at in 0usize..2000, value in any::<u8>(), n in 0usize..20) {
        let mut file = CrateFile::new();
        let paths: Vec<String> = (0..n).map(|i| format!("Users/dj/Music/t{i}.flac")).collect();
        file.set_track_paths(&paths);
        let mut bytes = file.to_bytes().unwrap();
        let at = at % bytes.len();
        bytes[at] = value;
        if let Ok(parsed) = CrateFile::parse(&bytes) {
            let _ = parsed.track_paths();
            let _ = parsed.columns();
            let _ = parsed.sort_order();
            prop_assert_eq!(parsed.to_bytes().unwrap(), bytes);
        }
    }

    /// Track paths of any Unicode text survive a write and re-read.
    #[test]
    fn track_paths_round_trip(paths in prop::collection::vec(".{0,60}", 0..20)) {
        let mut file = CrateFile::new();
        file.set_track_paths(&paths);
        let bytes = file.to_bytes().unwrap();
        let parsed = CrateFile::parse(&bytes).unwrap();
        prop_assert_eq!(parsed.track_paths().unwrap(), paths);
    }

    /// A crate name that the writer accepts parses back to the same segments.
    #[test]
    fn crate_filenames_round_trip(segments in prop::collection::vec(".{0,20}", 1..5)) {
        if let Ok(name) = crate_filename(&segments) {
            prop_assert_eq!(parse_crate_filename(&name), Some(segments));
        }
    }

    /// Arbitrary UTF-16 text either parses or errors, and parsed files serialize back.
    #[test]
    fn neworder_round_trips_when_accepted(text in ".{0,120}") {
        let bytes = encode_utf16be(&text);
        if let Ok(parsed) = NewOrder::parse(&bytes) {
            let _ = parsed.crates();
        }
        let valid = encode_utf16be(&format!("[begin record]\n[crate]{}\n[end record]\n", text.replace('\n', "")));
        if let Ok(parsed) = NewOrder::parse(&valid) {
            prop_assert_eq!(parsed.to_bytes(), valid);
        }
    }
}
