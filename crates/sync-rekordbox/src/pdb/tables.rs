//! Row encoders and relational table builder for Rekordbox `export.pdb`.

use std::collections::BTreeMap;

use super::page::{PdbFileBuilder, TableType};
use super::string::{encode_string, sanitize_text};
use super::{DeviceLibrary, PdbError, PdbPlaylistNode, PdbTrack};

/// Conservative per-field character caps so a `TrackRow` with all 21 string
/// slots populated in UTF-16LE always fits comfortably inside a 4096-byte page.
pub const MAX_PDB_TITLE_CHARS: usize = 200;
pub const MAX_PDB_FIELD_CHARS: usize = 160;
pub const MAX_PDB_COMMENT_CHARS: usize = 512;

/// Standard 8 Rekordbox track color labels (IDs 1..=8).
pub const STANDARD_COLORS: &[(u16, &str)] = &[
    (1, "Pink"),
    (2, "Red"),
    (3, "Orange"),
    (4, "Yellow"),
    (5, "Green"),
    (6, "Aqua"),
    (7, "Blue"),
    (8, "Purple"),
];

/// Standard CDJ browse menu columns (Table 16).
pub const STANDARD_COLUMNS: &[(u16, u16, &str)] = &[
    (1, 0x0080, "GENRE"),
    (2, 0x0081, "ARTIST"),
    (3, 0x0082, "ALBUM"),
    (4, 0x0083, "TRACK"),
    (5, 0x0084, "BPM"),
    (6, 0x0085, "RATING"),
    (7, 0x0086, "YEAR"),
    (8, 0x0087, "REMIXER"),
    (9, 0x0088, "LABEL"),
    (10, 0x0089, "ORIGINAL ARTIST"),
    (11, 0x008A, "KEY"),
    (12, 0x008B, "CUE"),
    (13, 0x008C, "COLOR"),
    (14, 0x008D, "COMMENT"),
    (15, 0x008E, "BITRATE"),
    (16, 0x008F, "TIME"),
    (17, 0x0090, "DATE ADDED"),
];

struct LookupTable {
    ordered: Vec<String>,
    ids: BTreeMap<String, u32>,
}

impl LookupTable {
    fn from_values<'a>(values: impl IntoIterator<Item = &'a str>) -> Self {
        let mut unique: Vec<String> = values
            .into_iter()
            .map(|s| sanitize_text(s.trim(), MAX_PDB_FIELD_CHARS))
            .filter(|s| !s.is_empty())
            .collect();
        unique.sort_by(|a, b| {
            a.to_lowercase()
                .cmp(&b.to_lowercase())
                .then_with(|| a.cmp(b))
        });
        unique.dedup();
        let mut ids = BTreeMap::new();
        for (idx, item) in unique.iter().enumerate() {
            let id = u32::try_from(idx + 1).expect("entity count fits in u32");
            ids.insert(item.clone(), id);
        }
        Self {
            ordered: unique,
            ids,
        }
    }

    fn id_of(&self, value: Option<&str>) -> u32 {
        value
            .map(|s| sanitize_text(s.trim(), MAX_PDB_FIELD_CHARS))
            .filter(|s| !s.is_empty())
            .and_then(|s| self.ids.get(&s).copied())
            .unwrap_or(0)
    }
}

struct AlbumRecord {
    id: u32,
    artist_id: u32,
    name: String,
}

struct PlaylistTreeRecord {
    id: u32,
    parent_id: u32,
    sort_order: u32,
    is_folder: bool,
    name: String,
}

struct PlaylistEntryRecord {
    entry_index: u32,
    track_id: u32,
    playlist_id: u32,
}

fn build_albums(
    tracks: &[PdbTrack],
    artists: &LookupTable,
) -> (Vec<AlbumRecord>, BTreeMap<(u32, String), u32>) {
    let mut keys: Vec<(u32, String)> = tracks
        .iter()
        .filter_map(|t| {
            let name = sanitize_text(t.album.as_deref()?.trim(), MAX_PDB_FIELD_CHARS);
            if name.is_empty() {
                return None;
            }
            let artist_id = artists.id_of(t.artist.as_deref());
            Some((artist_id, name))
        })
        .collect();
    keys.sort_by(|a, b| {
        a.1.to_lowercase()
            .cmp(&b.1.to_lowercase())
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.0.cmp(&b.0))
    });
    keys.dedup();
    let mut records = Vec::with_capacity(keys.len());
    let mut map = BTreeMap::new();
    for (idx, (artist_id, name)) in keys.into_iter().enumerate() {
        let id = u32::try_from(idx + 1).expect("album count fits in u32");
        map.insert((artist_id, name.clone()), id);
        records.push(AlbumRecord {
            id,
            artist_id,
            name,
        });
    }
    (records, map)
}

fn visit_playlist_nodes(
    nodes: &[PdbPlaylistNode],
    parent_id: u32,
    track_count: usize,
    next_id: &mut u32,
    tree: &mut Vec<PlaylistTreeRecord>,
    entries: &mut Vec<PlaylistEntryRecord>,
) -> Result<(), PdbError> {
    for (pos, node) in nodes.iter().enumerate() {
        let id = *next_id;
        *next_id = next_id
            .checked_add(1)
            .ok_or_else(|| PdbError::InvalidInput("too many playlist nodes".into()))?;
        let sort_order = u32::try_from(pos).expect("sort_order fits in u32");
        match node {
            PdbPlaylistNode::Folder { name, children } => {
                tree.push(PlaylistTreeRecord {
                    id,
                    parent_id,
                    sort_order,
                    is_folder: true,
                    name: name.clone(),
                });
                visit_playlist_nodes(children, id, track_count, next_id, tree, entries)?;
            }
            PdbPlaylistNode::Playlist {
                name,
                track_indices,
            } => {
                tree.push(PlaylistTreeRecord {
                    id,
                    parent_id,
                    sort_order,
                    is_folder: false,
                    name: name.clone(),
                });
                for (entry_pos, &track_idx) in track_indices.iter().enumerate() {
                    if track_idx >= track_count {
                        return Err(PdbError::InvalidInput(format!(
                            "playlist '{name}' references out-of-range track index {track_idx} (total {track_count})"
                        )));
                    }
                    entries.push(PlaylistEntryRecord {
                        entry_index: u32::try_from(entry_pos + 1)
                            .expect("playlist entry index fits in u32"),
                        track_id: u32::try_from(track_idx + 1).expect("track id fits in u32"),
                        playlist_id: id,
                    });
                }
            }
        }
    }
    Ok(())
}

fn flatten_playlists(
    nodes: &[PdbPlaylistNode],
    track_count: usize,
) -> Result<(Vec<PlaylistTreeRecord>, Vec<PlaylistEntryRecord>), PdbError> {
    let mut tree = Vec::new();
    let mut entries = Vec::new();
    let mut next_id = 1u32;
    visit_playlist_nodes(nodes, 0, track_count, &mut next_id, &mut tree, &mut entries)?;
    Ok((tree, entries))
}

fn index_shift(page_row_idx: usize) -> u16 {
    u16::try_from(page_row_idx.saturating_mul(0x20)).unwrap_or(u16::MAX)
}

fn encode_genre_or_label_row(id: u32, name: &str) -> Result<Vec<u8>, PdbError> {
    let encoded = encode_string(name)?;
    let mut row = Vec::with_capacity(4 + encoded.len());
    row.extend_from_slice(&id.to_le_bytes());
    row.extend_from_slice(&encoded);
    Ok(row)
}

fn encode_artist_row(id: u32, name: &str, page_row_idx: usize) -> Result<Vec<u8>, PdbError> {
    let encoded = encode_string(name)?;
    let shift = index_shift(page_row_idx);
    if encoded.len() <= 200 {
        // Subtype 0x0060: nearby 1-byte offset (0x0A = 10 bytes header)
        let mut row = Vec::with_capacity(10 + encoded.len());
        row.extend_from_slice(&0x0060u16.to_le_bytes());
        row.extend_from_slice(&shift.to_le_bytes());
        row.extend_from_slice(&id.to_le_bytes());
        row.push(0x03);
        row.push(0x0A);
        row.extend_from_slice(&encoded);
        Ok(row)
    } else {
        // Subtype 0x0064: far 2-byte offset (0x000C = 12 bytes header)
        let mut row = Vec::with_capacity(12 + encoded.len());
        row.extend_from_slice(&0x0064u16.to_le_bytes());
        row.extend_from_slice(&shift.to_le_bytes());
        row.extend_from_slice(&id.to_le_bytes());
        row.extend_from_slice(&0x0003u16.to_le_bytes());
        row.extend_from_slice(&0x000Cu16.to_le_bytes());
        row.extend_from_slice(&encoded);
        Ok(row)
    }
}

fn encode_album_row(record: &AlbumRecord, page_row_idx: usize) -> Result<Vec<u8>, PdbError> {
    let encoded = encode_string(&record.name)?;
    let shift = index_shift(page_row_idx);
    if encoded.len() <= 200 {
        // Subtype 0x0080: nearby 1-byte offset (0x16 = 22 bytes header)
        let mut row = Vec::with_capacity(22 + encoded.len());
        row.extend_from_slice(&0x0080u16.to_le_bytes());
        row.extend_from_slice(&shift.to_le_bytes());
        row.extend_from_slice(&0u32.to_le_bytes()); // unknown2
        row.extend_from_slice(&record.artist_id.to_le_bytes());
        row.extend_from_slice(&record.id.to_le_bytes());
        row.extend_from_slice(&0u32.to_le_bytes()); // unknown3
        row.push(0x03);
        row.push(0x16);
        row.extend_from_slice(&encoded);
        Ok(row)
    } else {
        // Subtype 0x0084: far 2-byte offset (0x0018 = 24 bytes header)
        let mut row = Vec::with_capacity(24 + encoded.len());
        row.extend_from_slice(&0x0084u16.to_le_bytes());
        row.extend_from_slice(&shift.to_le_bytes());
        row.extend_from_slice(&0u32.to_le_bytes());
        row.extend_from_slice(&record.artist_id.to_le_bytes());
        row.extend_from_slice(&record.id.to_le_bytes());
        row.extend_from_slice(&0u32.to_le_bytes());
        row.extend_from_slice(&0x0003u16.to_le_bytes());
        row.extend_from_slice(&0x0018u16.to_le_bytes());
        row.extend_from_slice(&encoded);
        Ok(row)
    }
}

fn encode_key_row(id: u32, name: &str) -> Result<Vec<u8>, PdbError> {
    let encoded = encode_string(name)?;
    let mut row = Vec::with_capacity(8 + encoded.len());
    row.extend_from_slice(&id.to_le_bytes());
    row.extend_from_slice(&id.to_le_bytes());
    row.extend_from_slice(&encoded);
    Ok(row)
}

fn encode_color_row(id: u16, name: &str) -> Result<Vec<u8>, PdbError> {
    let encoded = encode_string(name)?;
    let mut row = Vec::with_capacity(8 + encoded.len());
    row.extend_from_slice(&0u32.to_le_bytes()); // unknown1 (0x00..0x04)
    row.push(0x00); // u2 (0x04)
    row.extend_from_slice(&id.to_le_bytes()); // id (0x05..0x07)
    row.push(0x00); // u3 (0x07)
    row.extend_from_slice(&encoded); // name (0x08..)
    Ok(row)
}

fn encode_playlist_tree_row(record: &PlaylistTreeRecord) -> Result<Vec<u8>, PdbError> {
    let clean = sanitize_text(&record.name, MAX_PDB_FIELD_CHARS);
    let encoded = encode_string(&clean)?;
    let mut row = Vec::with_capacity(20 + encoded.len());
    row.extend_from_slice(&record.parent_id.to_le_bytes()); // 0x00..0x04
    row.extend_from_slice(&0u32.to_le_bytes()); // 0x04..0x08 unknown
    row.extend_from_slice(&record.sort_order.to_le_bytes()); // 0x08..0x0C
    row.extend_from_slice(&record.id.to_le_bytes()); // 0x0C..0x10
    row.extend_from_slice(&u32::from(record.is_folder).to_le_bytes()); // 0x10..0x14
    row.extend_from_slice(&encoded); // 0x14..
    Ok(row)
}

fn encode_playlist_entry_row(record: &PlaylistEntryRecord) -> Vec<u8> {
    let mut row = Vec::with_capacity(12);
    row.extend_from_slice(&record.entry_index.to_le_bytes());
    row.extend_from_slice(&record.track_id.to_le_bytes());
    row.extend_from_slice(&record.playlist_id.to_le_bytes());
    row
}

fn encode_artwork_row(id: u32, path: &str) -> Result<Vec<u8>, PdbError> {
    let encoded = encode_string(path)?;
    let mut row = Vec::with_capacity(4 + encoded.len());
    row.extend_from_slice(&id.to_le_bytes());
    row.extend_from_slice(&encoded);
    Ok(row)
}

fn encode_column_row(id: u16, category: u16, name: &str) -> Result<Vec<u8>, PdbError> {
    let encoded = encode_string(name)?;
    let mut row = Vec::with_capacity(4 + encoded.len());
    row.extend_from_slice(&id.to_le_bytes());
    row.extend_from_slice(&category.to_le_bytes());
    row.extend_from_slice(&encoded);
    Ok(row)
}

struct TrackRefs {
    id: u32,
    artist_id: u32,
    remixer_id: u32,
    album_id: u32,
    genre_id: u32,
    label_id: u32,
    key_id: u32,
    artwork_id: u32,
}

fn encode_track_row(
    track: &PdbTrack,
    refs: &TrackRefs,
    page_row_idx: usize,
) -> Result<Vec<u8>, PdbError> {
    const FIXED_HEADER_LEN: usize = 0x88;

    let mut header = [0u8; FIXED_HEADER_LEN];
    header[0x00..0x02].copy_from_slice(&0x0024u16.to_le_bytes()); // subtype
    header[0x02..0x04].copy_from_slice(&index_shift(page_row_idx).to_le_bytes());
    header[0x04..0x08].copy_from_slice(&0x000C_0700u32.to_le_bytes()); // bitmask
    header[0x08..0x0C].copy_from_slice(&track.sample_rate.to_le_bytes());
    header[0x0C..0x10].copy_from_slice(&0u32.to_le_bytes()); // composer_id
    let file_size = u32::try_from(track.file_size).unwrap_or(u32::MAX);
    header[0x10..0x14].copy_from_slice(&file_size.to_le_bytes());
    header[0x14..0x18].copy_from_slice(&0u32.to_le_bytes()); // unknown2
    header[0x18..0x1A].copy_from_slice(&19048u16.to_le_bytes()); // u3
    header[0x1A..0x1C].copy_from_slice(&30967u16.to_le_bytes()); // u4
    header[0x1C..0x20].copy_from_slice(&refs.artwork_id.to_le_bytes());
    header[0x20..0x24].copy_from_slice(&refs.key_id.to_le_bytes());
    header[0x24..0x28].copy_from_slice(&0u32.to_le_bytes()); // original_artist_id
    header[0x28..0x2C].copy_from_slice(&refs.label_id.to_le_bytes());
    header[0x2C..0x30].copy_from_slice(&refs.remixer_id.to_le_bytes());
    header[0x30..0x34].copy_from_slice(&track.bitrate_kbps.to_le_bytes());
    header[0x34..0x38].copy_from_slice(&track.track_number.to_le_bytes());
    let tempo = track.tempo_hundredths();
    header[0x38..0x3C].copy_from_slice(&tempo.to_le_bytes());
    header[0x3C..0x40].copy_from_slice(&refs.genre_id.to_le_bytes());
    header[0x40..0x44].copy_from_slice(&refs.album_id.to_le_bytes());
    header[0x44..0x48].copy_from_slice(&refs.artist_id.to_le_bytes());
    header[0x48..0x4C].copy_from_slice(&refs.id.to_le_bytes());
    header[0x4C..0x4E].copy_from_slice(&track.disc_number.to_le_bytes());
    header[0x4E..0x50].copy_from_slice(&0u16.to_le_bytes()); // play_count
    header[0x50..0x52].copy_from_slice(&track.year.to_le_bytes());
    header[0x52..0x54].copy_from_slice(&track.sample_depth.to_le_bytes());
    let duration = u16::try_from(track.duration_secs).unwrap_or(u16::MAX);
    header[0x54..0x56].copy_from_slice(&duration.to_le_bytes());
    header[0x56..0x58].copy_from_slice(&0x0029u16.to_le_bytes()); // u5
    header[0x58] = track.color_id;
    header[0x59] = track.rating.min(5);
    header[0x5A..0x5C].copy_from_slice(&(track.file_type as u16).to_le_bytes());
    header[0x5C..0x5E].copy_from_slice(&0x0003u16.to_le_bytes()); // u7

    let clean_path = sanitize_text(&track.file_path, 512);
    let filename = clean_path.rsplit('/').next().unwrap_or(&clean_path);
    let autoload = if track.autoload_hotcues { "ON" } else { "" };

    let isrc = sanitize_text(track.isrc.as_deref().unwrap_or(""), 64);
    let date_added = sanitize_text(&track.date_added, 32);
    let release_date = sanitize_text(track.release_date.as_deref().unwrap_or(""), 32);
    let mix_name = sanitize_text(track.mix_name.as_deref().unwrap_or(""), MAX_PDB_FIELD_CHARS);
    let analyze_path = sanitize_text(&track.analyze_path, 256);
    let analyze_date = sanitize_text(&track.analyze_date, 32);
    let comment = sanitize_text(
        track.comment.as_deref().unwrap_or(""),
        MAX_PDB_COMMENT_CHARS,
    );
    let title = sanitize_text(&track.title, MAX_PDB_TITLE_CHARS);

    let strings: [&str; 21] = [
        &isrc,         // 0: isrc
        "",            // 1: lyricist
        "1",           // 2: unknown_string_2
        "",            // 3: unknown_string_3
        "",            // 4: unknown_string_4
        "",            // 5: message
        "ON",          // 6: publish_track_info
        autoload,      // 7: autoload_hotcues
        "",            // 8: unknown_string_5
        "",            // 9: unknown_string_6
        &date_added,   // 10: date_added (YYYY-MM-DD)
        &release_date, // 11: release_date
        &mix_name,     // 12: mix_name
        "",            // 13: unknown_string_7
        &analyze_path, // 14: analyze_path
        &analyze_date, // 15: analyze_date (YYYY-MM-DD)
        &comment,      // 16: comment
        &title,        // 17: title
        "",            // 18: unknown_string_8
        filename,      // 19: filename
        &clean_path,   // 20: file_path
    ];

    // Share one empty short-ASCII string ([0x03]) right after the fixed header.
    let mut pool = Vec::with_capacity(256);
    let empty_offset = u16::try_from(FIXED_HEADER_LEN).expect("0x88 fits in u16");
    pool.push(0x03);

    for (slot, value) in strings.iter().enumerate() {
        let offset = if value.is_empty() {
            empty_offset
        } else {
            let ofs = FIXED_HEADER_LEN + pool.len();
            let ofs_u16 = u16::try_from(ofs).map_err(|_| PdbError::RowTooLarge(ofs))?;
            pool.extend_from_slice(&encode_string(value)?);
            ofs_u16
        };
        let at = 0x5E + slot * 2;
        header[at..at + 2].copy_from_slice(&offset.to_le_bytes());
    }

    let mut row = Vec::with_capacity(FIXED_HEADER_LEN + pool.len());
    row.extend_from_slice(&header);
    row.extend_from_slice(&pool);
    Ok(row)
}

/// Serializes `library` into a complete Pioneer Rekordbox DeviceSQL
/// `export.pdb` binary image.
pub fn write_pdb(library: &DeviceLibrary) -> Result<Vec<u8>, PdbError> {
    for (idx, track) in library.tracks.iter().enumerate() {
        if !track.file_path.starts_with('/') || track.file_path.contains('\\') {
            return Err(PdbError::InvalidInput(format!(
                "track {idx} file_path must start with '/' and use forward slashes: {:?}",
                track.file_path
            )));
        }
        if !track.analyze_path.starts_with("/PIONEER/USBANLZ/")
            || !std::path::Path::new(&track.analyze_path)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("DAT"))
        {
            return Err(PdbError::InvalidInput(format!(
                "track {idx} analyze_path must be under /PIONEER/USBANLZ/ and end in .DAT: {:?}",
                track.analyze_path
            )));
        }
        if track.color_id > 8 {
            return Err(PdbError::InvalidInput(format!(
                "track {idx} color_id {} exceeds 8",
                track.color_id
            )));
        }
    }

    let genres = LookupTable::from_values(library.tracks.iter().filter_map(|t| t.genre.as_deref()));
    let artists = LookupTable::from_values(
        library
            .tracks
            .iter()
            .flat_map(|t| [t.artist.as_deref(), t.remixer.as_deref()])
            .flatten(),
    );
    let (albums, album_ids) = build_albums(&library.tracks, &artists);
    let labels = LookupTable::from_values(library.tracks.iter().filter_map(|t| t.label.as_deref()));
    let keys = LookupTable::from_values(library.tracks.iter().filter_map(|t| t.key.as_deref()));
    let artworks = LookupTable::from_values(
        library
            .tracks
            .iter()
            .filter_map(|t| t.artwork_path.as_deref()),
    );
    let (playlist_tree, playlist_entries) =
        flatten_playlists(&library.playlists, library.tracks.len())?;

    let track_refs: Vec<TrackRefs> = library
        .tracks
        .iter()
        .enumerate()
        .map(|(idx, track)| {
            let artist_id = artists.id_of(track.artist.as_deref());
            let album_id = track
                .album
                .as_deref()
                .map(|s| sanitize_text(s.trim(), MAX_PDB_FIELD_CHARS))
                .filter(|s| !s.is_empty())
                .and_then(|name| album_ids.get(&(artist_id, name)).copied())
                .unwrap_or(0);
            TrackRefs {
                id: u32::try_from(idx + 1).expect("track count fits in u32"),
                artist_id,
                remixer_id: artists.id_of(track.remixer.as_deref()),
                album_id,
                genre_id: genres.id_of(track.genre.as_deref()),
                label_id: labels.id_of(track.label.as_deref()),
                key_id: keys.id_of(track.key.as_deref()),
                artwork_id: artworks.id_of(track.artwork_path.as_deref()),
            }
        })
        .collect();

    let mut file = PdbFileBuilder::new();
    for table_type in TableType::ALL {
        match table_type {
            TableType::Tracks => {
                file.add_table(table_type, library.tracks.len(), |i, row_idx| {
                    encode_track_row(&library.tracks[i], &track_refs[i], row_idx)
                })?;
            }
            TableType::Genres => {
                file.add_table(table_type, genres.ordered.len(), |i, _| {
                    encode_genre_or_label_row(
                        u32::try_from(i + 1).expect("genre id fits in u32"),
                        &genres.ordered[i],
                    )
                })?;
            }
            TableType::Artists => {
                file.add_table(table_type, artists.ordered.len(), |i, row_idx| {
                    encode_artist_row(
                        u32::try_from(i + 1).expect("artist id fits in u32"),
                        &artists.ordered[i],
                        row_idx,
                    )
                })?;
            }
            TableType::Albums => {
                file.add_table(table_type, albums.len(), |i, row_idx| {
                    encode_album_row(&albums[i], row_idx)
                })?;
            }
            TableType::Labels => {
                file.add_table(table_type, labels.ordered.len(), |i, _| {
                    encode_genre_or_label_row(
                        u32::try_from(i + 1).expect("label id fits in u32"),
                        &labels.ordered[i],
                    )
                })?;
            }
            TableType::Keys => {
                file.add_table(table_type, keys.ordered.len(), |i, _| {
                    encode_key_row(
                        u32::try_from(i + 1).expect("key id fits in u32"),
                        &keys.ordered[i],
                    )
                })?;
            }
            TableType::Colors => {
                file.add_table(table_type, STANDARD_COLORS.len(), |i, _| {
                    let (id, name) = STANDARD_COLORS[i];
                    encode_color_row(id, name)
                })?;
            }
            TableType::PlaylistTree => {
                file.add_table(table_type, playlist_tree.len(), |i, _| {
                    encode_playlist_tree_row(&playlist_tree[i])
                })?;
            }
            TableType::PlaylistEntries => {
                file.add_table(table_type, playlist_entries.len(), |i, _| {
                    Ok(encode_playlist_entry_row(&playlist_entries[i]))
                })?;
            }
            TableType::Artwork => {
                file.add_table(table_type, artworks.ordered.len(), |i, _| {
                    encode_artwork_row(
                        u32::try_from(i + 1).expect("artwork id fits in u32"),
                        &artworks.ordered[i],
                    )
                })?;
            }
            TableType::Columns => {
                file.add_table(table_type, STANDARD_COLUMNS.len(), |i, _| {
                    let (id, cat, name) = STANDARD_COLUMNS[i];
                    encode_column_row(id, cat, name)
                })?;
            }
            TableType::Unknown9
            | TableType::Unknown10
            | TableType::Unknown11
            | TableType::Unknown12
            | TableType::Unknown14
            | TableType::Unknown15
            | TableType::HistoryPlaylists
            | TableType::HistoryEntries
            | TableType::History => {
                file.add_table(table_type, 0, |_, _| unreachable!())?;
            }
        }
    }

    Ok(file.finish())
}
