//! MP4 / M4A tag writes: which `ilst` items hold each value, the splice
//! that rebuilds only those items, and the checks on the edited copy.
//!
//! An edit changes the targeted items, the sizes of the atoms around them,
//! and at most one padding atom. When the `moov` atom still has to change
//! size ahead of the audio, every chunk offset moves with it. See
//! `engineering/decisions/tag-writing.md`.

use std::fs::File;
use std::io::{self, Write};
use std::ops::Range;
use std::path::Path;

use lofty::id3::v1::GENRES;
use overtone_model::MetadataField;

use super::fields::{Kind, accepted};
use super::original::{Pending, UNREADABLE};
use super::parse_bpm;
use super::raw::mp4::{
    Atom, ITUNES_MEAN, Item, ItemData, ItemKey, Mp4Layout, children, decode_text,
};
use super::raw::{RawError, ranges_equal, read_range};
use super::splice::copy_range;
use crate::hash::payload_layout;

/// The `hdlr` atom Overtone adds with a new `meta` atom, as iTunes writes
/// it: handler `mdir`, manufacturer `appl`, empty name.
const HDLR: &[u8; 33] = b"\0\0\0\x21hdlr\0\0\0\0\0\0\0\0mdirappl\0\0\0\0\0\0\0\0\0";

/// The largest top-level padding atom `moov` borrows from.
const MAX_PADDING_BYTES: u64 = 64 << 20;

/// What one item holds after a write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    Text(String),
    /// The `tmpo` BPM, a whole number.
    Tempo(u16),
    /// `trkn` or `disk`: the number and the total (0 for none).
    Pair {
        number: u16,
        total: u16,
    },
}

/// One field edit: items with these keys are replaced or removed, and
/// afterwards exactly the written ones remain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Op {
    pub owned: Vec<ItemKey>,
    pub write: Vec<(ItemKey, Value)>,
}

fn atom_key(kind: [u8; 4]) -> ItemKey {
    ItemKey::Fourcc(kind)
}

fn freeform(name: &str) -> ItemKey {
    ItemKey::Freeform {
        mean: ITUNES_MEAN.to_vec(),
        name: name.as_bytes().to_vec(),
    }
}

/// Whether an item is there but says nothing: an empty value, or a `tmpo`,
/// `trkn`, or `disk` of zero. Taggers write these, and they read as no tag.
fn is_blank(item: &Item) -> bool {
    let [data] = item.data.as_slice() else {
        return false;
    };
    let zero = |bytes: &[u8]| bytes.iter().all(|b| *b == 0);
    if item.key == atom_key(*b"trkn") || item.key == atom_key(*b"disk") {
        data.value.get(2..6).is_some_and(zero)
    } else if item.key == atom_key(*b"tmpo") {
        zero(&data.value)
    } else {
        data.value.is_empty()
    }
}

/// The Comment writer's edit. `None` removes the item.
pub(crate) fn comment_op(comment: Option<&str>) -> Op {
    let key = atom_key(*b"\xa9cmt");
    Op {
        owned: vec![key.clone()],
        write: comment
            .map(|text| (key, Value::Text(text.to_string())))
            .into_iter()
            .collect(),
    }
}

/// Whether an item with `key` is one `field` is read from.
pub(crate) fn holds_field_item(field: MetadataField, key: &ItemKey) -> bool {
    match field {
        MetadataField::Comment => *key == atom_key(*b"\xa9cmt"),
        _ => keys(field).contains(key),
    }
}

/// What a preview shows for an item the scanner read nothing from; `None`
/// when the item says nothing.
pub(crate) fn shown_text(item: &Item) -> Option<String> {
    if item.data.is_empty() || is_blank(item) {
        return None;
    }
    let texts: Vec<String> = item
        .data
        .iter()
        .map(|data| {
            if let Some(text) = decode_text(data) {
                return text;
            }
            let number = |at: usize| {
                data.value
                    .get(at..at + 2)
                    .map(|b| u16::from_be_bytes([b[0], b[1]]))
            };
            let paired = item.key == atom_key(*b"trkn") || item.key == atom_key(*b"disk");
            if paired && let (Some(n), Some(total)) = (number(2), number(4)) {
                return format!("{n}/{total}");
            }
            UNREADABLE.to_string()
        })
        .collect();
    Some(texts.join("; "))
}

/// The items the scanner reads `field` from, in the order it prefers them.
/// The first is where a new value goes when the file has none.
fn keys(field: MetadataField) -> Vec<ItemKey> {
    use MetadataField as F;
    match field {
        F::Title => vec![atom_key(*b"\xa9nam")],
        F::Artist => vec![atom_key(*b"\xa9ART")],
        F::Album => vec![atom_key(*b"\xa9alb")],
        F::AlbumArtist => vec![atom_key(*b"aART")],
        F::Remixer => vec![freeform("REMIXER")],
        F::Label => vec![freeform("LABEL"), freeform("publisher")],
        // `gnre` is the old numbered genre, read only without a `©gen`.
        F::Genre => vec![atom_key(*b"\xa9gen"), atom_key(*b"gnre")],
        F::Year => vec![atom_key(*b"\xa9day")],
        F::Bpm => vec![freeform("BPM"), atom_key(*b"tmpo")],
        F::Key => vec![freeform("initialkey")],
        F::Grouping => vec![atom_key(*b"\xa9grp")],
        F::CatalogNumber => vec![freeform("CATALOGNUMBER")],
        F::Isrc => vec![freeform("ISRC")],
        F::ReleaseDate => vec![freeform("RELEASEDATE")],
        F::TrackNumber => vec![atom_key(*b"trkn")],
        F::DiscNumber => vec![atom_key(*b"disk")],
        F::Comment | F::StoreGenre => Vec::new(),
    }
}

/// `3` or `3/12` as `trkn` and `disk` store them.
pub(crate) fn number_pair(text: &str) -> Result<(u16, u16), String> {
    let (number, total) = match text.split_once('/') {
        Some((n, t)) => (n.trim(), t.trim()),
        None => (text.trim(), ""),
    };
    let parse = |part: &str| {
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse::<u16>().ok())
            .flatten()
    };
    let number = parse(number).filter(|n| *n > 0);
    let total = if total.is_empty() {
        Some(0)
    } else {
        parse(total)
    };
    number.zip(total).ok_or_else(|| {
        format!("M4A stores track and disc numbers as whole numbers like 3 or 3/12, not {text:?}")
    })
}

/// A number pair as the scanner reads it back.
pub(crate) fn pair_text(number: u16, total: u16) -> String {
    if total > 0 {
        format!("{number}/{total}")
    } else {
        number.to_string()
    }
}

fn text_of(items: &[Item], key: &ItemKey) -> Option<String> {
    let item = items.iter().find(|i| i.key == *key)?;
    item.data.iter().find_map(decode_text)
}

/// What `tmpo` holds for `bpm`: the nearest whole number, or nothing for a
/// BPM that rounds to zero.
pub(crate) fn tempo(bpm: f64) -> Option<u16> {
    let rounded = bpm.round();
    // `parse_bpm` keeps BPMs below 1000.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    (rounded >= 1.0).then_some(rounded as u16)
}

/// The BPM items: `tmpo` holds the rounded number every DJ app reads, and
/// the freeform `BPM`, which the scanner prefers, holds decimals.
fn bpm_op(items: &[Item], value: Option<&str>) -> Result<Op, String> {
    let owned = keys(MetadataField::Bpm);
    let Some(text) = value else {
        return Ok(Op {
            owned,
            write: Vec::new(),
        });
    };
    let bpm = parse_bpm(text).ok_or_else(|| format!("{text:?} isn't a BPM"))?;
    let rounded = tempo(bpm);
    let fractional = |bpm: f64| bpm.fract() != 0.0;
    let mut write = Vec::new();
    if let Some(rounded) = rounded {
        write.push((atom_key(*b"tmpo"), Value::Tempo(rounded)));
    }
    let precise = freeform("BPM");
    let existing = text_of(items, &precise);
    // A freeform BPM that only carried decimals goes when there are none; a
    // whole one the file already had is kept in step.
    let keep = fractional(bpm)
        || rounded.is_none()
        || existing.is_some_and(|old| parse_bpm(&old).is_none_or(|old| !fractional(old)));
    if keep {
        write.push((precise, Value::Text(text.to_string())));
    }
    Ok(Op { owned, write })
}

/// Plans one field edit against the file's items. `value` is normalised;
/// `None` clears the field.
pub(crate) fn field_op(
    items: &[Item],
    field: MetadataField,
    kind: Kind,
    value: Option<&str>,
) -> Result<Op, String> {
    // Clearing a field that already reads as nothing leaves its items alone.
    if value.is_none()
        && items
            .iter()
            .filter(|i| keys(field).contains(&i.key))
            .all(|i| is_blank(i) || i.data.is_empty())
    {
        return Ok(Op {
            owned: Vec::new(),
            write: Vec::new(),
        });
    }
    if field == MetadataField::Bpm {
        return bpm_op(items, value);
    }
    let keys = keys(field);
    let Some(text) = value else {
        return Ok(Op {
            owned: keys,
            write: Vec::new(),
        });
    };
    let Some(standard) = keys.first().cloned() else {
        return Err(format!(
            "Overtone doesn't write the {} field",
            field.as_str()
        ));
    };
    // An old numeric `gnre` that already says this needs no `©gen` over it,
    // so a restore removes the one a write added.
    if field == MetadataField::Genre && items.iter().any(|i| gnre_name(i) == Some(text)) {
        return Ok(Op {
            owned: vec![standard],
            write: Vec::new(),
        });
    }
    let (target, value) = match field {
        MetadataField::TrackNumber | MetadataField::DiscNumber => {
            let (number, total) = number_pair(text)?;
            (standard, Value::Pair { number, total })
        }
        // A `©gen` overrides `gnre`, which stays as it was.
        MetadataField::Genre => (standard, Value::Text(text.to_string())),
        _ => {
            let target = keys
                .iter()
                .find(|key| text_of(items, key).is_some_and(|t| accepted(kind, &t)))
                .or_else(|| keys.iter().find(|key| items.iter().any(|i| i.key == **key)))
                .cloned()
                .unwrap_or(standard);
            (target, Value::Text(text.to_string()))
        }
    };
    Ok(Op {
        owned: vec![target.clone()],
        write: vec![(target, value)],
    })
}

/// The genre a `gnre` item names: its number counts from 1 into the ID3v1
/// list.
fn gnre_name(item: &Item) -> Option<&'static str> {
    if item.key != atom_key(*b"gnre") {
        return None;
    }
    let [data] = item.data.as_slice() else {
        return None;
    };
    let number = u16::from_be_bytes(data.value.as_slice().try_into().ok()?);
    GENRES.get(usize::from(number).checked_sub(1)?).copied()
}

/// Refuses targeted items whose meaning Overtone would have to guess.
pub(crate) fn check_targets(items: &[Item], ops: &[Op]) -> Result<(), String> {
    for key in ops.iter().flat_map(|op| &op.owned) {
        let matches: Vec<&Item> = items.iter().filter(|i| i.key == *key).collect();
        if matches.len() > 1 {
            return Err(format!("it has several {} items", describe(key)));
        }
        if matches.first().is_some_and(|i| i.data.len() > 1) {
            return Err(format!("its {} item holds several values", describe(key)));
        }
    }
    Ok(())
}

fn describe(key: &ItemKey) -> String {
    match key {
        ItemKey::Fourcc(code) => code
            .iter()
            .map(|b| if *b == 0xA9 { '©' } else { char::from(*b) })
            .collect(),
        ItemKey::Freeform { name, .. } => String::from_utf8_lossy(name).into_owned(),
    }
}

// ---------------------------------------------------------------- items

fn boxed(kind: [u8; 4], body: &[u8]) -> Result<Vec<u8>, RawError> {
    let size =
        u32::try_from(body.len() + 8).map_err(|_| RawError::new("a metadata atom is too large"))?;
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend_from_slice(&size.to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(body);
    Ok(out)
}

/// The `data` atom for `value`, keeping the old value's type, locale, and
/// integer width where they can hold the new one.
fn data_atom(key: &ItemKey, old: Option<&ItemData>, value: &Value) -> Result<Vec<u8>, RawError> {
    let locale = old.map_or([0; 4], |d| d.locale);
    let (type_code, bytes) = match value {
        Value::Text(text) => match old.map(|d| d.type_code) {
            Some(2) => (2, text.encode_utf16().flat_map(u16::to_be_bytes).collect()),
            _ => (1, text.as_bytes().to_vec()),
        },
        Value::Tempo(bpm) => {
            let type_code = old
                .map(|d| d.type_code)
                .filter(|t| matches!(t, 0 | 21 | 22))
                .unwrap_or(21);
            let largest = |width: usize| -> u64 {
                let bits = 8 * width - usize::from(type_code == 21);
                (1u64 << bits) - 1
            };
            let width = old
                .map(|d| d.value.len())
                .filter(|w| matches!(w, 1 | 2 | 4) && u64::from(*bpm) <= largest(*w))
                .unwrap_or(if u64::from(*bpm) <= largest(2) { 2 } else { 4 });
            let bytes = u32::from(*bpm).to_be_bytes();
            (type_code, bytes[4 - width..].to_vec())
        }
        Value::Pair { number, total } => {
            let mut bytes = match old {
                Some(d) if d.value.len() >= 6 => d.value.clone(),
                // `trkn` carries two more reserved bytes than `disk`.
                _ if *key == atom_key(*b"trkn") => vec![0; 8],
                _ => vec![0; 6],
            };
            bytes[2..4].copy_from_slice(&number.to_be_bytes());
            bytes[4..6].copy_from_slice(&total.to_be_bytes());
            (old.map_or(0, |d| d.type_code), bytes)
        }
    };
    let mut body = type_code.to_be_bytes().to_vec();
    body.extend_from_slice(&locale);
    body.extend_from_slice(&bytes);
    boxed(*b"data", &body)
}

/// The item holding `value`: the old item with its value replaced, or a new
/// one.
fn item_bytes(key: &ItemKey, old: Option<&Item>, value: &Value) -> Result<Vec<u8>, RawError> {
    let data = data_atom(key, old.and_then(|i| i.data.first()), value)?;
    let kind = match key {
        ItemKey::Fourcc(code) => *code,
        ItemKey::Freeform { .. } => *b"----",
    };
    let mut body = Vec::new();
    if let Some(item) = old {
        // Keep `mean`, `name`, and anything else; only the value changes.
        let end = item.bytes.len() as u64;
        let header = if item.bytes[..4] == [0, 0, 0, 1] {
            16
        } else {
            8
        };
        let (kids, _) = children(&item.bytes, header..end, false)?;
        let mut replaced = false;
        for kid in kids {
            if &kid.kind == b"data" && !replaced {
                body.extend_from_slice(&data);
                replaced = true;
            } else {
                body.extend_from_slice(&item.bytes[kid.span()]);
            }
        }
        if !replaced {
            body.extend_from_slice(&data);
        }
    } else {
        if let ItemKey::Freeform { mean, name } = key {
            for (kind, text) in [(b"mean", mean), (b"name", name)] {
                let full = [&[0u8; 4][..], text].concat();
                body.extend_from_slice(&boxed(*kind, &full)?);
            }
        }
        body.extend_from_slice(&data);
    }
    boxed(kind, &body)
}

/// The `ilst` children after the edits: targeted items replaced in place or
/// removed, new ones appended, and every other item's bytes as they were.
/// `None` when nothing changes.
pub(crate) fn edited_items(items: &[Item], ops: &[Op]) -> Result<Option<Vec<Vec<u8>>>, RawError> {
    check_targets(items, ops).map_err(RawError::new)?;
    let mut written: Vec<&ItemKey> = Vec::new();
    let mut out = Vec::with_capacity(items.len() + ops.len());
    let value_for = |key: &ItemKey| {
        ops.iter()
            .flat_map(|op| &op.write)
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    };
    for item in items {
        if !ops.iter().any(|op| op.owned.contains(&item.key)) {
            out.push(item.bytes.clone());
        } else if let Some(value) = value_for(&item.key) {
            out.push(item_bytes(&item.key, Some(item), value)?);
            written.push(&item.key);
        }
    }
    for (key, value) in ops.iter().flat_map(|op| &op.write) {
        if !written.contains(&key) {
            out.push(item_bytes(key, None, value)?);
        }
    }
    let unchanged = out.len() == items.len() && out.iter().zip(items).all(|(a, b)| *a == b.bytes);
    Ok((!unchanged).then_some(out))
}

// ---------------------------------------------------------------- splice

/// The one part of `moov` an edit replaces.
struct Region {
    /// The bytes replaced, padding included.
    range: Range<usize>,
    /// Their replacement, without the padding.
    new: Vec<u8>,
    /// The padding atom right after them, if any.
    padding: Option<Vec<u8>>,
    /// The atoms around the region, whose sizes change with it (`moov`
    /// aside).
    parents: Vec<Atom>,
}

/// An atom with `old`'s header style around `body`.
fn rebox(old: Atom, body: &[u8]) -> Result<Vec<u8>, RawError> {
    if old.header == 16 {
        let size = body.len() as u64 + 16;
        let mut out = 1u32.to_be_bytes().to_vec();
        out.extend_from_slice(&old.kind);
        out.extend_from_slice(&size.to_be_bytes());
        out.extend_from_slice(body);
        Ok(out)
    } else {
        boxed(old.kind, body)
    }
}

fn region(mp4: &Mp4Layout, items: &[Vec<u8>]) -> Result<Option<Region>, RawError> {
    let list = items.concat();
    let padding_bytes = |atom: Option<Atom>| {
        atom.filter(|a| a.header == 8)
            .map(|a| mp4.moov[a.span()].to_vec())
    };
    let meta_kids = mp4.meta_children()?;
    if let Some(ilst) = mp4.ilst {
        let meta = mp4.meta.ok_or_else(|| RawError::new("ilst without meta"))?;
        let udta = mp4.udta.ok_or_else(|| RawError::new("meta without udta"))?;
        // Removing the last item undoes a `meta` atom Overtone added.
        let meta_body = usize::try_from(meta.atom.body().start).unwrap_or(usize::MAX);
        let ours = items.is_empty()
            && meta.atom.header == 8
            && meta.prefix == 4
            && mp4.moov.get(meta_body..).and_then(|s| s.get(..4)) == Some(&[0; 4][..])
            && meta_kids.len() == 2
            && mp4.moov[meta_kids[0].span()] == HDLR[..]
            && &meta_kids[1].kind == b"ilst";
        if ours {
            let (kids, terminator) = children(&mp4.moov, udta.body(), true)?;
            let (range, parents) = if kids.len() == 1 && terminator == 0 {
                (udta.span(), Vec::new())
            } else {
                (meta.atom.span(), vec![udta])
            };
            return Ok(Some(Region {
                range,
                new: Vec::new(),
                padding: None,
                parents,
            }));
        }
        let next = meta_kids
            .iter()
            .find(|a| a.start == ilst.end && a.is_padding())
            .copied();
        let padding = padding_bytes(next);
        let end = padding
            .as_ref()
            .map_or(ilst.at() + ilst.span().len(), |p| ilst.span().end + p.len());
        return Ok(Some(Region {
            range: ilst.at()..end,
            new: rebox(ilst, &list)?,
            padding,
            parents: vec![udta, meta.atom],
        }));
    }
    if items.is_empty() {
        return Ok(None);
    }
    let ilst = boxed(*b"ilst", &list)?;
    if let (Some(udta), Some(meta)) = (mp4.udta, mp4.meta) {
        // Ahead of existing padding, which then serves the new list.
        let next = meta_kids.iter().find(|a| a.is_padding()).copied();
        let at = next.map_or(meta.atom.span().end, |a| a.at());
        let padding = padding_bytes(next);
        let end = at + padding.as_ref().map_or(0, Vec::len);
        return Ok(Some(Region {
            range: at..end,
            new: ilst,
            padding,
            parents: vec![udta, meta.atom],
        }));
    }
    let mut body = vec![0u8; 4];
    body.extend_from_slice(HDLR);
    body.extend_from_slice(&ilst);
    let meta = boxed(*b"meta", &body)?;
    let (new, at, parents) = match mp4.udta {
        Some(udta) => {
            let (_, terminator) = children(&mp4.moov, udta.body(), true)?;
            let at = udta.span().end - usize::try_from(terminator).unwrap_or(0);
            (meta, at, vec![udta])
        }
        None => (boxed(*b"udta", &meta)?, mp4.moov.len(), Vec::new()),
    };
    Ok(Some(Region {
        range: at..at,
        new,
        padding: None,
        parents,
    }))
}

/// A padding atom of `new_len` bytes, keeping the old one's kind, contents
/// (as far as they fit), and fill byte, so shrinking it and growing it back
/// restores it.
fn resize_padding(old: &[u8], new_len: usize) -> Result<Vec<u8>, RawError> {
    let body = &old[8..];
    let fill = match body.first() {
        Some(first) if body.iter().all(|b| b == first) => *first,
        _ => 0,
    };
    let mut body = body.to_vec();
    body.resize(new_len - 8, fill);
    boxed([old[4], old[5], old[6], old[7]], &body)
}

/// The smallest padding atom left behind: a header and one byte, which
/// keeps the fill byte.
const MIN_PADDING: i64 = 9;

fn resized_len(len: usize, delta: i64) -> Option<usize> {
    let new = i64::try_from(len).ok()?.checked_sub(delta)?;
    (new >= MIN_PADDING)
        .then(|| usize::try_from(new).ok())
        .flatten()
}

/// Sets the size field of `atom`, found at its own start, to `len`.
fn set_size(moov: &mut [u8], atom: Atom, len: u64) -> Result<(), RawError> {
    let at = atom.at();
    if atom.to_end {
    } else if atom.header == 16 {
        moov[at + 8..at + 16].copy_from_slice(&len.to_be_bytes());
    } else {
        let len = u32::try_from(len).map_err(|_| RawError::new("the moov atom is too large"))?;
        moov[at..at + 4].copy_from_slice(&len.to_be_bytes());
    }
    Ok(())
}

fn add(value: u64, delta: i64) -> Result<u64, RawError> {
    value
        .checked_add_signed(delta)
        .ok_or_else(|| RawError::new("the edit doesn't fit the file's layout"))
}

/// Writes the original's bytes with `ops` applied into `dst`.
pub(super) fn splice(
    src: &mut File,
    dst: &mut impl Write,
    file_len: u64,
    mp4: &Mp4Layout,
    items: Option<Vec<Vec<u8>>>,
) -> Result<(), RawError> {
    let Some(mut region) = items
        .map(|items| region(mp4, &items))
        .transpose()?
        .flatten()
    else {
        return copy_range(src, dst, 0, file_len).map_err(RawError::from);
    };
    let moov_atom = mp4.moov_atom();
    let old_len = region.range.len() - region.padding.as_ref().map_or(0, Vec::len);
    let delta = i64::try_from(region.new.len()).unwrap_or(i64::MAX)
        - i64::try_from(old_len).unwrap_or(i64::MAX);

    // Absorb the change in padding, so nothing after `moov` moves: the
    // top-level padding behind it first, then the one behind `ilst`. Freed
    // space only goes into padding at least that large. Smaller padding
    // couldn't have taken the value being removed, so `moov` grew for it and
    // shrinking `moov` again is what restores the original file.
    let freed = u64::try_from(-delta).unwrap_or(0);
    let mut after_moov: Option<(Atom, Vec<u8>)> = None;
    if delta != 0 {
        let top = mp4
            .padding_after_moov()
            .filter(|a| a.header == 8 && a.len() <= MAX_PADDING_BYTES && !moov_atom.to_end)
            .filter(|a| a.len() >= freed);
        let top_len = top
            .and_then(|a| resized_len(usize::try_from(a.len()).ok()?, delta).map(|len| (a, len)));
        if let Some((atom, len)) = top_len {
            let old = read_range(src, atom.start..atom.end)?;
            after_moov = Some((atom, resize_padding(&old, len)?));
        } else if let Some(padding) = &region.padding
            && padding.len() as u64 >= freed
            && let Some(len) = resized_len(padding.len(), delta)
        {
            region.padding = Some(resize_padding(padding, len)?);
        }
    }

    let mut moov = mp4.moov[..region.range.start].to_vec();
    moov.extend_from_slice(&region.new);
    moov.extend_from_slice(region.padding.as_deref().unwrap_or_default());
    moov.extend_from_slice(&mp4.moov[region.range.end..]);
    let change = i64::try_from(moov.len()).unwrap_or(i64::MAX)
        - i64::try_from(mp4.moov.len()).unwrap_or(i64::MAX);

    let whole = Atom {
        start: 0,
        end: mp4.moov.len() as u64,
        ..moov_atom
    };
    for atom in std::iter::once(whole).chain(region.parents.iter().copied()) {
        set_size(&mut moov, atom, add(atom.len(), change)?)?;
    }

    // How far everything after `moov` and its padding moved.
    let shift = change
        + after_moov.as_ref().map_or(0, |(atom, new)| {
            i64::try_from(new.len()).unwrap_or(i64::MAX)
                - i64::try_from(atom.len()).unwrap_or(i64::MAX)
        });
    if shift != 0 {
        for table in &mp4.tables {
            let at = if table.at >= region.range.end {
                usize::try_from(add(table.at as u64, change)?).unwrap_or(usize::MAX)
            } else {
                table.at
            };
            let width = if table.wide { 8 } else { 4 };
            for (i, offset) in table.offsets(&mp4.moov).enumerate() {
                if offset < moov_atom.end {
                    continue;
                }
                let new = add(offset, shift)?;
                let slot = &mut moov[at + i * width..at + (i + 1) * width];
                if table.wide {
                    slot.copy_from_slice(&new.to_be_bytes());
                } else {
                    let new = u32::try_from(new).map_err(|_| {
                        RawError::new(
                            "its audio would move past 4 GiB, which its 32-bit chunk offsets can't address",
                        )
                    })?;
                    slot.copy_from_slice(&new.to_be_bytes());
                }
            }
        }
    }

    for (index, atom) in mp4.top.iter().enumerate() {
        match &after_moov {
            _ if index == mp4.moov_index => dst.write_all(&moov)?,
            Some((padding, new)) if padding.start == atom.start => dst.write_all(new)?,
            _ => copy_range(src, dst, atom.start, atom.end)?,
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- checks

type Check = Result<(), (&'static str, String)>;

fn walk_failed(err: &RawError) -> (&'static str, String) {
    ("atoms", err.0.clone())
}

fn read_failed(err: &io::Error) -> (&'static str, String) {
    ("read", format!("couldn't compare the files: {err}"))
}

/// Whether `new` is `old` padding at another size: same kind, same bytes as
/// far as they go.
fn same_padding(old: &[u8], new: &[u8]) -> bool {
    old.len() >= 8
        && new.len() >= 8
        && old[4..8] == new[4..8]
        && old[8..].iter().zip(&new[8..]).all(|(a, b)| a == b)
}

/// Everything in `moov` that a tag write must not change, in order, with
/// chunk offsets expressed as positions in the audio.
struct Skeleton {
    parts: Vec<(String, Vec<u8>)>,
    meta_padding: Vec<Vec<u8>>,
}

/// Whether `meta` holds only what Overtone puts in a new one.
fn is_new_meta(mp4: &Mp4Layout) -> Result<bool, RawError> {
    let Some(meta) = mp4.meta else {
        return Ok(true);
    };
    let kids = mp4.meta_children()?;
    let body = usize::try_from(meta.atom.body().start).unwrap_or(usize::MAX);
    Ok(meta.atom.header == 8
        && meta.prefix == 4
        && mp4.moov.get(body..).and_then(|s| s.get(..4)) == Some(&[0; 4][..])
        && kids.len() == 2
        && mp4.moov[kids[0].span()] == HDLR[..]
        && &kids[1].kind == b"ilst")
}

fn skeleton(mp4: &Mp4Layout, include_meta: bool) -> Result<Skeleton, RawError> {
    let mut out = Skeleton {
        parts: Vec::new(),
        meta_padding: Vec::new(),
    };
    collect(mp4, "moov", &mp4.moov_children()?, &mut out, 0)?;
    if include_meta && let Some(meta) = mp4.meta {
        let start = usize::try_from(meta.atom.body().start).unwrap_or(usize::MAX);
        let prefix = usize::try_from(meta.prefix).unwrap_or(0);
        out.parts.push((
            "meta version".into(),
            mp4.moov[start..start + prefix].to_vec(),
        ));
        for atom in mp4.meta_children()? {
            if atom.is_padding() {
                out.meta_padding.push(mp4.moov[atom.span()].to_vec());
            } else if &atom.kind != b"ilst" {
                out.parts
                    .push(("meta child".into(), mp4.moov[atom.span()].to_vec()));
            }
        }
    }
    Ok(out)
}

const MAX_COLLECT_DEPTH: usize = 32;

fn collect(
    mp4: &Mp4Layout,
    path: &str,
    atoms: &[Atom],
    out: &mut Skeleton,
    depth: usize,
) -> Result<(), RawError> {
    if depth >= MAX_COLLECT_DEPTH {
        return Err(RawError::new("its atoms are nested too deeply"));
    }
    for atom in atoms {
        let name = format!("{path}/{}", String::from_utf8_lossy(&atom.kind));
        match &atom.kind {
            b"trak" | b"mdia" | b"minf" | b"stbl" => {
                out.parts
                    .push((name.clone(), atom.header.to_be_bytes().to_vec()));
                let (kids, _) = children(&mp4.moov, atom.body(), false)?;
                collect(mp4, &name, &kids, out, depth + 1)?;
            }
            // Only the metadata atom inside it may change.
            b"udta" => {
                let (kids, terminator) = children(&mp4.moov, atom.body(), true)?;
                for kid in kids.iter().filter(|a| &a.kind != b"meta") {
                    out.parts
                        .push((format!("{name}/child"), mp4.moov[kid.span()].to_vec()));
                }
                if terminator > 0 {
                    out.parts
                        .push((format!("{name}/end"), terminator.to_be_bytes().to_vec()));
                }
            }
            b"stco" | b"co64" => {
                let body = atom.body();
                let start = usize::try_from(body.start).unwrap_or(usize::MAX);
                // The walker lists the tables in file order.
                let Ok(found) = mp4.tables.binary_search_by_key(&(start + 8), |t| t.at) else {
                    return Err(RawError::new("a chunk offset table went missing"));
                };
                let table = &mp4.tables[found];
                let mut bytes = mp4.moov[start..start + 8].to_vec();
                for offset in table.offsets(&mp4.moov) {
                    let after = mp4.mdat.partition_point(|r| r.start <= offset);
                    let Some(data) = after.checked_sub(1).map(|i| &mp4.mdat[i]) else {
                        return Err(RawError::new("a chunk offset points before the audio"));
                    };
                    bytes.extend_from_slice(&(after as u64).to_be_bytes());
                    bytes.extend_from_slice(&(offset - data.start).to_be_bytes());
                }
                let entries = table.count * if table.wide { 8 } else { 4 };
                bytes.extend_from_slice(&mp4.moov[table.at + entries..atom.span().end]);
                out.parts.push((name, bytes));
            }
            _ => out.parts.push((name, mp4.moov[atom.span()].to_vec())),
        }
    }
    Ok(())
}

fn holds(item: &Item, value: &Value) -> bool {
    let [data] = item.data.as_slice() else {
        return false;
    };
    match value {
        Value::Text(text) => decode_text(data).as_deref() == Some(text),
        Value::Tempo(bpm) => {
            data.value.len() <= 4
                && data
                    .value
                    .iter()
                    .fold(0u64, |acc, b| (acc << 8) | u64::from(*b))
                    == u64::from(*bpm)
        }
        Value::Pair { number, total } => {
            data.value.get(2..4) == Some(&number.to_be_bytes()[..])
                && data.value.get(4..6) == Some(&total.to_be_bytes()[..])
        }
    }
}

/// What the edited copy's items are checked against.
pub(super) enum Expected<'a> {
    /// A write: the planned edits.
    Ops(&'a [Op]),
    /// A restore: the saved items.
    Originals(&'a [Pending<'a>]),
}

fn check_items(original: &Mp4Layout, temp: &Mp4Layout, ops: &[Op]) -> Check {
    let rest = |mp4: &Mp4Layout| {
        mp4.items
            .iter()
            .filter(|i| !ops.iter().any(|op| op.owned.contains(&i.key)))
            .map(|i| i.bytes.clone())
            .collect::<Vec<_>>()
    };
    if rest(original) != rest(temp) {
        return Err((
            "metadata items",
            "items the write didn't target changed".into(),
        ));
    }
    for op in ops {
        for key in &op.owned {
            let found: Vec<&Item> = temp.items.iter().filter(|i| i.key == *key).collect();
            let wanted = op.write.iter().find(|(k, _)| k == key).map(|(_, v)| v);
            let right = match (wanted, found.as_slice()) {
                (None, []) => true,
                (Some(value), [item]) => holds(item, value),
                _ => false,
            };
            if !right {
                return Err((
                    "field value",
                    format!(
                        "{}: expected {wanted:?}, found {} items",
                        describe(key),
                        found.len()
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Checks the edited copy against the original: the same atoms, only the
/// targeted items and padding different, chunk offsets still pointing at
/// the same audio, and the audio itself byte for byte the same.
pub(super) fn check(
    original_path: &Path,
    original: &Mp4Layout,
    temp_path: &Path,
    temp: &Mp4Layout,
    expected: &Expected<'_>,
) -> Check {
    let kinds = |mp4: &Mp4Layout| mp4.top.iter().map(|a| a.kind).collect::<Vec<_>>();
    if kinds(original) != kinds(temp) {
        return Err(("atoms", "the top-level atoms changed".into()));
    }
    let padding = original.padding_after_moov();
    for (index, (a, b)) in original.top.iter().zip(&temp.top).enumerate() {
        if index == original.moov_index {
            if a.header != b.header || a.to_end != b.to_end {
                return Err(("atoms", "the moov header changed".into()));
            }
            continue;
        }
        if padding.is_some_and(|p| p.start == a.start) && a.len() != b.len() {
            let read = |path: &Path, atom: &Atom| {
                let mut file = File::open(path)?;
                read_range(&mut file, atom.start..atom.end).map_err(|e| io::Error::other(e.0))
            };
            let (old, new) = (
                read(original_path, a).map_err(|e| read_failed(&e))?,
                read(temp_path, b).map_err(|e| read_failed(&e))?,
            );
            if !same_padding(&old, &new) {
                return Err(("atoms", "the padding after moov changed".into()));
            }
            continue;
        }
        let same = ranges_equal(original_path, a.start..a.end, temp_path, b.start..b.end)
            .map_err(|e| read_failed(&e))?;
        if !same {
            return Err((
                "atoms",
                format!("the {} atom changed", String::from_utf8_lossy(&a.kind)),
            ));
        }
    }

    let both_meta = original.meta.is_some() && temp.meta.is_some();
    if !both_meta {
        let new_ok = is_new_meta(original).map_err(|e| walk_failed(&e))?
            && is_new_meta(temp).map_err(|e| walk_failed(&e))?;
        if !new_ok {
            return Err((
                "atoms",
                "a metadata atom was lost or added with extras".into(),
            ));
        }
    }
    let before = skeleton(original, both_meta).map_err(|e| walk_failed(&e))?;
    let after = skeleton(temp, both_meta).map_err(|e| walk_failed(&e))?;
    if before.parts != after.parts {
        let changed = before
            .parts
            .iter()
            .zip(&after.parts)
            .find(|(a, b)| a != b)
            .map_or("an atom was added or removed", |(a, _)| a.0.as_str());
        return Err(("atoms", format!("moov changed outside the tags: {changed}")));
    }
    if before.meta_padding.len() != after.meta_padding.len()
        || !before
            .meta_padding
            .iter()
            .zip(&after.meta_padding)
            .all(|(a, b)| same_padding(a, b))
    {
        return Err(("atoms", "padding in the metadata changed".into()));
    }
    match expected {
        Expected::Ops(ops) => check_items(original, temp, ops)?,
        Expected::Originals(originals) => {
            super::original::check_items(originals, &original.items, &temp.items)?;
        }
    }

    // The content hash's own walker, which shares no code with this one,
    // must find the same audio.
    let audio = |path: &Path| payload_layout(path).map_err(|e| ("audio payload", e.to_string()));
    let (a, b) = (audio(original_path)?, audio(temp_path)?);
    if a.ranges.len() != b.ranges.len() {
        return Err(("audio payload", "the number of mdat atoms changed".into()));
    }
    for (x, y) in a.ranges.into_iter().zip(b.ranges) {
        if !ranges_equal(original_path, x, temp_path, y).map_err(|e| read_failed(&e))? {
            return Err(("audio payload", "the audio bytes changed".into()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::m4a_files::{M4a, Meta, Udta};
    use crate::tags::raw::{self, Container};

    /// A 32-bit chunk offset can't follow audio past 4 GiB, and must not
    /// wrap around to the start of the file. Offsets this large need no
    /// real file: the splice takes them from the layout.
    #[test]
    fn refuses_to_wrap_a_chunk_offset_past_4_gib() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("a.m4a");
        let spec = M4a {
            top_padding: None,
            udta: Some(Udta {
                meta: Some(Meta {
                    padding: None,
                    ..Meta::default()
                }),
                ..Udta::default()
            }),
            ..M4a::default()
        };
        std::fs::write(&path, spec.build()).expect("write");
        let mut layout = raw::inspect(&path, Container::Mp4)
            .expect("walk")
            .mp4
            .expect("atoms");
        let file_len = std::fs::metadata(&path).expect("stat").len();
        let items = edited_items(&layout.items, &[comment_op(Some(&"x".repeat(100)))])
            .expect("plan")
            .expect("changed");
        let at = layout.tables[0].at;
        let spliced = |layout: &Mp4Layout| {
            let mut src = File::open(&path).expect("open");
            let mut out = Vec::new();
            splice(&mut src, &mut out, file_len, layout, Some(items.clone())).map(|()| out)
        };

        layout.moov[at..at + 4].copy_from_slice(&(u32::MAX - 50).to_be_bytes());
        let error = spliced(&layout).expect_err("past 4 GiB").0;
        assert!(error.contains("4 GiB"), "{error}");

        // One that still fits moves with the audio.
        layout.moov[at..at + 4].copy_from_slice(&(u32::MAX - 1000).to_be_bytes());
        let out = spliced(&layout).expect("fits");
        let grown = u32::try_from(out.len() as u64 - file_len).expect("small");
        let moved = (u32::MAX - 1000 + grown).to_be_bytes();
        assert!(out.windows(4).any(|w| w == moved));
    }
}
