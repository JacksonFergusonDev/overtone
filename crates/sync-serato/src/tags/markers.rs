//! `Serato Markers_`, the legacy fixed-size cue and loop table.
//!
//! Serato prefers this tag over `Serato Markers2` when both exist, but it
//! holds only the first five cues and nine loops, with no names. In ID3
//! `GEOB` data each entry is 22 bytes and positions and colors use the
//! 4-byte "serato32" encoding (7 payload bits per byte). In MP4 each entry is
//! 19 bytes with plain big-endian positions and RGB colors. Layouts follow
//! Holzhaus/serato-tags (MIT); see `THIRD-PARTY-NOTICES.md`.

use serde::Serialize;

use super::{Rgb, TagError, be_u32};

const VERSION: [u8; 2] = [0x02, 0x05];
const ID3_ENTRY_LEN: usize = 22;
const MP4_ENTRY_LEN: usize = 19;
const NO_POSITION: u32 = 0x7f7f_7f7f;
/// The tag always holds 5 cue slots then 9 loop slots.
const CUE_SLOTS: usize = 5;
/// Far more than Serato writes; a bigger count means corrupt data.
const MAX_ENTRIES: u32 = 64;

/// Which entry layout the tag data uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyLayout {
    /// `GEOB` frames in MP3, AIFF, and WAV.
    Id3,
    /// The `markers` atom in MP4.
    Mp4,
}

/// A cue from the legacy table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LegacyCue {
    pub index: u8,
    pub position_ms: u32,
    pub color: Rgb,
}

/// A loop from the legacy table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LegacyLoop {
    pub index: u8,
    pub start_ms: u32,
    pub end_ms: u32,
    pub color: Rgb,
    pub locked: bool,
}

/// Everything in one `Serato Markers_` tag. Empty slots are left out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LegacyMarkers {
    pub cues: Vec<LegacyCue>,
    pub loops: Vec<LegacyLoop>,
    pub track_color: Option<Rgb>,
}

/// Decodes a 4-byte serato32 value to its 24-bit plaintext.
pub(crate) fn serato32_to_u24(bytes: [u8; 4]) -> u32 {
    let [b0, b1, b2, b3] = bytes;
    let low = (b3 & 0x7f) | ((b2 & 0x01) << 7);
    let mid = ((b2 & 0x7f) >> 1) | ((b1 & 0x03) << 6);
    let high = ((b1 & 0x7f) >> 2) | ((b0 & 0x07) << 5);
    (u32::from(high) << 16) | (u32::from(mid) << 8) | u32::from(low)
}

fn rgb_of(value: u32) -> Rgb {
    let [_, r, g, b] = value.to_be_bytes();
    Rgb(r, g, b)
}

/// Parses the tag data of `Serato Markers_`.
pub fn parse_legacy_markers(data: &[u8], layout: LegacyLayout) -> Result<LegacyMarkers, TagError> {
    let err = |m: String| TagError::new("Serato Markers_", m);
    if data.get(..2) != Some(&VERSION) {
        return Err(err("unknown version header".into()));
    }
    let count = be_u32(data, 2).ok_or_else(|| err("cut off before the entry count".into()))?;
    if count > MAX_ENTRIES {
        return Err(err(format!("implausible entry count {count}")));
    }
    let entry_len = match layout {
        LegacyLayout::Id3 => ID3_ENTRY_LEN,
        LegacyLayout::Mp4 => MP4_ENTRY_LEN,
    };
    let count = count as usize;
    let table = data
        .get(6..6 + count * entry_len)
        .ok_or_else(|| err(format!("{count} entries of {entry_len} bytes don't fit")))?;
    let mut out = LegacyMarkers::default();
    for (slot, entry) in table.chunks_exact(entry_len).enumerate() {
        let (start, end, color, kind, locked) = match layout {
            LegacyLayout::Id3 => (
                (entry[0] != 0x7f)
                    .then(|| serato32_to_u24([entry[1], entry[2], entry[3], entry[4]])),
                (entry[5] != 0x7f)
                    .then(|| serato32_to_u24([entry[6], entry[7], entry[8], entry[9]])),
                rgb_of(serato32_to_u24([
                    entry[16], entry[17], entry[18], entry[19],
                ])),
                entry[20],
                entry[21] != 0,
            ),
            LegacyLayout::Mp4 => (
                Some(be_u32(entry, 0).unwrap_or(0)),
                Some(be_u32(entry, 4).unwrap_or(0)),
                Rgb(entry[14], entry[15], entry[16]),
                entry[17],
                entry[18] != 0,
            ),
        };
        // Cues have type 1 and loops type 3; empty slots have neither (or a
        // start of 0x7f7f7f7f). Classify by type, not slot, so a table with
        // an unexpected order still reads.
        let index = if slot < CUE_SLOTS {
            slot
        } else {
            slot - CUE_SLOTS
        };
        let index = u8::try_from(index).unwrap_or(u8::MAX);
        match (kind, start) {
            (1, Some(position_ms)) if position_ms != NO_POSITION => out.cues.push(LegacyCue {
                index,
                position_ms,
                color,
            }),
            (3, Some(start_ms)) if start_ms != NO_POSITION => {
                if let Some(end_ms) = end {
                    out.loops.push(LegacyLoop {
                        index,
                        start_ms,
                        end_ms,
                        color,
                        locked,
                    });
                }
            }
            _ => {}
        }
    }
    let footer = &data[6 + count * entry_len..];
    out.track_color = match layout {
        LegacyLayout::Id3 if footer.len() >= 4 => Some(rgb_of(serato32_to_u24([
            footer[0], footer[1], footer[2], footer[3],
        ]))),
        LegacyLayout::Mp4 if footer.len() >= 4 => Some(Rgb(footer[1], footer[2], footer[3])),
        _ => None,
    };
    Ok(out)
}

#[cfg(test)]
pub(crate) mod fixtures {
    /// Encodes 24 bits into serato32.
    pub fn u24_to_serato32(value: u32) -> [u8; 4] {
        let [_, high, mid, low] = value.to_be_bytes();
        [
            high >> 5,
            ((mid >> 6) | (high << 2)) & 0x7f,
            ((low >> 7) | (mid << 1)) & 0x7f,
            low & 0x7f,
        ]
    }

    pub fn id3_entry(
        kind: u8,
        start: Option<u32>,
        end: Option<u32>,
        color: u32,
        locked: bool,
    ) -> Vec<u8> {
        let mut e = Vec::new();
        for pos in [start, end] {
            match pos {
                Some(p) => {
                    e.push(0);
                    e.extend_from_slice(&u24_to_serato32(p));
                }
                None => e.extend_from_slice(&[0x7f; 5]),
            }
        }
        e.extend_from_slice(&[0, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f]);
        e.extend_from_slice(&u24_to_serato32(color));
        e.push(kind);
        e.push(u8::from(locked));
        assert_eq!(e.len(), 22);
        e
    }

    pub fn id3_tag(entries: &[Vec<u8>], track_color: u32) -> Vec<u8> {
        let mut data = vec![2, 5];
        data.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_be_bytes());
        for e in entries {
            data.extend_from_slice(e);
        }
        data.extend_from_slice(&u24_to_serato32(track_color));
        data
    }

    pub fn empty_slot() -> Vec<u8> {
        id3_entry(0, None, None, 0, false)
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;

    #[test]
    fn serato32_round_trips() {
        for value in [
            0,
            1,
            0xcc,
            0x0d_2a58 & 0xff_ffff,
            0xcc_0000,
            0xff_ffff,
            0x12_3456,
        ] {
            assert_eq!(serato32_to_u24(u24_to_serato32(value)), value);
        }
        // From the format notes: plaintext 00 00 cc is 00 00 01 4c.
        assert_eq!(serato32_to_u24([0, 0, 1, 0x4c]), 0xcc);
        assert_eq!(serato32_to_u24([0x06, 0x30, 0x00, 0x00]), 0xcc_0000);
    }

    #[test]
    fn parses_cues_loops_and_track_color() {
        let mut entries = vec![
            id3_entry(1, Some(0), None, 0xcc_0000, false),
            id3_entry(1, Some(218_400), None, 0xcc_8800, false),
        ];
        entries.extend((2..5).map(|_| empty_slot()));
        entries.push(id3_entry(3, Some(5000), Some(9000), 0x27_aae1, true));
        entries.extend((6..14).map(|_| empty_slot()));
        let m = parse_legacy_markers(&id3_tag(&entries, 0xff_ffff), LegacyLayout::Id3).unwrap();
        assert_eq!(m.cues.len(), 2);
        assert_eq!(m.cues[1].position_ms, 218_400);
        assert_eq!(m.cues[1].color, Rgb(0xcc, 0x88, 0));
        assert_eq!(m.loops.len(), 1);
        assert_eq!(m.loops[0].index, 0);
        assert_eq!((m.loops[0].start_ms, m.loops[0].end_ms), (5000, 9000));
        assert!(m.loops[0].locked);
        assert_eq!(m.track_color, Some(Rgb(255, 255, 255)));
    }

    #[test]
    fn parses_the_mp4_layout() {
        let mut data = vec![2, 5, 0, 0, 0, 1];
        data.extend_from_slice(&1234u32.to_be_bytes());
        data.extend_from_slice(&0u32.to_be_bytes());
        data.extend_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0]);
        data.extend_from_slice(&[1, 2, 3, 1, 0]);
        data.extend_from_slice(&[0, 9, 8, 7]);
        let m = parse_legacy_markers(&data, LegacyLayout::Mp4).unwrap();
        assert_eq!(
            m.cues,
            vec![LegacyCue {
                index: 0,
                position_ms: 1234,
                color: Rgb(1, 2, 3)
            }]
        );
        assert_eq!(m.track_color, Some(Rgb(9, 8, 7)));
    }

    #[test]
    fn malformed_data_is_an_error_not_a_panic() {
        assert!(parse_legacy_markers(b"", LegacyLayout::Id3).is_err());
        assert!(parse_legacy_markers(&[9, 9, 0, 0, 0, 0], LegacyLayout::Id3).is_err());
        assert!(parse_legacy_markers(&[2, 5, 255, 255, 255, 255], LegacyLayout::Id3).is_err());
        assert!(parse_legacy_markers(&[2, 5, 0, 0, 0, 14, 1], LegacyLayout::Id3).is_err());
        let good = id3_tag(&[id3_entry(1, Some(1), None, 0, false)], 0);
        for cut in 0..good.len() {
            let _ = parse_legacy_markers(&good[..cut], LegacyLayout::Id3);
            let _ = parse_legacy_markers(&good[..cut], LegacyLayout::Mp4);
        }
    }
}
