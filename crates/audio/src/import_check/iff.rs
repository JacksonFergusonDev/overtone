//! WAV (RIFF) and AIFF: the format chunk, header sizes, a data chunk cut
//! short, and the ID3 chunk.

use std::fs::File;

use overtone_model::ImportIssue;

use super::{Findings, clock, megabytes};
use crate::hash::source::{PayloadError, Source, u32_be, u32_le};

const WAV: &str = "WAV";
const AIFF: &str = "AIFF";
/// Largest ID3 chunk read for inspection.
const MAX_TAG_BYTES: u64 = 64 * 1024 * 1024;

/// One chunk as found, with its claimed and available size.
struct Chunk {
    id: [u8; 4],
    body: u64,
    claimed: u64,
}

/// Lists chunks from byte 12. Stops at a chunk that runs past the end of
/// the file and returns it last, so the caller can tell what was cut off.
fn chunks(src: &mut Source<File>, little_endian: bool) -> Result<Vec<Chunk>, PayloadError> {
    let container = if little_endian { WAV } else { AIFF };
    let mut found = Vec::new();
    let mut pos = 12;
    while src.len().saturating_sub(pos) >= 8 {
        let header: [u8; 8] = src.array_at(container, pos)?;
        let size = if little_endian {
            u32_le(&header[4..8])
        } else {
            u32_be(&header[4..8])
        };
        let mut id = [0; 4];
        id.copy_from_slice(&header[..4]);
        let body = pos + 8;
        let claimed = u64::from(size);
        found.push(Chunk { id, body, claimed });
        let next = body.saturating_add(claimed).saturating_add(claimed & 1);
        if next > src.len() {
            break;
        }
        pos = next;
    }
    Ok(found)
}

fn id_name(id: [u8; 4]) -> String {
    String::from_utf8_lossy(&id).trim_end().to_owned()
}

fn check_id3(
    src: &mut Source<File>,
    chunk: &Chunk,
    out: &mut Findings,
) -> Result<(), PayloadError> {
    let available = src
        .len()
        .saturating_sub(chunk.body)
        .min(chunk.claimed)
        .min(MAX_TAG_BYTES);
    let bytes = src.read_up_to(chunk.body, usize::try_from(available).unwrap_or(0))?;
    if let Some(claimed) = crate::hash::tag_blocks::id3v2_len(&bytes)
        && claimed > chunk.claimed
    {
        out.add(
            ImportIssue::DamagedTag,
            format!(
                "the ID3 tag claims {claimed} bytes but its chunk holds {}",
                chunk.claimed
            ),
        );
    }
    super::id3::inspect_tag(&bytes, out);
    Ok(())
}

/// A `LIST` chunk must start with a four-byte list type; ffmpeg refuses
/// to open a file with a shorter one.
fn check_lists(list: &[Chunk], out: &mut Findings) {
    if let Some(short) = list.iter().find(|c| &c.id == b"LIST" && c.claimed < 4) {
        out.add(
            ImportIssue::DamagedTag,
            format!(
                "a LIST chunk of {} bytes, too short to hold anything; ffmpeg refuses to open the file",
                short.claimed
            ),
        );
    }
}

/// Reports a data chunk claiming more than the file holds.
fn report_cut(chunk: &Chunk, file_len: u64, bytes_per_second: u64, out: &mut Findings) {
    let available = file_len.saturating_sub(chunk.body);
    if bytes_per_second == 0 {
        out.add(
            ImportIssue::Truncated,
            format!(
                "the {} chunk claims {} but the file ends after {}",
                id_name(chunk.id),
                megabytes(chunk.claimed),
                megabytes(available)
            ),
        );
        return;
    }
    let missing = (chunk.claimed - available) / bytes_per_second;
    out.add(
        ImportIssue::Truncated,
        format!(
            "the audio stops {} before the end the header gives ({} of {} present)",
            clock(missing, 1),
            clock(available / bytes_per_second, 1),
            clock(chunk.claimed / bytes_per_second, 1)
        ),
    );
}

pub(super) fn check_wav(src: &mut Source<File>, out: &mut Findings) -> Result<(), PayloadError> {
    let head: [u8; 8] = src.array_at(WAV, 0)?;
    if &head[..4] != b"RIFF" {
        out.add(
            ImportIssue::UnusualFormat,
            "an RF64 or BW64 WAV, which few DJ apps read",
        );
        return Ok(());
    }
    let list = chunks(src, true)?;
    let Some(fmt) = list.iter().find(|c| &c.id == b"fmt ") else {
        out.add(
            ImportIssue::Unreadable,
            "no fmt chunk, so the format is unknown",
        );
        return Ok(());
    };
    let fields = src.read_up_to(fmt.body, usize::try_from(fmt.claimed.min(40)).unwrap_or(0))?;
    if fields.len() < 16 {
        out.add(ImportIssue::Unreadable, "the fmt chunk is too short");
        return Ok(());
    }
    let mut tag = u16::from_le_bytes([fields[0], fields[1]]);
    let channels = u16::from_le_bytes([fields[2], fields[3]]);
    let rate = u32_le(&fields[4..8]);
    let byte_rate = u64::from(u32_le(&fields[8..12]));
    let bits = u16::from_le_bytes([fields[14], fields[15]]);
    if tag == 0xFFFE && fields.len() >= 26 {
        // WAVE_FORMAT_EXTENSIBLE: the sub-format GUID starts with the tag.
        tag = u16::from_le_bytes([fields[24], fields[25]]);
    }
    match tag {
        1 if !matches!(bits, 16 | 24) => out.add(
            ImportIssue::UnusualFormat,
            format!("{bits}-bit WAV; DJ apps read 16 and 24-bit"),
        ),
        1 => {}
        3 => out.add(
            ImportIssue::UnusualFormat,
            format!("{bits}-bit floating-point WAV, which Rekordbox and many players don't read"),
        ),
        0x50 | 0x55 => out.add(
            ImportIssue::WrongExtension,
            "MP3 audio inside a WAV wrapper; DJ apps expect PCM in a .wav file",
        ),
        other => out.add(
            ImportIssue::UnusualFormat,
            format!("compressed WAV (format tag {other:#06x}); DJ apps expect PCM"),
        ),
    }
    if channels > 2 {
        out.add(
            ImportIssue::UnusualFormat,
            format!("{channels} channels; DJ apps read mono and stereo"),
        );
    } else if rate == 0 || rate > 192_000 {
        out.add(
            ImportIssue::UnusualFormat,
            format!("a sample rate of {rate} Hz"),
        );
    }

    let Some(data) = list.iter().find(|c| &c.id == b"data") else {
        match list.last() {
            Some(last) if last.body + last.claimed > src.len() => out.add(
                ImportIssue::Truncated,
                format!(
                    "the file ends inside the {} chunk, before any audio",
                    id_name(last.id)
                ),
            ),
            _ => out.add(ImportIssue::Unreadable, "no data chunk"),
        }
        return Ok(());
    };
    if data.body + data.claimed > src.len() {
        report_cut(data, src.len(), byte_rate, out);
    } else if let Some(last) = list.last().filter(|c| c.body + c.claimed > src.len()) {
        out.add(
            ImportIssue::Truncated,
            format!(
                "the file ends inside the {} chunk after the audio",
                id_name(last.id)
            ),
        );
    }
    let riff_size = u64::from(u32_le(&head[4..8]));
    if riff_size == 0 || riff_size == u64::from(u32::MAX) {
        out.add(
            ImportIssue::LengthMismatch,
            "the RIFF header's size isn't filled in, as streaming tools leave it",
        );
    } else if riff_size + 8 > src.len() && !out.has(ImportIssue::Truncated) {
        out.add(
            ImportIssue::LengthMismatch,
            format!(
                "the RIFF header claims {} bytes, but the file has {}",
                riff_size + 8,
                src.len()
            ),
        );
    }
    check_lists(&list, out);
    for chunk in list.iter().filter(|c| matches!(&c.id, b"id3 " | b"ID3 ")) {
        check_id3(src, chunk, out)?;
    }
    Ok(())
}

/// An 80-bit IEEE extended float, as AIFF stores the sample rate.
fn extended_to_u32(bytes: &[u8]) -> u32 {
    let exponent = i32::from(u16::from_be_bytes([bytes[0] & 0x7F, bytes[1]])) - 16383;
    let mut mantissa = [0u8; 8];
    mantissa.copy_from_slice(&bytes[2..10]);
    let mantissa = u64::from_be_bytes(mantissa);
    if !(0..=31).contains(&exponent) {
        return 0;
    }
    u32::try_from(mantissa >> (63 - exponent)).unwrap_or(0)
}

pub(super) fn check_aiff(src: &mut Source<File>, out: &mut Findings) -> Result<(), PayloadError> {
    let head: [u8; 12] = src.array_at(AIFF, 0)?;
    let aifc = &head[8..12] == b"AIFC";
    let list = chunks(src, false)?;
    let Some(comm) = list.iter().find(|c| &c.id == b"COMM") else {
        out.add(
            ImportIssue::Unreadable,
            "no COMM chunk, so the format is unknown",
        );
        return Ok(());
    };
    let fields = src.read_up_to(
        comm.body,
        usize::try_from(comm.claimed.min(22)).unwrap_or(0),
    )?;
    if fields.len() < 18 {
        out.add(ImportIssue::Unreadable, "the COMM chunk is too short");
        return Ok(());
    }
    let channels = u16::from_be_bytes([fields[0], fields[1]]);
    let frames = u64::from(u32_be(&fields[2..6]));
    let bits = u16::from_be_bytes([fields[6], fields[7]]);
    let rate = extended_to_u32(&fields[8..18]);
    let compression = fields.get(18..22).unwrap_or(b"NONE");
    if aifc {
        match compression {
            b"NONE" | b"sowt" | b"twos" => {}
            b"fl32" | b"FL32" | b"fl64" | b"FL64" => out.add(
                ImportIssue::UnusualFormat,
                "floating-point AIFF, which many DJ apps don't read",
            ),
            other => out.add(
                ImportIssue::UnusualFormat,
                format!(
                    "compressed AIFF-C ({}); DJ apps expect PCM",
                    String::from_utf8_lossy(other)
                ),
            ),
        }
    }
    if !matches!(bits, 16 | 24) && !out.has(ImportIssue::UnusualFormat) {
        out.add(
            ImportIssue::UnusualFormat,
            format!("{bits}-bit AIFF; DJ apps read 16 and 24-bit"),
        );
    }
    if channels > 2 {
        out.add(
            ImportIssue::UnusualFormat,
            format!("{channels} channels; DJ apps read mono and stereo"),
        );
    }
    let frame_bytes = u64::from(channels) * u64::from(bits).div_ceil(8);
    let bytes_per_second = frame_bytes * u64::from(rate);
    let Some(ssnd) = list.iter().find(|c| &c.id == b"SSND") else {
        match list.last() {
            Some(last) if last.body + last.claimed > src.len() => out.add(
                ImportIssue::Truncated,
                format!(
                    "the file ends inside the {} chunk, before any audio",
                    id_name(last.id)
                ),
            ),
            _ => out.add(ImportIssue::Unreadable, "no SSND chunk"),
        }
        return Ok(());
    };
    if ssnd.body + ssnd.claimed > src.len() {
        report_cut(ssnd, src.len(), bytes_per_second, out);
    } else if frame_bytes > 0 && rate > 0 && compression != b"fl32" {
        let offset = u64::from(u32_be(&src.array_at::<4>(AIFF, ssnd.body)?));
        let sample_bytes = ssnd.claimed.saturating_sub(8 + offset);
        let held = sample_bytes / frame_bytes;
        if held + 1 < frames {
            out.add(
                ImportIssue::Truncated,
                format!(
                    "COMM says {}, but SSND holds {}",
                    clock(frames, rate),
                    clock(held, rate)
                ),
            );
        } else if held > frames + 1 {
            out.add(
                ImportIssue::LengthMismatch,
                format!(
                    "COMM says {}, but SSND holds {}",
                    clock(frames, rate),
                    clock(held, rate)
                ),
            );
        }
    }
    for chunk in list.iter().filter(|c| matches!(&c.id, b"ID3 " | b"id3 ")) {
        check_id3(src, chunk, out)?;
    }
    Ok(())
}
