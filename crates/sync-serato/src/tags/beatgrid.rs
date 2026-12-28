//! `Serato BeatGrid`: a list of beat markers and one footer byte.
//!
//! Layout: `01 00`, a big-endian `u32` marker count, then 8 bytes per marker
//! (an `f32` position in seconds, then for every marker but the last a `u32`
//! count of beats to the next marker, and for the last an `f32` BPM), then a
//! footer byte whose meaning is unknown. Follows Holzhaus/serato-tags (MIT);
//! see `THIRD-PARTY-NOTICES.md`.
//!
//! Real files break the format in ways this reader accepts: the footer byte
//! can be missing (triseratops #44), the marker count can be 0 (#46), and
//! more than one footer byte can follow.

use serde::Serialize;

use super::{TagError, be_u32};

const VERSION: [u8; 2] = [0x01, 0x00];
const MARKER_LEN: usize = 8;
/// A track needs at most a few dozen tempo changes; more means corrupt data.
const MAX_MARKERS: u32 = 4096;

/// A marker before the last: the beats until the next marker.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BeatMarker {
    pub position_s: f32,
    pub beats_to_next: u32,
}

/// The last marker, which carries the tempo from there to the end.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TerminalMarker {
    pub position_s: f32,
    pub bpm: f32,
}

/// Everything in one `Serato BeatGrid` tag.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct BeatGrid {
    pub markers: Vec<BeatMarker>,
    pub terminal: Option<TerminalMarker>,
    /// The footer byte, when present.
    pub footer: Option<u8>,
}

impl BeatGrid {
    /// The tempo of the first stretch: the terminal BPM for a single-marker
    /// grid, else computed from the first marker's beats and duration.
    pub fn first_bpm(&self) -> Option<f32> {
        let bpm = match (self.markers.first(), self.markers.get(1), &self.terminal) {
            (Some(first), Some(second), _) if first.beats_to_next > 0 => {
                let dt = second.position_s - first.position_s;
                (dt > 0.0).then(|| 60.0 * first.beats_to_next as f32 / dt)
            }
            (Some(first), None, Some(last)) if first.beats_to_next > 0 => {
                let dt = last.position_s - first.position_s;
                (dt > 0.0).then(|| 60.0 * first.beats_to_next as f32 / dt)
            }
            (None, _, Some(last)) => Some(last.bpm),
            _ => None,
        }?;
        (bpm.is_finite() && bpm > 0.0).then_some(bpm)
    }

    /// The number of markers, terminal included.
    pub fn marker_count(&self) -> usize {
        self.markers.len() + usize::from(self.terminal.is_some())
    }
}

fn be_f32(data: &[u8], at: usize) -> Option<f32> {
    be_u32(data, at).map(f32::from_bits)
}

/// Parses the tag data of `Serato BeatGrid`.
pub fn parse_beatgrid(data: &[u8]) -> Result<BeatGrid, TagError> {
    let err = |m: String| TagError::new("Serato BeatGrid", m);
    if data.get(..2) != Some(&VERSION) {
        return Err(err("unknown version header".into()));
    }
    let count = be_u32(data, 2).ok_or_else(|| err("cut off before the marker count".into()))?;
    if count > MAX_MARKERS {
        return Err(err(format!("implausible marker count {count}")));
    }
    let count = count as usize;
    let table = data
        .get(6..6 + count * MARKER_LEN)
        .ok_or_else(|| err(format!("{count} markers don't fit in {} bytes", data.len())))?;
    let mut grid = BeatGrid::default();
    for (i, marker) in table.as_chunks::<MARKER_LEN>().0.iter().enumerate() {
        let position_s = be_f32(marker.as_slice(), 0).unwrap_or(0.0);
        if !position_s.is_finite() {
            return Err(err(format!("marker {i} has a non-finite position")));
        }
        if i + 1 == count {
            let bpm = be_f32(marker.as_slice(), 4).unwrap_or(0.0);
            if !bpm.is_finite() {
                return Err(err("the terminal marker has a non-finite BPM".into()));
            }
            grid.terminal = Some(TerminalMarker { position_s, bpm });
        } else {
            grid.markers.push(BeatMarker {
                position_s,
                beats_to_next: be_u32(marker.as_slice(), 4).unwrap_or(0),
            });
        }
    }
    grid.footer = data.get(6 + count * MARKER_LEN).copied();
    Ok(grid)
}

#[cfg(test)]
pub(crate) mod fixtures {
    pub fn tag(
        non_terminal: &[(f32, u32)],
        terminal: Option<(f32, f32)>,
        footer: &[u8],
    ) -> Vec<u8> {
        let count = non_terminal.len() + usize::from(terminal.is_some());
        let mut d = vec![1, 0];
        d.extend_from_slice(&u32::try_from(count).unwrap().to_be_bytes());
        for (pos, beats) in non_terminal {
            d.extend_from_slice(&pos.to_be_bytes());
            d.extend_from_slice(&beats.to_be_bytes());
        }
        if let Some((pos, bpm)) = terminal {
            d.extend_from_slice(&pos.to_be_bytes());
            d.extend_from_slice(&bpm.to_be_bytes());
        }
        d.extend_from_slice(footer);
        d
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;

    #[test]
    fn parses_the_documented_example() {
        let data = [
            0x01, 0x00, 0, 0, 0, 1, 0x3e, 0x9c, 0x28, 0x38, 0x42, 0xe6, 0, 0, 0x37,
        ];
        let g = parse_beatgrid(&data).unwrap();
        assert!(g.markers.is_empty());
        let t = g.terminal.unwrap();
        assert!((t.position_s - 0.3047).abs() < 1e-3);
        assert!((t.bpm - 115.0).abs() < 1e-3);
        assert_eq!(g.footer, Some(0x37));
    }

    #[test]
    fn parses_several_markers() {
        let g =
            parse_beatgrid(&tag(&[(0.5, 64), (30.0, 32)], Some((45.0, 128.0)), &[0x12])).unwrap();
        assert_eq!(g.markers.len(), 2);
        assert_eq!(g.marker_count(), 3);
        assert_eq!(g.markers[1].beats_to_next, 32);
        assert!((g.first_bpm().unwrap() - 60.0 * 64.0 / 29.5).abs() < 1e-3);
    }

    #[test]
    fn a_missing_footer_byte_is_fine() {
        let g = parse_beatgrid(&tag(&[], Some((1.0, 120.0)), &[])).unwrap();
        assert_eq!(g.footer, None);
        assert_eq!(g.first_bpm(), Some(120.0));
    }

    #[test]
    fn extra_footer_bytes_are_ignored() {
        let g = parse_beatgrid(&tag(&[], Some((1.0, 120.0)), &[7, 0, 0])).unwrap();
        assert_eq!(g.footer, Some(7));
    }

    #[test]
    fn zero_markers_is_an_empty_grid() {
        let g = parse_beatgrid(&tag(&[], None, &[0])).unwrap();
        assert_eq!(g.marker_count(), 0);
        assert_eq!(g.first_bpm(), None);
        parse_beatgrid(&[1, 0, 0, 0, 0, 0]).unwrap();
    }

    #[test]
    fn malformed_data_is_an_error_not_a_panic() {
        assert!(parse_beatgrid(b"").is_err());
        assert!(parse_beatgrid(&[0, 1, 0, 0, 0, 0]).is_err());
        assert!(parse_beatgrid(&[1, 0, 0xff, 0xff, 0xff, 0xff]).is_err());
        assert!(parse_beatgrid(&[1, 0, 0, 0, 0, 3, 0, 0]).is_err());
        let nan = tag(&[], Some((f32::NAN, 120.0)), &[]);
        assert!(parse_beatgrid(&nan).is_err());
        let good = tag(&[(0.5, 64)], Some((45.0, 128.0)), &[1]);
        for cut in 0..good.len() {
            let _ = parse_beatgrid(&good[..cut]);
        }
    }
}
