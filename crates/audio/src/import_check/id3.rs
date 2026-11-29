//! ID3v2 tags: header flags, frames that don't add up, the iTunes v2.4
//! frame-size bug, compressed or encrypted frames, large artwork, and
//! Serato's GEOB frames.
//!
//! This walker is lenient where the tag writer's (`tags::raw::id3v2`) is
//! strict: it reports instead of refusing, and keeps going where it can.

use overtone_model::ImportIssue;

use super::{Findings, LARGE_ARTWORK_BYTES, megabytes, serato};
use crate::hash::tag_blocks::id3v2_len;
use crate::tags::raw::RawFrame;

/// Inspects every ID3v2 tag in `bytes`, which holds the tags at the start
/// of a file back to back.
pub(super) fn inspect_leading(bytes: &[u8], out: &mut Findings) {
    let mut pos = 0;
    while let Some(len) = id3v2_len(&bytes[pos..]) {
        let end = usize::try_from(len).map_or(bytes.len(), |len| (pos + len).min(bytes.len()));
        inspect_tag(&bytes[pos..end], out);
        pos = end;
        if pos >= bytes.len() {
            break;
        }
    }
}

/// Inspects one complete ID3v2 tag, header included.
pub(super) fn inspect_tag(tag: &[u8], out: &mut Findings) {
    if tag.len() < 10 || &tag[..3] != b"ID3" {
        out.add(
            ImportIssue::DamagedTag,
            "an ID3 chunk without a valid ID3v2 header",
        );
        return;
    }
    let major = tag[3];
    let flags = tag[5];
    if tag[6..10].iter().any(|b| b & 0x80 != 0) {
        out.add(
            ImportIssue::DamagedTag,
            "the ID3v2 tag's size isn't synchsafe (written by a buggy tagger)",
        );
        return;
    }
    if !(2..=4).contains(&major) {
        out.add(
            ImportIssue::DamagedTag,
            format!("an unknown ID3v2.{major} tag"),
        );
        return;
    }
    if flags & 0x80 != 0 {
        // Frame bytes are escaped, so they can't be walked without
        // undoing it first; the flag alone is worth reporting.
        out.add(
            ImportIssue::UnusualTag,
            "the ID3v2 tag is unsynchronised, which many tag readers mishandle",
        );
        return;
    }
    let mut start = 10;
    if flags & 0x40 != 0 {
        out.add(
            ImportIssue::UnusualTag,
            "the ID3v2 tag has an extended header",
        );
        let Some(size) = tag.get(10..14) else {
            out.add(
                ImportIssue::DamagedTag,
                "the ID3v2 extended header is cut off",
            );
            return;
        };
        let size = u32::from_be_bytes([size[0], size[1], size[2], size[3]]) as usize;
        // v2.3 counts the size field itself out; v2.4 counts it in.
        start += if major == 4 { size } else { size + 4 };
    }
    let body = &tag[..tag.len().min(10 + synchsafe(&tag[6..10]))];
    if body.len() < start {
        out.add(
            ImportIssue::DamagedTag,
            "the ID3v2 tag ends inside its header",
        );
        return;
    }
    if major == 2 {
        walk_v22(body, start, out);
        return;
    }
    match walk(body, start, major == 4) {
        Ok(frames) => {
            for f in &frames {
                inspect_frame(major, f, out);
            }
        }
        Err(at) if major == 4 => match walk(body, start, false) {
            Ok(frames) => {
                out.add(
                    ImportIssue::UnusualTag,
                    "the ID3v2.4 tag stores frame sizes as plain integers instead of synchsafe ones (an old iTunes bug), so readers that follow the standard misread it",
                );
                for f in &frames {
                    inspect_frame(major, f, out);
                }
            }
            Err(_) => damaged(at, out),
        },
        Err(at) => damaged(at, out),
    }
}

fn damaged(at: usize, out: &mut Findings) {
    out.add(
        ImportIssue::DamagedTag,
        format!("the ID3v2 tag's frames stop making sense at byte {at}"),
    );
}

fn synchsafe(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .fold(0, |acc, b| (acc << 7) | usize::from(b & 0x7F))
}

/// Lists v2.3 or v2.4 frames, or fails with the offset where they stop
/// adding up.
fn walk(tag: &[u8], start: usize, synchsafe_sizes: bool) -> Result<Vec<RawFrame>, usize> {
    let mut frames = Vec::new();
    let mut pos = start;
    while pos + 10 <= tag.len() {
        if tag[pos] == 0 {
            // Padding. Some taggers leave stale bytes in it; readers stop
            // at the first zero, so that is harmless.
            break;
        }
        let id = &tag[pos..pos + 4];
        if !id
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return Err(pos);
        }
        let size_bytes = &tag[pos + 4..pos + 8];
        if synchsafe_sizes && size_bytes.iter().any(|b| b & 0x80 != 0) {
            return Err(pos);
        }
        let size = if synchsafe_sizes {
            synchsafe(size_bytes)
        } else {
            u32::from_be_bytes([size_bytes[0], size_bytes[1], size_bytes[2], size_bytes[3]])
                as usize
        };
        let body = pos + 10;
        let Some(end) = body.checked_add(size).filter(|end| *end <= tag.len()) else {
            return Err(pos);
        };
        frames.push(RawFrame {
            id: String::from_utf8_lossy(id).into_owned(),
            flags: u16::from_be_bytes([tag[pos + 8], tag[pos + 9]]),
            body: tag[body..end].to_vec(),
        });
        pos = end;
    }
    Ok(frames)
}

/// ID3v2.2: three-letter IDs and three-byte sizes. Only artwork matters.
fn walk_v22(tag: &[u8], start: usize, out: &mut Findings) {
    let mut pos = start;
    while pos + 6 <= tag.len() && tag[pos] != 0 {
        let size = (usize::from(tag[pos + 3]) << 16)
            | (usize::from(tag[pos + 4]) << 8)
            | usize::from(tag[pos + 5]);
        let end = pos + 6 + size;
        if end > tag.len() {
            damaged(pos, out);
            return;
        }
        if &tag[pos..pos + 3] == b"PIC" && size > LARGE_ARTWORK_BYTES {
            out.add(
                ImportIssue::LargeArtwork,
                format!("a {} embedded picture", megabytes(size as u64)),
            );
        }
        pos = end;
    }
}

fn inspect_frame(major: u8, frame: &RawFrame, out: &mut Findings) {
    let (compressed, encrypted) = if major == 4 {
        (0x0008, 0x0004)
    } else {
        (0x0080, 0x0040)
    };
    if frame.flags & (compressed | encrypted) != 0 {
        out.add(
            ImportIssue::UnusualTag,
            format!("the {} frame is compressed or encrypted", frame.id),
        );
        return;
    }
    if major == 3
        && frame_starts_with_encoding(&frame.id)
        && matches!(frame.body.first(), Some(2 | 3))
    {
        out.add(
            ImportIssue::UnusualTag,
            format!(
                "the {} frame is marked as UTF-8 or UTF-16BE text, which ID3v2.3 doesn't allow (only ISO-8859-1 and UTF-16 with a byte order mark), so readers show garbled text",
                frame.id
            ),
        );
    }
    if major == 4 && frame.flags & DATA_LENGTH_INDICATOR != 0 {
        check_data_length(frame, out);
    }
    match frame.id.as_str() {
        "APIC" if frame.body.len() > LARGE_ARTWORK_BYTES => out.add(
            ImportIssue::LargeArtwork,
            format!("a {} embedded picture", megabytes(frame.body.len() as u64)),
        ),
        "GEOB" => {
            if let Some((description, payload)) = crate::convert::geob_parts(frame) {
                serato::check_field(&description, &payload, out);
            }
        }
        _ => {}
    }
}

/// ID3v2.4 format flag: the frame body starts with a synchsafe length of
/// the data as it was before unsynchronisation.
const DATA_LENGTH_INDICATOR: u16 = 0x0001;
/// ID3v2.4 format flag: the frame body is unsynchronised.
const FRAME_UNSYNCHRONISED: u16 = 0x0002;

/// Whether frames with this ID start with a text encoding byte.
fn frame_starts_with_encoding(id: &str) -> bool {
    id.starts_with('T')
        || matches!(
            id,
            "COMM" | "USLT" | "SYLT" | "WXXX" | "APIC" | "GEOB" | "USER" | "COMR"
        )
}

/// Checks a v2.4 frame's data length indicator against the bytes it holds:
/// equal when the frame isn't unsynchronised, and at most the stored length
/// when it is (unsynchronisation only adds bytes).
fn check_data_length(frame: &RawFrame, out: &mut Findings) {
    let stored = frame.body.len().saturating_sub(4);
    let indicated = frame
        .body
        .get(..4)
        .filter(|b| b.iter().all(|x| x & 0x80 == 0));
    let problem = match indicated {
        None => Some("is missing or isn't synchsafe".to_owned()),
        Some(bytes) => {
            let value = synchsafe(bytes);
            let ok = if frame.flags & FRAME_UNSYNCHRONISED != 0 {
                value <= stored
            } else {
                value == stored
            };
            (!ok).then(|| format!("says {value} bytes, but the frame holds {stored}"))
        }
    };
    if let Some(problem) = problem {
        out.add(
            ImportIssue::UnusualTag,
            format!("the {} frame's data length indicator {problem}", frame.id),
        );
    }
}

/// The frame IDs in the ID3v2 tags at the start of `bytes`, for telling
/// the DJ what a repair that drops the tags would lose. Empty when the
/// frames can't be walked.
pub(super) fn frame_ids(bytes: &[u8]) -> Vec<String> {
    let mut ids = Vec::new();
    let mut pos = 0;
    while let Some(len) = id3v2_len(&bytes[pos..]) {
        let end = usize::try_from(len).map_or(bytes.len(), |len| (pos + len).min(bytes.len()));
        let tag = &bytes[pos..end];
        if tag[3] >= 3 && tag[5] & 0xC0 == 0 {
            let walked = walk(tag, 10, tag[3] == 4).or_else(|_| walk(tag, 10, false));
            ids.extend(walked.unwrap_or_default().into_iter().map(|f| f.id));
        }
        pos = end;
        if pos >= bytes.len() {
            break;
        }
    }
    ids
}
