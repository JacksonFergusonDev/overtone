//! MP3: leading tags, junk before the first frame, a walk over every frame
//! header (format changes, free format, variable bitrate), the Xing or VBRI
//! frame count against the frames actually present, and trailing APE tags.

use std::fs::File;

use overtone_model::ImportIssue;

use super::{Findings, clock};
use crate::hash::mpeg::{MpegHeader, parse_mpeg_header};
use crate::hash::source::{PayloadError, Source};
use crate::hash::tag_blocks::trailing_tags_start;

/// Bytes read at a time during the frame walk.
const CHUNK: usize = 1024 * 1024;
/// Largest leading tag block read for inspection.
const MAX_TAG_BYTES: u64 = 64 * 1024 * 1024;
/// Frames of slack before a frame-count disagreement is reported: encoders
/// differ on whether they count the info frame and a cut final frame.
const FRAME_SLACK: u64 = 2;

/// An APE tag larger than this almost always holds cover art.
const LARGE_APE_BYTES: u64 = 100 * 1024;

/// Where the APEv2 tag at the end of an MP3 sits (header to footer), if
/// there is one, given where the audio ends. ID3v1 may follow it.
pub(super) fn ape_range(
    src: &mut Source<File>,
    audio_end: u64,
) -> Result<Option<std::ops::Range<u64>>, PayloadError> {
    let len = src.len();
    let mut end = len;
    if len >= audio_end + 128 && src.read_up_to(len - 128, 3)? == b"TAG" {
        end -= 128;
    }
    if end < audio_end + 32 {
        return Ok(None);
    }
    let footer = src.read_up_to(end - 32, 32)?;
    if !footer.starts_with(b"APETAGEX") {
        return Ok(None);
    }
    let size = u64::from(u32::from_le_bytes([
        footer[12], footer[13], footer[14], footer[15],
    ]));
    let flags = u32::from_le_bytes([footer[20], footer[21], footer[22], footer[23]]);
    let header = if flags & 0x8000_0000 != 0 { 32 } else { 0 };
    let start = end
        .checked_sub(size + header)
        .filter(|start| *start >= audio_end);
    Ok(start.map(|start| start..end))
}

pub(super) fn check(
    src: &mut Source<File>,
    tags_end: u64,
    tags: u32,
    first_frame: u64,
    out: &mut Findings,
) -> Result<(), PayloadError> {
    if tags > 1 {
        out.add(
            ImportIssue::RepeatedTags,
            format!("{tags} ID3v2 tags in a row at the start; readers see only the first"),
        );
    }
    if tags_end > 0 {
        let tag = src.read_up_to(0, usize::try_from(tags_end.min(MAX_TAG_BYTES)).unwrap_or(0))?;
        super::id3::inspect_leading(&tag, out);
    }
    if first_frame > tags_end {
        let gap = src.read_up_to(
            tags_end,
            usize::try_from(first_frame - tags_end).unwrap_or(0),
        )?;
        if gap.iter().any(|b| *b != 0) {
            out.add_repairable(
                ImportIssue::JunkBeforeAudio,
                format!(
                    "{} bytes of unexplained data between {} and the first audio frame",
                    gap.len(),
                    if tags_end > 0 {
                        "the tags"
                    } else {
                        "the start of the file"
                    }
                ),
            );
        }
    }
    let audio_end = trailing_tags_start(src, first_frame, src.len())?;
    if let Some(ape) = ape_range(src, audio_end)? {
        out.add_repairable(
            ImportIssue::ApeTag,
            format!(
                "a {} APE tag at the end of the file{}",
                super::megabytes(ape.end - ape.start),
                if ape.end - ape.start > LARGE_APE_BYTES {
                    ", probably holding artwork"
                } else {
                    ""
                }
            ),
        );
    }
    let walk = walk_frames(src, first_frame, audio_end)?;
    let Some(first) = walk.first else {
        return Ok(());
    };
    report(&walk, first, out);
    if let Some((at, len, tag)) = walk.lame {
        let (tag_ok, music_ok) = lame_checks(src, at, len, tag)?;
        if music_ok == Some(false) {
            out.add(
                ImportIssue::AudioChecksum,
                "the encoder's checksum of the audio no longer matches: the frames were changed after encoding, as MP3Gain and similar volume tools do",
            );
        } else if !tag_ok {
            out.add(
                ImportIssue::AudioChecksum,
                "the encoder's info header fails its own checksum",
            );
        }
    }
    Ok(())
}

#[derive(Debug, Default)]
struct Walk {
    first: Option<MpegHeader>,
    /// Frames counted, excluding a Xing, Info, or VBRI frame.
    frames: u64,
    /// Frames the Xing, Info, or VBRI header says the stream has.
    stated_frames: Option<u64>,
    variable_bitrate: bool,
    /// Where the stream first changes version, layer, or sample rate.
    change: Option<(u64, MpegHeader)>,
    free_format: bool,
    /// The LAME extension of the info frame: where the frame starts, its
    /// length, and what the tag says.
    lame: Option<(u64, u64, LameTag)>,
}

/// The checksums in a LAME (or Lavc, which writes the same layout) tag.
#[derive(Debug, Clone, Copy)]
struct LameTag {
    /// Bytes from the start of the info frame to the end of the audio.
    music_len: u64,
    music_crc: u16,
    /// The tag's CRC of the info frame up to the CRC itself.
    tag_crc: u16,
    /// Offset of the tag CRC in the info frame.
    tag_crc_at: usize,
}

/// Reads the LAME extension after a Xing or Info header.
fn lame_tag(frame: &[u8], header: MpegHeader) -> Option<LameTag> {
    let crc = if frame[1] & 1 == 0 { 2 } else { 0 };
    let xing = 4 + crc + header.side_info_len();
    let flags = u32::from_be_bytes(frame.get(xing + 4..xing + 8)?.try_into().ok()?);
    let mut at = xing + 8;
    for (bit, len) in [(1, 4), (2, 4), (4, 100), (8, 4)] {
        if flags & bit != 0 {
            at += len;
        }
    }
    let tag = frame.get(at..at + 36)?;
    if !matches!(&tag[..4], b"LAME" | b"Lavc" | b"Lavf") {
        return None;
    }
    Some(LameTag {
        music_len: u64::from(u32::from_be_bytes(tag[28..32].try_into().ok()?)),
        music_crc: u16::from_be_bytes([tag[32], tag[33]]),
        tag_crc: u16::from_be_bytes([tag[34], tag[35]]),
        tag_crc_at: at + 34,
    })
}

/// CRC-16/ARC, as LAME computes its checksums.
pub(crate) fn crc16(mut crc: u16, bytes: &[u8]) -> u16 {
    static TABLE: std::sync::OnceLock<[u16; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = [0u16; 256];
        for (i, slot) in table.iter_mut().enumerate() {
            let mut c = u16::try_from(i).expect("table index");
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    (c >> 1) ^ 0xA001
                } else {
                    c >> 1
                };
            }
            *slot = c;
        }
        table
    });
    for &byte in bytes {
        crc = (crc >> 8) ^ table[usize::from((crc ^ u16::from(byte)) & 0xFF)];
    }
    crc
}

/// Whether the LAME tag's two checksums match the file. `None` when the
/// tag leaves the music checksum out (zero length) or the range doesn't fit.
fn lame_checks(
    src: &mut Source<File>,
    frame_at: u64,
    frame_len: u64,
    tag: LameTag,
) -> Result<(bool, Option<bool>), PayloadError> {
    let head = src.read_up_to(frame_at, tag.tag_crc_at)?;
    let tag_ok = head.len() == tag.tag_crc_at && crc16(0, &head) == tag.tag_crc;
    let music = frame_at + frame_len..frame_at + tag.music_len;
    if tag.music_len <= frame_len || music.end > src.len() {
        return Ok((tag_ok, None));
    }
    let mut crc = 0;
    let mut buffer = vec![0u8; CHUNK];
    src.stream_range(music, &mut buffer, |chunk| crc = crc16(crc, chunk))?;
    Ok((tag_ok, Some(crc == tag.music_crc)))
}

/// Reads the stream in large chunks and follows frame headers from
/// `start`. Stops at the first gap: damage inside the stream is the
/// integrity check's job, and a strict reader sees the same stop.
fn walk_frames(src: &mut Source<File>, start: u64, end: u64) -> Result<Walk, PayloadError> {
    let mut walk = Walk::default();
    let mut buf = Vec::new();
    let mut buf_start = start;
    let mut pos = start;
    let mut samples = 0u64;
    loop {
        if end.saturating_sub(pos) < 4 {
            break;
        }
        // Keep the whole next header (and a Xing header, for the first
        // frame) in the buffer.
        let need = if walk.first.is_none() { 256 } else { 4 };
        if pos + need > buf_start + buf.len() as u64 {
            buf = src.read_up_to(pos, CHUNK.min(usize::try_from(end - pos).unwrap_or(CHUNK)))?;
            buf_start = pos;
        }
        let at = usize::try_from(pos - buf_start).unwrap_or(usize::MAX);
        let Some(header) = buf.get(at..).and_then(parse_mpeg_header) else {
            match resync(src, pos, end, walk.first)? {
                Some(next) => {
                    pos = next;
                    continue;
                }
                None => break,
            }
        };
        if header.len == 0 {
            walk.free_format = true;
            break;
        }
        match walk.first {
            None => {
                walk.first = Some(header);
                if let Some(stated) = info_frame_count(&buf[at..], header) {
                    walk.stated_frames = Some(stated);
                    walk.lame = lame_tag(&buf[at..], header).map(|tag| (pos, header.len, tag));
                    pos += header.len;
                    continue;
                }
            }
            Some(first) => {
                if !first.same_stream(header) && walk.change.is_none() {
                    walk.change = Some((samples, header));
                }
                if header.bitrate_kbps != first.bitrate_kbps {
                    walk.variable_bitrate = true;
                }
            }
        }
        walk.frames += 1;
        samples += u64::from(header.samples());
        pos += header.len;
    }
    Ok(walk)
}

/// Bytes searched past a damaged spot for the stream to pick up again.
const RESYNC_WINDOW: usize = 64 * 1024;

/// Finds the next frame after damage at `pos`: a header of the same stream
/// that the following header confirms. Damage itself is the integrity
/// check's business; this only keeps it from looking like truncation.
fn resync(
    src: &mut Source<File>,
    pos: u64,
    end: u64,
    first: Option<MpegHeader>,
) -> Result<Option<u64>, PayloadError> {
    let Some(first) = first else {
        return Ok(None);
    };
    let window = src.read_up_to(
        pos + 1,
        RESYNC_WINDOW.min(usize::try_from(end.saturating_sub(pos + 1)).unwrap_or(0)),
    )?;
    for i in 0..window.len().saturating_sub(4) {
        let Some(header) = parse_mpeg_header(&window[i..]) else {
            continue;
        };
        if header.len == 0 || !first.same_stream(header) {
            continue;
        }
        let next = i + usize::try_from(header.len).unwrap_or(usize::MAX);
        let confirmed = match window.get(next..) {
            Some(rest) if rest.len() >= 4 => {
                parse_mpeg_header(rest).is_some_and(|h| first.same_stream(h))
            }
            // The stream ends right after this frame.
            _ => pos + 1 + next as u64 >= end,
        };
        if confirmed {
            return Ok(Some(pos + 1 + i as u64));
        }
    }
    Ok(None)
}

/// The frame count from a Xing, Info, or VBRI header in the first frame.
fn info_frame_count(frame: &[u8], header: MpegHeader) -> Option<u64> {
    let crc = if frame[1] & 1 == 0 { 2 } else { 0 };
    let xing = 4 + crc + header.side_info_len();
    if let Some(tag) = frame.get(xing..xing + 12)
        && matches!(&tag[..4], b"Xing" | b"Info")
    {
        let flags = u32::from_be_bytes([tag[4], tag[5], tag[6], tag[7]]);
        // Bit 0: the frame count is present. A header without it still
        // marks this as an info frame, with no count.
        return Some(if flags & 1 != 0 {
            u64::from(u32::from_be_bytes([tag[8], tag[9], tag[10], tag[11]]))
        } else {
            u64::MAX
        });
    }
    let vbri = frame.get(36..54)?;
    (&vbri[..4] == b"VBRI")
        .then(|| u64::from(u32::from_be_bytes([vbri[14], vbri[15], vbri[16], vbri[17]])))
}

fn report(walk: &Walk, first: MpegHeader, out: &mut Findings) {
    if walk.free_format {
        out.add(
            ImportIssue::UnusualFormat,
            "free-format bitrate, which most decoders outside ffmpeg don't support",
        );
    }
    if first.version != 0 {
        let name = if first.version == 1 {
            "MPEG-2"
        } else {
            "MPEG-2.5"
        };
        out.add(
            ImportIssue::UnusualFormat,
            format!(
                "{name} Layer III at {} kHz; DJ apps expect MPEG-1 at 44.1 or 48 kHz",
                f64::from(first.sample_rate) / 1000.0
            ),
        );
    }
    if let Some((at, changed)) = walk.change {
        out.add(
            ImportIssue::StreamChanges,
            format!(
                "the stream changes from {} Hz to {} Hz (or changes MPEG version) at {}, as joined files do",
                first.sample_rate,
                changed.sample_rate,
                clock(at, first.sample_rate)
            ),
        );
    }
    let samples = u64::from(first.samples());
    match walk.stated_frames {
        Some(u64::MAX) => {}
        Some(stated) => {
            let slack = FRAME_SLACK.max(stated / 200);
            if walk.frames + slack < stated {
                out.add(
                    ImportIssue::Truncated,
                    format!(
                        "the header says {}, but the frames stop at {}",
                        clock(stated * samples, first.sample_rate),
                        clock(walk.frames * samples, first.sample_rate)
                    ),
                );
            } else if walk.frames > stated + slack {
                out.add(
                    ImportIssue::LengthMismatch,
                    format!(
                        "the header says {}, but the audio runs to {}",
                        clock(stated * samples, first.sample_rate),
                        clock(walk.frames * samples, first.sample_rate)
                    ),
                );
            }
        }
        None if walk.variable_bitrate => out.add(
            ImportIssue::UnknownLength,
            "variable bitrate with no Xing or VBRI header, so apps that estimate the length from the first frame show the wrong length and seek to the wrong place",
        ),
        None => {}
    }
}
