//! A track's musical map: beats, bars, labeled sections, and which
//! instruments play when, from Apple's Music Understanding framework
//! (`engineering/plans/music-understanding.md`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::TrackSection;

/// An instrument group Music Understanding follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum Instrument {
    Vocal,
    Drum,
    Bass,
    Other,
}

impl Instrument {
    pub const ALL: [Self; 4] = [Self::Vocal, Self::Drum, Self::Bass, Self::Other];

    /// The framework's name for the group.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Vocal => "vocal",
            Self::Drum => "drum",
            Self::Bass => "bass",
            Self::Other => "other",
        }
    }
}

/// A span of a track, in seconds from its start.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TimeRange {
    pub start_sec: f32,
    pub end_sec: f32,
}

/// Where one instrument group plays, and how strongly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct InstrumentLane {
    pub instrument: Instrument,
    /// Where it is present.
    pub spans: Vec<TimeRange>,
    /// Activity at [`MusicMap::curve_interval_sec`] steps, 0 (silent) to
    /// 255 (fully active). See [`activity_level`].
    pub activity: Vec<u8>,
}

/// Everything Overtone keeps from one Music Understanding analysis. Curves
/// are quantized to bytes so a whole library stays small.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MusicMap {
    pub duration_sec: f32,
    /// The framework's tempo for the whole track. Drum and bass usually
    /// comes back at half tempo.
    pub bpm: Option<f32>,
    /// Every beat, in seconds. Follows tempo drift in live-played tracks.
    pub beats: Vec<f32>,
    /// Bar starts (downbeats). Every bar is assumed to be 4 beats.
    pub bars: Vec<f32>,
    /// The largest parts of the track, usually 8 or 16 bars, labeled by
    /// Overtone from instrument activity and loudness.
    pub sections: Vec<TrackSection>,
    /// Starts of the middle level, usually 4 bars. Every section start is
    /// one.
    pub segment_starts: Vec<f32>,
    /// Starts of the smallest level, usually 2 bars. Every segment start is
    /// one.
    pub phrase_starts: Vec<f32>,
    /// Time of the first value of every curve.
    pub curve_start_sec: f32,
    /// Seconds between curve values.
    pub curve_interval_sec: f32,
    /// Vocal, drum, bass, and other, in that order.
    pub instruments: Vec<InstrumentLane>,
    /// Short-term (3 s) loudness at the curve steps. See [`loudness_lufs`].
    pub loudness: Vec<u8>,
    /// BS.1770 integrated loudness; `None` for silence.
    pub integrated_lufs: Option<f32>,
}

/// The LUFS a loudness byte of 0 stands for, and what silence reads as.
pub const LOUDNESS_FLOOR_LUFS: f32 = -70.0;
/// Loudness bytes per LU.
pub const LOUDNESS_STEPS_PER_LU: f32 = 3.0;

/// Quantizes an activity value in `0.0..=1.0`.
pub fn activity_byte(value: f32) -> u8 {
    // Clamped to 0..=255 first, so the cast can't truncate.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let byte = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    byte
}

/// An activity byte back in `0.0..=1.0`.
pub fn activity_level(byte: u8) -> f32 {
    f32::from(byte) / 255.0
}

/// Quantizes a loudness in LUFS to a third of an LU, from -70 to +15.
pub fn loudness_byte(lufs: f32) -> u8 {
    let steps = ((lufs - LOUDNESS_FLOOR_LUFS) * LOUDNESS_STEPS_PER_LU).round();
    // Clamped to 0..=255 first, so the cast can't truncate.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let byte = if steps.is_finite() {
        steps.clamp(0.0, 255.0) as u8
    } else {
        0
    };
    byte
}

/// A loudness byte back in LUFS.
pub fn loudness_lufs(byte: u8) -> f32 {
    LOUDNESS_FLOOR_LUFS + f32::from(byte) / LOUDNESS_STEPS_PER_LU
}

impl MusicMap {
    pub fn lane(&self, instrument: Instrument) -> Option<&InstrumentLane> {
        self.instruments.iter().find(|l| l.instrument == instrument)
    }

    /// The curve index for `sec`, clamped into `0..len`.
    pub fn curve_index(&self, sec: f32, len: usize) -> Option<usize> {
        if len == 0 || self.curve_interval_sec <= 0.0 {
            return None;
        }
        let steps = ((sec - self.curve_start_sec) / self.curve_interval_sec).floor();
        // Clamped to 0..len first, so the cast can't truncate.
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let index = steps.clamp(0.0, (len - 1) as f32) as usize;
        Some(index)
    }

    /// Seconds from the start before `instrument` first plays, or the whole
    /// track when it never does.
    pub fn free_intro_sec(&self, instrument: Instrument) -> f32 {
        self.lane(instrument)
            .and_then(|l| l.spans.iter().map(|s| s.start_sec).reduce(f32::min))
            .unwrap_or(self.duration_sec)
            .clamp(0.0, self.duration_sec)
    }

    /// Seconds after `instrument` last plays to the end, or the whole track
    /// when it never does.
    pub fn free_outro_sec(&self, instrument: Instrument) -> f32 {
        self.lane(instrument)
            .and_then(|l| l.spans.iter().map(|s| s.end_sec).reduce(f32::max))
            .map_or(self.duration_sec, |end| self.duration_sec - end)
            .clamp(0.0, self.duration_sec)
    }

    /// Whole bars that start before `sec`.
    pub fn bars_before(&self, sec: f32) -> usize {
        self.bars.iter().take_while(|&&b| b < sec - 0.01).count()
    }

    /// Whole bars that start at or after `sec`.
    pub fn bars_from(&self, sec: f32) -> usize {
        self.bars.iter().filter(|&&b| b >= sec - 0.01).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> MusicMap {
        MusicMap {
            duration_sec: 20.0,
            bpm: Some(120.0),
            beats: (0..40).map(|i| i as f32 * 0.5).collect(),
            bars: (0..10).map(|i| i as f32 * 2.0).collect(),
            sections: Vec::new(),
            segment_starts: Vec::new(),
            phrase_starts: Vec::new(),
            curve_start_sec: 0.0,
            curve_interval_sec: 0.1,
            instruments: vec![InstrumentLane {
                instrument: Instrument::Vocal,
                spans: vec![
                    TimeRange {
                        start_sec: 4.0,
                        end_sec: 8.0,
                    },
                    TimeRange {
                        start_sec: 10.0,
                        end_sec: 14.0,
                    },
                ],
                activity: vec![0, 255],
            }],
            loudness: Vec::new(),
            integrated_lufs: None,
        }
    }

    #[test]
    fn quantization_round_trips_within_half_a_step() {
        for value in [0.0, 0.25, 0.5, 1.0] {
            assert!((activity_level(activity_byte(value)) - value).abs() <= 0.51 / 255.0);
        }
        for lufs in [-70.0, -23.0, -8.4, 0.0, 5.0] {
            assert!((loudness_lufs(loudness_byte(lufs)) - lufs).abs() <= 0.51 / 3.0);
        }
        assert_eq!(loudness_byte(f32::NEG_INFINITY), 0);
        assert_eq!(loudness_byte(-90.0), 0);
        assert_eq!(loudness_byte(40.0), 255);
        assert_eq!(activity_byte(2.0), 255);
    }

    #[test]
    fn free_intro_and_outro_count_to_the_spans() {
        let map = map();
        assert_eq!(map.free_intro_sec(Instrument::Vocal), 4.0);
        assert_eq!(map.free_outro_sec(Instrument::Vocal), 6.0);
        assert_eq!(map.bars_before(4.0), 2);
        assert_eq!(map.bars_from(14.0), 3);
        // A missing lane plays nowhere.
        assert_eq!(map.free_intro_sec(Instrument::Drum), 20.0);
        assert_eq!(map.free_outro_sec(Instrument::Drum), 20.0);
    }

    #[test]
    fn curve_index_clamps_to_the_curve() {
        let map = map();
        assert_eq!(map.curve_index(-1.0, 10), Some(0));
        assert_eq!(map.curve_index(0.25, 10), Some(2));
        assert_eq!(map.curve_index(99.0, 10), Some(9));
        assert_eq!(map.curve_index(1.0, 0), None);
    }
}
