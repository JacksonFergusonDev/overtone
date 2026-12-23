use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SetChapter {
    pub start_sec: f64,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SetAnalysis {
    pub duration_sec: f64,
    pub waveform: Vec<[f32; 2]>,
    pub stereo: SetStereo,
    /// Percent of decoded samples at or above full scale.
    pub full_scale_percent: f64,
    /// Share of the signal's energy below roughly 120 Hz.
    pub bass_percent: f64,
    pub stereo_difference_db: Option<f64>,
    pub skipped_packets: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SetStereo {
    Mono,
    NearMono,
    Narrow,
    Stereo,
    Unclassified,
}
