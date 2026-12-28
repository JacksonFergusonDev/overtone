//! Byte-level MP4 / M4A walker for the parts a tag write touches: the
//! top-level atoms, `moov/udta/meta/ilst`, the padding around them, and
//! every chunk offset table (`stco`, `co64`).
//!
//! Only `moov` is read into memory, after its size has been checked against
//! the file and [`MAX_MOOV_BYTES`]. Layouts that can't be rewritten without
//! risk (fragmented, encrypted, QuickTime-keys metadata, offsets that don't
//! point into the audio) are refused.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;

use super::{RawError, read_range};

/// The largest `moov` atom Overtone reads. Real ones are a few megabytes,
/// mostly sample tables and cover art.
pub const MAX_MOOV_BYTES: u64 = 256 << 20;

/// Bounds the atoms read under one parent, so a file of tiny atoms can't
/// exhaust memory.
const MAX_SIBLINGS: usize = 1 << 16;

/// Deepest nested container chain accepted inside `moov`, so crafted files
/// with thousands of nested `udta` boxes cannot overflow the stack.
const MAX_DEPTH: usize = 32;

/// The `mean` of the freeform (`----`) items Overtone reads and writes.
pub const ITUNES_MEAN: &[u8] = b"com.apple.iTunes";

/// One atom, located in the file (top level) or inside `moov`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Atom {
    pub kind: [u8; 4],
    pub start: u64,
    pub end: u64,
    /// 8, or 16 for a 64-bit size.
    pub header: u64,
    /// The size field is 0: the atom runs to the end of the file.
    pub to_end: bool,
}

impl Atom {
    pub fn len(&self) -> u64 {
        self.end - self.start
    }

    pub fn is_empty(&self) -> bool {
        self.end == self.start
    }

    pub fn body(&self) -> Range<u64> {
        self.start + self.header..self.end
    }

    /// `free` and `skip` atoms hold nothing but padding.
    pub fn is_padding(&self) -> bool {
        matches!(&self.kind, b"free" | b"skip")
    }

    /// [`Self::start`] as an index into the `moov` bytes.
    pub fn at(&self) -> usize {
        to_usize(self.start)
    }

    /// The whole atom as a range of the `moov` bytes.
    pub fn span(&self) -> Range<usize> {
        to_usize(self.start)..to_usize(self.end)
    }
}

fn to_usize(value: u64) -> usize {
    // Only used for positions inside `moov`, which is at most 256 MiB.
    usize::try_from(value).unwrap_or(usize::MAX)
}

/// What identifies a metadata item.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ItemKey {
    Fourcc([u8; 4]),
    /// A `----` item, identified by its `mean` and `name`.
    Freeform {
        mean: Vec<u8>,
        name: Vec<u8>,
    },
}

/// One `data` atom of an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemData {
    /// The type set byte and well-known type: 0 implicit, 1 UTF-8,
    /// 2 UTF-16, 21 signed and 22 unsigned integer, 13 JPEG, 14 PNG.
    pub type_code: u32,
    pub locale: [u8; 4],
    pub value: Vec<u8>,
}

/// One child of `ilst`, kept as its stored bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub key: ItemKey,
    /// The whole atom, header included.
    pub bytes: Vec<u8>,
    pub data: Vec<ItemData>,
}

/// A `stco` or `co64` table inside `moov`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkTable {
    /// Where the first offset is, as an index into the `moov` bytes.
    pub at: usize,
    pub count: usize,
    /// 64-bit offsets (`co64`).
    pub wide: bool,
}

impl ChunkTable {
    /// The offsets as stored.
    pub fn offsets<'a>(&self, moov: &'a [u8]) -> impl Iterator<Item = u64> + 'a {
        let width = if self.wide { 8 } else { 4 };
        moov[self.at..self.at + self.count * width]
            .chunks_exact(width)
            .map(|bytes| bytes.iter().fold(0, |acc, b| (acc << 8) | u64::from(*b)))
    }
}

/// The `meta` atom that holds (or will hold) `ilst`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meta {
    pub atom: Atom,
    /// 4 for the usual full atom (version and flags), 0 for QuickTime's.
    pub prefix: u64,
}

/// Where everything a write touches lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mp4Layout {
    /// Top-level atoms, positions in the file.
    pub top: Vec<Atom>,
    pub moov_index: usize,
    /// The whole `moov` atom. The positions below index into it.
    pub moov: Vec<u8>,
    /// The `udta` holding `meta`, else the first `udta`.
    pub udta: Option<Atom>,
    pub meta: Option<Meta>,
    pub ilst: Option<Atom>,
    pub items: Vec<Item>,
    pub tables: Vec<ChunkTable>,
    /// Bodies of the `mdat` atoms, positions in the file.
    pub mdat: Vec<Range<u64>>,
}

impl Mp4Layout {
    pub fn moov_atom(&self) -> Atom {
        self.top[self.moov_index]
    }

    /// The top-level padding right after `moov`, which `moov` can grow into
    /// without moving the audio.
    pub fn padding_after_moov(&self) -> Option<Atom> {
        self.top
            .get(self.moov_index + 1)
            .copied()
            .filter(Atom::is_padding)
    }

    /// `moov`'s direct children.
    pub fn moov_children(&self) -> Result<Vec<Atom>, RawError> {
        let header = self.moov_atom().header;
        Ok(children(&self.moov, header..self.moov.len() as u64, false)?.0)
    }

    /// The `meta` atom's children, when there is one.
    pub fn meta_children(&self) -> Result<Vec<Atom>, RawError> {
        let Some(meta) = self.meta else {
            return Ok(Vec::new());
        };
        let body = meta.atom.body();
        Ok(children(&self.moov, body.start + meta.prefix..body.end, false)?.0)
    }

    /// The Comment (`©cmt`) a reader sees: its first text value, unless blank.
    pub fn comment(&self) -> Option<String> {
        let item = self
            .items
            .iter()
            .find(|i| i.key == ItemKey::Fourcc(*b"\xa9cmt"))?;
        item.data
            .iter()
            .find_map(decode_text)
            .map(|text| text.trim_end_matches('\0').to_string())
            .filter(|text| !text.trim().is_empty())
    }
}

/// The text of a UTF-8 or UTF-16 value.
pub fn decode_text(data: &ItemData) -> Option<String> {
    match data.type_code {
        1 => String::from_utf8(data.value.clone()).ok(),
        2 => {
            let (pairs, rest) = data.value.as_chunks::<2>();
            if !rest.is_empty() {
                return None;
            }
            let units: Vec<u16> = pairs.iter().map(|p| u16::from_be_bytes(*p)).collect();
            String::from_utf16(&units).ok()
        }
        _ => None,
    }
}

fn name_of(kind: [u8; 4]) -> String {
    kind.iter()
        .map(|b| {
            if *b == 0xA9 {
                '©'
            } else {
                char::from(*b).escape_default().next().unwrap_or('?')
            }
        })
        .collect()
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn be64(bytes: &[u8]) -> u64 {
    bytes[..8]
        .iter()
        .fold(0, |acc, b| (acc << 8) | u64::from(*b))
}

/// Parses one header. `head` holds at least 8 bytes (16 when the atom has a
/// 64-bit size) of an atom at `pos` whose parent ends at `end`.
fn header(head: &[u8], pos: u64, end: u64, top_level: bool) -> Result<Atom, RawError> {
    let kind = [head[4], head[5], head[6], head[7]];
    let (size, header, to_end) = match be32(head) {
        0 if top_level => (end - pos, 8, true),
        0 => {
            return Err(RawError::new(format!(
                "a {} atom inside moov has no size",
                name_of(kind)
            )));
        }
        1 if head.len() >= 16 => (be64(&head[8..16]), 16, false),
        1 => return Err(RawError::new("an atom's 64-bit size is cut off")),
        n => (u64::from(n), 8, false),
    };
    if size < header || size > end - pos {
        return Err(RawError::new(format!(
            "the {} atom at byte {pos} claims {size} bytes, which doesn't fit",
            name_of(kind)
        )));
    }
    Ok(Atom {
        kind,
        start: pos,
        end: pos + size,
        header,
        to_end,
    })
}

/// The atoms filling `range` of `buf`, and the length of a zero terminator
/// after them (QuickTime ends `udta` with four zero bytes), when allowed.
pub fn children(
    buf: &[u8],
    range: Range<u64>,
    terminator: bool,
) -> Result<(Vec<Atom>, u64), RawError> {
    let mut atoms = Vec::new();
    let mut pos = range.start;
    while pos < range.end {
        let rest = &buf[to_usize(pos)..to_usize(range.end)];
        if rest.len() < 8 {
            if terminator && rest.iter().all(|b| *b == 0) {
                return Ok((atoms, range.end - pos));
            }
            return Err(RawError::new(format!(
                "{} bytes inside moov belong to no atom",
                rest.len()
            )));
        }
        if atoms.len() >= MAX_SIBLINGS {
            return Err(RawError::new("it has too many atoms"));
        }
        let atom = header(&rest[..rest.len().min(16)], pos, range.end, false)?;
        pos = atom.end;
        atoms.push(atom);
    }
    Ok((atoms, 0))
}

fn top_level(file: &mut File, file_len: u64) -> Result<Vec<Atom>, RawError> {
    let mut atoms = Vec::new();
    let mut pos = 0;
    while pos < file_len {
        if file_len - pos < 8 {
            return Err(RawError::new("it has bytes after the last atom"));
        }
        if atoms.len() >= MAX_SIBLINGS {
            return Err(RawError::new("it has too many atoms"));
        }
        let mut head = [0u8; 16];
        let len = usize::try_from((file_len - pos).min(16)).unwrap_or(16);
        file.seek(SeekFrom::Start(pos))?;
        file.read_exact(&mut head[..len])?;
        let atom = header(&head[..len], pos, file_len, true)?;
        pos = atom.end;
        atoms.push(atom);
    }
    Ok(atoms)
}

const FRAGMENTED: &str = "it is a fragmented MP4, which Overtone can't rewrite safely";
const ENCRYPTED: &str = "it is encrypted (copy protected)";
const ITEM_LOCATIONS: &str = "it stores items at fixed file positions (iloc)";

/// Refuses a `meta` atom with an `iloc` child, whose offsets a resize of
/// `moov` would break.
fn refuse_item_locations(buf: &[u8], meta: Atom) -> Result<(), RawError> {
    let body = meta.body();
    let prefix = meta_prefix(&buf[to_usize(body.start)..to_usize(body.end)]);
    // A `meta` that doesn't parse as atoms can't hold a usable `iloc`.
    if let Ok((atoms, _)) = children(buf, body.start + prefix..body.end, true)
        && atoms.iter().any(|a| &a.kind == b"iloc")
    {
        return Err(RawError::new(ITEM_LOCATIONS));
    }
    Ok(())
}

/// 4 for a full `meta` atom (version and flags before the children), 0 for
/// QuickTime's plain one. Matches lofty's test.
fn meta_prefix(body: &[u8]) -> u64 {
    match body.get(4..8) {
        Some(b"hdlr" | b"ilst" | b"mhdr" | b"ctry" | b"lang") => 0,
        _ => 4.min(body.len() as u64),
    }
}

pub(crate) fn walk(file: &mut File, file_len: u64) -> Result<Mp4Layout, RawError> {
    let top = top_level(file, file_len)?;
    if top.first().is_none_or(|a| &a.kind != b"ftyp") {
        return Err(RawError::new("it doesn't start with an ftyp atom"));
    }
    let mut mdat = Vec::new();
    for atom in &top {
        match &atom.kind {
            b"moof" | b"mfra" | b"sidx" | b"styp" => return Err(RawError::new(FRAGMENTED)),
            b"pssh" => return Err(RawError::new(ENCRYPTED)),
            b"mdat" if !atom.body().is_empty() => mdat.push(atom.body()),
            b"meta" => {
                if atom.len() > MAX_MOOV_BYTES {
                    return Err(RawError::new("its meta atom is implausibly large"));
                }
                let bytes = read_range(file, atom.start..atom.end)?;
                let local = Atom {
                    start: 0,
                    end: bytes.len() as u64,
                    ..*atom
                };
                refuse_item_locations(&bytes, local)?;
            }
            _ => {}
        }
    }
    if mdat.is_empty() {
        return Err(RawError::new("it has no audio data (mdat)"));
    }
    let moovs: Vec<usize> = (0..top.len())
        .filter(|i| &top[*i].kind == b"moov")
        .collect();
    let [moov_index] = moovs[..] else {
        return Err(RawError::new(if moovs.is_empty() {
            "it has no moov atom"
        } else {
            "it has several moov atoms"
        }));
    };
    let moov_atom = top[moov_index];
    if moov_atom.len() > MAX_MOOV_BYTES {
        return Err(RawError::new("its moov atom is implausibly large"));
    }
    let moov = read_range(file, moov_atom.start..moov_atom.end)?;
    let mut layout = Mp4Layout {
        top,
        moov_index,
        moov,
        udta: None,
        meta: None,
        ilst: None,
        items: Vec::new(),
        tables: Vec::new(),
        mdat,
    };
    walk_moov(&mut layout)?;
    check_offsets(&layout)?;
    Ok(layout)
}

fn walk_moov(layout: &mut Mp4Layout) -> Result<(), RawError> {
    let mut metas = Vec::new();
    for atom in layout.moov_children()? {
        match &atom.kind {
            b"mvex" => return Err(RawError::new(FRAGMENTED)),
            b"pssh" => return Err(RawError::new(ENCRYPTED)),
            b"cmov" => return Err(RawError::new("its moov atom is compressed")),
            b"meta" => refuse_item_locations(&layout.moov, atom)?,
            b"trak" => walk_trak(layout, atom)?,
            b"udta" => {
                layout.udta.get_or_insert(atom);
                refuse_nested_item_locations(&layout.moov, atom, 0)?;
                let (kids, _) = children(&layout.moov, atom.body(), true)?;
                metas.extend(
                    kids.into_iter()
                        .filter(|a| &a.kind == b"meta")
                        .map(|m| (atom, m)),
                );
            }
            _ => {}
        }
    }
    let Some((udta, atom)) = metas.first().copied() else {
        return Ok(());
    };
    if metas.len() > 1 {
        return Err(RawError::new("it has several metadata (meta) atoms"));
    }
    let body = atom.body();
    let prefix = meta_prefix(&layout.moov[to_usize(body.start)..to_usize(body.end)]);
    layout.udta = Some(udta);
    layout.meta = Some(Meta { atom, prefix });
    let kids = layout.meta_children()?;
    let handler = kids.iter().find(|a| &a.kind == b"hdlr");
    if let Some(handler) = handler {
        let kind = layout.moov[handler.span()].get(16..20);
        if kind != Some(b"mdir") {
            return Err(RawError::new(format!(
                "its metadata isn't the iTunes kind (handler {:?})",
                String::from_utf8_lossy(kind.unwrap_or_default())
            )));
        }
    }
    let lists: Vec<Atom> = kids
        .iter()
        .filter(|a| &a.kind == b"ilst")
        .copied()
        .collect();
    match lists[..] {
        [] if handler.is_none() => Err(RawError::new("its metadata atom has no handler")),
        [] => Ok(()),
        [ilst] => {
            layout.ilst = Some(ilst);
            layout.items = items(&layout.moov, ilst.body())?;
            Ok(())
        }
        _ => Err(RawError::new("it has several metadata lists (ilst)")),
    }
}

/// The items filling an `ilst` body.
pub(crate) fn items(buf: &[u8], body: Range<u64>) -> Result<Vec<Item>, RawError> {
    let (atoms, _) = children(buf, body, false)?;
    atoms.into_iter().map(|atom| item(buf, atom)).collect()
}

fn item(buf: &[u8], atom: Atom) -> Result<Item, RawError> {
    let bytes = buf[atom.span()].to_vec();
    if atom.is_padding() {
        return Ok(Item {
            key: ItemKey::Fourcc(atom.kind),
            bytes,
            data: Vec::new(),
        });
    }
    let (kids, _) = children(buf, atom.body(), false)?;
    let mut data = Vec::new();
    let (mut mean, mut name) = (None, None);
    for kid in kids {
        let body = &buf[to_usize(kid.body().start)..to_usize(kid.body().end)];
        match &kid.kind {
            b"data" if body.len() >= 8 => data.push(ItemData {
                type_code: be32(body),
                locale: [body[4], body[5], body[6], body[7]],
                value: body[8..].to_vec(),
            }),
            b"data" => return Err(RawError::new("a metadata value is cut off")),
            // `mean` and `name` are full atoms: version and flags first.
            b"mean" => mean = body.get(4..).map(<[u8]>::to_vec),
            b"name" => name = body.get(4..).map(<[u8]>::to_vec),
            _ => {}
        }
    }
    let key = if &atom.kind == b"----" {
        ItemKey::Freeform {
            mean: mean.unwrap_or_default(),
            name: name.unwrap_or_default(),
        }
    } else {
        ItemKey::Fourcc(atom.kind)
    };
    Ok(Item { key, bytes, data })
}

/// Refuses `iloc` in any `meta` atom directly under `parent`, or under a
/// `udta` there.
fn refuse_nested_item_locations(buf: &[u8], parent: Atom, depth: usize) -> Result<(), RawError> {
    if depth >= MAX_DEPTH {
        return Err(RawError::new("its atoms are nested too deeply"));
    }
    let (kids, _) = children(buf, parent.body(), true)?;
    for kid in kids {
        match &kid.kind {
            b"meta" => refuse_item_locations(buf, kid)?,
            b"udta" => refuse_nested_item_locations(buf, kid, depth + 1)?,
            _ => {}
        }
    }
    Ok(())
}

fn walk_trak(layout: &mut Mp4Layout, trak: Atom) -> Result<(), RawError> {
    refuse_nested_item_locations(&layout.moov, trak, 0)?;
    let mut level = vec![trak];
    for kind in [b"mdia", b"minf", b"stbl"] {
        let mut next = Vec::new();
        for parent in level {
            let (kids, _) = children(&layout.moov, parent.body(), false)?;
            next.extend(kids.into_iter().filter(|a| &a.kind == kind));
        }
        level = next;
    }
    for stbl in level {
        let (kids, _) = children(&layout.moov, stbl.body(), false)?;
        for atom in kids {
            match &atom.kind {
                b"saio" | b"saiz" | b"senc" => return Err(RawError::new(ENCRYPTED)),
                b"stsd" => refuse_encrypted_entries(&layout.moov, atom)?,
                b"stco" | b"co64" => {
                    let wide = &atom.kind == b"co64";
                    let width = if wide { 8 } else { 4 };
                    let body = &layout.moov[to_usize(atom.body().start)..to_usize(atom.end)];
                    if body.len() < 8 {
                        return Err(RawError::new("a chunk offset table is cut off"));
                    }
                    let count = usize::try_from(be32(&body[4..8])).unwrap_or(usize::MAX);
                    if count > (body.len() - 8) / width {
                        return Err(RawError::new(
                            "a chunk offset table claims more entries than it holds",
                        ));
                    }
                    layout.tables.push(ChunkTable {
                        at: to_usize(atom.body().start) + 8,
                        count,
                        wide,
                    });
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn refuse_encrypted_entries(buf: &[u8], stsd: Atom) -> Result<(), RawError> {
    let body = stsd.body();
    // Version, flags, and entry count, then one atom per sample description.
    if body.end - body.start < 8 {
        return Err(RawError::new("a sample description is cut off"));
    }
    let (entries, _) = children(buf, body.start + 8..body.end, false)?;
    if entries.iter().any(|e| {
        matches!(
            &e.kind,
            b"enca" | b"encv" | b"enct" | b"encs" | b"drms" | b"drmi"
        )
    }) {
        return Err(RawError::new(ENCRYPTED));
    }
    Ok(())
}

/// Every chunk offset must point into the audio data, so that moving the
/// data moves what they point at.
fn check_offsets(layout: &Mp4Layout) -> Result<(), RawError> {
    for table in &layout.tables {
        for offset in table.offsets(&layout.moov) {
            let after = layout.mdat.partition_point(|r| r.start <= offset);
            if after == 0 || offset > layout.mdat[after - 1].end {
                return Err(RawError::new(
                    "its chunk offsets don't point into the audio data",
                ));
            }
        }
    }
    Ok(())
}
