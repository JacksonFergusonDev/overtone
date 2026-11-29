//! FLAC: STREAMINFO, the seek table, artwork, Serato fields, a tag in front
//! of the stream, and whether the audio runs as long as STREAMINFO says.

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
            STREAMINFO => {
                let bytes: [u8; 34] = src.array_at(CONTAINER, body)?;
                info = Some(parse_streaminfo(&bytes));
            }
            SEEKTABLE => seektable = Some((body, len)),
            PICTURE if len > LARGE_ARTWORK_BYTES as u64 => out.add(
                ImportIssue::LargeArtwork,
                format!("a {} embedded picture", megabytes(len)),
            ),
            VORBIS_COMMENT => {
                let bytes = src.read_up_to(body, usize::try_from(len).unwrap_or(0))?;
                match parse_vorbis_comment(&bytes) {
                    Ok(comment) => serato::check_vorbis(&comment.entries, out),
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
