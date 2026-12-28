//! `Serato Markers2`: hot cues, saved loops, track color, BPM lock, and Flip.
//!
//! The tag is `01 01`, then base64 text (linefeeds, optional padding, maybe
//! one stray character), then NUL padding. The decoded bytes are `01 01`
//! followed by entries: a NUL-terminated name, a big-endian `u32` length, and
//! that many bytes of data. An empty name (a lone NUL) ends the list. Layouts
//! follow Holzhaus/serato-tags (MIT); see `THIRD-PARTY-NOTICES.md`.

use serde::Serialize;

use super::b64::{StrayChar, decode_lenient};
use super::{Rgb, TagError, be_u32, c_string};

/// A hot cue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Cue {
    pub index: u8,
    pub position_ms: u32,
    pub color: Rgb,
    pub name: String,
}

/// A saved loop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Loop {
    pub index: u8,
    pub start_ms: u32,
    pub end_ms: u32,
    pub color: Rgb,
    pub locked: bool,
    pub name: String,
}

/// A Serato Flip recording, summarised.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Flip {
    pub index: u8,
    pub enabled: bool,
    pub name: String,
    pub looped: bool,
    pub subentries: u32,
}

/// An entry this parser doesn't model, kept by name and size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OtherEntry {
    pub name: String,
    pub len: usize,
}

/// Everything in one `Serato Markers2` tag.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Markers2 {
    pub cues: Vec<Cue>,
    pub loops: Vec<Loop>,
    pub flips: Vec<Flip>,
    pub track_color: Option<Rgb>,
    pub bpm_locked: Option<bool>,
    pub other: Vec<OtherEntry>,
}

/// Parses the tag data as stored in a `GEOB` frame (after container
/// decoding), starting with `01 01`.
pub fn parse_markers2(data: &[u8]) -> Result<Markers2, TagError> {
    let err = |m: &str| TagError::new("Serato Markers2", m);
    let Some(text) = data.strip_prefix(&[0x01, 0x01]) else {
        return Err(err("missing the 01 01 version header"));
    };
    let decoded = decode_lenient(text, StrayChar::AppendA).map_err(|m| err(&m))?;
    let Some(mut rest) = decoded.strip_prefix(&[0x01, 0x01]) else {
        return Err(err("decoded data lacks the 01 01 version header"));
    };
    let mut out = Markers2::default();
    loop {
        // An empty name ends the list; so does running out of bytes, since
        // some writers omit the terminating NUL.
        let Some(name_end) = rest.iter().position(|b| *b == 0) else {
            if rest.is_empty() {
                break;
            }
            return Err(err("an entry name has no terminator"));
        };
        if name_end == 0 {
            break;
        }
        let name = String::from_utf8_lossy(&rest[..name_end]).into_owned();
        let after = &rest[name_end + 1..];
        let len = be_u32(after, 0)
            .ok_or_else(|| err(&format!("entry {name} is cut off before its length")))?
            as usize;
        let end = 4usize
            .checked_add(len)
            .ok_or_else(|| err(&format!("entry {name} claims {len} bytes but fewer remain")))?;
        let body = after
            .get(4..end)
            .ok_or_else(|| err(&format!("entry {name} claims {len} bytes but fewer remain")))?;
        rest = &after[end..];
        apply_entry(&mut out, &name, body).map_err(|m| err(&format!("{name} entry: {m}")))?;
    }
    Ok(out)
}

fn apply_entry(out: &mut Markers2, name: &str, body: &[u8]) -> Result<(), String> {
    match name {
        "CUE" => {
            if body.len() < 12 {
                return Err(format!("{} bytes is too short", body.len()));
            }
            out.cues.push(Cue {
                index: body[1],
                position_ms: be_u32(body, 2).unwrap_or(0),
                color: Rgb(body[7], body[8], body[9]),
                name: c_string(&body[12..]),
            });
        }
        "LOOP" => {
            if body.len() < 20 {
                return Err(format!("{} bytes is too short", body.len()));
            }
            out.loops.push(Loop {
                index: body[1],
                start_ms: be_u32(body, 2).unwrap_or(0),
                end_ms: be_u32(body, 6).unwrap_or(0),
                color: Rgb(body[15], body[16], body[17]),
                locked: body[19] != 0,
                name: c_string(&body[20..]),
            });
        }
        "COLOR" => {
            if body.len() != 4 {
                return Err(format!("expected 4 bytes, found {}", body.len()));
            }
            out.track_color = Some(Rgb(body[1], body[2], body[3]));
        }
        "BPMLOCK" => {
            if body.len() != 1 {
                return Err(format!("expected 1 byte, found {}", body.len()));
            }
            out.bpm_locked = Some(body[0] != 0);
        }
        "FLIP" => match parse_flip(body) {
            Some(flip) => out.flips.push(flip),
            None => out.other.push(OtherEntry {
                name: name.to_string(),
                len: body.len(),
            }),
        },
        _ => out.other.push(OtherEntry {
            name: name.to_string(),
            len: body.len(),
        }),
    }
    Ok(())
}

fn parse_flip(body: &[u8]) -> Option<Flip> {
    let index = *body.get(1)?;
    let enabled = *body.get(2)? != 0;
    let rest = body.get(3..)?;
    let name_end = rest.iter().position(|b| *b == 0)?;
    let name = String::from_utf8_lossy(&rest[..name_end]).into_owned();
    let after = &rest[name_end + 1..];
    let looped = *after.first()? != 0;
    let subentries = be_u32(after, 1)?;
    Some(Flip {
        index,
        enabled,
        name,
        looped,
        subentries,
    })
}

#[cfg(test)]
pub(crate) mod fixtures {
    use super::super::b64;

    pub fn entry(name: &str, body: &[u8]) -> Vec<u8> {
        let mut out = name.as_bytes().to_vec();
        out.push(0);
        out.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    pub fn cue_body(index: u8, ms: u32, rgb: [u8; 3], name: &str) -> Vec<u8> {
        let mut b = vec![0, index];
        b.extend_from_slice(&ms.to_be_bytes());
        b.push(0);
        b.extend_from_slice(&rgb);
        b.extend_from_slice(&[0, 0]);
        b.extend_from_slice(name.as_bytes());
        b.push(0);
        b
    }

    pub fn loop_body(
        index: u8,
        start: u32,
        end: u32,
        rgb: [u8; 3],
        locked: bool,
        name: &str,
    ) -> Vec<u8> {
        let mut b = vec![0, index];
        b.extend_from_slice(&start.to_be_bytes());
        b.extend_from_slice(&end.to_be_bytes());
        b.extend_from_slice(&[0xff; 4]);
        b.push(0);
        b.extend_from_slice(&rgb);
        b.push(0);
        b.push(u8::from(locked));
        b.extend_from_slice(name.as_bytes());
        b.push(0);
        b
    }

    /// Wraps decoded entries the way Serato writes the tag.
    pub fn tag(entries: &[Vec<u8>], padded: bool, wrap: Option<usize>, pad_to: usize) -> Vec<u8> {
        let mut decoded = vec![1, 1];
        for e in entries {
            decoded.extend_from_slice(e);
        }
        decoded.push(0);
        let mut out = vec![1, 1];
        out.extend_from_slice(&b64::encode(&decoded, padded, wrap));
        while out.len() < pad_to {
            out.push(0);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;

    fn sample_entries() -> Vec<Vec<u8>> {
        vec![
            entry("COLOR", &[0, 0xff, 0xff, 0xff]),
            entry("BPMLOCK", &[1]),
            entry("CUE", &cue_body(0, 1500, [0xcc, 0, 0], "Intro")),
            entry("CUE", &cue_body(1, 61_000, [0, 0xcc, 0], "")),
            entry(
                "LOOP",
                &loop_body(0, 2000, 4086, [0x27, 0xaa, 0xe1], true, "Loop"),
            ),
        ]
    }

    fn check_sample(m: &Markers2) {
        assert_eq!(m.cues.len(), 2);
        assert_eq!(m.cues[0].name, "Intro");
        assert_eq!(m.cues[0].position_ms, 1500);
        assert_eq!(m.cues[0].color, Rgb(0xcc, 0, 0));
        assert_eq!(m.cues[1].index, 1);
        assert_eq!(m.cues[1].position_ms, 61_000);
        assert_eq!(m.loops.len(), 1);
        assert_eq!((m.loops[0].start_ms, m.loops[0].end_ms), (2000, 4086));
        assert!(m.loops[0].locked);
        assert_eq!(m.loops[0].color, Rgb(0x27, 0xaa, 0xe1));
        assert_eq!(m.track_color, Some(Rgb(255, 255, 255)));
        assert_eq!(m.bpm_locked, Some(true));
    }

    #[test]
    fn parses_every_base64_flavour() {
        for padded in [false, true] {
            for wrap in [None, Some(72)] {
                for pad_to in [0, 470] {
                    let data = tag(&sample_entries(), padded, wrap, pad_to);
                    check_sample(&parse_markers2(&data).unwrap());
                }
            }
        }
    }

    #[test]
    fn newline_terminated_text_parses() {
        let mut data = tag(&sample_entries(), false, Some(72), 0);
        data.push(b'\n');
        check_sample(&parse_markers2(&data).unwrap());
    }

    #[test]
    fn stray_final_character_is_repaired() {
        // Pad the entries until the base64 length is a multiple of four, then
        // add the one stray character Serato sometimes writes.
        let mut entries = sample_entries();
        let mut data = tag(&entries, false, None, 0);
        while !(data.len() - 2).is_multiple_of(4) {
            entries.push(entry("X", &[]));
            data = tag(&entries, false, None, 0);
        }
        data.push(b'A');
        assert_eq!((data.len() - 2) % 4, 1);
        let m = parse_markers2(&data).unwrap();
        check_sample(&m);
    }

    #[test]
    fn unknown_and_flip_entries_are_kept_by_name() {
        let mut flip = vec![0, 2, 1];
        flip.extend_from_slice(b"AA\0");
        flip.push(0);
        flip.extend_from_slice(&8u32.to_be_bytes());
        let data = tag(
            &[entry("FLIP", &flip), entry("NEW", &[1, 2, 3])],
            false,
            None,
            0,
        );
        let m = parse_markers2(&data).unwrap();
        assert_eq!(m.flips.len(), 1);
        assert_eq!(m.flips[0].subentries, 8);
        assert_eq!(
            m.other,
            vec![OtherEntry {
                name: "NEW".into(),
                len: 3
            }]
        );
    }

    #[test]
    fn empty_tag_has_no_markers() {
        let m = parse_markers2(&tag(&[], false, None, 470)).unwrap();
        assert_eq!(m, Markers2::default());
    }

    #[test]
    fn malformed_data_is_an_error_not_a_panic() {
        assert!(parse_markers2(b"").is_err());
        assert!(parse_markers2(&[2, 2, b'A']).is_err());
        let good = tag(&sample_entries(), false, None, 0);
        for cut in 0..good.len() {
            let _ = parse_markers2(&good[..cut]);
        }
        // A cue that claims more bytes than exist.
        let mut decoded = vec![1, 1];
        decoded.extend_from_slice(b"CUE\0\0\0\0\xff");
        let mut data = vec![1, 1];
        data.extend_from_slice(&super::super::b64::encode(&decoded, false, None));
        assert!(parse_markers2(&data).is_err());
        // Invalid base64.
        assert!(parse_markers2(&[1, 1, b'*', b'*']).is_err());
    }
}
