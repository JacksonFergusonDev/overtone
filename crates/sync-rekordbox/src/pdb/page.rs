//! 4096-byte DeviceSQL page builder and file header layout.
//!
//! Page 0 is the file header containing the 20-entry table directory. Every
//! table begins with a 4096-byte Index Page (`page_flags = 0x64`), followed by
//! zero or more linked Data Pages (`page_flags = 0x24`). Rows are placed in a
//! 4-byte-aligned heap starting at offset `0x28`, while the row index grows
//! backwards from offset `0x1000` in 16-row groups (`ofs[15..0]`, `row_pf`,
//! `tran_rf`).

use super::PdbError;

/// Fixed page size in Pioneer Rekordbox `export.pdb` files.
pub const PAGE_SIZE: usize = 4096;

/// Size of the common page header + data-page details before the row heap.
pub const DATA_HEAP_OFFSET: usize = 0x28;

/// Standard clean data page flags (no index bit, no deleted-rows bit).
pub const PAGE_FLAGS_DATA: u8 = 0x24;

/// Standard index / sentinel page flags (`0x40` index bit set).
pub const PAGE_FLAGS_INDEX: u8 = 0x64;

/// Maximum rows packed onto a single data page (15 groups of 16 = 240).
/// Staying under 256 guarantees compatibility with both modern 13-bit
/// `num_row_offsets` readers and legacy 8-bit `num_rows_small` readers.
pub const MAX_ROWS_PER_PAGE: usize = 240;

/// Sentinel value used for empty index page metadata fields.
pub const SENTINEL_U16: u16 = 0x1FFF;

/// Sentinel value used for empty index page entry slots.
pub const EMPTY_INDEX_ENTRY: u32 = 0x1FFF_FFF8;

/// Magic value in the index page header (`1004` = maximum 4-byte index slots).
pub const INDEX_PAGE_MAGIC: u16 = 0x03EC;

/// Standard Rekordbox table types in the 20-entry `export.pdb` directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u32)]
pub enum TableType {
    Tracks = 0,
    Genres = 1,
    Artists = 2,
    Albums = 3,
    Labels = 4,
    Keys = 5,
    Colors = 6,
    PlaylistTree = 7,
    PlaylistEntries = 8,
    Unknown9 = 9,
    Unknown10 = 10,
    Unknown11 = 11,
    Unknown12 = 12,
    Artwork = 13,
    Unknown14 = 14,
    Unknown15 = 15,
    Columns = 16,
    HistoryPlaylists = 17,
    HistoryEntries = 18,
    History = 19,
}

impl TableType {
    /// All 20 tables in the exact directory order Rekordbox writes.
    pub const ALL: [Self; 20] = [
        Self::Tracks,
        Self::Genres,
        Self::Artists,
        Self::Albums,
        Self::Labels,
        Self::Keys,
        Self::Colors,
        Self::PlaylistTree,
        Self::PlaylistEntries,
        Self::Unknown9,
        Self::Unknown10,
        Self::Unknown11,
        Self::Unknown12,
        Self::Artwork,
        Self::Unknown14,
        Self::Unknown15,
        Self::Columns,
        Self::HistoryPlaylists,
        Self::HistoryEntries,
        Self::History,
    ];

    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Tracks),
            1 => Some(Self::Genres),
            2 => Some(Self::Artists),
            3 => Some(Self::Albums),
            4 => Some(Self::Labels),
            5 => Some(Self::Keys),
            6 => Some(Self::Colors),
            7 => Some(Self::PlaylistTree),
            8 => Some(Self::PlaylistEntries),
            9 => Some(Self::Unknown9),
            10 => Some(Self::Unknown10),
            11 => Some(Self::Unknown11),
            12 => Some(Self::Unknown12),
            13 => Some(Self::Artwork),
            14 => Some(Self::Unknown14),
            15 => Some(Self::Unknown15),
            16 => Some(Self::Columns),
            17 => Some(Self::HistoryPlaylists),
            18 => Some(Self::HistoryEntries),
            19 => Some(Self::History),
            _ => None,
        }
    }
}

/// Directory entry for one table in Page 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TablePointer {
    pub table_type: TableType,
    pub empty_candidate: u32,
    pub first_page: u32,
    pub last_page: u32,
}

/// Packs `num_row_offsets` (13 bits) and `num_rows` (11 bits) into the 3-byte
/// little-endian bitfield at bytes `0x18..0x1B` of a page header.
pub fn pack_row_counts(num_row_offsets: u16, num_rows: u16) -> [u8; 3] {
    let packed = u32::from(num_row_offsets & 0x1FFF) | (u32::from(num_rows & 0x07FF) << 13);
    let bytes = packed.to_le_bytes();
    [bytes[0], bytes[1], bytes[2]]
}

/// Unpacks `(num_row_offsets, num_rows)` from bytes `0x18..0x1B` of a page
/// header.
pub fn unpack_row_counts(bytes: [u8; 3]) -> (u16, u16) {
    let packed = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]);
    let num_row_offsets = (packed & 0x1FFF) as u16;
    let num_rows = ((packed >> 13) & 0x07FF) as u16;
    (num_row_offsets, num_rows)
}

/// Footer byte count for `num_rows` entries on a data page.
///
/// Each group of up to 16 rows has a 2-byte presence bitmask (`row_pf`), a
/// 2-byte transaction bitmask (`tran_rf`), and 2 bytes per row offset.
pub const fn footer_size(num_rows: usize) -> usize {
    if num_rows == 0 {
        0
    } else {
        let groups = num_rows.div_ceil(16);
        groups * 4 + num_rows * 2
    }
}

/// Aligns `offset` up to the next 4-byte boundary.
pub const fn align4(offset: usize) -> usize {
    (offset + 3) & !3
}

/// Builds a 4096-byte Index Page (`page_flags = 0x64`) for `table_type`.
pub fn build_index_page(
    page_index: u32,
    table_type: TableType,
    next_page: u32,
    sequence: u32,
) -> [u8; PAGE_SIZE] {
    let mut page = [0u8; PAGE_SIZE];
    // Common header (0x00..0x20)
    page[0x04..0x08].copy_from_slice(&page_index.to_le_bytes());
    page[0x08..0x0C].copy_from_slice(&(table_type as u32).to_le_bytes());
    page[0x0C..0x10].copy_from_slice(&next_page.to_le_bytes());
    page[0x10..0x14].copy_from_slice(&sequence.to_le_bytes());
    // 0x18..0x1B = (0, 0)
    page[0x1B] = PAGE_FLAGS_INDEX;
    // Index page details (0x20..0x3C)
    page[0x20..0x22].copy_from_slice(&SENTINEL_U16.to_le_bytes());
    page[0x22..0x24].copy_from_slice(&SENTINEL_U16.to_le_bytes());
    page[0x24..0x26].copy_from_slice(&INDEX_PAGE_MAGIC.to_le_bytes());
    page[0x26..0x28].copy_from_slice(&0u16.to_le_bytes());
    page[0x28..0x2C].copy_from_slice(&page_index.to_le_bytes());
    page[0x2C..0x30].copy_from_slice(&next_page.to_le_bytes());
    page[0x30..0x34].copy_from_slice(&0x03FF_FFFFu32.to_le_bytes());
    page[0x34..0x38].copy_from_slice(&0u32.to_le_bytes());
    page[0x38..0x3A].copy_from_slice(&0u16.to_le_bytes());
    page[0x3A..0x3C].copy_from_slice(&SENTINEL_U16.to_le_bytes());

    // Fill the 1004 (`0x03EC`) empty index slots with `0x1FFFFFF8`.
    let empty_bytes = EMPTY_INDEX_ENTRY.to_le_bytes();
    for slot in 0..usize::from(INDEX_PAGE_MAGIC) {
        let at = 0x3C + slot * 4;
        page[at..at + 4].copy_from_slice(&empty_bytes);
    }
    page
}

/// Accumulates rows into a single 4096-byte Data Page.
pub struct DataPageBuilder {
    table_type: TableType,
    heap: Vec<u8>,
    row_offsets: Vec<u16>,
}

impl DataPageBuilder {
    pub fn new(table_type: TableType) -> Self {
        Self {
            table_type,
            heap: Vec::with_capacity(PAGE_SIZE - DATA_HEAP_OFFSET),
            row_offsets: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.row_offsets.is_empty()
    }

    pub fn row_count(&self) -> usize {
        self.row_offsets.len()
    }

    /// Whether a row of `row_len` bytes fits on this page without overlapping
    /// the row index footer.
    pub fn can_fit(&self, row_len: usize) -> bool {
        if self.row_offsets.len() >= MAX_ROWS_PER_PAGE {
            return false;
        }
        let next_heap_end = align4(self.heap.len() + row_len);
        let next_footer = footer_size(self.row_offsets.len() + 1);
        DATA_HEAP_OFFSET + next_heap_end + next_footer <= PAGE_SIZE
    }

    /// Appends a serialized row to the page heap. Caller must check [`can_fit`]
    /// first.
    pub fn push_row(&mut self, row: &[u8]) -> Result<(), PdbError> {
        if !self.can_fit(row.len()) {
            return Err(PdbError::RowTooLarge(row.len()));
        }
        let offset =
            u16::try_from(self.heap.len()).map_err(|_| PdbError::RowTooLarge(self.heap.len()))?;
        self.heap.extend_from_slice(row);
        let padded = align4(self.heap.len());
        self.heap.resize(padded, 0);
        self.row_offsets.push(offset);
        Ok(())
    }

    /// Finalizes the page into a 4096-byte buffer.
    pub fn finish(self, page_index: u32, next_page: u32, sequence: u32) -> [u8; PAGE_SIZE] {
        let mut page = [0u8; PAGE_SIZE];
        let num_rows = u16::try_from(self.row_offsets.len()).expect("capped at MAX_ROWS_PER_PAGE");
        let used_size = u16::try_from(self.heap.len()).expect("heap fits in page");
        let f_size = footer_size(self.row_offsets.len());
        let free_size = u16::try_from(PAGE_SIZE - DATA_HEAP_OFFSET - self.heap.len() - f_size)
            .expect("free_size fits in page");

        // Common page header (0x00..0x20)
        page[0x04..0x08].copy_from_slice(&page_index.to_le_bytes());
        page[0x08..0x0C].copy_from_slice(&(self.table_type as u32).to_le_bytes());
        page[0x0C..0x10].copy_from_slice(&next_page.to_le_bytes());
        page[0x10..0x14].copy_from_slice(&sequence.to_le_bytes());
        page[0x18..0x1B].copy_from_slice(&pack_row_counts(num_rows, num_rows));
        page[0x1B] = PAGE_FLAGS_DATA;
        page[0x1C..0x1E].copy_from_slice(&free_size.to_le_bytes());
        page[0x1E..0x20].copy_from_slice(&used_size.to_le_bytes());

        // Data page details (0x20..0x28)
        page[0x20..0x22].copy_from_slice(&num_rows.to_le_bytes()); // transaction_row_count
        page[0x22..0x24].copy_from_slice(&0u16.to_le_bytes()); // transaction_row_index
        page[0x24..0x26].copy_from_slice(&0u16.to_le_bytes()); // u6
        let u7 = u16::from(self.table_type == TableType::History);
        page[0x26..0x28].copy_from_slice(&u7.to_le_bytes());

        // Row heap (0x28..)
        page[DATA_HEAP_OFFSET..DATA_HEAP_OFFSET + self.heap.len()].copy_from_slice(&self.heap);

        // Row index footer growing backwards from PAGE_SIZE in 16-row groups.
        let num_groups = self.row_offsets.len().div_ceil(16);
        for group in 0..num_groups {
            let start = group * 16;
            let count = (self.row_offsets.len() - start).min(16);
            let group_end = PAGE_SIZE - group * 36;
            let mask: u16 = if count == 16 {
                0xFFFF
            } else {
                (1u16 << count) - 1
            };
            // tran_rf at group_end - 2, row_pf at group_end - 4
            page[group_end - 2..group_end].copy_from_slice(&mask.to_le_bytes());
            page[group_end - 4..group_end - 2].copy_from_slice(&mask.to_le_bytes());
            for (slot, &row_offset) in self.row_offsets[start..start + count].iter().enumerate() {
                let at = group_end - 6 - slot * 2;
                page[at..at + 2].copy_from_slice(&row_offset.to_le_bytes());
            }
        }
        page
    }
}

/// Allocates pages sequentially for all tables and emits the complete
/// `export.pdb` byte image.
pub struct PdbFileBuilder {
    pages: Vec<[u8; PAGE_SIZE]>,
    tables: Vec<TablePointer>,
    sequence: u32,
}

impl Default for PdbFileBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl PdbFileBuilder {
    pub fn new() -> Self {
        Self {
            // Reserve page 0 for the file header.
            pages: vec![[0u8; PAGE_SIZE]],
            tables: Vec::with_capacity(TableType::ALL.len()),
            sequence: 1,
        }
    }

    fn next_sequence(&mut self) -> u32 {
        let seq = self.sequence;
        self.sequence = self.sequence.saturating_add(1);
        seq
    }

    /// Adds a table whose rows are produced by `build_row(row_index_in_page)`.
    ///
    /// Passing a closure that takes the page-local row index lets row types
    /// that embed `index_shift = row_index * 0x20` (Tracks, Artists, Albums)
    /// compute it cleanly even across page boundaries.
    pub fn add_table<F>(
        &mut self,
        table_type: TableType,
        row_count: usize,
        mut build_row: F,
    ) -> Result<(), PdbError>
    where
        F: FnMut(usize, usize) -> Result<Vec<u8>, PdbError>,
    {
        let mut data_pages: Vec<DataPageBuilder> = Vec::new();
        for global_idx in 0..row_count {
            let page_row_idx = data_pages.last().map_or(0, DataPageBuilder::row_count);
            let row = build_row(global_idx, page_row_idx)?;
            if data_pages
                .last()
                .is_none_or(|page| !page.can_fit(row.len()))
            {
                let mut next_page = DataPageBuilder::new(table_type);
                let row_for_new_page = if page_row_idx == 0 {
                    row
                } else {
                    build_row(global_idx, 0)?
                };
                next_page.push_row(&row_for_new_page)?;
                data_pages.push(next_page);
            } else {
                data_pages
                    .last_mut()
                    .expect("checked non-empty")
                    .push_row(&row)?;
            }
        }

        let first_page = u32::try_from(self.pages.len()).expect("page index fits in u32");
        let index_seq = self.next_sequence();
        // Placeholder; updated once empty_candidate is assigned at finish().
        let index_next = if data_pages.is_empty() {
            0
        } else {
            first_page + 1
        };
        self.pages.push(build_index_page(
            first_page, table_type, index_next, index_seq,
        ));

        let mut last_page = first_page;
        let num_data_pages = data_pages.len();
        for (i, builder) in data_pages.into_iter().enumerate() {
            let page_index = u32::try_from(self.pages.len()).expect("page index fits in u32");
            let next_page = if i + 1 < num_data_pages {
                page_index + 1
            } else {
                0 // filled in at finish() with empty_candidate
            };
            let seq = self.next_sequence();
            self.pages.push(builder.finish(page_index, next_page, seq));
            last_page = page_index;
        }

        self.tables.push(TablePointer {
            table_type,
            empty_candidate: 0, // assigned in finish()
            first_page,
            last_page,
        });
        Ok(())
    }

    /// Finalizes table pointers, assigns `empty_candidate` indices past the
    /// last allocated page, writes Page 0, and returns the flat `export.pdb`
    /// byte vector.
    pub fn finish(mut self) -> Vec<u8> {
        let allocated_pages = u32::try_from(self.pages.len()).expect("page count fits in u32");
        let mut next_empty = allocated_pages;
        for pointer in &mut self.tables {
            pointer.empty_candidate = next_empty;
            next_empty += 1;
            let last_idx = usize::try_from(pointer.last_page).expect("valid page index");
            let last_page = &mut self.pages[last_idx];
            last_page[0x0C..0x10].copy_from_slice(&pointer.empty_candidate.to_le_bytes());
            if last_page[0x1B] == PAGE_FLAGS_INDEX {
                // Mirror next_page in the index page detail header too.
                last_page[0x2C..0x30].copy_from_slice(&pointer.empty_candidate.to_le_bytes());
            }
        }
        let next_unused_page = next_empty;
        let final_sequence = self.sequence;

        // Populate Page 0 (File Header).
        let header = &mut self.pages[0];
        header[0x00..0x04].copy_from_slice(&0u32.to_le_bytes());
        header[0x04..0x08].copy_from_slice(
            &u32::try_from(PAGE_SIZE)
                .expect("PAGE_SIZE fits in u32")
                .to_le_bytes(),
        );
        header[0x08..0x0C].copy_from_slice(
            &u32::try_from(self.tables.len())
                .expect("table count fits in u32")
                .to_le_bytes(),
        );
        header[0x0C..0x10].copy_from_slice(&next_unused_page.to_le_bytes());
        header[0x10..0x14].copy_from_slice(&1u32.to_le_bytes()); // unknown1
        header[0x14..0x18].copy_from_slice(&final_sequence.to_le_bytes());
        header[0x18..0x1C].copy_from_slice(&0u32.to_le_bytes());

        for (i, pointer) in self.tables.iter().enumerate() {
            let at = 0x1C + i * 16;
            header[at..at + 4].copy_from_slice(&(pointer.table_type as u32).to_le_bytes());
            header[at + 4..at + 8].copy_from_slice(&pointer.empty_candidate.to_le_bytes());
            header[at + 8..at + 12].copy_from_slice(&pointer.first_page.to_le_bytes());
            header[at + 12..at + 16].copy_from_slice(&pointer.last_page.to_le_bytes());
        }

        let mut out = Vec::with_capacity(self.pages.len() * PAGE_SIZE);
        for page in &self.pages {
            out.extend_from_slice(page);
        }
        out
    }
}
