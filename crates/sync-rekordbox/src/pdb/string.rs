//! DeviceSQL string encoding and decoding for Rekordbox `export.pdb`.
//!
//! DeviceSQL stores strings in three formats, discriminated by the first byte
//! (`length_and_kind`):
//! - Short ASCII (`(lk & 1) == 1`): total byte length including the header byte
//!   is `lk >> 1`, so strings of 0..=126 ASCII bytes encode in `1 + len` bytes.
//! - Long ASCII (`lk == 0x40`): `0x40`, `u16` LE total length (including the
//!   4-byte header), `0x00` pad byte, then raw ASCII bytes.
//! - Long UTF-16LE (`lk == 0x90`): `0x90`, `u16` LE total length (including the
//!   4-byte header), `0x00` pad byte, then UTF-16LE code units.

use super::PdbError;

/// Maximum payload length of a short ASCII DeviceSQL string.
pub const MAX_SHORT_ASCII_LEN: usize = 126;

/// Header byte for a long ASCII DeviceSQL string.
pub const LONG_ASCII_KIND: u8 = 0x40;

/// Header byte for a long UTF-16LE DeviceSQL string.
pub const LONG_UTF16LE_KIND: u8 = 0x90;

/// Maximum encoded byte length that fits in a 16-bit DeviceSQL length field.
pub const MAX_LONG_ENCODED_LEN: usize = u16::MAX as usize;

/// Strips embedded NULs and control characters (replacing line breaks and tabs
/// with spaces) and caps the result to at most `max_chars` Unicode scalar values
/// on a valid UTF-8 boundary.
pub fn sanitize_text(value: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(value.len().min(max_chars.saturating_mul(4)));
    let mut count = 0usize;
    for ch in value.chars() {
        if count >= max_chars {
            break;
        }
        if ch == '\0' {
            continue;
        }
        if ch == '\r' || ch == '\n' || ch == '\t' {
            out.push(' ');
            count += 1;
        } else if !ch.is_control() {
            out.push(ch);
            count += 1;
        }
    }
    out
}

/// Encodes `value` into a DeviceSQL string.
///
/// Strings containing only ASCII characters up to 126 bytes use the compact
/// short-ASCII form (`[0x03]` for `""`). Longer ASCII strings use `0x40`, and
/// strings containing any non-ASCII scalar value use `0x90` (UTF-16LE).
pub fn encode_string(value: &str) -> Result<Vec<u8>, PdbError> {
    if value.is_ascii() {
        let bytes = value.as_bytes();
        if bytes.len() <= MAX_SHORT_ASCII_LEN {
            let total_len = bytes.len() + 1;
            let header = u8::try_from(total_len)
                .expect("short ASCII length fits in u8")
                .checked_shl(1)
                .expect("short ASCII total_len <= 127")
                | 1;
            let mut out = Vec::with_capacity(total_len);
            out.push(header);
            out.extend_from_slice(bytes);
            return Ok(out);
        }
        let total_len = bytes
            .len()
            .checked_add(4)
            .filter(|&len| len <= MAX_LONG_ENCODED_LEN)
            .ok_or(PdbError::StringTooLong(bytes.len()))?;
        let total_u16 = u16::try_from(total_len).expect("checked against u16::MAX");
        let mut out = Vec::with_capacity(total_len);
        out.push(LONG_ASCII_KIND);
        out.extend_from_slice(&total_u16.to_le_bytes());
        out.push(0x00);
        out.extend_from_slice(bytes);
        return Ok(out);
    }

    let utf16_units: Vec<u16> = value.encode_utf16().collect();
    let byte_len = utf16_units
        .len()
        .checked_mul(2)
        .ok_or(PdbError::StringTooLong(value.len()))?;
    let total_len = byte_len
        .checked_add(4)
        .filter(|&len| len <= MAX_LONG_ENCODED_LEN)
        .ok_or(PdbError::StringTooLong(byte_len))?;
    let total_u16 = u16::try_from(total_len).expect("checked against u16::MAX");
    let mut out = Vec::with_capacity(total_len);
    out.push(LONG_UTF16LE_KIND);
    out.extend_from_slice(&total_u16.to_le_bytes());
    out.push(0x00);
    for unit in utf16_units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    Ok(out)
}

/// Decodes a DeviceSQL string from the start of `data`, returning the decoded
/// string and the number of bytes consumed.
pub fn decode_string(data: &[u8]) -> Result<(String, usize), PdbError> {
    let &kind = data
        .first()
        .ok_or_else(|| PdbError::InvalidFormat("unexpected EOF reading DeviceSQL string".into()))?;

    if (kind & 1) == 1 {
        let total_len = usize::from(kind >> 1);
        if total_len < 1 || total_len > data.len() {
            return Err(PdbError::InvalidFormat(format!(
                "short ASCII DeviceSQL string length {total_len} out of bounds (available {})",
                data.len()
            )));
        }
        let body = &data[1..total_len];
        let text = std::str::from_utf8(body).map_err(|err| {
            PdbError::InvalidFormat(format!("invalid UTF-8/ASCII in short string: {err}"))
        })?;
        return Ok((text.to_owned(), total_len));
    }

    if data.len() < 4 {
        return Err(PdbError::InvalidFormat(
            "truncated long DeviceSQL string header".into(),
        ));
    }
    let total_len = usize::from(u16::from_le_bytes([data[1], data[2]]));
    if total_len < 4 || total_len > data.len() {
        return Err(PdbError::InvalidFormat(format!(
            "long DeviceSQL string length {total_len} out of bounds (available {})",
            data.len()
        )));
    }
    let body = &data[4..total_len];
    match kind {
        LONG_ASCII_KIND => {
            let text = std::str::from_utf8(body).map_err(|err| {
                PdbError::InvalidFormat(format!("invalid ASCII in long string: {err}"))
            })?;
            Ok((text.to_owned(), total_len))
        }
        LONG_UTF16LE_KIND => {
            if !body.len().is_multiple_of(2) {
                return Err(PdbError::InvalidFormat(format!(
                    "UTF-16LE DeviceSQL string has odd payload length {}",
                    body.len()
                )));
            }
            let units: Vec<u16> = body
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            let text = String::from_utf16(&units).map_err(|err| {
                PdbError::InvalidFormat(format!("invalid UTF-16LE in DeviceSQL string: {err}"))
            })?;
            Ok((text, total_len))
        }
        other => Err(PdbError::InvalidFormat(format!(
            "unsupported DeviceSQL string kind 0x{other:02x}"
        ))),
    }
}
