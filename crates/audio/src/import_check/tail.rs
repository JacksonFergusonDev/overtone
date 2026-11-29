//! The tag blocks after an MP3's last frame, told apart: ID3v1, APEv2,
//! Lyrics3v2, and ID3v2 with a footer. The payload hash strips all of them
//! as one run ([`crate::hash::tag_blocks::trailing_tags_start`]); this walks
//! the same run to say what is in it and whether each block is well formed.
//!
//! Which tag combinations to look for, and the idea of comparing an APEv2
//! header with its footer, follow what mp3val and MP3 Diags report. No code
//! or message text is taken from either.

use std::fs::File;
use std::ops::Range;

use crate::hash::source::{PayloadError, Source};
use crate::hash::tag_blocks::id3v2_footer_len;

const ID3V1_LEN: u64 = 128;
const APE_PART: u64 = 32;
const LYRICS3V2_TRAILER: u64 = 15;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TailKind {
    Id3v1,
    /// An APEv2 tag; `broken` says how its header and footer disagree.
    Ape {
        broken: Option<&'static str>,
    },
    Lyrics3v2,
    Id3v2Footer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TailBlock {
    pub kind: TailKind,
    pub range: Range<u64>,
}

/// The blocks between `audio_end` and `len`, last block first. Stops at the
/// first thing that isn't a well-sized block.
pub(super) fn scan(
    src: &mut Source<File>,
    audio_end: u64,
    len: u64,
) -> Result<Vec<TailBlock>, PayloadError> {
    let mut blocks = Vec::new();
    let mut end = len;
    while end > audio_end {
        let available = end - audio_end;
        let n = usize::try_from(available.min(ID3V1_LEN)).unwrap_or(0);
        let tail = src.read_up_to(end - n as u64, n)?;
        if tail.len() != n {
            break;
        }
        let (kind, size) = if n == 128 && tail.starts_with(b"TAG") {
            (TailKind::Id3v1, ID3V1_LEN)
        } else if n >= 32 && tail[n - 32..].starts_with(b"APETAGEX") {
            let footer = &tail[n - 32..];
            let size = u64::from(u32::from_le_bytes([
                footer[12], footer[13], footer[14], footer[15],
            ]));
            let flags = u32::from_le_bytes([footer[20], footer[21], footer[22], footer[23]]);
            let header = if flags & (1 << 31) != 0 { APE_PART } else { 0 };
            let total = size + header;
            if size < APE_PART || total > available {
                break;
            }
            let broken = ape_problem(src, end - total, header > 0, footer, flags)?;
            (TailKind::Ape { broken }, total)
        } else if n >= 15 && tail.ends_with(b"LYRICS200") {
            let digits = &tail[n - 15..n - 9];
            let Some(body) = digits.iter().try_fold(0_u64, |acc, &d| {
                d.is_ascii_digit().then(|| acc * 10 + u64::from(d - b'0'))
            }) else {
                break;
            };
            let total = body + LYRICS3V2_TRAILER;
            if total > available || src.read_up_to(end - total, 11)? != b"LYRICSBEGIN" {
                break;
            }
            (TailKind::Lyrics3v2, total)
        } else if n >= 10
            && let Some(total) = id3v2_footer_len(&tail[n - 10..])
        {
            if total > available {
                break;
            }
            (TailKind::Id3v2Footer, total)
        } else {
            break;
        };
        blocks.push(TailBlock {
            kind,
            range: end - size..end,
        });
        end -= size;
    }
    Ok(blocks)
}

/// How an APEv2 tag's header and footer fail to agree, if they do.
fn ape_problem(
    src: &mut Source<File>,
    start: u64,
    has_header: bool,
    footer: &[u8],
    flags: u32,
) -> Result<Option<&'static str>, PayloadError> {
    // Bit 29 marks a header; a footer carrying it was written by mistake.
    if flags & (1 << 29) != 0 {
        return Ok(Some("its footer is marked as a header"));
    }
    if !has_header {
        return Ok(None);
    }
    let header = src.read_up_to(start, 32)?;
    if !header.starts_with(b"APETAGEX") {
        return Ok(Some("its footer promises a header that isn't there"));
    }
    // Version, size, and item count are repeated in both.
    let same = header[8..20] == footer[8..20];
    Ok((!same).then_some("its header and footer disagree about its size or version"))
}
