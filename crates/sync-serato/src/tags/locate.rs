//! Finds Serato's tag bytes inside an audio file, per container.
//!
//! This is deliberately more forgiving than the strict walkers in
//! `overtone_audio::tags::raw`, which refuse any file they can't account for
//! byte by byte (unsynchronisation, odd chunk layouts, duplicate ID3 chunks)
//! because they guard writes. Reading cues doesn't need that, and a refusal
//! there would hide a DJ's cues. Each container yields the same thing: the
//! "GEOB form" of each tag, meaning the bytes an ID3 `GEOB` frame holds
//! (`01 01` plus base64 for Markers2, the binary table for the others).
//!
//! - MP3, and the `ID3 ` chunk of WAV and AIFF: `GEOB` frames described as
//!   `Serato Markers2`, `Serato Markers_`, `Serato BeatGrid`.
//! - FLAC: base64 `SERATO_MARKERS_V2` and `SERATO_BEATGRID` Vorbis comments
//!   wrapping a MIME header and the GEOB form.
//! - MP4: `----:com.serato.dj:markersv2`, `markers`, `beatgrid` atoms with
//!   the same base64 wrapping.
//!
//! Ogg Vorbis stores the tags differently and isn't read.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::b64::{StrayChar, decode_lenient};
use super::{Container, TagError};
use crate::SeratoError;

/// Tag bytes, or why they couldn't be extracted, per tag.
type Slot = Option<Result<Vec<u8>, TagError>>;

/// The three tags, as found.
#[derive(Default)]
pub(super) struct RawTags {
    pub markers2: Slot,
    pub markers: Slot,
    pub beatgrid: Slot,
}

const MARKERS2: &str = "Serato Markers2";
const MARKERS: &str = "Serato Markers_";
const BEATGRID: &str = "Serato BeatGrid";
const MIME: &[u8] = b"application/octet-stream";
/// No tag block in a real file comes near this; it bounds allocation on
/// corrupt sizes.
const MAX_BLOCK: u64 = 64 * 1024 * 1024;

pub(super) fn read_raw(path: &Path) -> Result<(Container, RawTags), SeratoError> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut head = [0u8; 12];
    let got = read_up_to(&mut file, &mut head)?;
    let head = &head[..got];
    let container = sniff(&mut file, head, len)?;
    let raw = match container {
        Container::Mp3 => {
            let tag = if head.starts_with(b"ID3") {
                read_id3_at(&mut file, 0, len)?
            } else {
                None
            };
            from_id3(tag.as_deref())
        }
        Container::Flac => from_flac(&mut file, len)?,
        Container::Wav | Container::Aiff => from_iff(&mut file, len, container == Container::Aiff)?,
        Container::Mp4 => from_mp4(&mut file, len)?,
    };
    Ok((container, raw))
}

fn read_up_to(file: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = file.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

fn sniff(file: &mut File, head: &[u8], len: u64) -> Result<Container, SeratoError> {
    if head.starts_with(b"fLaC") {
        return Ok(Container::Flac);
    }
    if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        return Ok(Container::Wav);
    }
    if head.len() >= 12 && &head[..4] == b"FORM" && matches!(&head[8..12], b"AIFF" | b"AIFC") {
        return Ok(Container::Aiff);
    }
    if head.len() >= 8 && &head[4..8] == b"ftyp" {
        return Ok(Container::Mp4);
    }
    if head.starts_with(b"ID3") {
        // A FLAC file with a leading ID3 tag is still FLAC.
        if let Some(tag_len) = id3_total_len(head) {
            file.seek(SeekFrom::Start(tag_len))?;
            let mut magic = [0u8; 4];
            if tag_len + 4 <= len && read_up_to(file, &mut magic)? == 4 && &magic == b"fLaC" {
                return Ok(Container::Flac);
            }
        }
        return Ok(Container::Mp3);
    }
    if head.len() >= 2 && head[0] == 0xff && head[1] & 0xe0 == 0xe0 {
        return Ok(Container::Mp3);
    }
    Err(SeratoError::InvalidFormat(
        "not an MP3, FLAC, WAV, AIFF, or MP4 file".into(),
    ))
}

// ---------------------------------------------------------------- ID3v2

fn synchsafe(bytes: &[u8]) -> Option<u32> {
    if bytes.len() < 4 || bytes.iter().any(|b| b & 0x80 != 0) {
        return None;
    }
    Some(bytes.iter().fold(0, |acc, b| (acc << 7) | u32::from(*b)))
}

/// Header plus body length of the ID3v2 tag whose header is in `head`.
fn id3_total_len(head: &[u8]) -> Option<u64> {
    if head.len() < 10 || &head[..3] != b"ID3" {
        return None;
    }
    let size = synchsafe(&head[6..10])?;
    let footer = if head[5] & 0x10 != 0 { 10 } else { 0 };
    Some(10 + u64::from(size) + footer)
}

fn read_id3_at(file: &mut File, offset: u64, len: u64) -> Result<Option<Vec<u8>>, SeratoError> {
    file.seek(SeekFrom::Start(offset))?;
    let mut header = [0u8; 10];
    if read_up_to(file, &mut header)? < 10 {
        return Ok(None);
    }
    let Some(total) = id3_total_len(&header) else {
        return Ok(None);
    };
    let total = total.min(len.saturating_sub(offset));
    if total > MAX_BLOCK {
        return Err(SeratoError::InvalidFormat(format!(
            "the ID3v2 tag claims {total} bytes"
        )));
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut tag = vec![0u8; usize::try_from(total).unwrap_or(0)];
    file.read_exact(&mut tag)?;
    Ok(Some(tag))
}

fn from_id3(tag: Option<&[u8]>) -> RawTags {
    let mut raw = RawTags::default();
    let Some(tag) = tag else { return raw };
    match geob_frames(tag) {
        Ok(frames) => {
            for (description, data) in frames {
                let slot = match description.as_str() {
                    MARKERS2 => &mut raw.markers2,
                    MARKERS => &mut raw.markers,
                    BEATGRID => &mut raw.beatgrid,
                    _ => continue,
                };
                // Serato writes one of each; a repeat is a corrupt copy.
                if slot.is_none() {
                    *slot = Some(Ok(data));
                }
            }
        }
        Err(message) => {
            // Unknown which tags exist, so report once under Markers2.
            raw.markers2 = Some(Err(TagError::new("ID3v2", message)));
        }
    }
    raw
}

fn remove_unsync(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        out.push(data[i]);
        if data[i] == 0xff && data.get(i + 1) == Some(&0) {
            i += 1;
        }
        i += 1;
    }
    out
}

/// The `(description, data)` of every readable `GEOB` frame in an ID3v2 tag.
fn geob_frames(tag: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let major = *tag.get(3).ok_or("truncated ID3v2 header")?;
    let flags = *tag.get(5).ok_or("truncated ID3v2 header")?;
    if !(3..=4).contains(&major) {
        return Err(format!("ID3v2.{major} is not supported"));
    }
    let mut body: Vec<u8> = tag.get(10..).unwrap_or(&[]).to_vec();
    // v2.3 frame sizes don't count the bytes unsynchronisation inserted, but
    // v2.4 sizes do, so there it is removed from each frame.
    let tag_unsynced = flags & 0x80 != 0;
    if tag_unsynced && major == 3 {
        body = remove_unsync(&body);
    }
    let mut pos = 0usize;
    if flags & 0x40 != 0 {
        // Extended header: v2.4 sizes include themselves, v2.3 sizes don't.
        let size = if major == 4 {
            synchsafe(body.get(..4).ok_or("truncated extended header")?).map(|s| s as usize)
        } else {
            body.get(..4).and_then(|b| {
                4usize.checked_add(u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
            })
        };
        pos = size.ok_or("invalid extended header")?;
    }
    let mut out = Vec::new();
    while body.len().saturating_sub(pos) >= 10 {
        let id = &body[pos..pos + 4];
        if id[0] == 0 {
            break; // padding
        }
        let raw_size = [body[pos + 4], body[pos + 5], body[pos + 6], body[pos + 7]];
        let plain = u32::from_be_bytes(raw_size) as usize;
        let size = if major == 4 {
            // Some v2.4 writers use plain sizes; take whichever fits.
            match synchsafe(&raw_size) {
                Some(s)
                    if pos
                        .checked_add(10)
                        .and_then(|p| p.checked_add(s as usize))
                        .is_some_and(|e| e <= body.len()) =>
                {
                    s as usize
                }
                _ => plain,
            }
        } else {
            plain
        };
        let fflags = body[pos + 9];
        let start = pos + 10;
        let Some(end) = start.checked_add(size).filter(|e| *e <= body.len()) else {
            break; // truncated tag: use what came before
        };
        pos = end;
        if id != b"GEOB" {
            continue;
        }
        let (compressed, encrypted, unsynced, has_length, grouped) = if major == 4 {
            (
                fflags & 0x08 != 0,
                fflags & 0x04 != 0,
                tag_unsynced || fflags & 0x02 != 0,
                fflags & 0x01 != 0,
                fflags & 0x40 != 0,
            )
        } else {
            (
                fflags & 0x80 != 0,
                fflags & 0x40 != 0,
                false,
                false,
                fflags & 0x20 != 0,
            )
        };
        if compressed || encrypted {
            continue;
        }
        let mut frame = &body[start..end];
        if grouped {
            frame = frame.get(1..).unwrap_or(&[]);
        }
        if has_length {
            frame = frame.get(4..).unwrap_or(&[]);
        }
        let owned;
        if unsynced {
            owned = remove_unsync(frame);
            frame = &owned;
        }
        if let Some(parsed) = parse_geob(frame) {
            out.push(parsed);
        }
    }
    Ok(out)
}

/// Splits a `GEOB` body into its description and data.
fn parse_geob(frame: &[u8]) -> Option<(String, Vec<u8>)> {
    let encoding = *frame.first()?;
    let wide = matches!(encoding, 1 | 2);
    let mut pos = 1;
    let mime_end = frame[pos..].iter().position(|b| *b == 0)?;
    pos += mime_end + 1;
    let (_filename, next) = terminated(frame, pos, wide)?;
    let (description, next) = terminated(frame, next, wide)?;
    Some((decode_text(description, encoding), frame[next..].to_vec()))
}

/// The bytes up to the string terminator at or after `pos`, and the position after it.
fn terminated(frame: &[u8], pos: usize, wide: bool) -> Option<(&[u8], usize)> {
    let rest = frame.get(pos..)?;
    if wide {
        let mut i = 0;
        while i + 1 < rest.len() {
            if rest[i] == 0 && rest[i + 1] == 0 {
                return Some((&rest[..i], pos + i + 2));
            }
            i += 2;
        }
        None
    } else {
        let end = rest.iter().position(|b| *b == 0)?;
        Some((&rest[..end], pos + end + 1))
    }
}

fn decode_text(bytes: &[u8], encoding: u8) -> String {
    match encoding {
        0 => bytes.iter().map(|b| char::from(*b)).collect(),
        1 | 2 => {
            let (big, rest) = match bytes {
                [0xff, 0xfe, rest @ ..] => (false, rest),
                [0xfe, 0xff, rest @ ..] => (true, rest),
                _ => (encoding == 2, bytes),
            };
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| {
                    if big {
                        u16::from_be_bytes(*c)
                    } else {
                        u16::from_le_bytes(*c)
                    }
                })
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

// ---------------------------------------------------------------- WAV, AIFF

fn from_iff(file: &mut File, len: u64, big_endian: bool) -> Result<RawTags, SeratoError> {
    let mut offset = 12u64;
    let mut raw = RawTags::default();
    for _ in 0..4096 {
        if offset + 8 > len {
            break;
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut header = [0u8; 8];
        file.read_exact(&mut header)?;
        let size_bytes = [header[4], header[5], header[6], header[7]];
        let size = u64::from(if big_endian {
            u32::from_be_bytes(size_bytes)
        } else {
            u32::from_le_bytes(size_bytes)
        });
        let data_start = offset + 8;
        let size = size.min(len.saturating_sub(data_start));
        if header[..4].eq_ignore_ascii_case(b"ID3 ")
            && let Some(tag) = read_id3_at(file, data_start, data_start + size)?
        {
            let found = from_id3(Some(&tag));
            raw.markers2 = raw.markers2.or(found.markers2);
            raw.markers = raw.markers.or(found.markers);
            raw.beatgrid = raw.beatgrid.or(found.beatgrid);
        }
        offset = data_start + size + (size & 1);
    }
    Ok(raw)
}

// ---------------------------------------------------------------- FLAC

fn from_flac(file: &mut File, len: u64) -> Result<RawTags, SeratoError> {
    let mut start = 0u64;
    let mut head = [0u8; 10];
    file.seek(SeekFrom::Start(0))?;
    if read_up_to(file, &mut head)? == 10
        && let Some(prefix) = id3_total_len(&head)
    {
        start = prefix;
    }
    let mut pos = start + 4;
    let mut raw = RawTags::default();
    for _ in 0..1024 {
        if pos + 4 > len {
            break;
        }
        file.seek(SeekFrom::Start(pos))?;
        let mut header = [0u8; 4];
        file.read_exact(&mut header)?;
        let last = header[0] & 0x80 != 0;
        let kind = header[0] & 0x7f;
        let size = u64::from(u32::from_be_bytes([0, header[1], header[2], header[3]]));
        let body_start = pos + 4;
        if kind == 4 {
            if size > MAX_BLOCK || body_start + size > len {
                return Err(SeratoError::InvalidFormat(
                    "the FLAC VORBIS_COMMENT block is cut off".into(),
                ));
            }
            let mut body = vec![0u8; usize::try_from(size).unwrap_or(0)];
            file.read_exact(&mut body)?;
            for (key, value) in vorbis_entries(&body) {
                if key.eq_ignore_ascii_case("SERATO_MARKERS_V2") {
                    raw.markers2 = raw
                        .markers2
                        .or_else(|| Some(unwrap_encoded(value, MARKERS2)));
                } else if key.eq_ignore_ascii_case("SERATO_BEATGRID") {
                    raw.beatgrid = raw
                        .beatgrid
                        .or_else(|| Some(unwrap_encoded(value, BEATGRID)));
                }
            }
        }
        if last {
            break;
        }
        pos = body_start + size;
    }
    Ok(raw)
}

/// `(key, value)` for each `key=value` entry, stopping quietly at truncation.
fn vorbis_entries(body: &[u8]) -> Vec<(String, &[u8])> {
    let read_len = |at: usize| {
        let end = at.checked_add(4)?;
        let b = body.get(at..end)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let mut out = Vec::new();
    let Some(vendor) = read_len(0) else {
        return out;
    };
    let Some(count_at) = 4usize.checked_add(vendor) else {
        return out;
    };
    let Some(count) = read_len(count_at) else {
        return out;
    };
    let Some(mut pos) = count_at.checked_add(4) else {
        return out;
    };
    for _ in 0..count {
        let Some(len) = read_len(pos) else { break };
        let Some(entry_start) = pos.checked_add(4) else {
            break;
        };
        let Some(entry_end) = entry_start.checked_add(len) else {
            break;
        };
        let Some(entry) = body.get(entry_start..entry_end) else {
            break;
        };
        pos = entry_end;
        if let Some(eq) = entry.iter().position(|b| *b == b'=') {
            out.push((
                String::from_utf8_lossy(&entry[..eq]).into_owned(),
                &entry[eq + 1..],
            ));
        }
    }
    out
}

/// Decodes the base64 wrapping used by FLAC and MP4 and strips its MIME
/// header, leaving the GEOB form.
fn unwrap_encoded(text: &[u8], description: &str) -> Result<Vec<u8>, TagError> {
    let err = |m: String| TagError::new(description, m);
    let decoded = decode_lenient(text, StrayChar::DropLast).map_err(&err)?;
    let rest = decoded
        .strip_prefix(MIME)
        .and_then(|r| r.strip_prefix(&[0]))
        .ok_or_else(|| err("the decoded data lacks the application/octet-stream header".into()))?;
    let mut parts = rest.splitn(3, |b| *b == 0);
    let (_filename, found, data) = (parts.next(), parts.next(), parts.next());
    let (Some(found), Some(data)) = (found, data) else {
        return Err(err("the decoded header is cut off".into()));
    };
    if found != description.as_bytes() {
        return Err(err(format!(
            "the decoded header names {:?}",
            String::from_utf8_lossy(found)
        )));
    }
    Ok(data.to_vec())
}

// ---------------------------------------------------------------- MP4

/// `(kind, body)` for each atom in `buf`; stops at the first malformed size.
fn atoms(buf: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= buf.len() {
        let size32 = u32::from_be_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]);
        let kind = [buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]];
        let (header, size) = match size32 {
            0 => (8, buf.len() - pos),
            1 => {
                let Some(big) = buf.get(pos + 8..pos + 16) else {
                    break;
                };
                let size = u64::from_be_bytes(big.try_into().unwrap_or([0; 8]));
                (16, usize::try_from(size).unwrap_or(usize::MAX))
            }
            n => (8, n as usize),
        };
        if size < header || pos.saturating_add(size) > buf.len() {
            break;
        }
        out.push((kind, &buf[pos + header..pos + size]));
        pos += size;
    }
    out
}

fn child(buf: &[u8], kind: [u8; 4]) -> Option<&[u8]> {
    atoms(buf)
        .into_iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, b)| b)
}

fn from_mp4(file: &mut File, len: u64) -> Result<RawTags, SeratoError> {
    // Find `moov` at the top level by seeking over everything else.
    let mut pos = 0u64;
    let mut moov = None;
    while pos + 8 <= len {
        file.seek(SeekFrom::Start(pos))?;
        let mut header = [0u8; 16];
        let got = read_up_to(file, &mut header)?;
        if got < 8 {
            break;
        }
        let size32 = u64::from(u32::from_be_bytes([
            header[0], header[1], header[2], header[3],
        ]));
        let (hdr, size) = match size32 {
            0 => (8, len - pos),
            1 if got >= 16 => (
                16,
                u64::from_be_bytes(header[8..16].try_into().unwrap_or([0; 8])),
            ),
            n => (8, n),
        };
        if size < hdr || size > len - pos {
            break;
        }
        if &header[4..8] == b"moov" {
            if size - hdr > MAX_BLOCK {
                return Err(SeratoError::InvalidFormat(
                    "the moov atom is implausibly large".into(),
                ));
            }
            file.seek(SeekFrom::Start(pos + hdr))?;
            let mut body = vec![0u8; usize::try_from(size - hdr).unwrap_or(0)];
            file.read_exact(&mut body)?;
            moov = Some(body);
            break;
        }
        pos += size;
    }
    let mut raw = RawTags::default();
    let Some(moov) = moov else { return Ok(raw) };
    let ilst = child(&moov, *b"udta")
        .and_then(|udta| child(udta, *b"meta"))
        .or_else(|| child(&moov, *b"meta"))
        // `meta` is a full atom: 4 bytes of version and flags precede its children.
        .and_then(|meta| meta.get(4..))
        .and_then(|meta| child(meta, *b"ilst"));
    let Some(ilst) = ilst else { return Ok(raw) };
    for (kind, item) in atoms(ilst) {
        if &kind != b"----" {
            continue;
        }
        let (mut mean, mut name, mut data) = (None, None, None);
        for (k, body) in atoms(item) {
            match &k {
                b"mean" => mean = body.get(4..),
                b"name" => name = body.get(4..),
                b"data" => data = body.get(8..),
                _ => {}
            }
        }
        let (Some(mean), Some(name), Some(data)) = (mean, name, data) else {
            continue;
        };
        if mean != b"com.serato.dj" {
            continue;
        }
        let name = String::from_utf8_lossy(name).to_ascii_lowercase();
        match name.as_str() {
            "markersv2" => {
                raw.markers2 = raw
                    .markers2
                    .or_else(|| Some(unwrap_encoded(data, MARKERS2)));
            }
            "markers" => {
                raw.markers = raw.markers.or_else(|| Some(unwrap_encoded(data, MARKERS)));
            }
            "beatgrid" => {
                raw.beatgrid = raw
                    .beatgrid
                    .or_else(|| Some(unwrap_encoded(data, BEATGRID)));
            }
            _ => {}
        }
    }
    Ok(raw)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn geob(description: &str, data: &[u8], encoding: u8) -> Vec<u8> {
        let mut body = vec![encoding];
        body.extend_from_slice(b"application/octet-stream\0");
        if matches!(encoding, 1 | 2) {
            body.extend_from_slice(&[0, 0]);
            for unit in description.encode_utf16() {
                body.extend_from_slice(&if encoding == 1 {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                });
            }
            body.extend_from_slice(&[0, 0]);
        } else {
            body.push(0);
            body.extend_from_slice(description.as_bytes());
            body.push(0);
        }
        body.extend_from_slice(data);
        body
    }

    pub fn frame(major: u8, id: &str, flags: u16, body: &[u8]) -> Vec<u8> {
        let mut out = id.as_bytes().to_vec();
        let size = u32::try_from(body.len()).unwrap();
        if major == 4 {
            out.extend_from_slice(&synchsafe_bytes(size));
        } else {
            out.extend_from_slice(&size.to_be_bytes());
        }
        out.extend_from_slice(&flags.to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    fn synchsafe_bytes(v: u32) -> [u8; 4] {
        [
            u8::try_from((v >> 21) & 0x7f).unwrap(),
            u8::try_from((v >> 14) & 0x7f).unwrap(),
            u8::try_from((v >> 7) & 0x7f).unwrap(),
            u8::try_from(v & 0x7f).unwrap(),
        ]
    }

    pub fn id3_tag(major: u8, flags: u8, frames: &[Vec<u8>], padding: usize) -> Vec<u8> {
        let mut body: Vec<u8> = frames.concat();
        body.extend(std::iter::repeat_n(0, padding));
        let mut out = b"ID3".to_vec();
        out.extend_from_slice(&[major, 0, flags]);
        out.extend_from_slice(&synchsafe_bytes(u32::try_from(body.len()).unwrap()));
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn finds_geobs_in_v23_and_v24_with_padding_and_other_frames() {
        for major in [3, 4] {
            let tag = id3_tag(
                major,
                0,
                &[
                    frame(major, "TIT2", 0, b"\0Title"),
                    frame(
                        major,
                        "GEOB",
                        0,
                        &geob("Serato Markers2", b"\x01\x01AAAA", 0),
                    ),
                    frame(major, "GEOB", 0, &geob("Serato Overview", b"zzz", 0)),
                    frame(
                        major,
                        "GEOB",
                        0,
                        &geob("Serato BeatGrid", &[1, 0, 0, 0, 0, 0], 0),
                    ),
                ],
                300,
            );
            let raw = from_id3(Some(&tag));
            assert_eq!(raw.markers2.unwrap().unwrap(), b"\x01\x01AAAA");
            assert_eq!(raw.beatgrid.unwrap().unwrap(), [1, 0, 0, 0, 0, 0]);
            assert!(raw.markers.is_none());
        }
    }

    #[test]
    fn handles_utf16_descriptions_and_unsynchronisation() {
        for encoding in [1, 2] {
            let tag = id3_tag(
                3,
                0,
                &[frame(
                    3,
                    "GEOB",
                    0,
                    &geob("Serato Markers_", b"\x02\x05x", encoding),
                )],
                0,
            );
            assert_eq!(from_id3(Some(&tag)).markers.unwrap().unwrap(), b"\x02\x05x");
        }
        // Tag-level unsynchronisation: every FF is followed by an inserted 00.
        let inner = frame(
            3,
            "GEOB",
            0,
            &geob("Serato BeatGrid", &[0xff, 0xe0, 0xff], 0),
        );
        let mut unsynced = Vec::new();
        for b in &inner {
            unsynced.push(*b);
            if *b == 0xff {
                unsynced.push(0);
            }
        }
        let mut tag = b"ID3".to_vec();
        tag.extend_from_slice(&[3, 0, 0x80]);
        tag.extend_from_slice(&synchsafe_bytes(u32::try_from(unsynced.len()).unwrap()));
        tag.extend_from_slice(&unsynced);
        assert_eq!(
            from_id3(Some(&tag)).beatgrid.unwrap().unwrap(),
            [0xff, 0xe0, 0xff]
        );
    }

    #[test]
    fn a_truncated_tag_keeps_the_frames_before_the_cut() {
        let mut tag = id3_tag(
            3,
            0,
            &[
                frame(
                    3,
                    "GEOB",
                    0,
                    &geob("Serato BeatGrid", &[1, 0, 0, 0, 0, 0], 0),
                ),
                frame(3, "TIT2", 0, &[0; 100]),
            ],
            0,
        );
        tag.truncate(tag.len() - 50);
        assert!(from_id3(Some(&tag)).beatgrid.unwrap().is_ok());
        for cut in 0..tag.len() {
            let _ = from_id3(Some(&tag[..cut]));
        }
    }

    fn vorbis_block(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&6u32.to_le_bytes());
        out.extend_from_slice(b"vendor");
        out.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
        for (k, v) in entries {
            let mut e = format!("{k}=").into_bytes();
            e.extend_from_slice(v);
            out.extend_from_slice(&u32::try_from(e.len()).unwrap().to_le_bytes());
            out.extend_from_slice(&e);
        }
        out
    }

    pub fn wrapped(description: &str, data: &[u8], wrap: Option<usize>) -> Vec<u8> {
        let mut raw = b"application/octet-stream\0\0".to_vec();
        raw.extend_from_slice(description.as_bytes());
        raw.push(0);
        raw.extend_from_slice(data);
        super::super::b64::encode(&raw, false, wrap)
    }

    #[test]
    fn unwraps_flac_style_values() {
        let data = b"\x01\x01QUJD";
        for wrap in [None, Some(72)] {
            let text = wrapped("Serato Markers2", data, wrap);
            assert_eq!(unwrap_encoded(&text, MARKERS2).unwrap(), data);
        }
        let text = wrapped("Serato BeatGrid", b"x", None);
        assert!(unwrap_encoded(&text, MARKERS2).is_err());
        assert!(unwrap_encoded(b"AAAA", MARKERS2).is_err());
        let entries = vorbis_block(&[
            ("TITLE", b"x".to_vec()),
            ("serato_markers_v2", wrapped("Serato Markers2", data, None)),
        ]);
        let parsed = vorbis_entries(&entries);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[1].0, "serato_markers_v2");
        for cut in 0..entries.len() {
            let _ = vorbis_entries(&entries[..cut]);
        }
    }

    fn atom(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = u32::try_from(body.len() + 8)
            .unwrap()
            .to_be_bytes()
            .to_vec();
        out.extend_from_slice(&kind);
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn walks_mp4_freeform_atoms() {
        let text = wrapped("Serato Markers2", b"\x01\x01QUJD", Some(72));
        let item = atom(
            *b"----",
            &[
                atom(*b"mean", &[&[0u8; 4][..], b"com.serato.dj"].concat()),
                atom(*b"name", &[&[0u8; 4][..], b"markersv2"].concat()),
                atom(*b"data", &[&[0, 0, 0, 1, 0, 0, 0, 0][..], &text].concat()),
            ]
            .concat(),
        );
        let other = atom(
            *b"----",
            &atom(*b"mean", &[&[0u8; 4][..], b"com.apple.iTunes"].concat()),
        );
        let meta = atom(
            *b"meta",
            &[&[0u8; 4][..], &atom(*b"ilst", &[other, item].concat())].concat(),
        );
        let moov = atom(*b"moov", &atom(*b"udta", &meta));
        let mut file = atom(*b"ftyp", b"M4A \0\0\0\0");
        file.extend_from_slice(&atom(*b"mdat", &[7; 50]));
        file.extend_from_slice(&moov);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.m4a");
        std::fs::write(&path, &file).unwrap();
        let (container, raw) = read_raw(&path).unwrap();
        assert_eq!(container, Container::Mp4);
        assert_eq!(raw.markers2.unwrap().unwrap(), b"\x01\x01QUJD");
        assert!(raw.beatgrid.is_none());
    }

    #[test]
    fn v24_unsynchronisation_is_removed_per_frame() {
        let unsync = |bytes: &[u8]| {
            let mut out = Vec::new();
            for b in bytes {
                out.push(*b);
                if *b == 0xff {
                    out.push(0);
                }
            }
            out
        };
        // v2.4 frame sizes count the inserted zeros. The frame's own flag is
        // optional when the tag's is set.
        for flag in [0, 0x02] {
            let tag = id3_tag(
                4,
                0x80,
                &[
                    frame(4, "APIC", flag, &unsync(&[0xff; 40])),
                    frame(
                        4,
                        "GEOB",
                        flag,
                        &unsync(&geob("Serato BeatGrid", &[0xff, 0, 0xe0, 0xff], 0)),
                    ),
                ],
                0,
            );
            assert_eq!(
                from_id3(Some(&tag)).beatgrid.unwrap().unwrap(),
                [0xff, 0, 0xe0, 0xff],
                "frame flags {flag:#x}"
            );
        }
    }

    #[test]
    fn an_mp4_atom_size_that_overflows_ends_the_walk() {
        let mut file = atom(*b"ftyp", b"M4A \0\0\0\0");
        let at = u64::try_from(file.len()).unwrap();
        file.extend_from_slice(&[0, 0, 0, 1]);
        file.extend_from_slice(b"free");
        // Ends at 2^64, which wraps to the start of the file.
        file.extend_from_slice(&(u64::MAX - at + 1).to_be_bytes());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.m4a");
        std::fs::write(&path, &file).unwrap();
        let (container, raw) = read_raw(&path).unwrap();
        assert_eq!(container, Container::Mp4);
        assert!(raw.markers2.is_none());
    }
}
