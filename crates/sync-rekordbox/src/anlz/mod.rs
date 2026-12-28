//! Pioneer / AlphaTheta Rekordbox ANLZ (`ANLZ0000.DAT` and `ANLZ0000.EXT`)
//! encoder and structural validator.
//!
//! Each exported track on a CDJ USB stick gets a companion directory under
//! `PIONEER/USBANLZ/Pxxx/<8-hex>/` containing:
//! - `ANLZ0000.DAT`: `PMAI`, `PPTH`, `PQTZ`, `PWAV`, `PWV2`, and `PCOB`
//! - `ANLZ0000.EXT`: `PMAI`, `PPTH`, `PWV3`, `PCOB`, `PCO2`, `PWV5`, and `PWV4`

mod validate;
mod writer;

#[cfg(test)]
mod tests;

use thiserror::Error;

pub use validate::{ParsedAnlz, ParsedBeatEntry, ParsedCueEntry, ParsedTagHeader, validate_anlz};
pub use writer::{
    PWAV_COLUMNS, PWV2_COLUMNS, PWV3_ENTRIES_PER_SEC, PWV4_COLUMNS, build_anlz, estimate_anlz_bytes,
};

/// Errors produced when encoding or validating Rekordbox ANLZ files.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AnlzError {
    #[error("invalid ANLZ input: {0}")]
    InvalidInput(String),
    #[error("invalid ANLZ binary format: {0}")]
    InvalidFormat(String),
}

/// Deterministic relative paths on a USB stick for one track's ANLZ files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnlzPaths {
    /// Relative to USB root, no leading slash: `PIONEER/USBANLZ/Pxxx/<8-hex>/ANLZ0000.DAT`.
    pub dat_relative: String,
    /// Relative to USB root, no leading slash: `PIONEER/USBANLZ/Pxxx/<8-hex>/ANLZ0000.EXT`.
    pub ext_relative: String,
    /// Leading-slash path written into `export.pdb` `TrackRow.analyze_path`.
    pub pdb_analyze_path: String,
}

/// Derives deterministic, FAT32-safe `PIONEER/USBANLZ/Pxxx/<8-hex>/ANLZ0000.{DAT,EXT}`
/// paths from a track's leading-slash USB `file_path`.
pub fn anlz_paths_for(usb_file_path: &str) -> AnlzPaths {
    let hash = blake3::hash(usb_file_path.as_bytes());
    let bytes = hash.as_bytes();
    let bucket_raw = u16::from_be_bytes([bytes[0], bytes[1]]);
    let bucket = (bucket_raw % 999) + 1; // P001..=P999
    let dir_id = u32::from_be_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]);
    let base = format!("PIONEER/USBANLZ/P{bucket:03}/{dir_id:08X}");
    let dat_relative = format!("{base}/ANLZ0000.DAT");
    let ext_relative = format!("{base}/ANLZ0000.EXT");
    let pdb_analyze_path = format!("/{dat_relative}");
    AnlzPaths {
        dat_relative,
        ext_relative,
        pdb_analyze_path,
    }
}

/// One beat tick in a `PQTZ` beatgrid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BeatGridEntry {
    /// Beat within the 4/4 bar (`1..=4`, where `1` is the downbeat).
    pub beat_number: u16,
    /// Tempo at this beat in hundredths of a BPM (`round(bpm * 100)`).
    pub tempo_hundredths: u16,
    /// Beat position in milliseconds from the start of the track.
    pub time_ms: u32,
}

/// Single cue point vs loop cue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueKind {
    Single,
    Loop { end_ms: u32 },
}

/// A hot cue (`hot_cue_slot = Some(1..=8)`) or memory cue (`None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CueEntry {
    /// `Some(1..=8)` for hot cues A..H, `None` for memory cues.
    pub hot_cue_slot: Option<u8>,
    pub position_ms: u32,
    pub kind: CueKind,
    pub color_rgb: Option<[u8; 3]>,
    pub comment: String,
}

/// Encoded `.DAT` and `.EXT` byte buffers for one track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnlzFiles {
    pub dat: Vec<u8>,
    pub ext: Vec<u8>,
}

/// Everything needed to generate `ANLZ0000.DAT` and `ANLZ0000.EXT` for a track.
#[derive(Debug, Clone, PartialEq)]
pub struct AnlzTrackInput {
    /// Must match `PdbTrack.file_path` exactly (leading `/`, forward slashes).
    pub file_path: String,
    pub duration_ms: u64,
    /// Ordered beatgrid entries for `PQTZ`.
    pub beats: Vec<BeatGridEntry>,
    /// Min/max amplitude pairs in `-1.0..=1.0` from Overtone's cached waveform.
    pub waveform_buckets: Vec<[f32; 2]>,
    /// Hot cues and memory cues (converted from Serato tags when available).
    pub cues: Vec<CueEntry>,
}

/// Builds a clean constant-BPM beatgrid starting at `first_beat_ms` up to
/// `duration_ms`.
pub fn constant_bpm_beatgrid(bpm: f64, duration_ms: u64, first_beat_ms: u64) -> Vec<BeatGridEntry> {
    if !bpm.is_finite() || !(20.0..=400.0).contains(&bpm) || duration_ms == 0 {
        return Vec::new();
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let tempo_hundredths = (bpm * 100.0).round().clamp(1.0, f64::from(u16::MAX)) as u16;
    let step_ms = 60_000.0 / bpm;
    let mut entries = Vec::new();
    let mut index = 0u64;
    loop {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let time_ms = first_beat_ms as f64 + index as f64 * step_ms;
        if time_ms > duration_ms as f64 {
            break;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let time_u32 = time_ms.round().clamp(0.0, f64::from(u32::MAX)) as u32;
        let beat_number = u16::try_from((index % 4) + 1).expect("1..=4");
        entries.push(BeatGridEntry {
            beat_number,
            tempo_hundredths,
            time_ms: time_u32,
        });
        index += 1;
        if entries.len() >= 10_000 {
            break;
        }
    }
    entries
}

/// Converts beat timestamps (seconds) and downbeat timestamps (seconds) into
/// Rekordbox `PQTZ` entries.
pub fn beatgrid_from_beats(
    beats_sec: &[f32],
    downbeats_sec: &[f32],
    fallback_bpm: Option<f64>,
) -> Vec<BeatGridEntry> {
    if beats_sec.is_empty() {
        return Vec::new();
    }
    let fallback_tempo =
        fallback_bpm
            .filter(|b| b.is_finite() && *b > 0.0)
            .map_or(12_000u16, |b| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let t = (b * 100.0).round().clamp(1.0, f64::from(u16::MAX)) as u16;
                t
            });

    let is_downbeat = |t: f32| -> bool {
        if downbeats_sec.is_empty() {
            return false;
        }
        let idx = downbeats_sec.partition_point(|&d| d < t - 0.04);
        downbeats_sec
            .get(idx)
            .is_some_and(|&d| (d - t).abs() <= 0.04)
    };

    let mut out = Vec::with_capacity(beats_sec.len());
    let mut phase = 0u16;
    let mut prev_ms = 0u32;
    for (i, &t) in beats_sec.iter().enumerate() {
        if !t.is_finite() || t < 0.0 {
            continue;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let time_ms = (f64::from(t) * 1000.0)
            .round()
            .clamp(0.0, f64::from(u32::MAX)) as u32;
        if !out.is_empty() && time_ms <= prev_ms {
            continue;
        }
        prev_ms = time_ms;

        let beat_number = if (!downbeats_sec.is_empty() && is_downbeat(t)) || phase == 0 {
            phase = 1;
            1
        } else {
            phase = (phase % 4) + 1;
            phase
        };

        let tempo_hundredths = beats_sec
            .get(i + 1)
            .map(|&next| f64::from(next) - f64::from(t))
            .filter(|&dt| dt.is_finite() && (0.15..=3.0).contains(&dt))
            .map_or(fallback_tempo, |dt| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let bpm100 = (6_000.0 / dt).round().clamp(1.0, f64::from(u16::MAX)) as u16;
                bpm100
            });

        out.push(BeatGridEntry {
            beat_number,
            tempo_hundredths,
            time_ms,
        });
    }
    out
}
