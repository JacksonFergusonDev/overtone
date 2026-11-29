//! MP4 / M4A: top-level atoms that run past the end of the file, a missing
//! `moov` (the index of where the audio is), fragmented files, and a codec
//! other than AAC or ALAC.

use std::fs::File;
use std::path::Path;

use overtone_model::{AudioFormat, ImportIssue};

use super::{Findings, megabytes};
use crate::hash::source::{PayloadError, Source, u32_be, u64_be};

const CONTAINER: &str = "MP4";

pub(super) fn check(
    src: &mut Source<File>,
    path: &Path,
    out: &mut Findings,
) -> Result<(), PayloadError> {
    let mut pos = 0;
    let mut moov = false;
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
            b"moov" => moov = true,
            b"mdat" => mdat = true,
            b"moof" => fragmented = true,
            _ => {}
        }
        if pos + size > src.len() {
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
