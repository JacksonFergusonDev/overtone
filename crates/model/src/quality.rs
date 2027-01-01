use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{MaybeKnown, TimeRange, UnixMillis};

/// Automated spectral quality verdict for a track.
///
/// Verdicts only flag tracks for human review by ear and spectrogram.
/// Overtone never deletes or moves files based on a verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum QualityVerdict {
    /// Not analyzed yet.
    Unchecked,
    /// Spectrum is consistent with the container's claimed quality.
    Pass,
    /// Something looks off, but it is often a legitimate master (vinyl rip, lo-fi, heavy low-pass).
    Warning,
    /// Strong evidence of a lossy transcode or fake hi-res upsample.
    Suspect,
    /// Analysis ran but the audio carries too little high-frequency content
    /// to judge (common for dub, ambient, and older masters). Not flagged.
    Inconclusive,
}

impl QualityVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unchecked => "unchecked",
            Self::Pass => "pass",
            Self::Warning => "warning",
            Self::Suspect => "suspect",
            Self::Inconclusive => "inconclusive",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "unchecked" => Self::Unchecked,
            "pass" => Self::Pass,
            "warning" => Self::Warning,
            "suspect" => Self::Suspect,
            "inconclusive" => Self::Inconclusive,
            _ => return None,
        })
    }

    /// Whether the verdict asks a human to listen and look.
    pub fn needs_review(self) -> bool {
        matches!(self, Self::Warning | Self::Suspect)
    }
}

/// The DJ's own decision about a flagged track, kept separate from the
/// automated verdict so re-running analysis never erases a human judgement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    #[default]
    Unreviewed,
    /// Listened and looked: the flag was a false positive.
    VerifiedOk,
    /// Confirmed bad; the DJ wants to find a better copy. The file is left in place.
    ReplaceWanted,
}

impl ReviewStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unreviewed => "unreviewed",
            Self::VerifiedOk => "verified_ok",
            Self::ReplaceWanted => "replace_wanted",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "unreviewed" => Self::Unreviewed,
            "verified_ok" => Self::VerifiedOk,
            "replace_wanted" => Self::ReplaceWanted,
            _ => return None,
        })
    }
}

/// Spectral measurements and verdict recorded for one track.
#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct QualityReport {
    pub verdict: QualityVerdict,
    /// Estimated frequency where the spectrum's energy falls off, in Hz.
    pub cutoff_hz: Option<f32>,
    /// Confidence in the verdict, from 0.0 to 1.0.
    pub confidence: Option<f32>,
    /// Human-readable explanation of the verdict.
    pub reason: Option<String>,
    /// Version of the analyzer that produced this report, so reports from
    /// older heuristics can be re-run.
    pub analyzer_version: u32,
    pub analyzed_at: UnixMillis,
    pub review: ReviewStatus,
    pub reviewed_at: Option<UnixMillis>,
    /// What the spectral rules alone decided, before the model's opinion
    /// was weighed in. `None` in reports from before analyzer version 6.
    pub spectral_verdict: Option<QualityVerdict>,
    /// Confidence of `spectral_verdict`, from 0.0 to 1.0.
    pub spectral_confidence: Option<f32>,
    /// The trained model's opinion, for lossless files it could read.
    pub model: Option<ModelOpinion>,
    /// Whether a file declaring more than 16 bits holds zero-padded audio
    /// (either the whole file or whole passages).
    #[serde(default)]
    pub bit_depth_padded: bool,
}

named_enum! {
    /// A codec the trained model can name as a file's lossy source.
    SourceCodec {
        Mp3 => "mp3",
        Aac => "aac",
        Vorbis => "vorbis",
        Opus => "opus",
        Wma => "wma",
        Mp2 => "mp2",
        Musepack => "musepack",
    }
}

impl SourceCodec {
    /// The codec's name as people write it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Mp3 => "MP3",
            Self::Aac => "AAC",
            Self::Vorbis => "Vorbis",
            Self::Opus => "Opus",
            Self::Wma => "WMA",
            Self::Mp2 => "MP2",
            Self::Musepack => "Musepack",
        }
    }
}

/// A trained model's estimate that a lossless file was decoded from a lossy
/// source. It sees patterns the spectral rules don't, but can't say why, so
/// it is shown beside the spectral verdict rather than replacing it.
#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ModelOpinion {
    /// Model name and version, such as "lossprint 1.0".
    pub model: String,
    /// Probability that the audio was decoded from a lossy file, 0.0 to 1.0.
    pub transcode_probability: f32,
    /// Most likely source codec, when the model thinks it's a transcode.
    pub encoder: Option<MaybeKnown<SourceCodec>>,
    /// Estimated source bitrate in kbps, when the model thinks it's a transcode.
    pub bitrate_kbps: Option<f32>,
}

impl ModelOpinion {
    /// Probability at and above which the model calls a file a transcode.
    pub const TRANSCODE_THRESHOLD: f32 = 0.5;

    pub fn says_transcode(&self) -> bool {
        self.transcode_probability >= Self::TRANSCODE_THRESHOLD
    }
}

/// Loudness and level measurements from the analysis pass. Reports only:
/// Overtone never changes gain, trims silence, or rewrites audio.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct LoudnessReport {
    /// Integrated loudness (EBU R128), in LUFS. `None` for silence.
    pub integrated_lufs: Option<f64>,
    /// Loudness range (EBU Tech 3342), in LU.
    pub loudness_range_lu: Option<f64>,
    /// Highest true peak over all channels (4x oversampled), in dBTP.
    pub true_peak_dbtp: Option<f64>,
    /// Highest sample peak over all channels, in dBFS.
    pub sample_peak_dbfs: Option<f64>,
    /// Runs of at least three consecutive full-scale samples in a channel.
    pub clipped_runs: u64,
    /// Silence before the first sound above -60 dBFS, in milliseconds.
    pub leading_silence_ms: u64,
}

/// Shape of a detected high-frequency wall.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum WallShape {
    /// Steep cliff with a flat floor: typical of an encoder low-pass.
    Hard,
    /// Clear drop, but a shelf rather than a cliff (AAC-style, or an EQ).
    Soft,
}

/// High-frequency wall details for spectrogram overlays.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ForensicWall {
    pub kind: WallShape,
    pub cutoff_hz: f32,
    /// End of a faint two-step MP3 sfb21 shelf above `cutoff_hz`, or `cutoff_hz` itself.
    pub shelf_end_hz: f32,
    /// Mean level drop across the wall, in dB.
    pub drop_db: f32,
    /// Local slope across the cutoff, in dB per octave.
    pub steepness_db_per_oct: f32,
    /// Standard deviation of the floor above the wall, in dB.
    pub floor_spread_db: f32,
    /// Peak-hold gap between program below the wall and above it, in dB.
    pub hold_gap_db: f32,
    /// Highest frequency reached by sporadic passages above the wall, when present.
    pub sporadic_content_to_hz: Option<f32>,
}

/// Opus 20 kHz band-edge signature for spectrogram overlays.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ForensicOpusEdge {
    pub edge_hz: f32,
    pub step_db: f32,
    pub floor_spread_db: f32,
}

/// The lossy codec whose frame grid was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub enum LossyCodec {
    #[serde(rename = "MP3")]
    Mp3,
    #[serde(rename = "AAC")]
    Aac,
}

impl LossyCodec {
    pub fn name(self) -> &'static str {
        match self {
            Self::Mp3 => "MP3",
            Self::Aac => "AAC",
        }
    }
}

/// Confirmed MP3 or AAC inverse-MDCT frame grid hits for inspection overlays.
#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ForensicFrameGrid {
    pub codec: LossyCodec,
    pub hits: u32,
    pub segments: u32,
    /// Center timestamps of confirming 0.19 s segments, in seconds.
    pub hit_times_sec: Vec<f32>,
    pub zero_share: f32,
    pub control_share: f32,
    /// Original sample rate the audio was resampled back to when the grid
    /// only appeared after rate conversion (e.g. 44.1 kHz inside a 48 or 96 kHz file).
    #[serde(default)]
    pub resampled_to_hz: Option<u32>,
}

/// Trained model (lossprint) score for one 14.5-second window.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ModelWindowScore {
    pub start_sec: f32,
    pub end_sec: f32,
    pub transcode_probability: f32,
    pub bitrate_kbps: f32,
}

/// On-demand forensic evidence backing a track's quality verdict, for
/// spectrogram overlays and the aligned Mean + Peak-Hold profile.
#[derive(Debug, Clone, PartialEq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct TrackForensics {
    pub sample_rate_hz: u32,
    pub nyquist_hz: f32,
    pub duration_sec: f32,
    /// Expected frequency ceiling for the file's container and bitrate, in Hz.
    pub expected_cutoff_hz: Option<f32>,
    /// Short label for `expected_cutoff_hz`, such as `"320 kbps MP3"` or `"44.1 kHz lossless"`.
    pub expected_cutoff_label: Option<String>,
    pub wall: Option<ForensicWall>,
    pub opus_edge: Option<ForensicOpusEdge>,
    /// Highest frequency where peak-hold reaches audible content, in Hz.
    pub content_edge_hz: Option<f32>,
    /// Smoothed mean spectrum (0 Hz to Nyquist, Spek dB scale from -120 to 0).
    pub mean_db: Vec<f32>,
    /// 99th-percentile peak-hold spectrum (0 Hz to Nyquist, Spek dB scale from -120 to 0).
    pub hold_db: Vec<f32>,
    pub frame_grid: Option<ForensicFrameGrid>,
    /// Passages where a 24-bit file holds zero-padded 16-bit audio.
    pub padded_spans: Vec<TimeRange>,
    /// Per-window trained model scores across the track, when scored on Core ML.
    pub model_windows: Vec<ModelWindowScore>,
    /// Lowpass filter frequency declared in the MP3 LAME header, in Hz, when present.
    #[serde(default)]
    pub lame_lowpass_hz: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdict_strings_roundtrip() {
        for verdict in [
            QualityVerdict::Unchecked,
            QualityVerdict::Pass,
            QualityVerdict::Warning,
            QualityVerdict::Suspect,
            QualityVerdict::Inconclusive,
        ] {
            assert_eq!(QualityVerdict::parse(verdict.as_str()), Some(verdict));
            let json = serde_json::to_string(&verdict).expect("serialize");
            assert_eq!(json, format!("\"{}\"", verdict.as_str()));
        }
    }

    #[test]
    fn frame_grid_codecs_serialize_in_uppercase() {
        for (codec, name) in [(LossyCodec::Mp3, "MP3"), (LossyCodec::Aac, "AAC")] {
            assert_eq!(codec.name(), name);
            let json = serde_json::to_string(&codec).expect("serialize");
            assert_eq!(json, format!("\"{name}\""));
        }
    }

    /// A companion on a newer version may name a codec this one doesn't know.
    #[test]
    fn an_opinion_keeps_an_encoder_it_does_not_know() {
        for encoder in ["\"mp3\"", "\"atrac\"", "null"] {
            let json = format!(
                r#"{{"model":"lossprint 2.0","transcode_probability":0.75,"encoder":{encoder},"bitrate_kbps":null}}"#
            );
            let opinion: ModelOpinion = serde_json::from_str(&json).expect("read");
            assert_eq!(serde_json::to_string(&opinion).expect("write"), json);
        }
    }

    #[test]
    fn review_strings_roundtrip() {
        for status in [
            ReviewStatus::Unreviewed,
            ReviewStatus::VerifiedOk,
            ReviewStatus::ReplaceWanted,
        ] {
            assert_eq!(ReviewStatus::parse(status.as_str()), Some(status));
            let json = serde_json::to_string(&status).expect("serialize");
            assert_eq!(json, format!("\"{}\"", status.as_str()));
        }
    }
}
