use proptest::prelude::*;

use super::page::{PAGE_SIZE, TableType, pack_row_counts, unpack_row_counts};
use super::string::{LONG_ASCII_KIND, LONG_UTF16LE_KIND, decode_string, encode_string};
use super::{DeviceLibrary, PdbFileType, PdbPlaylistNode, PdbTrack, validate_pdb, write_pdb};

fn sample_track(index: usize) -> PdbTrack {
    PdbTrack {
        title: format!("Track {index:03}"),
        artist: Some(format!("Artist {}", index % 7)),
        remixer: index
            .is_multiple_of(5)
            .then(|| format!("Remixer {}", index % 3)),
        album: Some(format!("Album {}", index % 4)),
        genre: Some(if index.is_multiple_of(2) {
            "Drum & Bass".into()
        } else {
            "UK Garage".into()
        }),
        label: Some("Hospital Records".into()),
        key: Some(if index.is_multiple_of(2) {
            "8A".into()
        } else {
            "11B".into()
        }),
        comment: Some("Club weapon #dubs".into()),
        mix_name: None,
        isrc: Some("GBAYE0601498".into()),
        bpm: Some(128.0 + (index % 50) as f64 * 0.25),
        duration_secs: 245,
        bitrate_kbps: 1411,
        sample_rate: 44_100,
        sample_depth: 16,
        file_size: 42_000_000,
        file_type: PdbFileType::Aiff,
        year: 2025,
        track_number: u32::try_from(index + 1).unwrap(),
        disc_number: 1,
        rating: 4,
        color_id: 2,
        artwork_path: None,
        file_path: format!("/Vibes/Track_{index:03}.aiff"),
        analyze_path: format!("/PIONEER/USBANLZ/P001/{index:08X}/ANLZ0000.DAT"),
        analyze_date: "2026-12-28".into(),
        date_added: "2026-12-28".into(),
        release_date: Some("2025-06-01".into()),
        autoload_hotcues: true,
    }
}

#[test]
fn empty_library_writes_all_20_tables_and_validates() {
    let bytes = write_pdb(&DeviceLibrary::default()).unwrap();
    assert!(bytes.len().is_multiple_of(PAGE_SIZE));
    let parsed = validate_pdb(&bytes).unwrap();
    assert_eq!(parsed.page_size as usize, PAGE_SIZE);
    assert_eq!(parsed.num_tables, 20);
    assert_eq!(parsed.tables.len(), 20);
    assert!(parsed.tracks.is_empty());
    assert_eq!(parsed.colors.len(), 8);
    assert!(!parsed.columns.is_empty());
}

#[test]
fn full_library_with_nested_playlists_and_unicode_round_trips() {
    let mut t0 = sample_track(0);
    t0.title = "Café del Mar — Édition 日本語".into();
    t0.artist = Some("Søren & Björk".into());
    t0.comment = Some("A".repeat(150)); // forces Long ASCII (0x40)
    t0.file_type = PdbFileType::Flac;
    t0.bpm = Some(174.25);

    let mut t1 = sample_track(1);
    t1.file_type = PdbFileType::Mp3;
    t1.bpm = Some(130.50);

    let lib = DeviceLibrary {
        tracks: vec![t0, t1],
        playlists: vec![PdbPlaylistNode::Folder {
            name: "Dubs".into(),
            children: vec![
                PdbPlaylistNode::Playlist {
                    name: "Deep".into(),
                    track_indices: vec![0, 1],
                },
                PdbPlaylistNode::Playlist {
                    name: "Rollers".into(),
                    track_indices: vec![1],
                },
            ],
        }],
    };

    let bytes = write_pdb(&lib).unwrap();
    let parsed = validate_pdb(&bytes).unwrap();
    assert_eq!(parsed.tracks.len(), 2);
    assert_eq!(parsed.tracks[0].title, "Café del Mar — Édition 日本語");
    assert_eq!(parsed.tracks[0].tempo, 17425);
    assert_eq!(parsed.tracks[0].file_type, PdbFileType::Flac as u16);
    assert_eq!(parsed.tracks[0].comment, "A".repeat(150));
    assert_eq!(parsed.tracks[0].autoload_hotcues, "ON");
    assert_eq!(parsed.artists[&parsed.tracks[0].artist_id], "Søren & Björk");
    assert_eq!(parsed.tracks[1].tempo, 13050);
    assert_eq!(parsed.playlist_tree.len(), 3);
    assert_eq!(parsed.playlist_entries.len(), 3);

    // Artists, genres, keys should be sorted alphabetically.
    let artist_names: Vec<&str> = parsed.artists.values().map(String::as_str).collect();
    let mut expected = artist_names.clone();
    expected.sort_by_key(|a| a.to_lowercase());
    assert_eq!(artist_names, expected);
}

#[test]
fn multi_page_pagination_handles_hundreds_of_tracks_and_entries() {
    let count = 60;
    let tracks: Vec<PdbTrack> = (0..count).map(sample_track).collect();
    let playlists = vec![PdbPlaylistNode::Playlist {
        name: "Big Set".into(),
        track_indices: (0..count).collect(),
    }];
    let bytes = write_pdb(&DeviceLibrary { tracks, playlists }).unwrap();
    let parsed = validate_pdb(&bytes).unwrap();
    assert_eq!(parsed.tracks.len(), count);
    assert_eq!(parsed.playlist_entries.len(), count);
    let tracks_table = parsed
        .tables
        .iter()
        .find(|t| t.table_type == TableType::Tracks)
        .unwrap();
    assert!(
        tracks_table.last_page > tracks_table.first_page + 1,
        "60 tracks should span multiple data pages"
    );
}

#[test]
fn string_encoding_boundaries_select_exact_formats() {
    // Empty -> single byte 0x03
    let empty = encode_string("").unwrap();
    assert_eq!(empty, vec![0x03]);
    assert_eq!(decode_string(&empty).unwrap(), (String::new(), 1));

    // Max short ASCII (126 bytes) -> 127 bytes total, header 0xFF
    let s126 = "a".repeat(126);
    let e126 = encode_string(&s126).unwrap();
    assert_eq!(e126.len(), 127);
    assert_eq!(e126[0], 0xFF);
    assert_eq!(decode_string(&e126).unwrap(), (s126, 127));

    // 127 ASCII -> Long ASCII (0x40), 131 bytes total
    let s127 = "b".repeat(127);
    let e127 = encode_string(&s127).unwrap();
    assert_eq!(e127[0], LONG_ASCII_KIND);
    assert_eq!(e127.len(), 131);
    assert_eq!(decode_string(&e127).unwrap(), (s127, 131));

    // Non-ASCII -> UTF-16LE (0x90)
    let uni = "Écoute ✓";
    let e_uni = encode_string(uni).unwrap();
    assert_eq!(e_uni[0], LONG_UTF16LE_KIND);
    assert_eq!(
        decode_string(&e_uni).unwrap(),
        (uni.to_owned(), e_uni.len())
    );
}

#[test]
fn row_count_bitfield_packs_and_unpacks() {
    for offsets in [0u16, 1, 15, 16, 17, 127, 240, 255, 512, 8191] {
        for rows in [0u16, 1, 16, 240, 2047] {
            let packed = pack_row_counts(offsets, rows);
            assert_eq!(unpack_row_counts(packed), (offsets, rows));
        }
    }
}

#[test]
fn oversized_unicode_metadata_and_embedded_nuls_fit_in_page_and_validate() {
    let mut track = sample_track(0);
    track.title = "Title\0With\0Nuls\nLine2".into();
    track.artist = Some("Artist\0Name".into());
    track.comment = Some(format!("\0{}", "日本語🎵é".repeat(1000)));
    let bytes = write_pdb(&DeviceLibrary {
        tracks: vec![track],
        playlists: vec![PdbPlaylistNode::Playlist {
            name: "Set\0List".into(),
            track_indices: vec![0],
        }],
    })
    .unwrap();
    let parsed = validate_pdb(&bytes).unwrap();
    assert_eq!(parsed.tracks.len(), 1);
    assert_eq!(parsed.tracks[0].title, "TitleWithNuls Line2");
    assert!(!parsed.tracks[0].comment.contains('\0'));
    assert_eq!(parsed.tracks[0].comment.chars().count(), 512);
    assert_eq!(parsed.artists[&parsed.tracks[0].artist_id], "ArtistName");
    assert_eq!(parsed.playlist_tree[&1].name, "SetList");
}

#[test]
fn rejects_corrupt_pdb_images() {
    let bytes = write_pdb(&DeviceLibrary {
        tracks: vec![sample_track(0)],
        playlists: vec![],
    })
    .unwrap();
    // Truncated
    assert!(validate_pdb(&bytes[..bytes.len() - 1]).is_err());
    // Bad header magic
    let mut bad_magic = bytes.clone();
    bad_magic[0] = 1;
    assert!(validate_pdb(&bad_magic).is_err());
    // Corrupt foreign key: artist_id in first track data page
    let parsed = validate_pdb(&bytes).unwrap();
    let tracks_tbl = parsed
        .tables
        .iter()
        .find(|t| t.table_type == TableType::Tracks)
        .unwrap();
    let data_page_start = (tracks_tbl.first_page as usize + 1) * PAGE_SIZE;
    let mut bad_fk = bytes.clone();
    // Track 0 starts at DATA_HEAP_OFFSET (0x28); artist_id is at +0x44
    bad_fk[data_page_start + 0x28 + 0x44..data_page_start + 0x28 + 0x48]
        .copy_from_slice(&999_999u32.to_le_bytes());
    assert!(validate_pdb(&bad_fk).is_err());
}

proptest! {
    #[test]
    fn device_sql_string_round_trips_any_unicode(s in "\\PC{0,300}") {
        let encoded = encode_string(&s).unwrap();
        let (decoded, consumed) = decode_string(&encoded).unwrap();
        prop_assert_eq!(decoded, s);
        prop_assert_eq!(consumed, encoded.len());
    }

    #[test]
    fn random_track_batches_produce_valid_pdb(
        titles in prop::collection::vec("[A-Za-z0-9 éöü日本語_-]{1,40}", 0..25),
        bpms in prop::collection::vec(60.0f64..200.0, 25..26),
    ) {
        let tracks: Vec<PdbTrack> = titles
            .into_iter()
            .enumerate()
            .map(|(i, title)| {
                let mut t = sample_track(i);
                t.title = title;
                t.bpm = Some(bpms[0] + i as f64 * 0.1);
                t
            })
            .collect();
        let playlists = if tracks.is_empty() {
            vec![]
        } else {
            vec![PdbPlaylistNode::Playlist {
                name: "PropTest".into(),
                track_indices: (0..tracks.len()).collect(),
            }]
        };
        let bytes = write_pdb(&DeviceLibrary { tracks: tracks.clone(), playlists }).unwrap();
        let parsed = validate_pdb(&bytes).unwrap();
        prop_assert_eq!(parsed.tracks.len(), tracks.len());
        for (expected, actual) in tracks.iter().zip(&parsed.tracks) {
            prop_assert_eq!(&actual.title, &expected.title);
            prop_assert_eq!(&actual.file_path, &expected.file_path);
            prop_assert_eq!(&actual.analyze_path, &expected.analyze_path);
        }
    }
}
