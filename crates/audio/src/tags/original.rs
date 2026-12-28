//! What Overtone's writes changed in a field, byte for byte, and the restore
//! that undoes exactly that.
//!
//! A field can be read from several places: frames (ID3v2), keys (Vorbis
//! comment), or item names (`ilst`), such as `LABEL` and `ORGANIZATION`. A
//! [`FieldState`] is what every one of them holds. An [`Original`] keeps, for
//! each place a write changed, what it held before the first change and after
//! the latest one. A restore puts the "before" back only where the file still
//! says what Overtone wrote, so places Overtone never touched, and values
//! another program has set since, stay as they are. Nothing is read as a
//! value on the way back, so text the scanner reads as something shorter, or
//! as nothing at all, returns unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use overtone_fs::{FileStamp, FsError, ProtectedRoots};
use overtone_model::{MetadataField, TrackTags};
use serde::{Deserialize, Serialize};

use super::fields;
use super::mp4;
use super::raw::mp4::{Item, ItemKey};
use super::raw::{
    self, Container, Id3v2Layout, Layout, RawError, RawFrame, VorbisComment, id3v2::FRAME_UNSYNC,
};
use super::read::{detect, read_as, read_with, scan_options};
use super::splice::{self, Editor};
use super::verify::Verifier;
use super::write::{prepare, scanner_view, writable_container};
use super::{WriteOutcome, WriteReport, meta};
use crate::AudioError;

/// Shown in a preview for a value that is there but can't be read as text.
pub(super) const UNREADABLE: &str = "(a value Overtone can't read)";

const CHANGED_SINCE: &str = "another program changed it since Overtone wrote it";
const TAG_REMOVED: &str = "another program removed its ID3 tag since Overtone wrote it";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Format {
    Id3,
    Vorbis,
    Mp4,
}

/// One frame, entry, or item as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    /// Its position among the tag's frames, entries, or items.
    at: usize,
    /// The frame ID and flags; empty and zero outside ID3.
    id: String,
    flags: u16,
    /// The frame body, or the whole entry or item.
    #[serde(with = "hex")]
    bytes: Vec<u8>,
}

/// Where entries that stand for one another are: the tag (0, or 1 for a
/// second ID3 chunk) and the frame ID, Vorbis key, or item name.
type Place = (usize, String);

/// Everything a file holds that one field can be read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldState {
    field: MetadataField,
    format: Format,
    /// The version of each ID3v2 tag.
    majors: Vec<u8>,
    places: BTreeMap<Place, Vec<Entry>>,
    /// The value the scanner reads.
    read: Option<String>,
}

impl FieldState {
    /// The field this is the state of.
    pub fn field(&self) -> MetadataField {
        self.field
    }

    fn at(&self, place: &Place) -> &[Entry] {
        self.places.get(place).map_or(&[], Vec::as_slice)
    }
}

/// One place Overtone's writes changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Change {
    tag: usize,
    place: String,
    /// The ID3v2 version `before`'s frames are in.
    major: u8,
    /// What it held before Overtone first changed it.
    before: Vec<Entry>,
    /// What it held after Overtone's latest change.
    after: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Written {
    format: Format,
    /// The value the scanner read after the latest write.
    read: Option<String>,
    changes: Vec<Change>,
}

/// What Overtone's writes changed in one field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Original {
    field: MetadataField,
    /// `None` until a write has been recorded.
    written: Option<Written>,
}

mod hex {
    use std::fmt::Write as _;

    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        let mut text = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            let _ = write!(text, "{byte:02x}");
        }
        serializer.serialize_str(&text)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;
        let digits = text.as_bytes();
        if digits.len() % 2 != 0 {
            return Err(D::Error::custom("odd number of hex digits"));
        }
        digits
            .chunks(2)
            .map(|pair| {
                std::str::from_utf8(pair)
                    .ok()
                    .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                    .ok_or_else(|| D::Error::custom("not hex"))
            })
            .collect()
    }
}

impl Original {
    /// Nothing written yet.
    pub fn new(field: MetadataField) -> Self {
        Self {
            field,
            written: None,
        }
    }

    /// The field this is the original of.
    pub fn field(&self) -> MetadataField {
        self.field
    }

    /// Adds a write that took the field from `before` to `after`. A place
    /// keeps what it held before its first change.
    pub fn record(&mut self, before: &FieldState, after: &FieldState) {
        let written = self.written.get_or_insert_with(|| Written {
            format: after.format,
            read: None,
            changes: Vec::new(),
        });
        written.read.clone_from(&after.read);
        // A file since replaced by another format keeps the earlier record,
        // which a restore then treats by value.
        if written.format != after.format {
            return;
        }
        let places: BTreeSet<&Place> = before.places.keys().chain(after.places.keys()).collect();
        for place in places {
            let (old, new) = (before.at(place), after.at(place));
            if same_bytes(old, new) {
                continue;
            }
            let (tag, name) = place;
            let known = written
                .changes
                .iter_mut()
                .find(|c| c.tag == *tag && c.place == *name);
            match known {
                Some(change) => change.after = new.to_vec(),
                None => written.changes.push(Change {
                    tag: *tag,
                    place: name.clone(),
                    major: before
                        .majors
                        .get(*tag)
                        .or_else(|| after.majors.get(*tag))
                        .copied()
                        .unwrap_or(4),
                    before: old.to_vec(),
                    after: new.to_vec(),
                }),
            }
        }
    }

    /// The value the scanner read right after the latest write; `None` if no
    /// write was recorded.
    pub fn written_value(&self) -> Option<Option<&str>> {
        self.written.as_ref().map(|w| w.read.as_deref())
    }

    /// The text the library stores.
    pub fn encode(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Reads [`Self::encode`]'s text back; `None` if it isn't one.
    pub fn decode(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }
}

/// Which entries hold `field`.
fn holds_field_entry(field: MetadataField, entry: &[u8]) -> bool {
    if field == MetadataField::Comment {
        return VorbisComment::is_comment_entry(entry);
    }
    fields::vorbis_keys(field).any(|key| fields::holds_key(entry, key))
}

fn id3_place(field: MetadataField, frame: &RawFrame) -> Option<String> {
    if field == MetadataField::Comment {
        return frame.comment().map(|(key, _)| {
            let language = String::from_utf8_lossy(&key.language);
            format!("COMM:{language}:{}", key.description)
        });
    }
    let key = fields::frame_key(frame);
    fields::id3_keys(field)
        .contains(&key.as_str())
        .then_some(key)
}

fn vorbis_place(field: MetadataField, entry: &[u8]) -> Option<String> {
    holds_field_entry(field, entry).then(|| {
        let key = entry.split(|b| *b == b'=').next().unwrap_or_default();
        String::from_utf8_lossy(key).to_ascii_uppercase()
    })
}

fn item_place(field: MetadataField, key: &ItemKey) -> Option<String> {
    mp4::holds_field_item(field, key).then(|| match key {
        ItemKey::Fourcc(kind) => kind.iter().map(|&b| char::from(b)).collect(),
        ItemKey::Freeform { mean, name } => format!(
            "----:{}:{}",
            String::from_utf8_lossy(mean),
            String::from_utf8_lossy(name).to_ascii_uppercase()
        ),
    })
}

fn raw_frame(entry: &Entry) -> RawFrame {
    RawFrame {
        id: entry.id.clone(),
        flags: entry.flags,
        body: entry.bytes.clone(),
    }
}

/// The same frames, entries, or items, wherever they sit. Unsynchronisation
/// depends on the tag, not on what a frame says.
fn same_bytes(a: &[Entry], b: &[Entry]) -> bool {
    let stored = |e: &Entry| (e.id.clone(), e.flags & !FRAME_UNSYNC, e.bytes.clone());
    a.len() == b.len() && a.iter().map(stored).eq(b.iter().map(stored))
}

/// What an entry says, however it is encoded: the frame's text, the entry's
/// value, or the item's data.
fn meaning(format: Format, entry: &Entry) -> Vec<u8> {
    let trimmed = |bytes: &[u8]| {
        let end = bytes.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1);
        bytes[..end].to_vec()
    };
    match format {
        Format::Id3 => {
            let frame = raw_frame(entry);
            let text = if frame.id == "COMM" {
                frame.comment().map(|(_, text)| text)
            } else {
                fields::frame_text(&frame)
            };
            text.map_or_else(|| entry.bytes.clone(), |t| trimmed(t.as_bytes()))
        }
        Format::Vorbis => {
            let value = entry.bytes.splitn(2, |b| *b == b'=').nth(1);
            trimmed(value.unwrap_or_default())
        }
        Format::Mp4 => {
            // The type and value of each `data` atom inside the item.
            let mut said = Vec::new();
            let header = if entry.bytes.get(..4) == Some(&[0, 0, 0, 1][..]) {
                16u64
            } else {
                8u64
            };
            let end = entry.bytes.len() as u64;
            if header <= end
                && let Ok((kids, _)) = super::raw::mp4::children(&entry.bytes, header..end, false)
            {
                for kid in kids {
                    if &kid.kind != b"data" {
                        continue;
                    }
                    let body_range = kid.body();
                    let body_start = usize::try_from(body_range.start).unwrap_or(usize::MAX);
                    let body_end = usize::try_from(body_range.end).unwrap_or(usize::MAX);
                    if let Some(body) = entry.bytes.get(body_start..body_end)
                        && body.len() >= 8
                    {
                        let (kind, value) = (&body[..4], &body[8..]);
                        said.extend_from_slice(kind);
                        // A big-endian integer may be stored at any width; text
                        // may or may not be terminated.
                        if kind == 21u32.to_be_bytes() {
                            let from = value.iter().position(|b| *b != 0);
                            said.extend_from_slice(&value[from.unwrap_or(value.len())..]);
                        } else {
                            said.extend(trimmed(value));
                        }
                    }
                }
            }
            if said.is_empty() {
                entry.bytes.clone()
            } else {
                said
            }
        }
    }
}

fn same_value(format: Format, a: &[Entry], b: &[Entry]) -> bool {
    a.len() == b.len()
        && a.iter()
            .map(|e| meaning(format, e))
            .eq(b.iter().map(|e| meaning(format, e)))
}

/// `current` without what `owned` picks out, with `saved` put back at its
/// old positions, in order. Positions recorded at different writes can
/// collide.
fn merge<T: Clone>(
    current: &[T],
    owned: impl Fn(&T) -> bool,
    mut saved: Vec<(usize, T)>,
) -> Vec<T> {
    let mut out: Vec<T> = current.iter().filter(|t| !owned(t)).cloned().collect();
    saved.sort_by_key(|(at, _)| *at);
    let mut next = 0;
    for (at, item) in saved {
        let at = at.max(next).min(out.len());
        out.insert(at, item);
        next = at + 1;
    }
    out
}

type Places = (Format, Vec<u8>, BTreeMap<Place, Vec<Entry>>);

/// Every place `field` can be read from in `layout`, and what each holds.
fn places(layout: &Layout, field: MetadataField) -> Result<Places, RawError> {
    let mut places: BTreeMap<Place, Vec<Entry>> = BTreeMap::new();
    let mut majors = Vec::new();
    let stored = |at: usize, bytes: &[u8]| Entry {
        at,
        id: String::new(),
        flags: 0,
        bytes: bytes.to_vec(),
    };
    let format = match layout.container {
        Container::Flac => {
            let comment = match &layout.flac {
                Some(flac) => flac.vorbis_comment()?,
                None => None,
            };
            let entries = comment.as_ref().map_or(&[][..], |vc| &vc.entries[..]);
            for (at, entry) in entries.iter().enumerate() {
                if let Some(name) = vorbis_place(field, entry) {
                    places.entry((0, name)).or_default().push(stored(at, entry));
                }
            }
            Format::Vorbis
        }
        Container::Mp4 => {
            let items = layout.mp4.iter().flat_map(|atoms| atoms.items.iter());
            for (at, item) in items.enumerate() {
                if let Some(name) = item_place(field, &item.key) {
                    places
                        .entry((0, name))
                        .or_default()
                        .push(stored(at, &item.bytes));
                }
            }
            Format::Mp4
        }
        _ => {
            let tags = [&layout.id3v2, &layout.second_id3v2];
            for (tag, layout) in tags.into_iter().flatten().enumerate() {
                majors.push(layout.major);
                for (at, frame) in layout.frames.iter().enumerate() {
                    if let Some(name) = id3_place(field, frame) {
                        places.entry((tag, name)).or_default().push(Entry {
                            at,
                            id: frame.id.clone(),
                            flags: frame.flags,
                            bytes: frame.body.clone(),
                        });
                    }
                }
            }
            Format::Id3
        }
    };
    Ok((format, majors, places))
}

/// The value the scanner read for `field`.
fn scanned(field: MetadataField, tags: &TrackTags) -> Option<String> {
    match field {
        MetadataField::Comment => tags.comment.clone(),
        _ => field.file_value(tags),
    }
}

/// Reads what `path` holds for each of `fields`, to be compared across a
/// write.
pub fn capture_fields(
    path: &Path,
    fields: &[MetadataField],
) -> Result<Vec<FieldState>, AudioError> {
    let (layout, tags) = prepare(path)?;
    fields
        .iter()
        .map(|&field| {
            let (format, majors, places) =
                places(&layout, field).map_err(|err| refused(path, err.0))?;
            Ok(FieldState {
                field,
                format,
                majors,
                places,
                read: scanned(field, &tags),
            })
        })
        .collect()
}

/// What restoring one field takes.
enum Plan<'a> {
    /// It already holds what it did.
    Nothing,
    /// Put these places back as they were.
    Replace(Vec<&'a Change>),
    /// The saved bytes don't fit the file any more.
    ByValue(String),
    /// Leave it, for this reason.
    Keep(String),
}

fn plan<'a>(layout: &Layout, original: &'a Original) -> Result<Plan<'a>, RawError> {
    let Some(written) = &original.written else {
        return Ok(Plan::Keep("Overtone didn't record what it wrote".into()));
    };
    let (format, majors, current) = places(layout, original.field)?;
    if format != written.format {
        return Ok(Plan::ByValue("the file's format changed since".into()));
    }
    // Frame bodies mean different things in another ID3v2 version.
    for change in &written.changes {
        if format == Format::Id3
            && let Some(&major) = majors.get(change.tag)
            && major != change.major
        {
            return Ok(Plan::ByValue(format!(
                "another program changed its tag from ID3v2.{} to ID3v2.{major}",
                change.major
            )));
        }
    }
    let tag_gone = |change: &Change| format == Format::Id3 && majors.get(change.tag).is_none();
    let mut replace = Vec::new();
    for change in &written.changes {
        let now = current
            .get(&(change.tag, change.place.clone()))
            .map_or(&[][..], Vec::as_slice);
        if same_bytes(now, &change.before) {
            continue;
        }
        if same_value(format, now, &change.after) {
            replace.push(change);
        } else if !same_value(format, now, &change.before) {
            let gone = written.changes.iter().any(tag_gone);
            let reason = if gone { TAG_REMOVED } else { CHANGED_SINCE };
            return Ok(Plan::Keep(reason.into()));
        }
    }
    // A removed tag comes back as ID3v2.4, which older frames don't fit.
    let unfit = |c: &&Change| tag_gone(c) && !c.before.is_empty() && (c.tag > 0 || c.major != 4);
    Ok(if replace.is_empty() {
        Plan::Nothing
    } else if replace.iter().any(unfit) {
        Plan::ByValue(TAG_REMOVED.into())
    } else {
        Plan::Replace(replace)
    })
}

/// A field's places to put back.
pub(crate) struct Pending<'a> {
    field: MetadataField,
    changes: Vec<&'a Change>,
}

/// What a restore of `originals` would replace in `layout`.
#[cfg(test)]
pub(super) fn pending<'a>(layout: &Layout, originals: &'a [Original]) -> Vec<Pending<'a>> {
    originals
        .iter()
        .filter_map(|original| match plan(layout, original) {
            Ok(Plan::Replace(changes)) => Some(Pending {
                field: original.field,
                changes,
            }),
            _ => None,
        })
        .collect()
}

/// The entries `pending` puts into tag `tag`.
fn saved<'a>(pending: &'a [Pending<'a>], tag: usize) -> Vec<&'a Entry> {
    let mut saved: Vec<&Entry> = pending
        .iter()
        .flat_map(|p| &p.changes)
        .filter(|c| c.tag == tag)
        .flat_map(|c| &c.before)
        .collect();
    saved.sort_by_key(|e| e.at);
    saved
}

/// Whether `pending` replaces what `place_of` finds in tag `tag`.
fn replaced(
    pending: &[Pending],
    tag: usize,
    place_of: impl Fn(MetadataField) -> Option<String>,
) -> bool {
    pending.iter().any(|p| {
        place_of(p.field)
            .is_some_and(|place| p.changes.iter().any(|c| c.tag == tag && c.place == place))
    })
}

struct RestoreEditor<'a>(&'a [Pending<'a>]);

impl Editor for RestoreEditor<'_> {
    fn id3_frames(&self, tag: &Id3v2Layout, which: usize) -> Result<Vec<RawFrame>, RawError> {
        Ok(merge(
            &tag.frames,
            |frame| replaced(self.0, which, |field| id3_place(field, frame)),
            saved(self.0, which)
                .into_iter()
                .map(|e| (e.at, raw_frame(e)))
                .collect(),
        ))
    }

    fn vorbis_entries(
        &self,
        existing: Option<&VorbisComment>,
    ) -> Result<Option<Vec<Vec<u8>>>, RawError> {
        let current = existing.map_or(&[][..], |vc| &vc.entries[..]);
        let entries = merge(
            current,
            |entry: &Vec<u8>| replaced(self.0, 0, |field| vorbis_place(field, entry)),
            saved(self.0, 0)
                .into_iter()
                .map(|e| (e.at, e.bytes.clone()))
                .collect(),
        );
        Ok((entries != current).then_some(entries))
    }

    fn mp4_items(&self, items: &[Item]) -> Result<Option<Vec<Vec<u8>>>, RawError> {
        let current: Vec<(Option<&ItemKey>, Vec<u8>)> = items
            .iter()
            .map(|item| (Some(&item.key), item.bytes.clone()))
            .collect();
        let merged: Vec<Vec<u8>> = merge(
            &current,
            |(key, _)| key.is_some_and(|key| replaced(self.0, 0, |field| item_place(field, key))),
            saved(self.0, 0)
                .into_iter()
                .map(|e| (e.at, (None, e.bytes.clone())))
                .collect(),
        )
        .into_iter()
        .map(|(_, bytes)| bytes)
        .collect();
        let same = merged.iter().eq(items.iter().map(|item| &item.bytes));
        Ok((!same).then_some(merged))
    }
}

/// The restored ID3 tag: every other frame survives, and the replaced places
/// hold the saved frames.
pub(crate) fn check_id3(
    pending: &[Pending],
    which: usize,
    before: Option<&Id3v2Layout>,
    after: Option<&Id3v2Layout>,
    report: &mut WriteReport,
) -> Result<(), (&'static str, String)> {
    let split = |tag: Option<&Id3v2Layout>| -> (Vec<RawFrame>, Vec<RawFrame>) {
        tag.map_or_else(Vec::new, |t| t.frames.clone())
            .into_iter()
            .partition(|frame| replaced(pending, which, |field| id3_place(field, frame)))
    };
    let (_, rest_before) = split(before);
    let (restored, rest_after) = split(after);
    let said =
        |id: &str, flags: u16, body: &[u8]| (id.to_string(), flags & !FRAME_UNSYNC, body.to_vec());
    let wanted: Vec<_> = saved(pending, which)
        .iter()
        .map(|e| said(&e.id, e.flags, &e.bytes))
        .collect();
    let restored: Vec<_> = restored
        .iter()
        .map(|f| said(&f.id, f.flags, &f.body))
        .collect();
    if restored != wanted {
        return Err((
            "field value",
            "the restored frames differ from the saved ones".into(),
        ));
    }
    if let (Some(before), Some(after)) = (before, after)
        && before.major != after.major
    {
        return Err(("id3 version", "the ID3v2 version changed".into()));
    }
    super::verify::compare_frames(
        &rest_before.iter().collect::<Vec<_>>(),
        &rest_after.iter().collect::<Vec<_>>(),
        report,
    )
}

/// The restored Vorbis comment, the same way.
pub(crate) fn check_vorbis(
    pending: &[Pending],
    before: Option<&VorbisComment>,
    after: Option<&VorbisComment>,
) -> Result<(), (&'static str, String)> {
    let lost = || ("vorbis comment", "the VORBIS_COMMENT block was lost".into());
    let entries = |vc: Option<&VorbisComment>| vc.map_or_else(Vec::new, |v| v.entries.clone());
    if before.is_some() && after.is_none() {
        return Err(lost());
    }
    if let (Some(before), Some(after)) = (before, after)
        && before.vendor != after.vendor
    {
        return Err(("vorbis comment", "the vendor string changed".into()));
    }
    let owned = |entry: &Vec<u8>| replaced(pending, 0, |field| vorbis_place(field, entry));
    let (_, rest_before): (Vec<_>, Vec<_>) = entries(before).into_iter().partition(owned);
    let (restored, rest_after): (Vec<_>, Vec<_>) = entries(after).into_iter().partition(owned);
    if rest_before != rest_after {
        return Err((
            "vorbis comment",
            "fields the restore didn't target changed".into(),
        ));
    }
    if !restored
        .iter()
        .eq(saved(pending, 0).iter().map(|e| &e.bytes))
    {
        return Err((
            "field value",
            "the restored entries differ from the saved ones".into(),
        ));
    }
    Ok(())
}

/// The restored `ilst`: the items the restore doesn't replace, and exactly
/// the saved ones where it does.
pub(crate) fn check_items(
    pending: &[Pending],
    before: &[Item],
    after: &[Item],
) -> Result<(), (&'static str, String)> {
    let split = |items: &[Item]| -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let (owned, rest): (Vec<&Item>, Vec<&Item>) = items
            .iter()
            .partition(|item| replaced(pending, 0, |field| item_place(field, &item.key)));
        let bytes = |v: Vec<&Item>| v.into_iter().map(|i| i.bytes.clone()).collect();
        (bytes(owned), bytes(rest))
    };
    let (_, rest_before) = split(before);
    let (restored, rest_after) = split(after);
    if rest_before != rest_after {
        return Err((
            "metadata items",
            "items the restore didn't target changed".into(),
        ));
    }
    if !restored
        .iter()
        .eq(saved(pending, 0).iter().map(|e| &e.bytes))
    {
        return Err((
            "field value",
            "the restored items differ from the saved ones".into(),
        ));
    }
    Ok(())
}

fn refused(path: &Path, reason: impl Into<String>) -> AudioError {
    AudioError::WriteRefused {
        path: path.to_path_buf(),
        reason: reason.into(),
    }
}

/// Copies `field` from `from`, so the rest of two reads can be compared.
fn adopt(field: MetadataField, into: &mut TrackTags, from: &TrackTags) {
    use MetadataField as F;
    match field {
        F::Title => into.title.clone_from(&from.title),
        F::Artist => into.artist.clone_from(&from.artist),
        F::Album => into.album.clone_from(&from.album),
        F::AlbumArtist => into.album_artist.clone_from(&from.album_artist),
        F::Remixer => into.remixer.clone_from(&from.remixer),
        F::Label => into.label.clone_from(&from.label),
        F::Genre => into.genre.clone_from(&from.genre),
        F::Year => into.year = from.year,
        F::Bpm => into.bpm = from.bpm,
        F::Key => into.key.clone_from(&from.key),
        F::Comment => into.comment.clone_from(&from.comment),
        F::Grouping => into.grouping.clone_from(&from.grouping),
        F::CatalogNumber => into.catalog_number.clone_from(&from.catalog_number),
        F::Isrc => into.isrc.clone_from(&from.isrc),
        F::ReleaseDate => into.release_date.clone_from(&from.release_date),
        F::TrackNumber => into.track_number.clone_from(&from.track_number),
        F::DiscNumber => into.disc_number.clone_from(&from.disc_number),
        F::StoreGenre => {}
    }
}

/// What [`restore_originals`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    pub outcome: WriteOutcome,
    /// Fields left as they are, and why: another program has changed them.
    pub kept: Vec<(MetadataField, String)>,
    /// Fields whose saved bytes don't fit the file as it is now, and why.
    /// Nothing was done for them.
    pub by_value: Vec<(MetadataField, String)>,
}

/// Undoes recorded writes, byte for byte, with the same copy, checks, and
/// atomic replace as a write. Only places that still say what was written are
/// put back. The values aren't validated: they were in the file.
pub fn restore_originals(
    roots: &ProtectedRoots,
    path: &Path,
    originals: &[Original],
) -> Result<Restored, AudioError> {
    roots.check(path)?;
    let read = FileStamp::of(path)?;
    let (layout, tags) = prepare(path)?;
    let mut kept = Vec::new();
    let mut by_value = Vec::new();
    let mut pending = Vec::new();
    for original in originals {
        match plan(&layout, original).map_err(|err| refused(path, err.0))? {
            Plan::Nothing => {}
            Plan::Replace(changes) => pending.push(Pending {
                field: original.field,
                changes,
            }),
            Plan::ByValue(reason) => by_value.push((original.field, reason)),
            Plan::Keep(reason) => kept.push((original.field, reason)),
        }
    }
    if pending.is_empty() {
        return Ok(Restored {
            outcome: WriteOutcome::Unchanged,
            kept,
            by_value,
        });
    }
    let properties = read_with(path, scan_options().read_tags(false))?.properties;
    let file_type = detect(path)?;

    let mut failure: Option<AudioError> = None;
    let mut report = None;
    let result = overtone_fs::edit_via_copy(roots, path, &read, |temp| {
        let verified = (|| {
            splice::write_edited(path, &layout, temp, &RestoreEditor(&pending))
                .map_err(|err| refused(path, format!("couldn't write the copy: {}", err.0)))?;
            meta::carry_over(path, temp)?;
            let failed = |check: &'static str, detail: String| AudioError::VerificationFailed {
                path: path.to_path_buf(),
                check,
                detail,
            };
            let temp_layout = raw::inspect(temp, layout.container).map_err(|err| {
                failed(
                    "structure",
                    format!("the edited copy doesn't walk cleanly: {}", err.0),
                )
            })?;
            let report = Verifier {
                original_path: path,
                original: &layout,
                temp_path: temp,
                temp: &temp_layout,
                expected: None,
                fields: None,
                restore: Some(&pending),
            }
            .run()?;
            let reread = scanner_view(temp, &temp_layout)
                .map_err(|err| failed("re-read", err.to_string()))?;
            let mut expected = tags.clone();
            for restored in &pending {
                adopt(restored.field, &mut expected, &reread);
            }
            if reread != expected {
                return Err(failed(
                    "re-read",
                    format!("other tags changed: expected {expected:?}, read back {reread:?}"),
                ));
            }
            let reread_properties = read_as(temp, file_type, scan_options().read_tags(false))
                .map_err(|err| failed("re-read", err.to_string()))?
                .properties;
            if reread_properties != properties {
                return Err(failed(
                    "re-read",
                    format!(
                        "stream properties changed: {properties:?} became {reread_properties:?}"
                    ),
                ));
            }
            Ok(report)
        })();
        match verified {
            Ok(r) => {
                report = Some(r);
                Ok(())
            }
            Err(err) => {
                let message = err.to_string();
                failure = Some(err);
                Err(FsError::io(temp, std::io::Error::other(message)))
            }
        }
    });
    match (result, failure) {
        (Ok(()), _) => Ok(Restored {
            outcome: WriteOutcome::Written(report.unwrap_or_default()),
            kept,
            by_value,
        }),
        (Err(_), Some(err)) => Err(err),
        (Err(err), None) => Err(err.into()),
    }
}

/// `scanned`, or, when the scanner reads nothing but the file does hold a
/// value for `field`, that value as text. A preview shows it, so nothing is
/// overwritten unseen.
pub fn shown_value(path: &Path, field: MetadataField, scanned: Option<String>) -> Option<String> {
    scanned.or_else(|| unread(path, field))
}

fn unread(path: &Path, field: MetadataField) -> Option<String> {
    let layout = raw::inspect(path, writable_container(path).ok()?).ok()?;
    let texts: Vec<String> = match layout.container {
        Container::Mp4 => layout
            .mp4
            .as_ref()?
            .items
            .iter()
            .filter(|item| mp4::holds_field_item(field, &item.key))
            .filter_map(mp4::shown_text)
            .collect(),
        Container::Flac => layout
            .flac
            .as_ref()?
            .vorbis_comment()
            .ok()??
            .entries
            .iter()
            .filter(|entry| holds_field_entry(field, entry))
            .map(|entry| fields::vorbis_value(entry))
            .collect(),
        _ => {
            let tag = layout.id3v2.as_ref()?;
            let frames: Vec<&RawFrame> = if field == MetadataField::Comment {
                // Only the frame that reads as the Comment.
                tag.target_comment()
                    .and_then(|(at, ..)| tag.frames.get(at))
                    .into_iter()
                    .collect()
            } else {
                tag.frames
                    .iter()
                    .filter(|frame| id3_place(field, frame).is_some())
                    .collect()
            };
            frames.into_iter().filter_map(frame_shown).collect()
        }
    };
    let shown = texts
        .iter()
        .map(|text| text.trim_matches(|c: char| c == '\0' || c.is_whitespace()))
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("; ");
    (!shown.is_empty()).then(|| shown.replace('\0', "; "))
}

fn frame_shown(frame: &RawFrame) -> Option<String> {
    let text = if frame.id == "COMM" {
        frame.comment().map(|(_, text)| text)
    } else {
        fields::frame_text(frame)
    };
    match text {
        Some(text) => Some(text),
        // An encoding byte alone says nothing.
        None => (frame.body.len() > 1).then(|| UNREADABLE.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempo(value: &[u8]) -> [Entry; 1] {
        let atom = |kind: &[u8], body: &[u8]| {
            let size = u32::try_from(body.len() + 8).expect("small");
            [&size.to_be_bytes(), kind, body].concat()
        };
        let data = atom(
            b"data",
            &[&21u32.to_be_bytes(), &[0; 4][..], value].concat(),
        );
        [Entry {
            at: 0,
            id: String::new(),
            flags: 0,
            bytes: atom(b"tmpo", &data),
        }]
    }

    #[test]
    fn integers_compare_by_number_whatever_their_width() {
        let same = |a: &[u8], b: &[u8]| same_value(Format::Mp4, &tempo(a), &tempo(b));
        assert!(same(&[0, 174], &[174]));
        assert!(!same(&[1, 0], &[1]), "256 isn't 1");
        assert!(!same(&[0, 174], &[0, 175]));
    }

    #[test]
    fn mp4_meaning_compares_64bit_largesize_item_and_data_children() {
        let atom32 = |kind: &[u8; 4], body: &[u8]| {
            let size = u32::try_from(body.len() + 8).expect("small");
            [&size.to_be_bytes()[..], &kind[..], body].concat()
        };
        let atom64 = |kind: &[u8; 4], body: &[u8]| {
            let size = (body.len() + 16) as u64;
            [
                &1u32.to_be_bytes()[..],
                &kind[..],
                &size.to_be_bytes(),
                body,
            ]
            .concat()
        };
        let payload = [&1u32.to_be_bytes()[..], &[0; 4], b"hello"].concat();
        let plain = [Entry {
            at: 0,
            id: String::new(),
            flags: 0,
            bytes: atom32(b"\xa9cmt", &atom32(b"data", &payload)),
        }];
        let wide = [Entry {
            at: 0,
            id: String::new(),
            flags: 0,
            bytes: atom64(b"\xa9cmt", &atom64(b"data", &payload)),
        }];
        let other_payload = [&1u32.to_be_bytes()[..], &[0; 4], b"world"].concat();
        let wide_other = [Entry {
            at: 0,
            id: String::new(),
            flags: 0,
            bytes: atom64(b"\xa9cmt", &atom64(b"data", &other_payload)),
        }];
        assert!(same_value(Format::Mp4, &plain, &wide));
        assert!(!same_value(Format::Mp4, &plain, &wide_other));
    }
}
