//! Key and BPM that other software leaves in a file outside the standard
//! tags.
//!
//! - Mixed In Key writes a `GEOB` frame described `Key` (and a Vorbis
//!   `KEY` field in FLAC) holding base64 JSON such as
//!   `{"key":"3A","source":"mixedinkey","algorithm":94}`.
//! - Serato writes a `GEOB` frame described `Serato Autotags`: two version
//!   bytes (`01 01`), then NUL-terminated text for the BPM (`162.00`), the
//!   auto gain, and the gain. Layout from files on the testing ground; see
//!   Holzhaus/serato-tags for the other Serato frames.
//! - Some taggers put the key or BPM in a `TXXX` frame instead of `TKEY`
//!   or `TBPM`, or use `INITIAL_KEY` in Vorbis comments.
//!
//! None of this changes [`overtone_model::TrackTags`], which holds the
//! standard tags only, so tag writes and their verification are unaffected.

use lofty::id3::v2::{Frame, Id3v2Tag};
use lofty::ogg::tag::VorbisComments;
use overtone_model::{EmbeddedKeyBpm, KeyBpmSource};

use super::read::parse_bpm;
use crate::convert::decode_base64_lenient;

const MIK_KEY_GEOB: &str = "Key";
const SERATO_AUTOTAGS_GEOB: &str = "Serato Autotags";

/// Key and BPM in an ID3v2 tag beyond `TKEY` and `TBPM`.
pub(crate) fn id3_embedded(tag: Option<&Id3v2Tag>) -> EmbeddedKeyBpm {
    let mut out = EmbeddedKeyBpm::default();
    let Some(tag) = tag else {
        return out;
    };
    let mut mik_key = None;
    let mut serato_bpm = None;
    let mut user_key = None;
    let mut user_bpm = None;
    for frame in tag {
        match frame {
            Frame::Binary(binary) if frame.id_str() == "GEOB" => {
                let Some((descriptor, payload)) = parse_geob(&binary.data) else {
                    continue;
                };
                if descriptor == MIK_KEY_GEOB && mik_key.is_none() {
                    mik_key = mik_payload_key(payload);
                } else if descriptor == SERATO_AUTOTAGS_GEOB && serato_bpm.is_none() {
                    serato_bpm = serato_autotags_bpm(payload);
                }
            }
            Frame::UserText(text) => {
                let description = text.description.trim();
                let value = text
                    .content
                    .trim_matches(|c: char| c == '\0' || c.is_whitespace());
                if value.is_empty() {
                    continue;
                }
                if user_key.is_none()
                    && ["INITIALKEY", "INITIAL_KEY", "INITIAL KEY", "KEY"]
                        .iter()
                        .any(|name| description.eq_ignore_ascii_case(name))
                {
                    user_key = Some(value.to_string());
                } else if user_bpm.is_none()
                    && ["BPM", "TEMPO"]
                        .iter()
                        .any(|name| description.eq_ignore_ascii_case(name))
                {
                    user_bpm = parse_bpm(value);
                }
            }
            _ => {}
        }
    }
    if let Some(key) = mik_key {
        out.key = Some(key);
        out.key_source = Some(KeyBpmSource::MixedInKey);
    } else if let Some(key) = user_key {
        out.key = Some(key);
        out.key_source = Some(KeyBpmSource::File);
    }
    if let Some(bpm) = user_bpm {
        out.bpm = Some(bpm);
        out.bpm_source = Some(KeyBpmSource::File);
    } else if let Some(bpm) = serato_bpm {
        out.bpm = Some(bpm);
        out.bpm_source = Some(KeyBpmSource::Serato);
    }
    out
}

/// Key in Vorbis comments beyond `INITIALKEY`: `INITIAL_KEY`, or Mixed In
/// Key's JSON in `KEY`.
pub(crate) fn vorbis_embedded(tag: Option<&VorbisComments>) -> EmbeddedKeyBpm {
    let mut out = EmbeddedKeyBpm::default();
    let Some(tag) = tag else {
        return out;
    };
    let mik = tag
        .get_all("KEY")
        .find_map(|value| mik_payload_key(value.as_bytes()));
    if let Some(key) = mik {
        out.key = Some(key);
        out.key_source = Some(KeyBpmSource::MixedInKey);
    } else if let Some(key) = tag
        .get("INITIAL_KEY")
        .map(str::trim)
        .filter(|key| !key.is_empty())
    {
        out.key = Some(key.to_string());
        out.key_source = Some(KeyBpmSource::File);
    }
    out
}

/// Whether a Vorbis `KEY` value is Mixed In Key's base64 JSON rather than
/// a key, so the standard reader can skip it.
pub(crate) fn is_mik_payload(text: &str) -> bool {
    mik_payload_key(text.as_bytes()).is_some()
}

/// The `key` field of Mixed In Key's base64 JSON.
fn mik_payload_key(payload: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(payload)
        .ok()?
        .trim()
        .trim_end_matches('\0');
    // Base64 JSON objects start with `{"` (`eyJ`).
    if !text.starts_with("eyJ") {
        return None;
    }
    let json = decode_base64_lenient(text.as_bytes())?;
    let value: serde_json::Value = serde_json::from_slice(json.trim_ascii()).ok()?;
    let key = value.get("key")?.as_str()?.trim();
    (!key.is_empty()).then(|| key.to_string())
}

/// The BPM in a `Serato Autotags` payload.
fn serato_autotags_bpm(payload: &[u8]) -> Option<f64> {
    let rest = payload.strip_prefix(&[0x01, 0x01])?;
    let end = rest.iter().position(|b| *b == 0)?;
    parse_bpm(std::str::from_utf8(&rest[..end]).ok()?)
}

/// The descriptor and payload of a `GEOB` frame body: an encoding byte,
/// a Latin-1 MIME type, then a file name and descriptor in that encoding.
fn parse_geob(body: &[u8]) -> Option<(String, &[u8])> {
    let (&encoding, rest) = body.split_first()?;
    let wide = matches!(encoding, 1 | 2);
    let mime_end = rest.iter().position(|b| *b == 0)?;
    let rest = &rest[mime_end + 1..];
    let (_file_name, rest) = split_terminated(rest, wide)?;
    let (descriptor, payload) = split_terminated(rest, wide)?;
    let descriptor = if wide {
        decode_utf16(descriptor, encoding == 2)
    } else {
        String::from_utf8_lossy(descriptor).into_owned()
    };
    Some((descriptor, payload))
}

/// Splits at the first terminator: one NUL, or two NULs on an even offset
/// for UTF-16.
fn split_terminated(bytes: &[u8], wide: bool) -> Option<(&[u8], &[u8])> {
    if wide {
        let at = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .position(|pair| *pair == [0, 0])?
            * 2;
        Some((&bytes[..at], &bytes[at + 2..]))
    } else {
        let at = bytes.iter().position(|b| *b == 0)?;
        Some((&bytes[..at], &bytes[at + 1..]))
    }
}

fn decode_utf16(bytes: &[u8], big_endian_default: bool) -> String {
    let (big_endian, bytes) = match bytes {
        [0xFE, 0xFF, rest @ ..] => (true, rest),
        [0xFF, 0xFE, rest @ ..] => (false, rest),
        _ => (big_endian_default, bytes),
    };
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            if big_endian {
                u16::from_be_bytes(*pair)
            } else {
                u16::from_le_bytes(*pair)
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geob(encoding: u8, descriptor: &str, payload: &[u8]) -> Vec<u8> {
        let mut body = vec![encoding];
        body.extend_from_slice(b"application/octet-stream\0\0");
        body.extend_from_slice(descriptor.as_bytes());
        body.push(0);
        body.extend_from_slice(payload);
        body
    }

    #[test]
    fn reads_serato_autotags_bpm() {
        let body = geob(
            0,
            "Serato Autotags",
            b"\x01\x01162.00\x002.890\x000.000\x00",
        );
        let (descriptor, payload) = parse_geob(&body).expect("geob");
        assert_eq!(descriptor, "Serato Autotags");
        assert_eq!(serato_autotags_bpm(payload), Some(162.0));
        assert_eq!(serato_autotags_bpm(b"\x02\x01162.00\x00"), None);
        assert_eq!(serato_autotags_bpm(b"\x01\x010.00\x00"), None);
    }

    #[test]
    fn reads_mixed_in_key_json() {
        // Real payloads, one with a trailing newline.
        let a = b"eyJrZXkiOiIzQSIsInNvdXJjZSI6Im1peGVkaW5rZXkiLCJhbGdvcml0aG0iOjk0fQ==";
        let b = b"eyJhbGdvcml0aG0iOjk0LCJrZXkiOiI1QSIsInNvdXJjZSI6Im1peGVkaW5rZXkifQ==\n";
        assert_eq!(mik_payload_key(a).as_deref(), Some("3A"));
        assert_eq!(mik_payload_key(b).as_deref(), Some("5A"));
        let body = geob(3, "Key", a);
        let (descriptor, payload) = parse_geob(&body).expect("geob");
        assert_eq!(descriptor, "Key");
        assert_eq!(mik_payload_key(payload).as_deref(), Some("3A"));
        assert!(is_mik_payload(std::str::from_utf8(b).expect("utf8")));
        assert!(!is_mik_payload("8A"));
        assert!(!is_mik_payload("Am"));
    }

    #[test]
    fn reads_utf16_geob_descriptors() {
        let mut body = vec![1u8];
        body.extend_from_slice(b"application/json\0");
        body.extend_from_slice(&[0xFF, 0xFE, 0, 0]);
        body.extend_from_slice(&[0xFF, 0xFE, b'K', 0, b'e', 0, b'y', 0, 0, 0]);
        body.extend_from_slice(b"payload");
        let (descriptor, payload) = parse_geob(&body).expect("geob");
        assert_eq!(descriptor, "Key");
        assert_eq!(payload, b"payload");
    }
}
