//! Pure-Rust binary parser and structural validator for Rekordbox ANLZ
//! (`.DAT` / `.EXT`) files.

use super::AnlzError;

/// One parsed tag header inside a `PMAI` container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTagHeader {
    pub kind: [u8; 4],
    pub header_len: u32,
    pub tag_len: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedBeatEntry {
    pub beat_number: u16,
    pub tempo_hundredths: u16,
    pub time_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCueEntry {
    pub is_hot_cue_list: bool,
    pub hot_cue_slot: u32,
    pub cue_type: u8,
    pub time_ms: u32,
    pub loop_time_ms: u32,
    pub comment: Option<String>,
    pub color_id: u8,
    pub color_rgb: Option<[u8; 3]>,
}

/// Validated summary of a parsed `.DAT` or `.EXT` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAnlz {
    pub file_len: u32,
    pub tags: Vec<ParsedTagHeader>,
    pub path: Option<String>,
    pub beats: Vec<ParsedBeatEntry>,
    pub pwav_len: Option<usize>,
    pub pwv2_len: Option<usize>,
    pub pwv3_len: Option<usize>,
    pub pwv4_entries: Option<usize>,
    pub pwv5_entries: Option<usize>,
    pub pcob_cues: Vec<ParsedCueEntry>,
    pub pco2_cues: Vec<ParsedCueEntry>,
}

fn be_u16(data: &[u8], at: usize) -> Result<u16, AnlzError> {
    let end = at
        .checked_add(2)
        .ok_or_else(|| AnlzError::InvalidFormat(format!("offset overflow at {at}")))?;
    let bytes = data
        .get(at..end)
        .ok_or_else(|| AnlzError::InvalidFormat(format!("truncated u16 at offset {at}")))?;
    Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn be_u32(data: &[u8], at: usize) -> Result<u32, AnlzError> {
    let end = at
        .checked_add(4)
        .ok_or_else(|| AnlzError::InvalidFormat(format!("offset overflow at {at}")))?;
    let bytes = data
        .get(at..end)
        .ok_or_else(|| AnlzError::InvalidFormat(format!("truncated u32 at offset {at}")))?;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn decode_utf16be_nul(bytes: &[u8]) -> Result<String, AnlzError> {
    if !bytes.len().is_multiple_of(2) {
        return Err(AnlzError::InvalidFormat(format!(
            "UTF-16BE string has odd byte length {}",
            bytes.len()
        )));
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u16::from_be_bytes([p[0], p[1]]))
        .collect();
    let trimmed = units.strip_suffix(&[0]).unwrap_or(&units);
    String::from_utf16(trimmed)
        .map_err(|err| AnlzError::InvalidFormat(format!("invalid UTF-16BE string: {err}")))
}

/// Parses and validates a Rekordbox ANLZ `.DAT` or `.EXT` file.
pub fn validate_anlz(data: &[u8]) -> Result<ParsedAnlz, AnlzError> {
    if data.len() < 28 {
        return Err(AnlzError::InvalidFormat(format!(
            "ANLZ file too short: {} bytes",
            data.len()
        )));
    }
    if &data[0..4] != b"PMAI" {
        return Err(AnlzError::InvalidFormat("missing PMAI magic header".into()));
    }
    let pmai_header_len = be_u32(data, 4)? as usize;
    let file_len = be_u32(data, 8)?;
    if pmai_header_len < 12 || pmai_header_len > data.len() {
        return Err(AnlzError::InvalidFormat(format!(
            "invalid PMAI header length {pmai_header_len}"
        )));
    }
    if file_len as usize != data.len() {
        return Err(AnlzError::InvalidFormat(format!(
            "PMAI len_file {file_len} does not match actual length {}",
            data.len()
        )));
    }

    let mut out = ParsedAnlz {
        file_len,
        tags: Vec::new(),
        path: None,
        beats: Vec::new(),
        pwav_len: None,
        pwv2_len: None,
        pwv3_len: None,
        pwv4_entries: None,
        pwv5_entries: None,
        pcob_cues: Vec::new(),
        pco2_cues: Vec::new(),
    };

    let mut pos = pmai_header_len;
    while pos < data.len() {
        if pos.checked_add(12).is_none_or(|end| end > data.len()) {
            return Err(AnlzError::InvalidFormat(format!(
                "truncated tag header at offset {pos}"
            )));
        }
        let kind: [u8; 4] = [data[pos], data[pos + 1], data[pos + 2], data[pos + 3]];
        let header_len = be_u32(data, pos + 4)?;
        let tag_len = be_u32(data, pos + 8)?;
        if header_len < 12 || tag_len < header_len {
            return Err(AnlzError::InvalidFormat(format!(
                "invalid tag lengths for {:?}: header={header_len}, tag={tag_len}",
                String::from_utf8_lossy(&kind)
            )));
        }
        let end = pos
            .checked_add(tag_len as usize)
            .filter(|&end| end <= data.len())
            .ok_or_else(|| {
                AnlzError::InvalidFormat(format!(
                    "tag {:?} at {pos} with len {tag_len} overflows file ({})",
                    String::from_utf8_lossy(&kind),
                    data.len()
                ))
            })?;
        let tag = &data[pos..end];
        let body = &tag[header_len as usize..];

        out.tags.push(ParsedTagHeader {
            kind,
            header_len,
            tag_len,
        });

        match &kind {
            b"PPTH" => {
                if header_len != 16 {
                    return Err(AnlzError::InvalidFormat(format!(
                        "PPTH header_len must be 16, got {header_len}"
                    )));
                }
                let len_path = be_u32(tag, 12)? as usize;
                if len_path != body.len() {
                    return Err(AnlzError::InvalidFormat(format!(
                        "PPTH len_path {len_path} != body len {}",
                        body.len()
                    )));
                }
                if len_path > 0 {
                    out.path = Some(decode_utf16be_nul(body)?);
                }
            }
            b"PQTZ" => {
                if header_len != 24 {
                    return Err(AnlzError::InvalidFormat(format!(
                        "PQTZ header_len must be 24, got {header_len}"
                    )));
                }
                let count = be_u32(tag, 20)? as usize;
                let expected_bytes = count
                    .checked_mul(8)
                    .ok_or_else(|| AnlzError::InvalidFormat("PQTZ count overflow".into()))?;
                if expected_bytes != body.len() {
                    return Err(AnlzError::InvalidFormat(format!(
                        "PQTZ count {count} expects {expected_bytes} bytes, got {}",
                        body.len()
                    )));
                }
                for chunk in body.as_chunks::<8>().0 {
                    out.beats.push(ParsedBeatEntry {
                        beat_number: u16::from_be_bytes([chunk[0], chunk[1]]),
                        tempo_hundredths: u16::from_be_bytes([chunk[2], chunk[3]]),
                        time_ms: u32::from_be_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]),
                    });
                }
            }
            b"PWAV" => {
                let len_preview = be_u32(tag, 12)? as usize;
                if len_preview != body.len() {
                    return Err(AnlzError::InvalidFormat(format!(
                        "PWAV len_preview {len_preview} != body len {}",
                        body.len()
                    )));
                }
                out.pwav_len = Some(len_preview);
            }
            b"PWV2" => {
                let len_preview = be_u32(tag, 12)? as usize;
                if len_preview != body.len() {
                    return Err(AnlzError::InvalidFormat(format!(
                        "PWV2 len_preview {len_preview} != body len {}",
                        body.len()
                    )));
                }
                out.pwv2_len = Some(len_preview);
            }
            b"PWV3" => {
                let entry_bytes = be_u32(tag, 12)? as usize;
                let entries = be_u32(tag, 16)? as usize;
                if entry_bytes != 1 || entries != body.len() {
                    return Err(AnlzError::InvalidFormat(format!(
                        "PWV3 mismatch: entry_bytes={entry_bytes}, entries={entries}, body={}",
                        body.len()
                    )));
                }
                out.pwv3_len = Some(entries);
            }
            b"PWV4" => {
                let entry_bytes = be_u32(tag, 12)? as usize;
                let entries = be_u32(tag, 16)? as usize;
                let expected = entries
                    .checked_mul(6)
                    .ok_or_else(|| AnlzError::InvalidFormat("PWV4 entry count overflow".into()))?;
                if entry_bytes != 6 || expected != body.len() {
                    return Err(AnlzError::InvalidFormat(format!(
                        "PWV4 mismatch: entry_bytes={entry_bytes}, entries={entries}, body={}",
                        body.len()
                    )));
                }
                out.pwv4_entries = Some(entries);
            }
            b"PWV5" => {
                let entry_bytes = be_u32(tag, 12)? as usize;
                let entries = be_u32(tag, 16)? as usize;
                let expected = entries
                    .checked_mul(2)
                    .ok_or_else(|| AnlzError::InvalidFormat("PWV5 entry count overflow".into()))?;
                if entry_bytes != 2 || expected != body.len() {
                    return Err(AnlzError::InvalidFormat(format!(
                        "PWV5 mismatch: entry_bytes={entry_bytes}, entries={entries}, body={}",
                        body.len()
                    )));
                }
                out.pwv5_entries = Some(entries);
            }
            b"PCOB" => {
                let list_type = be_u32(tag, 12)?;
                let count = usize::from(be_u16(tag, 18)?);
                let mut cursor = 0usize;
                for _ in 0..count {
                    if cursor.checked_add(56).is_none_or(|end| end > body.len()) {
                        return Err(AnlzError::InvalidFormat("truncated PCPT cue entry".into()));
                    }
                    let entry = &body[cursor..];
                    if &entry[0..4] != b"PCPT" {
                        return Err(AnlzError::InvalidFormat("expected PCPT cue magic".into()));
                    }
                    let entry_len = be_u32(entry, 8)? as usize;
                    let next_cursor = cursor
                        .checked_add(entry_len)
                        .filter(|&end| entry_len >= 40 && end <= body.len())
                        .ok_or_else(|| {
                            AnlzError::InvalidFormat(format!("invalid PCPT len_entry {entry_len}"))
                        })?;
                    out.pcob_cues.push(ParsedCueEntry {
                        is_hot_cue_list: list_type == 1,
                        hot_cue_slot: be_u32(entry, 12)?,
                        cue_type: entry[28],
                        time_ms: be_u32(entry, 32)?,
                        loop_time_ms: be_u32(entry, 36)?,
                        comment: None,
                        color_id: 0,
                        color_rgb: None,
                    });
                    cursor = next_cursor;
                }
                if cursor != body.len() {
                    return Err(AnlzError::InvalidFormat(format!(
                        "PCOB trailing bytes: parsed {cursor} of {}",
                        body.len()
                    )));
                }
            }
            b"PCO2" => {
                let list_type = be_u32(tag, 12)?;
                let count = usize::from(be_u16(tag, 16)?);
                let mut cursor = 0usize;
                for _ in 0..count {
                    if cursor.checked_add(48).is_none_or(|end| end > body.len()) {
                        return Err(AnlzError::InvalidFormat("truncated PCP2 cue entry".into()));
                    }
                    let entry = &body[cursor..];
                    if &entry[0..4] != b"PCP2" {
                        return Err(AnlzError::InvalidFormat("expected PCP2 cue magic".into()));
                    }
                    let entry_len = be_u32(entry, 8)? as usize;
                    let next_cursor = cursor
                        .checked_add(entry_len)
                        .filter(|&end| entry_len >= 48 && end <= body.len())
                        .ok_or_else(|| {
                            AnlzError::InvalidFormat(format!("invalid PCP2 len_entry {entry_len}"))
                        })?;
                    let len_comment = be_u32(entry, 40)? as usize;
                    let color_ofs = 44usize
                        .checked_add(len_comment)
                        .filter(|&ofs| ofs.checked_add(4).is_some_and(|end| end <= entry_len))
                        .ok_or_else(|| {
                            AnlzError::InvalidFormat(format!(
                                "PCP2 comment length {len_comment} overflows entry {entry_len}"
                            ))
                        })?;
                    let comment = if len_comment > 0 {
                        Some(decode_utf16be_nul(&entry[44..color_ofs])?)
                    } else {
                        Some(String::new())
                    };
                    let rgb = [
                        entry[color_ofs + 1],
                        entry[color_ofs + 2],
                        entry[color_ofs + 3],
                    ];
                    out.pco2_cues.push(ParsedCueEntry {
                        is_hot_cue_list: list_type == 1,
                        hot_cue_slot: be_u32(entry, 12)?,
                        cue_type: entry[16],
                        time_ms: be_u32(entry, 20)?,
                        loop_time_ms: be_u32(entry, 24)?,
                        comment,
                        color_id: entry[28],
                        color_rgb: Some(rgb),
                    });
                    cursor = next_cursor;
                }
                if cursor != body.len() {
                    return Err(AnlzError::InvalidFormat(format!(
                        "PCO2 trailing bytes: parsed {cursor} of {}",
                        body.len()
                    )));
                }
            }
            _ => {}
        }

        pos = end;
    }

    Ok(out)
}
