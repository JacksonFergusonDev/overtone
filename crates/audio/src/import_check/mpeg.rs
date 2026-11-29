//! MP3: leading tags, junk before the first frame, a walk over every frame
//! header (format changes, free format, variable bitrate, frame checksums,
//! the Xing, Info, or VBRI header against the stream), what follows the last
//! frame, and trailing tags.
//!
//! The checks for junk or a cut frame after the audio, the byte count in a
//! Xing or VBRI header, failed frame CRCs, and several APE tags follow what
//! mp3val reports (<https://mp3val.sourceforge.net>, GPL-2.0-or-later). The
//! checks for a second stream, a duplicate or misplaced Xing header, a Xing
//! header that disagrees with the stream, a first frame at a different
//! bitrate, and Lyrics3 tags follow the defect list of MP3 Diags
//! (GPL-2.0-only), reimplemented from the idea alone. Neither project's
//! code or message text is used here.

use std::fs::File;
use std::ops::Range;

use overtone_model::ImportIssue;

use super::tail::{self, TailKind};
use super::{Findings, clock, megabytes};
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
/// Fewer audio frames than this are too few for a reader to recognise the
/// file as MPEG audio.
const MIN_FRAMES: u64 = 10;
/// Frames at the start searched for Xing, Info, or VBRI headers.
const INFO_SEARCH_FRAMES: u64 = 6;

/// An APE tag larger than this almost always holds cover art.
const LARGE_APE_BYTES: u64 = 100 * 1024;
/// Longest Lyrics3 v1 tag: 5100 bytes of text plus its markers.
const LYRICS3V1_MAX: u64 = 5100 + 20;

/// The tags after the audio that a repair can strip without touching the
/// audio payload: APE tags and Lyrics3v2 tags.
pub(super) fn strippable_tail(
    src: &mut Source<File>,
    audio_end: u64,
) -> Result<Vec<Range<u64>>, PayloadError> {
    let len = src.len();
    Ok(tail::scan(src, audio_end, len)?
        .into_iter()
        .filter(|b| matches!(b.kind, TailKind::Ape { .. } | TailKind::Lyrics3v2))
        .map(|b| b.range)
        .collect())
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
            let place = if tags_end > 0 {
                "the tags"
            } else {
                "the start of the file"
            };
            if let Some(detail) = info_frame_in_other_format(src, &gap, first_frame)? {
                out.add(ImportIssue::BadInfoHeader, detail);
            } else if gap.starts_with(b"TAG") && gap.len() >= 128 {
                // ID3v1 belongs at the end; at the start a reader sees junk.
                out.add_repairable(
                    ImportIssue::JunkBeforeAudio,
                    format!(
                        "an ID3v1 tag ({} bytes in all) between {place} and the first audio frame, where ID3v1 isn't read",
                        gap.len()
                    ),
                );
            } else {
                out.add_repairable(
                    ImportIssue::JunkBeforeAudio,
                    format!(
                        "{} bytes of unexplained data between {place} and the first audio frame",
                        gap.len()
                    ),
                );
            }
        }
    }
    let audio_end = trailing_tags_start(src, first_frame, src.len())?;
    let len = src.len();
    report_tail_tags(&tail::scan(src, audio_end, len)?, out);
    let walk = walk_frames(src, first_frame, audio_end)?;
    let Some(first) = walk.first else {
        return Ok(());
    };
    report(&walk, first, out);
    check_after_audio(src, &walk, first, audio_end, out)?;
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

/// When the bytes before the first audio frame are exactly one Xing, Info,
/// or VBRI frame whose format differs from the audio's (so the frame finder
/// can't chain it to the audio and counts it as junk), what that says.
fn info_frame_in_other_format(
    src: &mut Source<File>,
    gap: &[u8],
    first_frame: u64,
) -> Result<Option<String>, PayloadError> {
    let Some(info) = parse_mpeg_header(gap) else {
        return Ok(None);
    };
    if info.len != gap.len() as u64 || info_header(gap, info).is_none() {
        return Ok(None);
    }
    let Some(audio) = parse_mpeg_header(&src.read_up_to(first_frame, 4)?) else {
        return Ok(None);
    };
    Ok(Some(format!(
        "the info frame is {}, but the audio after it is {}, so apps that read the sample rate from it show the wrong length",
        describe(info),
        describe(audio)
    )))
}

/// What the tag blocks after the audio say: APE tags (how many, how big,
/// whether header and footer agree) and Lyrics3v2.
fn report_tail_tags(blocks: &[tail::TailBlock], out: &mut Findings) {
    let apes: Vec<&tail::TailBlock> = blocks
        .iter()
        .filter(|b| matches!(b.kind, TailKind::Ape { .. }))
        .collect();
    if !apes.is_empty() {
        let bytes: u64 = apes.iter().map(|b| b.range.end - b.range.start).sum();
        let broken = apes.iter().find_map(|b| match b.kind {
            TailKind::Ape { broken } => broken,
            _ => None,
        });
        let mut detail = if let [one] = apes.as_slice() {
            format!(
                "a {} APE tag at the end of the file",
                megabytes(one.range.end - one.range.start)
            )
        } else {
            format!(
                "{} APE tags ({} in all) at the end of the file; readers use one and ignore the rest",
                apes.len(),
                megabytes(bytes)
            )
        };
        if bytes > LARGE_APE_BYTES {
            detail.push_str(", probably holding artwork");
        }
        if let Some(broken) = broken {
            detail.push_str(&format!("; {broken}"));
        }
        out.add_repairable(ImportIssue::ApeTag, detail);
    }
    if blocks.iter().any(|b| b.kind == TailKind::Lyrics3v2) {
        out.add_repairable(
            ImportIssue::LyricsTag,
            "a Lyrics3 tag after the audio, which many readers don't know and some mistake for audio",
        );
    }
}

#[derive(Debug, Default)]
struct Walk {
    /// The first audio frame, or the info frame until the audio starts.
    first: Option<MpegHeader>,
    /// Frames counted, excluding a Xing, Info, or VBRI frame.
    frames: u64,
    /// The Xing, Info, or VBRI header in the first frame.
    info: Option<InfoHeader>,
    /// Whether `first` is still the info frame's own header.
    first_is_info: bool,
    variable_bitrate: bool,
    /// Where the stream first changes version, layer, or sample rate.
    change: Option<(u64, MpegHeader)>,
    free_format: bool,
    /// The LAME extension of the info frame: where the frame starts, its
    /// length, and what the tag says.
    lame: Option<(u64, u64, LameTag)>,
    /// A Xing, Info, or VBRI header found in a later frame: its frame
    /// number (the first frame is 1) and name.
    extra_info: Option<(u64, &'static str)>,
    /// Bytes of every frame walked, info frame included, as the Xing and
    /// VBRI byte counts measure them.
    mpeg_bytes: u64,
    /// Where the last complete frame ends.
    end: u64,
    /// The last frame runs past the end of the audio: bytes present and
    /// bytes the frame needs.
    partial: Option<(u64, u64)>,
    /// The walk stopped before the end of the audio (damage it couldn't
    /// resync past, or free format).
    stopped_early: bool,
    /// Frames with a CRC, and how many of those fail it.
    crc_checked: u64,
    crc_failed: u64,
    /// Bitrate of the first audio frame, of the second, and whether every
    /// frame after the first matches the second.
    first_bitrate: Option<u32>,
    rest_bitrate: Option<u32>,
    rest_uniform: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoder {
    Lame,
    /// Lavf or Lavc, FFmpeg's writers.
    Ffmpeg,
    Other,
    /// The slot is zeros or cut off.
    Missing,
}

/// A Xing, Info, or VBRI header: what it says about the stream.
#[derive(Debug, Clone, Copy)]
struct InfoHeader {
    name: &'static str,
    /// Whether the encoder slot after the Xing fields names LAME, Lavf or
    /// Lavc, something else, or nothing.
    encoder: Encoder,
    frames: Option<u64>,
    bytes: Option<u64>,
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
    let mut walk = Walk {
        rest_uniform: true,
        end: start,
        ..Walk::default()
    };
    let mut buf = Vec::new();
    let mut buf_start = start;
    let mut pos = start;
    let mut samples = 0u64;
    // Frames seen, info frame included.
    let mut seen = 0u64;
    loop {
        if end.saturating_sub(pos) < 4 {
            break;
        }
        // Keep the whole next header, the side information after it, and a
        // Xing or VBRI header in the buffer (more of it for the first frame,
        // which holds a LAME tag).
        let need = if walk.first.is_none() { 256 } else { 64 };
        if pos + need > buf_start + buf.len() as u64 {
            buf = src.read_up_to(pos, CHUNK.min(usize::try_from(end - pos).unwrap_or(CHUNK)))?;
            buf_start = pos;
        }
        let at = usize::try_from(pos - buf_start).unwrap_or(usize::MAX);
        let Some(header) = buf.get(at..).and_then(parse_mpeg_header) else {
            if let Some(next) = resync(src, pos, end, walk.first)? {
                pos = next;
                continue;
            }
            walk.stopped_early = true;
            break;
        };
        if header.len == 0 {
            walk.free_format = true;
            walk.stopped_early = true;
            break;
        }
        seen += 1;
        let frame = &buf[at..];
        let mut is_info_frame = false;
        match walk.first {
            None => {
                walk.first = Some(header);
                if let Some(info) = info_header(frame, header) {
                    walk.info = Some(info);
                    walk.first_is_info = true;
                    walk.lame = lame_tag(frame, header).map(|tag| (pos, header.len, tag));
                    is_info_frame = true;
                }
            }
            Some(first) => {
                if walk.first_is_info {
                    // The first audio frame. The frame finder only accepts
                    // a first frame that chains into the audio, so the info
                    // frame is in the same format.
                    walk.first_is_info = false;
                    walk.first = Some(header);
                } else {
                    if (!first.same_stream(header) || first.mono != header.mono)
                        && walk.change.is_none()
                    {
                        walk.change = Some((samples, header));
                    }
                    if header.bitrate_kbps != first.bitrate_kbps {
                        walk.variable_bitrate = true;
                    }
                }
                if seen <= INFO_SEARCH_FRAMES
                    && walk.extra_info.is_none()
                    && let Some(extra) = info_header(frame, header)
                {
                    walk.extra_info = Some((seen, extra.name));
                }
            }
        }
        let next = pos + header.len;
        if next > end {
            // The last frame is cut short.
            walk.partial = Some((end - pos, header.len));
            walk.end = pos;
            break;
        }
        walk.mpeg_bytes += header.len;
        walk.end = next;
        if is_info_frame {
            pos = next;
            continue;
        }
        if header.layer == 3 && frame[1] & 1 == 0 {
            check_frame_crc(frame, header, &mut walk);
        }
        match walk.frames {
            0 => walk.first_bitrate = Some(header.bitrate_kbps),
            1 => walk.rest_bitrate = Some(header.bitrate_kbps),
            _ => walk.rest_uniform &= walk.rest_bitrate == Some(header.bitrate_kbps),
        }
        walk.frames += 1;
        samples += u64::from(header.samples());
        pos = next;
    }
    Ok(walk)
}

/// Checks the CRC-16 of a protected Layer III frame: it covers the last two
/// header bytes and the side information, and sits right after the header.
fn check_frame_crc(frame: &[u8], header: MpegHeader, walk: &mut Walk) {
    let side = header.side_info_len();
    let Some(covered) = frame.get(..6 + side) else {
        return;
    };
    let stored = u16::from_be_bytes([covered[4], covered[5]]);
    walk.crc_checked += 1;
    if mpeg_crc(&covered[2..4], &covered[6..]) != stored {
        walk.crc_failed += 1;
    }
}

/// The CRC-16 of MPEG audio (polynomial 0x8005, start value 0xFFFF, most
/// significant bit first) over `parts` in order.
fn mpeg_crc(head: &[u8], side_info: &[u8]) -> u16 {
    let mut crc = 0xFFFF_u16;
    for &byte in head.iter().chain(side_info) {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    crc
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

/// The Xing, Info, or VBRI header in an MPEG frame, if it has one.
fn info_header(frame: &[u8], header: MpegHeader) -> Option<InfoHeader> {
    if header.layer != 3 {
        return None;
    }
    let crc = if frame.get(1)? & 1 == 0 { 2 } else { 0 };
    let xing = 4 + crc + header.side_info_len();
    if let Some(tag) = frame.get(xing..xing + 8)
        && matches!(&tag[..4], b"Xing" | b"Info")
    {
        let flags = u32::from_be_bytes([tag[4], tag[5], tag[6], tag[7]]);
        let field = |at: usize| {
            let bytes = frame.get(xing + at..xing + at + 4)?;
            Some(u64::from(u32::from_be_bytes(bytes.try_into().ok()?)))
        };
        // Bit 0: the frame count is present. Bit 1: the byte count follows
        // it, or comes first when the frame count is left out.
        let frames = (flags & 1 != 0).then(|| field(8)).flatten();
        let bytes_at = if flags & 1 != 0 { 12 } else { 8 };
        let bytes = (flags & 2 != 0).then(|| field(bytes_at)).flatten();
        // The encoder name follows whichever of frames, bytes, a 100-byte
        // table of contents, and quality are present.
        let mut slot = 8;
        for (bit, len) in [(1, 4), (2, 4), (4, 100), (8, 4)] {
            if flags & bit != 0 {
                slot += len;
            }
        }
        let encoder = match frame.get(xing + slot..xing + slot + 4) {
            Some(b"LAME") => Encoder::Lame,
            Some(b"Lavf" | b"Lavc") => Encoder::Ffmpeg,
            Some(name) if name.iter().all(|b| *b == 0) => Encoder::Missing,
            Some(_) => Encoder::Other,
            None => Encoder::Missing,
        };
        return Some(InfoHeader {
            encoder,
            name: if &tag[..4] == b"Xing" { "Xing" } else { "Info" },
            frames,
            bytes,
        });
    }
    let vbri = frame.get(36..54)?;
    (&vbri[..4] == b"VBRI").then(|| InfoHeader {
        encoder: Encoder::Other,
        name: "VBRI",
        frames: Some(u64::from(u32::from_be_bytes([
            vbri[14], vbri[15], vbri[16], vbri[17],
        ]))),
        bytes: Some(u64::from(u32::from_be_bytes([
            vbri[10], vbri[11], vbri[12], vbri[13],
        ]))),
    })
}

/// "MPEG-1 at 44.1 kHz", for saying how two headers differ.
fn describe(header: MpegHeader) -> String {
    let version = ["MPEG-1", "MPEG-2", "MPEG-2.5"][usize::from(header.version.min(2))];
    format!(
        "{version} Layer {} at {} kHz",
        header.layer,
        f64::from(header.sample_rate) / 1000.0
    )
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
        let what = if first.same_stream(changed) {
            format!(
                "switches from {} to {}",
                if first.mono { "mono" } else { "stereo" },
                if changed.mono { "mono" } else { "stereo" }
            )
        } else {
            format!(
                "changes from {} Hz to {} Hz (or changes MPEG version)",
                first.sample_rate, changed.sample_rate
            )
        };
        out.add(
            ImportIssue::StreamChanges,
            format!(
                "the stream {what} at {}, as joined files do",
                clock(at, first.sample_rate)
            ),
        );
    }
    let samples = u64::from(first.samples());
    let mut length_reported = false;
    match walk.info.and_then(|info| info.frames) {
        Some(stated) => {
            let slack = FRAME_SLACK.max(stated / 200);
            if walk.frames + slack < stated {
                length_reported = true;
                out.add(
                    ImportIssue::Truncated,
                    format!(
                        "the header says {}, but the frames stop at {}",
                        clock(stated * samples, first.sample_rate),
                        clock(walk.frames * samples, first.sample_rate)
                    ),
                );
            } else if walk.frames > stated + slack {
                length_reported = true;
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
        None if walk.info.is_none() && walk.variable_bitrate => out.add(
            ImportIssue::UnknownLength,
            "variable bitrate with no Xing or VBRI header, so apps that estimate the length from the first frame show the wrong length and seek to the wrong place",
        ),
        None => {}
    }
    report_info(walk, length_reported, out);
    report_frames(walk, first, out);
}

/// The Xing, Info, or VBRI header against the stream it heads.
fn report_info(walk: &Walk, length_reported: bool, out: &mut Findings) {
    if let Some(info) = walk.info
        && info.name != "VBRI"
        && matches!(info.encoder, Encoder::Ffmpeg | Encoder::Missing)
        && let Some(first) = walk.first
    {
        let who = if info.encoder == Encoder::Ffmpeg {
            "written by FFmpeg (Lavf or Lavc)"
        } else {
            "with no encoder named"
        };
        out.add(
            ImportIssue::AmbiguousFirstFrame,
            format!(
                "the first frame is an {} frame {who}; Traktor counts it as audio and Rekordbox skips it, so cue points and beatgrids sit {} ms apart between the two apps. DJ apps still import the file",
                info.name,
                u64::from(first.samples()) * 1000 / u64::from(first.sample_rate)
            ),
        );
    }
    if let Some((frame, name)) = walk.extra_info {
        let detail = match walk.info {
            Some(info) => format!(
                "a second {name} header in frame {frame}, after the {} header in the first",
                info.name
            ),
            None => format!(
                "a {name} header in frame {frame} instead of the first frame, where readers look for it"
            ),
        };
        out.add(ImportIssue::BadInfoHeader, detail);
    }
    // A byte count that is off by a few frames follows from a cut or
    // padded file, which the frame count and tail checks already report.
    if let Some(info) = walk.info
        && let Some(stated) = info.bytes
        && !length_reported
        && walk.partial.is_none()
    {
        let slack = BYTES_SLACK_FRAMES * walk.first.map_or(0, |f| f.len);
        if stated.abs_diff(walk.mpeg_bytes) > slack {
            out.add(
                ImportIssue::BadInfoHeader,
                format!(
                    "the {} header says the audio is {} bytes, but the frames add up to {}",
                    info.name, stated, walk.mpeg_bytes
                ),
            );
        }
    }
}

/// Frames' worth of difference allowed between a header's byte count and
/// the frames walked.
const BYTES_SLACK_FRAMES: u64 = 2;

fn report_frames(walk: &Walk, first: MpegHeader, out: &mut Findings) {
    if walk.crc_failed > 0 {
        out.add(
            ImportIssue::AudioChecksum,
            format!(
                "{} of {} checksummed frames fail their own CRC",
                walk.crc_failed, walk.crc_checked
            ),
        );
    }
    if walk.frames < MIN_FRAMES && !walk.stopped_early {
        out.add(
            ImportIssue::UnusualFormat,
            format!(
                "only {} audio {} ({}), too few for a reader to recognise as MPEG audio",
                walk.frames,
                if walk.frames == 1 { "frame" } else { "frames" },
                clock(walk.frames * u64::from(first.samples()), first.sample_rate)
            ),
        );
    }
    if walk.frames >= MIN_FRAMES
        && walk.rest_uniform
        && let (Some(head), Some(rest)) = (walk.first_bitrate, walk.rest_bitrate)
        && head != rest
    {
        out.add(
            ImportIssue::UnusualFormat,
            format!("the first frame is {head} kbps but every other frame is {rest} kbps"),
        );
    }
}

/// Bytes searched past the last frame for another stream.
const SECOND_STREAM_WINDOW: usize = 64 * 1024;

/// What sits between the last complete frame and the trailing tags: a cut
/// frame, a Lyrics3 v1 tag, another MPEG stream, or bytes that belong to
/// nothing. The payload hash counts all of these as audio.
fn check_after_audio(
    src: &mut Source<File>,
    walk: &Walk,
    first: MpegHeader,
    audio_end: u64,
    out: &mut Findings,
) -> Result<(), PayloadError> {
    let left = audio_end.saturating_sub(walk.end);
    if walk.free_format || left == 0 {
        return Ok(());
    }
    if let Some((have, needed)) = walk.partial {
        out.add(
            ImportIssue::TrailingJunk,
            format!("the last audio frame is cut short ({have} of its {needed} bytes)"),
        );
        return Ok(());
    }
    // Lyrics3 v1 has no length, so the payload hash can't strip it.
    let lookback = left.min(LYRICS3V1_MAX);
    let tail = src.read_up_to(audio_end - lookback, usize::try_from(lookback).unwrap_or(0))?;
    if tail.ends_with(b"LYRICSEND") && tail.windows(11).any(|w| w == b"LYRICSBEGIN") {
        out.add(
            ImportIssue::LyricsTag,
            "an old Lyrics3 tag after the audio, which many readers don't know and some mistake for audio",
        );
        return Ok(());
    }
    let window = src.read_up_to(
        walk.end,
        usize::try_from(left.min(SECOND_STREAM_WINDOW as u64)).unwrap_or(0),
    )?;
    if let Some(at) = second_stream(&window, first) {
        out.add(
            ImportIssue::StreamChanges,
            format!(
                "a second MPEG stream ({}) starts {at} bytes after the first one ends",
                describe(parse_mpeg_header(&window[at..]).unwrap_or(first))
            ),
        );
        return Ok(());
    }
    let zeros = window.iter().all(|b| *b == 0);
    out.add(
        ImportIssue::TrailingJunk,
        format!(
            "{left} bytes of {} after the last audio frame, inside the audio as far as a strict reader can tell",
            if zeros { "zeros" } else { "unexplained data" }
        ),
    );
    Ok(())
}

/// Where in `window` a run of frames in a different format starts.
fn second_stream(window: &[u8], first: MpegHeader) -> Option<usize> {
    (0..window.len().saturating_sub(4)).find(|&i| {
        let Some(head) = parse_mpeg_header(&window[i..]) else {
            return false;
        };
        if head.len == 0 || first.same_stream(head) {
            return false;
        }
        // Three frames in a row, each where the last ends.
        let mut at = i;
        (0..3).all(|_| {
            let Some(h) = window.get(at..).and_then(parse_mpeg_header) else {
                return false;
            };
            at += usize::try_from(h.len).unwrap_or(usize::MAX).max(1);
            h.len != 0 && head.same_stream(h)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::mpeg_crc;

    #[test]
    fn crc_matches_the_published_check_value() {
        // CRC-16/CMS (polynomial 0x8005, start 0xFFFF, no reflection, no
        // final xor) has the catalogued check value 0xAEE7 for "123456789".
        assert_eq!(mpeg_crc(b"12345", b"6789"), 0xAEE7);
    }
}
