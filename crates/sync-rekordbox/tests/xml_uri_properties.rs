//! Adversarial property tests for Rekordbox `Location` URI percent-encoding
//! and `rekordbox.xml` write -> read round-trips and malformed XML rejection.

use std::path::{Path, PathBuf};

use overtone_sync_rekordbox::{
    PlaylistNode, RekordboxXml, XmlTrack, location_from_uri, location_uri, parse_playlist_xml,
    parse_xml, to_xml,
};
use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;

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

fn xml_safe_string() -> impl Strategy<Value = String> {
    // Excludes XML-illegal control chars and whitespace controls that `to_xml`
    // intentionally normalizes to spaces, so exact round-trip holds.
    "[a-zA-Z0-9 !#$%&'()*+,./:;<=>?@\\[\\]^_`{|}~\"éÉ日🎧-]{0,32}"
}

fn raw_text_with_controls() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![
            4 => any::<char>(),
            1 => prop::sample::select(vec!['&', '<', '>', '"', '\'', '\0', '\t', '\n', '\r', '\u{1b}', '\u{7f}', '\u{fffe}']),
        ],
        0..40,
    )
    .prop_map(|chars| chars.into_iter().collect())
}

fn unix_component() -> impl Strategy<Value = String> {
    "[a-zA-Z0-9 %#?&+()_.,;=@~éÉ日🎧-]{1,16}"
        .prop_filter("normal component", |s| s != "." && s != "..")
}

fn unix_path() -> impl Strategy<Value = PathBuf> {
    prop::collection::vec(unix_component(), 1..6).prop_map(|parts| {
        let mut path = PathBuf::from("/");
        for part in parts {
            path.push(part);
        }
        path
    })
}

fn xml_track(id: u32) -> impl Strategy<Value = XmlTrack> {
    (
        unix_path(),
        prop::option::of(xml_safe_string()),
        prop::option::of(xml_safe_string()),
        prop::option::of(xml_safe_string()),
        prop::option::of(xml_safe_string()),
        prop::option::of(xml_safe_string()),
        prop::option::of(xml_safe_string()),
        prop::option::of(xml_safe_string()),
        prop::option::of(1u64..100_000_000),
        prop::option::of(1u32..7200),
        prop::option::of(6000u32..20000), // hundredths of BPM so `:.2` round-trips
        prop::option::of(1950i32..2030),
    )
        .prop_map(
            move |(
                location,
                name,
                artist,
                album,
                genre,
                comments,
                remixer,
                label,
                size_bytes,
                total_time_s,
                bpm_hundredths,
                year,
            )| XmlTrack {
                track_id: id,
                location,
                name,
                artist,
                album,
                genre,
                kind: Some("FLAC File".into()),
                size_bytes,
                total_time_s,
                average_bpm: bpm_hundredths.map(|b| f64::from(b) / 100.0),
                tonality: Some("8A".into()),
                bit_rate_kbps: Some(1411),
                sample_rate_hz: Some(44_100),
                comments,
                remixer,
                label,
                year,
                date_added: Some("2026-12-28".into()),
            },
        )
}

fn playlist_node(track_ids: Vec<u32>, depth: u32) -> BoxedStrategy<PlaylistNode> {
    let empty = track_ids.is_empty();
    let leaf = (
        xml_safe_string(),
        prop::collection::vec(
            if empty {
                Just(1u32).boxed()
            } else {
                prop::sample::select(track_ids.clone()).boxed()
            },
            0..=track_ids.len().min(6),
        ),
    )
        .prop_map(move |(name, ids)| PlaylistNode::Playlist {
            name,
            track_ids: if empty { vec![] } else { ids },
        });
    if depth == 0 {
        return leaf.boxed();
    }
    prop_oneof![
        3 => leaf,
        1 => (
            xml_safe_string(),
            prop::collection::vec(playlist_node(track_ids, depth - 1), 0..4),
        )
            .prop_map(|(name, children)| PlaylistNode::Folder { name, children }),
    ]
    .boxed()
}

proptest! {
    #![proptest_config(config(256))]

    /// Every Unix path (spaces, `%`, `#`, `?`, `&`, Unicode NFC/NFD, nested
    /// folders) round-trips byte-identically through `location_uri` and
    /// `location_from_uri`.
    #[test]
    fn location_uri_round_trips_unicode_paths(path in unix_path()) {
        let uri = location_uri(&path);
        prop_assert!(uri.starts_with("file://localhost/"));
        prop_assert!(!uri["file://".len()..].contains("//"));
        prop_assert_eq!(location_from_uri(&uri), Some(path));
    }

    /// Arbitrary strings into `location_from_uri` never panic.
    #[test]
    fn location_from_uri_arbitrary_never_panics(input in ".*") {
        let _ = location_from_uri(&input);
    }

    /// Non-UTF-8 raw Unix path bytes round-trip losslessly through
    /// `location_uri` -> `location_from_uri`.
    #[cfg(unix)]
    #[test]
    fn location_uri_round_trips_non_utf8_unix_bytes(
        segments in prop::collection::vec(
            prop::collection::vec(1u8..=255u8, 1..16)
                .prop_filter("no slash or dots", |b| {
                    !b.contains(&b'/') && b != b"." && b != b".."
                }),
            1..5,
        ),
    ) {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let mut raw = Vec::new();
        for seg in segments {
            raw.push(b'/');
            raw.extend_from_slice(&seg);
        }
        let path = PathBuf::from(OsString::from_vec(raw));
        let uri = location_uri(&path);
        prop_assert_eq!(location_from_uri(&uri), Some(path));
    }

    /// Arbitrary `RekordboxXml` documents (overlapping track memberships,
    /// special XML chars in artist/title/vibe names, empty/nested folders,
    /// stable TrackIDs) round-trip cleanly through `to_xml` -> `parse_xml`.
    #[test]
    fn rekordbox_xml_round_trips(
        (tracks, playlists) in (0usize..8).prop_flat_map(|n| {
            let track_strats: Vec<_> = (1..=u32::try_from(n).unwrap())
                .map(xml_track)
                .collect();
            let ids: Vec<u32> = (1..=u32::try_from(n).unwrap()).collect();
            (
                track_strats,
                prop::collection::vec(playlist_node(ids, 2), 0..4),
            )
        }),
        product_version in "[0-9a-zA-Z.-]{1,12}",
    ) {
        let doc = RekordboxXml {
            product_version,
            tracks,
            playlists,
        };
        let xml = to_xml(&doc);
        let parsed = parse_xml(&xml).expect("valid XML parses");
        prop_assert_eq!(parsed, doc);
    }

    /// Even when names/fields contain XML-illegal control chars (`\0`, `\x1b`,
    /// `\u{fffe}`), `to_xml` strips them and emits well-formed XML that
    /// `parse_xml` accepts without error.
    #[test]
    fn rekordbox_xml_sanitizes_control_characters(
        name in raw_text_with_controls(),
        artist in raw_text_with_controls(),
        vibe in raw_text_with_controls(),
    ) {
        let doc = RekordboxXml {
            product_version: "1.0".into(),
            tracks: vec![XmlTrack {
                track_id: 1,
                location: PathBuf::from("/Music/a.mp3"),
                name: Some(name),
                artist: Some(artist),
                ..XmlTrack::default()
            }],
            playlists: vec![PlaylistNode::Playlist {
                name: vibe,
                track_ids: vec![1],
            }],
        };
        let xml = to_xml(&doc);
        let parsed = parse_xml(&xml).expect("sanitized XML must parse");
        prop_assert_eq!(parsed.tracks.len(), 1);
        prop_assert_eq!(parsed.tracks[0].track_id, 1);
    }

    /// Arbitrary or truncated XML strings into `parse_xml` and
    /// `parse_playlist_xml` never panic.
    #[test]
    fn rekordbox_xml_malformed_never_panics(input in ".*") {
        let _ = parse_xml(&input);
        let _ = parse_playlist_xml(&input);
    }
}

#[test]
fn percent_encoding_rejects_sign_prefix_and_bad_hex() {
    // Rust's `u8::from_str_radix("+1", 16)` returns `Ok(1)` unless we check
    // `is_ascii_hexdigit`. Make sure malformed `%+1` and `%-1` are rejected.
    assert_eq!(location_from_uri("file://localhost/a%+1b"), None);
    assert_eq!(location_from_uri("file://localhost/a%-1b"), None);
    assert_eq!(location_from_uri("file://localhost/a%1"), None);
    assert_eq!(location_from_uri("file://localhost/a%ZZ"), None);
    assert_eq!(
        location_from_uri("file://localhost/a%20b"),
        Some(Path::new("/a b").to_path_buf())
    );
}

#[test]
fn non_finite_and_non_positive_bpm_in_rekordbox_xml_is_ignored() {
    let xml = r#"<DJ_PLAYLISTS Version="1.0.0">
        <COLLECTION Entries="4">
            <TRACK TrackID="1" AverageBpm="NaN" Location="file://localhost/a.mp3"/>
            <TRACK TrackID="2" AverageBpm="inf" Location="file://localhost/b.mp3"/>
            <TRACK TrackID="3" AverageBpm="0.00" Location="file://localhost/c.mp3"/>
            <TRACK TrackID="4" AverageBpm="-120.0" Location="file://localhost/d.mp3"/>
        </COLLECTION>
        <PLAYLISTS><NODE Type="0" Name="ROOT" Count="0"/></PLAYLISTS>
    </DJ_PLAYLISTS>"#;
    let doc = parse_xml(xml).expect("parses");
    for track in &doc.tracks {
        assert_eq!(track.average_bpm, None, "track {}", track.track_id);
    }
}
