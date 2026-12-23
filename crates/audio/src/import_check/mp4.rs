//! MP4 / M4A: top-level atoms that run past the end of the file, a missing
//! `moov` (the index of where the audio is), fragmented files, a codec
//! other than AAC or ALAC, and Serato's `markers` atom.

use std::fs::File;
use std::ops::Range;
use std::path::Path;

use overtone_model::{AudioFormat, ImportIssue};

use super::{Findings, megabytes, serato};
use crate::hash::source::{PayloadError, Source, u32_be, u64_be};

const CONTAINER: &str = "MP4";

pub(super) fn check(
    src: &mut Source<File>,
    path: &Path,
    out: &mut Findings,
) -> Result<(), PayloadError> {
    let mut pos = 0;
    let mut moov = false;
    let mut moov_range = 0..0;
    let mut mdat = false;
    let mut fragmented = false;
    while src.len().saturating_sub(pos) >= 8 {
        let header: [u8; 16] = match src.array_at(CONTAINER, pos) {
            Ok(header) => header,
            Err(PayloadError::Malformed { .. }) => {
                let mut short = [0u8; 16];
                short[..8].copy_from_slice(&src.array_at::<8>(CONTAINER, pos)?);
                short
            }
            Err(err) => return Err(err),
        };
        let kind = &header[4..8];
        let size = match u32_be(&header[..4]) {
            0 => src.len() - pos,
            1 => u64_be(&header[8..16]),
            size => u64::from(size),
        };
        if size < 8 {
            out.add(
                ImportIssue::Unreadable,
                format!("an atom with an impossible size at byte {pos}"),
            );
            return Ok(());
        }
        match kind {
            b"moov" => {
                moov = true;
                let body = if u32_be(&header[..4]) == 1 { 16 } else { 8 };
                moov_range = pos + body..pos.saturating_add(size).min(src.len());
            }
            b"mdat" => mdat = true,
            b"moof" => fragmented = true,
            _ => {}
        }
        if size > src.len() - pos {
            out.add(
                ImportIssue::Truncated,
                format!(
                    "the {} atom claims {} but the file ends after {}",
                    String::from_utf8_lossy(kind),
                    megabytes(size),
                    megabytes(src.len() - pos)
                ),
            );
            break;
        }
        pos += size;
    }
    if !moov {
        out.add(
            ImportIssue::Unreadable,
            "no moov atom (the index of where the audio is), as an unfinished download leaves",
        );
        return Ok(());
    }
    if !mdat {
        out.add(
            ImportIssue::Unreadable,
            "no mdat atom, so there is no audio",
        );
        return Ok(());
    }
    if let Some(value) = serato_markers(src, moov_range)? {
        serato::check_mp4_markers(&value, out);
    }
    if fragmented {
        out.add(
            ImportIssue::UnusualFormat,
            "a fragmented MP4, as streaming services deliver; DJ apps expect a plain M4A",
        );
    }
    if !out.has(ImportIssue::Truncated)
        && let Ok(layout) = crate::hash::payload_layout(path)
        && !matches!(layout.format, Some(AudioFormat::Aac | AudioFormat::Alac))
    {
        out.add(
            ImportIssue::UnusualFormat,
            "MP4 audio that isn't AAC or ALAC, which DJ apps don't read",
        );
    }
    Ok(())
}

/// One atom inside a parent: its type and where its body is.
struct Atom {
    kind: [u8; 4],
    body: Range<u64>,
}

/// Most atoms read from one parent: an ilst holds one per tag, so a few
/// hundred is generous.
const MAX_ATOMS: usize = 4096;
/// Longest Serato value read; the real ones are under 6 KB of base64.
const MAX_VALUE: u64 = 64 * 1024;

/// The atoms in `range`, stopping at the first one that doesn't fit.
fn children(src: &mut Source<File>, range: Range<u64>) -> Result<Vec<Atom>, PayloadError> {
    let mut atoms = Vec::new();
    let mut pos = range.start;
    while range.end.saturating_sub(pos) >= 8 && atoms.len() < MAX_ATOMS {
        let head = src.read_up_to(pos, 16)?;
        if head.len() < 8 {
            break;
        }
        let (size, header) = match u32_be(&head[..4]) {
            0 => (range.end - pos, 8),
            1 if head.len() >= 16 => (u64_be(&head[8..16]), 16),
            1 => break,
            size => (u64::from(size), 8),
        };
        if size < header || size > range.end - pos {
            break;
        }
        atoms.push(Atom {
            kind: [head[4], head[5], head[6], head[7]],
            body: pos + header..pos + size,
        });
        pos += size;
    }
    Ok(atoms)
}

fn bodies(atoms: &[Atom], kind: [u8; 4]) -> Vec<Range<u64>> {
    atoms
        .iter()
        .filter(|a| a.kind == kind)
        .map(|a| a.body.clone())
        .collect()
}

fn child(atoms: &[Atom], kind: [u8; 4]) -> Option<Range<u64>> {
    bodies(atoms, kind).into_iter().next()
}

/// The text of Serato's `----:com.serato.dj:markers` tag, from the iTunes
/// metadata at `moov` > `udta` > `meta` > `ilst`.
fn serato_markers(
    src: &mut Source<File>,
    moov: Range<u64>,
) -> Result<Option<Vec<u8>>, PayloadError> {
    let mut lists = Vec::new();
    for udta in bodies(&children(src, moov)?, *b"udta") {
        for meta in bodies(&children(src, udta)?, *b"meta") {
            // `meta` is a full box: four bytes of version and flags first.
            let inside = children(src, meta.start + 4..meta.end)?;
            lists.extend(bodies(&inside, *b"ilst"));
        }
    }
    for ilst in lists {
        if let Some(value) = serato_markers_in(src, ilst)? {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

fn serato_markers_in(
    src: &mut Source<File>,
    ilst: Range<u64>,
) -> Result<Option<Vec<u8>>, PayloadError> {
    for item in children(src, ilst)?.iter().filter(|a| &a.kind == b"----") {
        let parts = children(src, item.body.clone())?;
        let text = |src: &mut Source<File>, range: Range<u64>, skip: u64| {
            let from = range.start + skip;
            src.read_up_to(
                from,
                usize::try_from(range.end.saturating_sub(from).min(MAX_VALUE)).unwrap_or(0),
            )
        };
        let (Some(mean), Some(name), Some(data)) = (
            child(&parts, *b"mean"),
            child(&parts, *b"name"),
            child(&parts, *b"data"),
        ) else {
            continue;
        };
        if text(src, mean, 4)? == b"com.serato.dj" && text(src, name, 4)? == b"markers" {
            // `data` starts with four bytes of type and four of locale.
            return Ok(Some(text(src, data, 8)?));
        }
    }
    Ok(None)
}
