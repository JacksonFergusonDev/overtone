//! FLAC: STREAMINFO, the seek table, artwork, Serato fields, the legality of
//! picture, cue sheet, and Vorbis comment blocks, a tag in front of the
//! stream, and whether the audio runs as long as STREAMINFO says.
//!
//! The legality rules for pictures, cue sheets, and Vorbis comments are
//! those of libFLAC's `format.c` (`FLAC__format_picture_is_legal`,
//! `FLAC__format_cuesheet_is_legal`, and the Vorbis comment entry checks),
//! reimplemented here for blocks that are read from bytes instead of
//! built in memory. libFLAC is BSD-3-Clause licensed, Copyright (C)
//! 2000-2009 Josh Coalson and 2011-2025 Xiph.Org Foundation.

use std::fs::File;

use overtone_model::ImportIssue;

use super::{Findings, LARGE_ARTWORK_BYTES, clock, megabytes, serato};
use crate::hash::source::{PayloadError, Source, u64_be};
use crate::hash::tag_blocks::trailing_tags_start;
use crate::tags::raw::parse_vorbis_comment;

const CONTAINER: &str = "FLAC";
const STREAMINFO: u8 = 0;
const SEEKTABLE: u8 = 3;
const VORBIS_COMMENT: u8 = 4;
const CUESHEET: u8 = 5;
const PICTURE: u8 = 6;
const INVALID: u8 = 127;
/// A seek point with this sample number is a placeholder.
const PLACEHOLDER: u64 = u64::MAX;

/// Bytes read from the end of the audio to find the last frames.
const TAIL_WINDOW: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy)]
struct StreamInfo {
    max_block: u32,
    max_frame: u32,
    rate: u32,
    channels: u8,
    bits: u8,
    total: u64,
}

fn parse_streaminfo(body: &[u8]) -> StreamInfo {
    let b = body;
    StreamInfo {
        max_block: u32::from(u16::from_be_bytes([b[2], b[3]])),
        max_frame: u32::from_be_bytes([0, b[7], b[8], b[9]]),
        rate: (u32::from(b[10]) << 12) | (u32::from(b[11]) << 4) | (u32::from(b[12]) >> 4),
        channels: ((b[12] >> 1) & 0b111) + 1,
        bits: (((b[12] & 1) << 4) | (b[13] >> 4)) + 1,
        total: (u64::from(b[13] & 0x0F) << 32)
            | u64::from(u32::from_be_bytes([b[14], b[15], b[16], b[17]])),
    }
}

pub(super) fn check(
    src: &mut Source<File>,
    marker: u64,
    tags: u32,
    out: &mut Findings,
) -> Result<(), PayloadError> {
    if marker > 0 {
        let what = if tags > 1 {
            format!("{tags} ID3v2 tags ({marker} bytes)")
        } else {
            format!("an ID3v2 tag ({marker} bytes)")
        };
        out.add_repairable(
            ImportIssue::TagBeforeFlac,
            format!("{what} in front of the FLAC stream, where readers expect the fLaC marker"),
        );
        let tag = src.read_up_to(0, usize::try_from(marker).unwrap_or(usize::MAX))?;
        super::id3::inspect_leading(&tag, out);
    }

    // Metadata blocks.
    let mut pos = marker + 4;
    let mut info = None;
    let mut seektable = None;
    // STREAMINFO, SEEKTABLE, and VORBIS_COMMENT blocks seen: the format
    // allows each once.
    let mut once_only = [0u32; 3];
    loop {
        let header: [u8; 4] = src.array_at(CONTAINER, pos)?;
        let last = header[0] & 0x80 != 0;
        let kind = header[0] & 0x7F;
        let len = u64::from(u32::from_be_bytes([0, header[1], header[2], header[3]]));
        let body = pos + 4;
        if kind == INVALID {
            out.add(
                ImportIssue::Unreadable,
                format!("invalid metadata block type at byte {pos}"),
            );
            return Ok(());
        }
        if info.is_none() && (kind != STREAMINFO || len != 34) {
            out.add(
                ImportIssue::Unreadable,
                "the first metadata block isn't STREAMINFO",
            );
            return Ok(());
        }
        if body + len > src.len() {
            out.add(
                ImportIssue::Truncated,
                "the file ends inside its metadata, before any audio",
            );
            return Ok(());
        }
        match kind {
            STREAMINFO => once_only[0] += 1,
            SEEKTABLE => once_only[1] += 1,
            VORBIS_COMMENT => once_only[2] += 1,
            _ => {}
        }
        match kind {
            STREAMINFO => {
                let bytes: [u8; 34] = src.array_at(CONTAINER, body)?;
                info = Some(parse_streaminfo(&bytes));
            }
            SEEKTABLE => seektable = Some((body, len)),
            PICTURE => {
                if len > LARGE_ARTWORK_BYTES as u64 {
                    out.add(
                        ImportIssue::LargeArtwork,
                        format!("a {} embedded picture", megabytes(len)),
                    );
                }
                let head =
                    src.read_up_to(body, usize::try_from(len.min(PICTURE_HEAD)).unwrap_or(0))?;
                if let Some(problem) = picture_problem(&head, len) {
                    out.add(
                        ImportIssue::BadFlacMetadata,
                        format!("the picture block {problem}"),
                    );
                }
            }
            CUESHEET => {
                let bytes =
                    src.read_up_to(body, usize::try_from(len.min(CUESHEET_MAX)).unwrap_or(0))?;
                if let Some(problem) = cuesheet_problem(&bytes, len) {
                    out.add(
                        ImportIssue::BadFlacMetadata,
                        format!("the cue sheet {problem}"),
                    );
                }
            }
            VORBIS_COMMENT => {
                let bytes = src.read_up_to(body, usize::try_from(len).unwrap_or(0))?;
                match parse_vorbis_comment(&bytes) {
                    Ok(comment) => {
                        if let Some(problem) = comment.entries.iter().find_map(|e| entry_problem(e))
                        {
                            out.add(
                                ImportIssue::BadFlacMetadata,
                                format!("the Vorbis comment {problem}"),
                            );
                        }
                        serato::check_vorbis(&comment.entries, out);
                    }
                    Err(err) => out.add(
                        ImportIssue::DamagedTag,
                        format!("the Vorbis comment block doesn't parse: {err}"),
                    ),
                }
            }
            _ => {}
        }
        pos = body + len;
        if last {
            break;
        }
    }
    for (count, name) in once_only
        .into_iter()
        .zip(["STREAMINFO", "SEEKTABLE", "VORBIS_COMMENT"])
    {
        if count > 1 {
            out.add(
                ImportIssue::UnusualTag,
                format!(
                    "{count} {name} blocks; the FLAC format allows one, so readers disagree on which they use"
                ),
            );
        }
    }
    let info = info.expect("the loop returns unless STREAMINFO was read");
    let audio_start = pos;
    let audio_end = trailing_tags_start(src, audio_start, src.len())?;

    if !matches!(info.bits, 16 | 24) {
        out.add(
            ImportIssue::UnusualFormat,
            format!("{}-bit FLAC; DJ apps read 16 and 24-bit", info.bits),
        );
    } else if info.channels > 2 {
        out.add(
            ImportIssue::UnusualFormat,
            format!("{} channels; DJ apps read mono and stereo", info.channels),
        );
    } else if info.rate == 0 || info.rate > 192_000 {
        out.add(
            ImportIssue::UnusualFormat,
            format!("a sample rate of {} Hz", info.rate),
        );
    }
    if audio_end < src.len() {
        out.add(
            ImportIssue::UnusualTag,
            "an ID3v1 or APE tag after the FLAC audio, which FLAC doesn't define",
        );
    }
    if audio_start >= audio_end {
        out.add(ImportIssue::Truncated, "no audio after the metadata");
        return Ok(());
    }
    let sync: [u8; 2] = src.array_at(CONTAINER, audio_start)?;
    if sync[0] != 0xFF || sync[1] & 0xFE != 0xF8 {
        out.add(
            ImportIssue::Unreadable,
            format!("no audio frame where the metadata ends (byte {audio_start})"),
        );
        return Ok(());
    }

    if let Some((body, len)) = seektable {
        check_seektable(src, body, len, &info, audio_end - audio_start, out)?;
    }
    if info.total == 0 {
        out.add(
            ImportIssue::UnknownLength,
            "STREAMINFO doesn't give the length (0 samples), so apps must read the whole file to find it",
        );
        return Ok(());
    }
    check_length(src, audio_start, audio_end, &info, out)
}

/// Bytes of a picture block read to check its text fields.
const PICTURE_HEAD: u64 = 64 * 1024;
/// The largest cue sheet worth reading: 100 tracks with 255 indices each is
/// well under this.
const CUESHEET_MAX: u64 = 1024 * 1024;

fn be32(bytes: &[u8], at: usize) -> Option<u64> {
    let b = bytes.get(at..at + 4)?;
    Some(u64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])))
}

/// Whether `bytes` is UTF-8 that libFLAC accepts: well formed, without
/// surrogates, overlong forms, or the non-characters U+FFFE and U+FFFF.
fn legal_utf8(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|s| !s.contains(['\u{FFFE}', '\u{FFFF}']))
}

/// What is wrong with a PICTURE block, given its first bytes and its full
/// length: a MIME type outside printable ASCII, a description that isn't
/// UTF-8, or field lengths that don't add up to the block.
fn picture_problem(head: &[u8], len: u64) -> Option<String> {
    let truncated = || Some("is too short for its own fields".to_owned());
    let Some(mime_len) = be32(head, 4) else {
        return truncated();
    };
    let mime_end = 8 + mime_len;
    if mime_end + 4 > len {
        return truncated();
    }
    // The text fields are small; give up checking them past what was read.
    let mime = usize::try_from(mime_end)
        .ok()
        .and_then(|end| head.get(8..end))?;
    if mime.iter().any(|b| !(0x20..=0x7E).contains(b)) {
        return Some("has a MIME type with characters outside printable ASCII".to_owned());
    }
    let desc_len = be32(head, usize::try_from(mime_end).ok()?)?;
    let desc_start = mime_end + 4;
    // Width, height, depth, colour count, and the data length follow.
    let data_len_at = desc_start + desc_len + 16;
    if data_len_at + 4 > len {
        return Some("has a description that runs past the end of the block".to_owned());
    }
    if let Some(desc) =
        head.get(usize::try_from(desc_start).ok()?..usize::try_from(desc_start + desc_len).ok()?)
        && !legal_utf8(desc)
    {
        return Some("has a description that isn't valid UTF-8".to_owned());
    }
    // The data length sits too far in to have been read for a long description.
    let data_len = be32(head, usize::try_from(data_len_at).ok()?)?;
    (data_len_at + 4 + data_len != len).then(|| {
        format!(
            "says its picture is {data_len} bytes, but the block holds {}",
            len.saturating_sub(data_len_at + 4)
        )
    })
}

/// One cue sheet track, as far as legality needs it.
struct CueTrack {
    offset: u64,
    number: u8,
    indices: Vec<(u64, u8)>,
}

/// What is wrong with a CUESHEET block, by libFLAC's rules for a cue sheet
/// that is (or isn't) CD-DA.
fn cuesheet_problem(bytes: &[u8], len: u64) -> Option<String> {
    const HEADER: usize = 128 + 8 + 1 + 258;
    if bytes.len() < HEADER + 1 {
        return Some("is too short for its own fields".to_owned());
    }
    let lead_in = u64::from_be_bytes(bytes[128..136].try_into().ok()?);
    let is_cd = bytes[136] & 0x80 != 0;
    let count = usize::from(bytes[HEADER]);
    // A block read in full that stops inside its tracks is damaged; one cut
    // short by the read limit is only too big to check.
    let cut = || (bytes.len() as u64 == len).then(|| "ends inside its tracks".to_owned());
    let mut pos = HEADER + 1;
    let mut tracks = Vec::with_capacity(count);
    for _ in 0..count {
        let Some(head) = bytes.get(pos..pos + 36) else {
            return cut();
        };
        let indices = usize::from(head[35]);
        let offset = u64::from_be_bytes(head[..8].try_into().ok()?);
        pos += 36;
        let mut list = Vec::with_capacity(indices);
        for _ in 0..indices {
            let Some(index) = bytes.get(pos..pos + 12) else {
                return cut();
            };
            list.push((u64::from_be_bytes(index[..8].try_into().ok()?), index[8]));
            pos += 12;
        }
        tracks.push(CueTrack {
            offset,
            number: head[8],
            indices: list,
        });
    }
    if pos as u64 != len {
        return Some(format!(
            "has {count} tracks that take {pos} bytes, but the block is {len}"
        ));
    }
    if is_cd {
        if lead_in < 2 * 44_100 {
            return Some("is a CD-DA cue sheet with a lead-in shorter than 2 seconds".to_owned());
        }
        if lead_in % 588 != 0 {
            return Some(
                "is a CD-DA cue sheet whose lead-in isn't a whole number of 588-sample frames"
                    .to_owned(),
            );
        }
    }
    let Some(last) = tracks.last() else {
        return Some("has no tracks, not even the lead-out".to_owned());
    };
    if is_cd && last.number != 170 {
        return Some("is a CD-DA cue sheet whose lead-out isn't track 170".to_owned());
    }
    for (i, track) in tracks.iter().enumerate() {
        let n = track.number;
        if n == 0 {
            return Some("has a track numbered 0".to_owned());
        }
        if is_cd && !((1..=99).contains(&n) || n == 170) {
            return Some(format!("is a CD-DA cue sheet with a track numbered {n}"));
        }
        if is_cd && track.offset % 588 != 0 {
            return Some(format!(
                "is a CD-DA cue sheet where track {n} doesn't start on a 588-sample boundary"
            ));
        }
        if i + 1 < tracks.len() {
            match track.indices.first() {
                None => return Some(format!("has track {n} without an index point")),
                Some((_, first)) if *first > 1 => {
                    return Some(format!("has track {n} whose first index isn't 0 or 1"));
                }
                _ => {}
            }
        }
        for (j, (offset, number)) in track.indices.iter().enumerate() {
            if is_cd && offset % 588 != 0 {
                return Some(format!(
                    "is a CD-DA cue sheet where an index of track {n} isn't on a 588-sample boundary"
                ));
            }
            if j > 0 && *number != track.indices[j - 1].1.wrapping_add(1) {
                return Some(format!(
                    "has track {n} whose index numbers don't count up by 1"
                ));
            }
        }
    }
    None
}

/// What is wrong with one Vorbis comment `NAME=value` entry: a name outside
/// printable ASCII (0x20 to 0x7D), or a value that isn't UTF-8.
fn entry_problem(entry: &[u8]) -> Option<String> {
    let eq = entry.iter().position(|b| *b == b'=')?;
    let name = &entry[..eq];
    let shown = String::from_utf8_lossy(&name[..name.len().min(40)]).into_owned();
    if name.iter().any(|b| !(0x20..=0x7D).contains(b)) {
        return Some(format!(
            "has a field name ({shown:?}) with characters outside printable ASCII"
        ));
    }
    (!legal_utf8(&entry[eq + 1..])).then(|| format!("has a {shown} value that isn't valid UTF-8"))
}

fn check_seektable(
    src: &mut Source<File>,
    body: u64,
    len: u64,
    info: &StreamInfo,
    audio_len: u64,
    out: &mut Findings,
) -> Result<(), PayloadError> {
    if !len.is_multiple_of(18) {
        out.add(
            ImportIssue::BadSeekTable,
            format!("the seek table is {len} bytes, not a whole number of 18-byte points"),
        );
        return Ok(());
    }
    let bytes = src.read_up_to(body, usize::try_from(len).unwrap_or(0))?;
    let mut previous: Option<u64> = None;
    for (index, point) in bytes.as_chunks::<18>().0.iter().enumerate() {
        let sample = u64_be(&point[..8]);
        if sample == PLACEHOLDER {
            continue;
        }
        let offset = u64_be(&point[8..16]);
        let problem = if previous.is_some_and(|p| sample <= p) {
            Some("is out of order")
        } else if info.total > 0 && sample >= info.total {
            Some("points past the last sample")
        } else if offset >= audio_len {
            Some("points past the end of the audio")
        } else {
            None
        };
        if let Some(problem) = problem {
            out.add(
                ImportIssue::BadSeekTable,
                format!("seek point {} of {} {problem}", index + 1, bytes.len() / 18),
            );
            return Ok(());
        }
        previous = Some(sample);
    }
    Ok(())
}

/// Finds the last two consecutive frames and compares where the audio ends
/// with STREAMINFO's total. Requiring two consecutive frame headers, each
/// with a valid CRC-8 and fields that agree with STREAMINFO, rules out
/// false syncs inside compressed audio.
fn check_length(
    src: &mut Source<File>,
    audio_start: u64,
    audio_end: u64,
    info: &StreamInfo,
    out: &mut Findings,
) -> Result<(), PayloadError> {
    let window = TAIL_WINDOW.max(u64::from(info.max_frame) * 3);
    let start = audio_end.saturating_sub(window).max(audio_start);
    let tail = src.read_up_to(start, usize::try_from(audio_end - start).unwrap_or(0))?;
    let headers: Vec<FrameHeader> = (0..tail.len().saturating_sub(1))
        .filter(|&i| tail[i] == 0xFF && tail[i + 1] & 0xFE == 0xF8)
        .filter_map(|i| parse_frame_header(&tail[i..], info))
        .collect();
    // The last header that some earlier header leads straight into. A false
    // sync can sit between two real frames, so any earlier one may match.
    let Some(end) = (1..headers.len())
        .rev()
        .find(|&j| {
            headers[..j]
                .iter()
                .any(|h| h.first_sample + u64::from(h.block) == headers[j].first_sample)
        })
        .map(|j| headers[j].first_sample + u64::from(headers[j].block))
    else {
        // Too short or too damaged at the end to tell; the integrity check
        // covers damage.
        return Ok(());
    };
    if end < info.total {
        out.add(
            ImportIssue::Truncated,
            format!(
                "STREAMINFO says {}, but the audio stops at {}",
                clock(info.total, info.rate),
                clock(end, info.rate)
            ),
        );
    } else if end > info.total {
        out.add(
            ImportIssue::LengthMismatch,
            format!(
                "STREAMINFO says {}, but the audio runs to {}",
                clock(info.total, info.rate),
                clock(end, info.rate)
            ),
        );
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct FrameHeader {
    first_sample: u64,
    block: u32,
}

/// Parses a FLAC frame header at the start of `bytes`, checking its CRC-8
/// and that its sample rate and bit depth codes agree with STREAMINFO.
fn parse_frame_header(bytes: &[u8], info: &StreamInfo) -> Option<FrameHeader> {
    if bytes.len() < 6 {
        return None;
    }
    let variable = bytes[1] & 1 == 1;
    let block_code = bytes[2] >> 4;
    let rate_code = bytes[2] & 0x0F;
    let channel_code = bytes[3] >> 4;
    let size_code = (bytes[3] >> 1) & 0b111;
    if block_code == 0
        || rate_code == 15
        || channel_code > 10
        || bytes[3] & 1 != 0
        || size_code == 3
    {
        return None;
    }
    let channels = if channel_code < 8 {
        channel_code + 1
    } else {
        2
    };
    if channels != info.channels {
        return None;
    }
    let bits = match size_code {
        0 => info.bits,
        1 => 8,
        2 => 12,
        4 => 16,
        5 => 20,
        6 => 24,
        _ => 32,
    };
    if bits != info.bits {
        return None;
    }
    let mut pos = 4;
    let number = read_utf8_number(bytes, &mut pos)?;
    let block = match block_code {
        1 => 192,
        2..=5 => 576 << (block_code - 2),
        6 => u32::from(*bytes.get(pos)?) + 1,
        7 => u32::from(u16::from_be_bytes([*bytes.get(pos)?, *bytes.get(pos + 1)?])) + 1,
        _ => 256 << (block_code - 8),
    };
    pos += match block_code {
        6 => 1,
        7 => 2,
        _ => 0,
    };
    let rate = match rate_code {
        0 => info.rate,
        1 => 88_200,
        2 => 176_400,
        3 => 192_000,
        4 => 8_000,
        5 => 16_000,
        6 => 22_050,
        7 => 24_000,
        8 => 32_000,
        9 => 44_100,
        10 => 48_000,
        11 => 96_000,
        12 => u32::from(*bytes.get(pos)?) * 1000,
        13 => u32::from(u16::from_be_bytes([*bytes.get(pos)?, *bytes.get(pos + 1)?])),
        _ => u32::from(u16::from_be_bytes([*bytes.get(pos)?, *bytes.get(pos + 1)?])) * 10,
    };
    pos += match rate_code {
        12 => 1,
        13 | 14 => 2,
        _ => 0,
    };
    if rate != info.rate {
        return None;
    }
    if crc8(&bytes[..pos]) != *bytes.get(pos)? {
        return None;
    }
    let first_sample = if variable {
        number
    } else {
        number * u64::from(info.max_block)
    };
    Some(FrameHeader {
        first_sample,
        block,
    })
}

/// FLAC's UTF-8-like coded frame or sample number (up to 36 bits).
fn read_utf8_number(bytes: &[u8], pos: &mut usize) -> Option<u64> {
    let first = *bytes.get(*pos)?;
    let extra = first.leading_ones() as usize;
    let (mut value, extra) = match extra {
        0 => (u64::from(first), 0),
        2..=7 => (u64::from(first) & (0x7F >> extra), extra - 1),
        _ => return None,
    };
    for i in 1..=extra {
        let byte = *bytes.get(*pos + i)?;
        if byte & 0xC0 != 0x80 {
            return None;
        }
        value = (value << 6) | u64::from(byte & 0x3F);
    }
    *pos += extra + 1;
    Some(value)
}

/// CRC-8 with polynomial x^8 + x^2 + x + 1, as FLAC frame headers use.
fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |mut crc, &byte| {
        crc ^= byte;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
        }
        crc
    })
}
