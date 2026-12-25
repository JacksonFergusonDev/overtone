//! What a file held for one field before Overtone first wrote it, byte for
//! byte, and the restore that puts it back.
//!
//! An [`Original`] is the field's frames (ID3v2), entries (Vorbis comment),
//! or items (`ilst`) as stored, with their positions. It can hold several of
//! them, or none. Restoring doesn't read them as values, so it brings back
//! text the scanner reads as something shorter, or as nothing at all.

use std::path::Path;

use overtone_fs::{FileStamp, FsError, ProtectedRoots};
use overtone_model::{MetadataField, TrackTags};
use serde::{Deserialize, Serialize};

use super::fields;
use super::mp4;
use super::raw::mp4::{Item, ItemKey};
use super::raw::{
    self, CommentKey, Container, Id3v2Layout, Layout, RawError, RawFrame, VorbisComment,
    id3v2::FRAME_UNSYNC,
};
use super::read::{detect, read_as, read_with, scan_options};
use super::splice::{self, Editor};
use super::verify::Verifier;
use super::write::{preflight, prepare, scanner_view, writable_container};
use super::{WriteOutcome, WriteReport, meta};
use crate::AudioError;

/// Shown in a preview for a value that is there but can't be read as text.
pub(super) const UNREADABLE: &str = "(a value Overtone can't read)";

/// One field as a file stored it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Original {
    field: MetadataField,
    stored: Stored,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "format", rename_all = "lowercase")]
enum Stored {
    /// One entry per ID3v2 tag the file had: none, one, or two (WAV, AIFF).
    Id3 { tags: Vec<Frames> },
    /// Vorbis comment entries with their positions.
    Vorbis { entries: Vec<Placed> },
    /// `ilst` items with their positions.
    Mp4 { items: Vec<Placed> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Frames {
    major: u8,
    frames: Vec<Frame>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Frame {
    at: usize,
    id: String,
    flags: u16,
    #[serde(with = "hex")]
    body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Placed {
    at: usize,
    #[serde(with = "hex")]
    bytes: Vec<u8>,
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
    /// The field this is the original of.
    pub fn field(&self) -> MetadataField {
        self.field
    }

    /// The text the library stores.
    pub fn encode(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Reads [`Self::encode`]'s text back; `None` if it isn't one.
    pub fn decode(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    /// The saved frames of the file's first (`which == 0`) or second tag.
    fn frames(&self, which: usize) -> Option<&Frames> {
        match &self.stored {
            Stored::Id3 { tags } => tags.get(which),
            _ => None,
        }
    }
}

/// Which frames, entries, or items hold `field`.
fn holds_field_entry(field: MetadataField, entry: &[u8]) -> bool {
    if field == MetadataField::Comment {
        return VorbisComment::is_comment_entry(entry);
    }
    fields::vorbis_keys(field).any(|key| fields::holds_key(entry, key))
}

/// The identities of the Comment frames a restore replaces in `tag`: the
/// saved one, and the one that reads as the Comment now.
fn comment_keys(tag: Option<&Id3v2Layout>, saved: Option<&Frames>) -> Vec<CommentKey> {
    let mut keys: Vec<CommentKey> = saved
        .iter()
        .flat_map(|saved| &saved.frames)
        .filter_map(|frame| raw_frame(frame).comment().map(|(key, _)| key))
        .collect();
    match tag.and_then(Id3v2Layout::target_comment) {
        Some((_, key, _)) => keys.push(key),
        None if keys.is_empty() => keys.push(CommentKey::default_target()),
        None => {}
    }
    keys
}

/// Whether a frame of `tag` is one `original` replaces.
fn owns_frame<'a>(
    original: &'a Original,
    which: usize,
    tag: Option<&Id3v2Layout>,
) -> impl Fn(&RawFrame) -> bool + 'a {
    let comments = (original.field == MetadataField::Comment)
        .then(|| comment_keys(tag, original.frames(which)));
    let ids = fields::id3_keys(original.field);
    move |frame| match &comments {
        Some(keys) => frame.comment().is_some_and(|(key, _)| keys.contains(&key)),
        None => ids.contains(&fields::frame_key(frame).as_str()),
    }
}

fn raw_frame(frame: &Frame) -> RawFrame {
    RawFrame {
        id: frame.id.clone(),
        flags: frame.flags,
        body: frame.body.clone(),
    }
}

/// Whether an item with `key` is one `originals` replace.
fn owns_item(originals: &[Original], key: &ItemKey) -> bool {
    originals
        .iter()
        .any(|o| mp4::holds_field_item(o.field, key))
}

/// `current` without what `owned` picks out, with `saved` put back at its
/// old positions.
fn merge<T: Clone>(
    current: &[T],
    owned: impl Fn(&T) -> bool,
    mut saved: Vec<(usize, T)>,
) -> Vec<T> {
    let mut out: Vec<T> = current.iter().filter(|t| !owned(t)).cloned().collect();
    saved.sort_by_key(|(at, _)| *at);
    for (at, item) in saved {
        out.insert(at.min(out.len()), item);
    }
    out
}

fn saved_frames(originals: &[Original], which: usize) -> Vec<(usize, RawFrame)> {
    let mut saved: Vec<(usize, RawFrame)> = originals
        .iter()
        .filter_map(|o| o.frames(which))
        .flat_map(|f| &f.frames)
        .map(|frame| (frame.at, raw_frame(frame)))
        .collect();
    saved.sort_by_key(|(at, _)| *at);
    saved
}

fn saved_placed(originals: &[Original]) -> Vec<(usize, Vec<u8>)> {
    let mut saved: Vec<(usize, Vec<u8>)> = originals
        .iter()
        .filter_map(|o| match &o.stored {
            Stored::Vorbis { entries } => Some(entries),
            Stored::Mp4 { items } => Some(items),
            Stored::Id3 { .. } => None,
        })
        .flatten()
        .map(|placed| (placed.at, placed.bytes.clone()))
        .collect();
    saved.sort_by_key(|(at, _)| *at);
    saved
}

/// The field as `layout` holds it. `like` is the saved original a current
/// Comment is compared with.
fn stored(
    layout: &Layout,
    field: MetadataField,
    like: Option<&Original>,
) -> Result<Stored, RawError> {
    let place = |(at, bytes): (usize, &Vec<u8>)| Placed {
        at,
        bytes: bytes.clone(),
    };
    Ok(match layout.container {
        Container::Flac => {
            let comment = match &layout.flac {
                Some(flac) => flac.vorbis_comment()?,
                None => None,
            };
            let entries = comment.as_ref().map_or(&[][..], |vc| &vc.entries[..]);
            Stored::Vorbis {
                entries: entries
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| holds_field_entry(field, entry))
                    .map(place)
                    .collect(),
            }
        }
        Container::Mp4 => Stored::Mp4 {
            items: layout
                .mp4
                .iter()
                .flat_map(|atoms| atoms.items.iter().enumerate())
                .filter(|(_, item)| mp4::holds_field_item(field, &item.key))
                .map(|(at, item)| place((at, &item.bytes)))
                .collect(),
        },
        _ => {
            let empty = Original {
                field,
                stored: Stored::Id3 { tags: Vec::new() },
            };
            let like = like.unwrap_or(&empty);
            let tags = [&layout.id3v2, &layout.second_id3v2];
            Stored::Id3 {
                tags: tags
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .map(|(which, tag)| {
                        // Capturing a Comment takes only the one that reads
                        // as the Comment, which is all a write changes.
                        let owned = owns_frame(like, which, Some(tag));
                        Frames {
                            major: tag.major,
                            frames: tag
                                .frames
                                .iter()
                                .enumerate()
                                .filter(|(_, frame)| owned(frame))
                                .map(|(at, frame)| Frame {
                                    at,
                                    id: frame.id.clone(),
                                    flags: frame.flags,
                                    body: frame.body.clone(),
                                })
                                .collect(),
                        }
                    })
                    .collect(),
            }
        }
    })
}

/// Reads what `path` holds for `field`, to be recorded before a write.
pub fn capture_original(path: &Path, field: MetadataField) -> Result<Original, AudioError> {
    let layout = preflight(path, writable_container(path)?)?;
    let stored = stored(&layout, field, None).map_err(|err| refused(path, err.0))?;
    Ok(Original { field, stored })
}

/// The same frames, entries, or items, wherever they sit.
fn same_content(a: &Stored, b: &Stored) -> bool {
    let frames = |tags: &[Frames]| {
        let mut out: Vec<Vec<RawFrame>> = tags
            .iter()
            .map(|t| t.frames.iter().map(raw_frame).collect())
            .collect();
        while out.last().is_some_and(Vec::is_empty) {
            out.pop();
        }
        out
    };
    let bytes = |placed: &[Placed]| placed.iter().map(|p| p.bytes.clone()).collect::<Vec<_>>();
    match (a, b) {
        (Stored::Id3 { tags: a }, Stored::Id3 { tags: b }) => frames(a) == frames(b),
        (Stored::Vorbis { entries: a }, Stored::Vorbis { entries: b })
        | (Stored::Mp4 { items: a }, Stored::Mp4 { items: b }) => bytes(a) == bytes(b),
        _ => false,
    }
}

/// Why `original` can't go back into a file laid out like `layout`.
fn applies(layout: &Layout, original: &Original) -> Result<(), String> {
    let changed = || "the file's format changed since".to_string();
    match (&original.stored, layout.container) {
        (Stored::Vorbis { .. }, Container::Flac) | (Stored::Mp4 { .. }, Container::Mp4) => Ok(()),
        (Stored::Id3 { tags }, Container::Mp3 | Container::Wav | Container::Aiff) => {
            for (which, saved) in tags.iter().enumerate() {
                if saved.frames.is_empty() {
                    continue;
                }
                let tag = match which {
                    0 => layout.id3v2.as_ref(),
                    _ => layout.second_id3v2.as_ref(),
                };
                if which > 0 && tag.is_none() {
                    return Err("the file's second ID3 tag is gone".to_string());
                }
                // A file without a tag gets an ID3v2.4 one.
                let major = tag.map_or(4, |t| t.major);
                if major != saved.major {
                    return Err(format!(
                        "another program changed its tag from ID3v2.{} to ID3v2.{major}",
                        saved.major
                    ));
                }
            }
            Ok(())
        }
        _ => Err(changed()),
    }
}

struct RestoreEditor<'a>(&'a [Original]);

impl Editor for RestoreEditor<'_> {
    fn id3_frames(&self, tag: &Id3v2Layout, which: usize) -> Result<Vec<RawFrame>, RawError> {
        let owned: Vec<_> = self
            .0
            .iter()
            .map(|o| owns_frame(o, which, Some(tag)))
            .collect();
        Ok(merge(
            &tag.frames,
            |frame| owned.iter().any(|owns| owns(frame)),
            saved_frames(self.0, which),
        ))
    }

    fn vorbis_entries(
        &self,
        existing: Option<&VorbisComment>,
    ) -> Result<Option<Vec<Vec<u8>>>, RawError> {
        let current = existing.map_or(&[][..], |vc| &vc.entries[..]);
        let entries = merge(
            current,
            |entry: &Vec<u8>| self.0.iter().any(|o| holds_field_entry(o.field, entry)),
            saved_placed(self.0),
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
            |(key, _)| key.is_some_and(|key| owns_item(self.0, key)),
            saved_placed(self.0)
                .into_iter()
                .map(|(at, bytes)| (at, (None, bytes)))
                .collect(),
        )
        .into_iter()
        .map(|(_, bytes)| bytes)
        .collect();
        let same = merged.iter().eq(items.iter().map(|item| &item.bytes));
        Ok((!same).then_some(merged))
    }
}

/// The restored ID3 tag: every other frame survives, and the field's frames
/// are the saved ones.
pub(crate) fn check_id3(
    originals: &[Original],
    which: usize,
    before: Option<&Id3v2Layout>,
    after: Option<&Id3v2Layout>,
    report: &mut WriteReport,
) -> Result<(), (&'static str, String)> {
    let owned: Vec<_> = originals
        .iter()
        .map(|o| owns_frame(o, which, before))
        .collect();
    let split = |tag: Option<&Id3v2Layout>| -> (Vec<RawFrame>, Vec<RawFrame>) {
        tag.map_or_else(Vec::new, |t| t.frames.clone())
            .into_iter()
            .partition(|frame| owned.iter().any(|owns| owns(frame)))
    };
    let (_, rest_before) = split(before);
    let (restored, rest_after) = split(after);
    // Unsynchronisation depends on the tag, not on what the frame says.
    let said = |frame: &RawFrame| {
        (
            frame.id.clone(),
            frame.flags & !FRAME_UNSYNC,
            frame.body.clone(),
        )
    };
    let wanted: Vec<_> = saved_frames(originals, which)
        .iter()
        .map(|(_, f)| said(f))
        .collect();
    if restored.iter().map(said).collect::<Vec<_>>() != wanted {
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
    originals: &[Original],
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
    let owned = |entry: &Vec<u8>| originals.iter().any(|o| holds_field_entry(o.field, entry));
    let (_, rest_before): (Vec<_>, Vec<_>) = entries(before).into_iter().partition(owned);
    let (restored, rest_after): (Vec<_>, Vec<_>) = entries(after).into_iter().partition(owned);
    if rest_before != rest_after {
        return Err((
            "vorbis comment",
            "fields the restore didn't target changed".into(),
        ));
    }
    let wanted: Vec<_> = saved_placed(originals)
        .into_iter()
        .map(|(_, b)| b)
        .collect();
    if restored != wanted {
        return Err((
            "field value",
            "the restored entries differ from the saved ones".into(),
        ));
    }
    Ok(())
}

/// The restored `ilst`: the items the restore doesn't target, and exactly
/// the saved ones for those it does.
pub(crate) fn check_items(
    originals: &[Original],
    before: &[Item],
    after: &[Item],
) -> Result<(), (&'static str, String)> {
    let split = |items: &[Item]| -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let (owned, rest): (Vec<&Item>, Vec<&Item>) = items
            .iter()
            .partition(|item| owns_item(originals, &item.key));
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
    let wanted: Vec<_> = saved_placed(originals)
        .into_iter()
        .map(|(_, b)| b)
        .collect();
    if restored != wanted {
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
    /// Fields whose saved bytes can't go back into the file as it is now,
    /// and why. Nothing was done for them.
    pub skipped: Vec<(MetadataField, String)>,
}

/// Puts saved originals back, byte for byte, with the same copy, checks, and
/// atomic replace as a write. A field the file already holds that way isn't
/// rewritten. The values aren't validated: they were in the file.
pub fn restore_originals(
    roots: &ProtectedRoots,
    path: &Path,
    originals: &[Original],
) -> Result<Restored, AudioError> {
    roots.check(path)?;
    let read = FileStamp::of(path)?;
    let (layout, tags) = prepare(path)?;
    let mut skipped = Vec::new();
    let mut changed = Vec::new();
    for original in originals {
        match applies(&layout, original) {
            Ok(()) => {
                let now = stored(&layout, original.field, Some(original))
                    .map_err(|err| refused(path, err.0))?;
                if !same_content(&now, &original.stored) {
                    changed.push(original.clone());
                }
            }
            Err(reason) => skipped.push((original.field, reason)),
        }
    }
    if changed.is_empty() {
        return Ok(Restored {
            outcome: WriteOutcome::Unchanged,
            skipped,
        });
    }
    let properties = read_with(path, scan_options().read_tags(false))?.properties;
    let file_type = detect(path)?;

    let mut failure: Option<AudioError> = None;
    let mut report = None;
    let result = overtone_fs::edit_via_copy(roots, path, &read, |temp| {
        let verified = (|| {
            splice::write_edited(path, &layout, temp, &RestoreEditor(&changed))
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
                restore: Some(&changed),
            }
            .run()?;
            let reread = scanner_view(temp, &temp_layout)
                .map_err(|err| failed("re-read", err.to_string()))?;
            let mut expected = tags.clone();
            for original in &changed {
                adopt(original.field, &mut expected, &reread);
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
            skipped,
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
            let original = Original {
                field,
                stored: stored(&layout, field, None).ok()?,
            };
            saved_frames(std::slice::from_ref(&original), 0)
                .iter()
                .filter_map(|(_, frame)| frame_shown(frame))
                .collect()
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
