//! A forgiving base64 decoder for the text Serato stores in tags.
//!
//! Serato writes base64 with linefeeds every 72 characters, without padding
//! (or with it, depending on the writer), sometimes with one stray extra
//! character that makes the length one more than a multiple of four, and
//! sometimes with trailing NUL or newline bytes. A strict decoder rejects all
//! of that, so this one accepts it.

/// What to do when the character count is one more than a multiple of four,
/// which no base64 string can have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StrayChar {
    /// Pretend an `A` follows, as the `Serato Markers2` format notes suggest.
    AppendA,
    /// Ignore the last character, as Mixxx does for `BeatGrid`.
    DropLast,
}

fn value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    }
}

/// Decodes `input`, skipping whitespace and `=`, stopping at the first NUL.
pub(crate) fn decode_lenient(input: &[u8], stray: StrayChar) -> Result<Vec<u8>, String> {
    let mut sextets: Vec<u8> = Vec::with_capacity(input.len());
    for &byte in input {
        match byte {
            0 => break,
            b'=' | b' ' | b'\t' | b'\r' | b'\n' => {}
            _ => sextets
                .push(value(byte).ok_or_else(|| format!("invalid base64 character 0x{byte:02x}"))?),
        }
    }
    if sextets.len() % 4 == 1 {
        match stray {
            StrayChar::AppendA => sextets.push(0),
            StrayChar::DropLast => {
                sextets.pop();
            }
        }
    }
    let mut out = Vec::with_capacity(sextets.len() * 3 / 4);
    for group in sextets.chunks(4) {
        let mut acc = 0u32;
        for (i, s) in group.iter().enumerate() {
            acc |= u32::from(*s) << (18 - 6 * i);
        }
        let bytes = acc.to_be_bytes();
        // 2 characters hold 1 byte, 3 hold 2, 4 hold 3.
        out.extend_from_slice(&bytes[1..group.len()]);
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) fn encode(bytes: &[u8], padded: bool, wrap: Option<usize>) -> Vec<u8> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = Vec::new();
    for chunk in bytes.chunks(3) {
        let mut acc = 0u32;
        for (i, b) in chunk.iter().enumerate() {
            acc |= u32::from(*b) << (16 - 8 * i);
        }
        for i in 0..=chunk.len() {
            text.push(ALPHABET[((acc >> (18 - 6 * i)) & 63) as usize]);
        }
        if padded {
            text.extend(std::iter::repeat_n(b'=', 3 - chunk.len()));
        }
    }
    match wrap {
        Some(width) => {
            let mut wrapped = Vec::new();
            for (i, line) in text.chunks(width).enumerate() {
                if i > 0 {
                    wrapped.push(b'\n');
                }
                wrapped.extend_from_slice(line);
            }
            wrapped
        }
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_padded_unpadded_and_wrapped_text_alike() {
        let data: Vec<u8> = (0..200u8).collect();
        for padded in [true, false] {
            for wrap in [None, Some(72)] {
                let text = encode(&data, padded, wrap);
                assert_eq!(decode_lenient(&text, StrayChar::AppendA).unwrap(), data);
            }
        }
    }

    #[test]
    fn stops_at_nul_padding_and_ignores_trailing_newline() {
        let mut text = encode(b"hello world", false, None);
        text.push(b'\n');
        text.extend_from_slice(&[0, 0, 0]);
        assert_eq!(
            decode_lenient(&text, StrayChar::AppendA).unwrap(),
            b"hello world"
        );
    }

    #[test]
    fn one_extra_character_is_repaired() {
        let mut text = encode(b"abc", false, None);
        text.push(b'Q');
        assert_eq!(decode_lenient(&text, StrayChar::DropLast).unwrap(), b"abc");
        assert_eq!(
            decode_lenient(&text, StrayChar::AppendA).unwrap(),
            b"abc\x40"
        );
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode_lenient(b"ab*d", StrayChar::AppendA).is_err());
    }
}
