//! Pure-Rust binary parser and structural validator for Rekordbox `export.pdb`.
//!
//! Used both by automated/property tests and by Overtone's USB exporter to
//! verify a newly written `export.pdb` before swapping it into place.

use std::collections::{BTreeMap, HashSet};

use super::PdbError;
use super::page::{
    DATA_HEAP_OFFSET, PAGE_SIZE, TablePointer, TableType, footer_size, unpack_row_counts,
};
use super::string::decode_string;

/// Parsed and validated representation of an `export.pdb` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPdb {
    pub page_size: u32,
    pub num_tables: u32,
    pub next_unused_page: u32,
    pub sequence: u32,
    pub tables: Vec<TablePointer>,
    pub tracks: Vec<ParsedTrackRow>,
    pub genres: BTreeMap<u32, String>,
    pub artists: BTreeMap<u32, String>,
    pub albums: BTreeMap<u32, ParsedAlbumRow>,
    pub labels: BTreeMap<u32, String>,
    pub keys: BTreeMap<u32, String>,
    pub colors: BTreeMap<u16, String>,
    pub artworks: BTreeMap<u32, String>,
    pub columns: Vec<(u16, u16, String)>,
    pub playlist_tree: BTreeMap<u32, ParsedPlaylistNode>,
    pub playlist_entries: Vec<ParsedPlaylistEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAlbumRow {
    pub id: u32,
    pub artist_id: u32,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPlaylistNode {
    pub id: u32,
    pub parent_id: u32,
    pub sort_order: u32,
    pub is_folder: bool,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPlaylistEntry {
    pub entry_index: u32,
    pub track_id: u32,
    pub playlist_id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTrackRow {
    pub id: u32,
    pub sample_rate: u32,
    pub file_size: u32,
    pub artwork_id: u32,
    pub key_id: u32,
    pub label_id: u32,
    pub remixer_id: u32,
    pub bitrate: u32,
    pub track_number: u32,
    pub tempo: u32,
    pub genre_id: u32,
    pub album_id: u32,
    pub artist_id: u32,
    pub disc_number: u16,
    pub year: u16,
    pub sample_depth: u16,
    pub duration: u16,
    pub color_id: u8,
    pub rating: u8,
    pub file_type: u16,
    pub isrc: String,
    pub autoload_hotcues: String,
    pub date_added: String,
    pub release_date: String,
    pub mix_name: String,
    pub analyze_path: String,
    pub analyze_date: String,
    pub comment: String,
    pub title: String,
    pub filename: String,
    pub file_path: String,
}

fn le_u16(data: &[u8], at: usize) -> Result<u16, PdbError> {
    let bytes = data
        .get(at..at + 2)
        .ok_or_else(|| PdbError::InvalidFormat(format!("truncated u16 at 0x{at:x}")))?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn le_u32(data: &[u8], at: usize) -> Result<u32, PdbError> {
    let bytes = data
        .get(at..at + 4)
        .ok_or_else(|| PdbError::InvalidFormat(format!("truncated u32 at 0x{at:x}")))?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Parses and validates an `export.pdb` binary image, checking page layout,
/// row index footers, string encodings, playlist tree acyclicity, and every
/// cross-table foreign key.
pub fn validate_pdb(data: &[u8]) -> Result<ParsedPdb, PdbError> {
    if data.is_empty() || !data.len().is_multiple_of(PAGE_SIZE) {
        return Err(PdbError::InvalidFormat(format!(
            "export.pdb length {} is not a positive multiple of {PAGE_SIZE}",
            data.len()
        )));
    }
    let total_pages = u32::try_from(data.len() / PAGE_SIZE)
        .map_err(|_| PdbError::InvalidFormat("file exceeds u32 page count".into()))?;

    let header = &data[..PAGE_SIZE];
    let magic = le_u32(header, 0x00)?;
    if magic != 0 {
        return Err(PdbError::InvalidFormat(format!(
            "expected 0 at header offset 0x00, got 0x{magic:08x}"
        )));
    }
    let page_size = le_u32(header, 0x04)?;
    if page_size as usize != PAGE_SIZE {
        return Err(PdbError::InvalidFormat(format!(
            "unsupported page size {page_size}"
        )));
    }
    let num_tables = le_u32(header, 0x08)?;
    let next_unused_page = le_u32(header, 0x0C)?;
    let sequence = le_u32(header, 0x14)?;

    let dir_end = 0x1Cusize
        .checked_add(
            usize::try_from(num_tables)
                .unwrap_or(usize::MAX)
                .saturating_mul(16),
        )
        .ok_or_else(|| PdbError::InvalidFormat("table directory overflows page 0".into()))?;
    if dir_end > PAGE_SIZE {
        return Err(PdbError::InvalidFormat(format!(
            "table directory ({num_tables} tables) exceeds page 0"
        )));
    }

    let mut tables = Vec::with_capacity(num_tables as usize);
    let mut seen_types = HashSet::new();
    for i in 0..num_tables as usize {
        let at = 0x1C + i * 16;
        let raw_type = le_u32(header, at)?;
        let table_type = TableType::from_u32(raw_type).ok_or_else(|| {
            PdbError::InvalidFormat(format!("unknown table type {raw_type} in directory"))
        })?;
        if !seen_types.insert(table_type) {
            return Err(PdbError::InvalidFormat(format!(
                "duplicate table type {table_type:?}"
            )));
        }
        let empty_candidate = le_u32(header, at + 4)?;
        let first_page = le_u32(header, at + 8)?;
        let last_page = le_u32(header, at + 12)?;
        if first_page == 0 || first_page >= total_pages {
            return Err(PdbError::InvalidFormat(format!(
                "table {table_type:?} first_page {first_page} out of range 1..{total_pages}"
            )));
        }
        if last_page == 0 || last_page >= total_pages {
            return Err(PdbError::InvalidFormat(format!(
                "table {table_type:?} last_page {last_page} out of range 1..{total_pages}"
            )));
        }
        tables.push(TablePointer {
            table_type,
            empty_candidate,
            first_page,
            last_page,
        });
    }

    let mut parsed = ParsedPdb {
        page_size,
        num_tables,
        next_unused_page,
        sequence,
        tables: tables.clone(),
        tracks: Vec::new(),
        genres: BTreeMap::new(),
        artists: BTreeMap::new(),
        albums: BTreeMap::new(),
        labels: BTreeMap::new(),
        keys: BTreeMap::new(),
        colors: BTreeMap::new(),
        artworks: BTreeMap::new(),
        columns: Vec::new(),
        playlist_tree: BTreeMap::new(),
        playlist_entries: Vec::new(),
    };

    for ptr in &tables {
        let mut visited = HashSet::new();
        let mut current = ptr.first_page;
        loop {
            if !visited.insert(current) {
                return Err(PdbError::InvalidFormat(format!(
                    "cycle in page chain for table {:?} at page {current}",
                    ptr.table_type
                )));
            }
            if current == 0 || current >= total_pages {
                return Err(PdbError::InvalidFormat(format!(
                    "page index {current} out of range for table {:?}",
                    ptr.table_type
                )));
            }
            let page_start = current as usize * PAGE_SIZE;
            let page = &data[page_start..page_start + PAGE_SIZE];

            let page_index = le_u32(page, 0x04)?;
            let page_table_type = le_u32(page, 0x08)?;
            let next_page = le_u32(page, 0x0C)?;
            if page_index != current {
                return Err(PdbError::InvalidFormat(format!(
                    "page {current} header reports page_index {page_index}"
                )));
            }
            if page_table_type != ptr.table_type as u32 {
                return Err(PdbError::InvalidFormat(format!(
                    "page {current} reports table type {page_table_type}, expected {:?}",
                    ptr.table_type
                )));
            }

            let flags = page[0x1B];
            let is_data_page = (flags & 0x40) == 0;
            if is_data_page {
                parse_data_page(page, ptr.table_type, &mut parsed)?;
            }

            if current == ptr.last_page {
                break;
            }
            current = next_page;
        }
    }

    validate_foreign_keys(&parsed)?;
    Ok(parsed)
}

fn parse_data_page(
    page: &[u8],
    table_type: TableType,
    out: &mut ParsedPdb,
) -> Result<(), PdbError> {
    let (num_row_offsets, num_rows) = unpack_row_counts([page[0x18], page[0x19], page[0x1A]]);
    let free_size = usize::from(le_u16(page, 0x1C)?);
    let used_size = usize::from(le_u16(page, 0x1E)?);
    let f_size = footer_size(usize::from(num_row_offsets));
    if DATA_HEAP_OFFSET + used_size + free_size + f_size != PAGE_SIZE {
        return Err(PdbError::InvalidFormat(format!(
            "data page accounting mismatch for {table_type:?}: header(40) + used({used_size}) + free({free_size}) + footer({f_size}) != {PAGE_SIZE}"
        )));
    }
    let heap = &page[DATA_HEAP_OFFSET..DATA_HEAP_OFFSET + used_size];

    let mut present_count = 0u16;
    let num_offsets = usize::from(num_row_offsets);
    let num_groups = num_offsets.div_ceil(16);
    for group in 0..num_groups {
        let group_end = PAGE_SIZE
            .checked_sub(group * 36)
            .ok_or_else(|| PdbError::InvalidFormat("row group underflows page".into()))?;
        let present_mask = le_u16(page, group_end - 4)?;
        let count = (num_offsets - group * 16).min(16);
        for slot in 0..count {
            if (present_mask & (1u16 << slot)) == 0 {
                continue;
            }
            present_count += 1;
            let row_offset = usize::from(le_u16(page, group_end - 6 - slot * 2)?);
            if row_offset >= heap.len() {
                return Err(PdbError::InvalidFormat(format!(
                    "row offset 0x{row_offset:x} exceeds used heap 0x{:x} in {table_type:?}",
                    heap.len()
                )));
            }
            let row = &heap[row_offset..];
            parse_row(table_type, row, out)?;
        }
    }
    if present_count != num_rows {
        return Err(PdbError::InvalidFormat(format!(
            "data page for {table_type:?} header reports {num_rows} rows, bitmasks have {present_count}"
        )));
    }
    Ok(())
}

fn parse_row(table_type: TableType, row: &[u8], out: &mut ParsedPdb) -> Result<(), PdbError> {
    match table_type {
        TableType::Tracks => {
            out.tracks.push(parse_track_row(row)?);
        }
        TableType::Genres => {
            let id = le_u32(row, 0)?;
            let (name, _) = decode_string(row.get(4..).unwrap_or_default())?;
            if out.genres.insert(id, name).is_some() {
                return Err(PdbError::InvalidFormat(format!("duplicate genre id {id}")));
            }
        }
        TableType::Artists => {
            let subtype = le_u16(row, 0)?;
            let id = le_u32(row, 4)?;
            let ofs = match subtype {
                0x0060 => usize::from(*row.get(9).ok_or_else(|| {
                    PdbError::InvalidFormat("truncated artist row (0x60)".into())
                })?),
                0x0064 => usize::from(le_u16(row, 10)?),
                other => {
                    return Err(PdbError::InvalidFormat(format!(
                        "unknown artist row subtype 0x{other:04x}"
                    )));
                }
            };
            let (name, _) = decode_string(row.get(ofs..).unwrap_or_default())?;
            if out.artists.insert(id, name).is_some() {
                return Err(PdbError::InvalidFormat(format!("duplicate artist id {id}")));
            }
        }
        TableType::Albums => {
            let subtype = le_u16(row, 0)?;
            let artist_id = le_u32(row, 8)?;
            let id = le_u32(row, 12)?;
            let ofs =
                match subtype {
                    0x0080 => usize::from(*row.get(0x15).ok_or_else(|| {
                        PdbError::InvalidFormat("truncated album row (0x80)".into())
                    })?),
                    0x0084 => usize::from(le_u16(row, 0x16)?),
                    other => {
                        return Err(PdbError::InvalidFormat(format!(
                            "unknown album row subtype 0x{other:04x}"
                        )));
                    }
                };
            let (name, _) = decode_string(row.get(ofs..).unwrap_or_default())?;
            if out
                .albums
                .insert(
                    id,
                    ParsedAlbumRow {
                        id,
                        artist_id,
                        name,
                    },
                )
                .is_some()
            {
                return Err(PdbError::InvalidFormat(format!("duplicate album id {id}")));
            }
        }
        TableType::Labels => {
            let id = le_u32(row, 0)?;
            let (name, _) = decode_string(row.get(4..).unwrap_or_default())?;
            if out.labels.insert(id, name).is_some() {
                return Err(PdbError::InvalidFormat(format!("duplicate label id {id}")));
            }
        }
        TableType::Keys => {
            let id = le_u32(row, 0)?;
            let id2 = le_u32(row, 4)?;
            if id != id2 {
                return Err(PdbError::InvalidFormat(format!(
                    "key row id mismatch: {id} != {id2}"
                )));
            }
            let (name, _) = decode_string(row.get(8..).unwrap_or_default())?;
            if out.keys.insert(id, name).is_some() {
                return Err(PdbError::InvalidFormat(format!("duplicate key id {id}")));
            }
        }
        TableType::Colors => {
            let id = le_u16(row, 5)?;
            let (name, _) = decode_string(row.get(8..).unwrap_or_default())?;
            if out.colors.insert(id, name).is_some() {
                return Err(PdbError::InvalidFormat(format!("duplicate color id {id}")));
            }
        }
        TableType::PlaylistTree => {
            let parent_id = le_u32(row, 0x00)?;
            let sort_order = le_u32(row, 0x08)?;
            let id = le_u32(row, 0x0C)?;
            let is_folder = le_u32(row, 0x10)? != 0;
            let (name, _) = decode_string(row.get(0x14..).unwrap_or_default())?;
            if out
                .playlist_tree
                .insert(
                    id,
                    ParsedPlaylistNode {
                        id,
                        parent_id,
                        sort_order,
                        is_folder,
                        name,
                    },
                )
                .is_some()
            {
                return Err(PdbError::InvalidFormat(format!(
                    "duplicate playlist_tree id {id}"
                )));
            }
        }
        TableType::PlaylistEntries => {
            out.playlist_entries.push(ParsedPlaylistEntry {
                entry_index: le_u32(row, 0x00)?,
                track_id: le_u32(row, 0x04)?,
                playlist_id: le_u32(row, 0x08)?,
            });
        }
        TableType::Artwork => {
            let id = le_u32(row, 0)?;
            let (path, _) = decode_string(row.get(4..).unwrap_or_default())?;
            if out.artworks.insert(id, path).is_some() {
                return Err(PdbError::InvalidFormat(format!(
                    "duplicate artwork id {id}"
                )));
            }
        }
        TableType::Columns => {
            let id = le_u16(row, 0)?;
            let category = le_u16(row, 2)?;
            let (name, _) = decode_string(row.get(4..).unwrap_or_default())?;
            out.columns.push((id, category, name));
        }
        TableType::Unknown9
        | TableType::Unknown10
        | TableType::Unknown11
        | TableType::Unknown12
        | TableType::Unknown14
        | TableType::Unknown15
        | TableType::HistoryPlaylists
        | TableType::HistoryEntries
        | TableType::History => {}
    }
    Ok(())
}

fn parse_track_row(row: &[u8]) -> Result<ParsedTrackRow, PdbError> {
    if row.len() < 0x88 {
        return Err(PdbError::InvalidFormat(format!(
            "track row truncated: {} bytes < 0x88",
            row.len()
        )));
    }
    let subtype = le_u16(row, 0x00)?;
    if subtype != 0x0024 {
        return Err(PdbError::InvalidFormat(format!(
            "unexpected track row subtype 0x{subtype:04x}"
        )));
    }
    let mut strings = Vec::with_capacity(21);
    for slot in 0..21 {
        let ofs = usize::from(le_u16(row, 0x5E + slot * 2)?);
        let slice = row.get(ofs..).ok_or_else(|| {
            PdbError::InvalidFormat(format!(
                "track string slot {slot} offset 0x{ofs:x} out of bounds"
            ))
        })?;
        let (text, _) = decode_string(slice)?;
        strings.push(text);
    }
    Ok(ParsedTrackRow {
        id: le_u32(row, 0x48)?,
        sample_rate: le_u32(row, 0x08)?,
        file_size: le_u32(row, 0x10)?,
        artwork_id: le_u32(row, 0x1C)?,
        key_id: le_u32(row, 0x20)?,
        label_id: le_u32(row, 0x28)?,
        remixer_id: le_u32(row, 0x2C)?,
        bitrate: le_u32(row, 0x30)?,
        track_number: le_u32(row, 0x34)?,
        tempo: le_u32(row, 0x38)?,
        genre_id: le_u32(row, 0x3C)?,
        album_id: le_u32(row, 0x40)?,
        artist_id: le_u32(row, 0x44)?,
        disc_number: le_u16(row, 0x4C)?,
        year: le_u16(row, 0x50)?,
        sample_depth: le_u16(row, 0x52)?,
        duration: le_u16(row, 0x54)?,
        color_id: row[0x58],
        rating: row[0x59],
        file_type: le_u16(row, 0x5A)?,
        isrc: strings[0].clone(),
        autoload_hotcues: strings[7].clone(),
        date_added: strings[10].clone(),
        release_date: strings[11].clone(),
        mix_name: strings[12].clone(),
        analyze_path: strings[14].clone(),
        analyze_date: strings[15].clone(),
        comment: strings[16].clone(),
        title: strings[17].clone(),
        filename: strings[19].clone(),
        file_path: strings[20].clone(),
    })
}

fn validate_foreign_keys(pdb: &ParsedPdb) -> Result<(), PdbError> {
    let mut track_ids = HashSet::with_capacity(pdb.tracks.len());
    for track in &pdb.tracks {
        if track.id == 0 || !track_ids.insert(track.id) {
            return Err(PdbError::InvalidFormat(format!(
                "invalid or duplicate track id {}",
                track.id
            )));
        }
        if !track.file_path.starts_with('/') {
            return Err(PdbError::InvalidFormat(format!(
                "track {} file_path missing leading '/': {:?}",
                track.id, track.file_path
            )));
        }
        if track.artist_id != 0 && !pdb.artists.contains_key(&track.artist_id) {
            return Err(PdbError::InvalidFormat(format!(
                "track {} references missing artist_id {}",
                track.id, track.artist_id
            )));
        }
        if track.remixer_id != 0 && !pdb.artists.contains_key(&track.remixer_id) {
            return Err(PdbError::InvalidFormat(format!(
                "track {} references missing remixer_id {}",
                track.id, track.remixer_id
            )));
        }
        if track.album_id != 0 && !pdb.albums.contains_key(&track.album_id) {
            return Err(PdbError::InvalidFormat(format!(
                "track {} references missing album_id {}",
                track.id, track.album_id
            )));
        }
        if track.genre_id != 0 && !pdb.genres.contains_key(&track.genre_id) {
            return Err(PdbError::InvalidFormat(format!(
                "track {} references missing genre_id {}",
                track.id, track.genre_id
            )));
        }
        if track.label_id != 0 && !pdb.labels.contains_key(&track.label_id) {
            return Err(PdbError::InvalidFormat(format!(
                "track {} references missing label_id {}",
                track.id, track.label_id
            )));
        }
        if track.key_id != 0 && !pdb.keys.contains_key(&track.key_id) {
            return Err(PdbError::InvalidFormat(format!(
                "track {} references missing key_id {}",
                track.id, track.key_id
            )));
        }
        if track.artwork_id != 0 && !pdb.artworks.contains_key(&track.artwork_id) {
            return Err(PdbError::InvalidFormat(format!(
                "track {} references missing artwork_id {}",
                track.id, track.artwork_id
            )));
        }
        if track.color_id != 0 && !pdb.colors.contains_key(&u16::from(track.color_id)) {
            return Err(PdbError::InvalidFormat(format!(
                "track {} references missing color_id {}",
                track.id, track.color_id
            )));
        }
    }

    for album in pdb.albums.values() {
        if album.artist_id != 0 && !pdb.artists.contains_key(&album.artist_id) {
            return Err(PdbError::InvalidFormat(format!(
                "album {} references missing artist_id {}",
                album.id, album.artist_id
            )));
        }
    }

    for node in pdb.playlist_tree.values() {
        let mut cursor = node.parent_id;
        let mut seen = HashSet::from([node.id]);
        while cursor != 0 {
            if !seen.insert(cursor) {
                return Err(PdbError::InvalidFormat(format!(
                    "cycle in playlist_tree involving node {}",
                    node.id
                )));
            }
            let parent = pdb.playlist_tree.get(&cursor).ok_or_else(|| {
                PdbError::InvalidFormat(format!(
                    "playlist node {} references missing parent_id {cursor}",
                    node.id
                ))
            })?;
            if !parent.is_folder {
                return Err(PdbError::InvalidFormat(format!(
                    "playlist node {} has non-folder parent {}",
                    node.id, parent.id
                )));
            }
            cursor = parent.parent_id;
        }
    }

    for entry in &pdb.playlist_entries {
        if !track_ids.contains(&entry.track_id) {
            return Err(PdbError::InvalidFormat(format!(
                "playlist entry references missing track_id {}",
                entry.track_id
            )));
        }
        let playlist = pdb.playlist_tree.get(&entry.playlist_id).ok_or_else(|| {
            PdbError::InvalidFormat(format!(
                "playlist entry references missing playlist_id {}",
                entry.playlist_id
            ))
        })?;
        if playlist.is_folder {
            return Err(PdbError::InvalidFormat(format!(
                "playlist entry points to folder {} instead of playlist",
                entry.playlist_id
            )));
        }
    }

    Ok(())
}
