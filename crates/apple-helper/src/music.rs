//! Music Understanding results (macOS 27 and later), as the helper's
//! `musicUnderstanding.analyze` command returns them. Times are seconds from
//! the start of the track.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{HelperError, HelperProcess};

/// The helper's feature name.
pub const FEATURE: &str = "musicUnderstanding";

/// About 3 to 6 s a track on an M3; this leaves room for long mixes.
pub const ANALYZE_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Analysis {
    Rhythm,
    Key,
    Structure,
    InstrumentActivity,
    Loudness,
    Pace,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalyzeOptions {
    /// Which analyses to run; all when `None`. Fewer is faster.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analyses: Option<Vec<Analysis>>,
    /// Seconds per value of the activity and loudness curves, each value
    /// the highest in its window (0.5 when `None`; 0 keeps the framework's
    /// 20 activity and 10 loudness values a second).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub curve_interval: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TimeSpan {
    pub start: f64,
    pub end: f64,
}

/// Values at a fixed interval: `values[i]` is at `start + i * interval`
/// seconds.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Curve {
    pub start: f64,
    pub interval: f64,
    pub values: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpanValue {
    pub start: f64,
    pub end: f64,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rhythm {
    pub beats: Vec<f64>,
    /// Bar starts (downbeats).
    pub bars: Vec<f64>,
    /// The framework's tempo for the whole track. Drum and bass usually comes
    /// back at half tempo with a half-time grid, so offer half and double.
    pub bpm: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeySpan {
    pub start: f64,
    pub end: f64,
    /// 0 for C through 11 for B.
    pub pitch_class: u8,
    /// As the framework spells it, such as `F#` or `Gb`.
    pub tonic: String,
    pub minor: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Structure {
    /// The largest parts of the track. Unlabeled.
    pub sections: Vec<TimeSpan>,
    pub segments: Vec<TimeSpan>,
    pub phrases: Vec<TimeSpan>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstrumentActivity {
    /// Where the instrument group is present.
    pub spans: Vec<TimeSpan>,
    /// How active it is, 0 to 1.
    pub activity: Curve,
}

/// The LUFS the helper reports for silence.
pub const SILENT_LUFS: f64 = -70.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Loudness {
    /// LUFS; `None` for silence.
    pub integrated: Option<f64>,
    /// Stops at about 0 dB and is timed at the track's end, so it can't
    /// detect clipping. Use Overtone's own true peak for that.
    pub peak: f64,
    /// Short-term (3 s) loudness in LUFS, silence at [`SILENT_LUFS`].
    #[serde(default)]
    pub short_term: Option<Curve>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MusicAnalysis {
    /// The macOS build that analyzed it. The models change with the OS.
    pub os_build: String,
    pub duration: Option<f64>,
    pub rhythm: Option<Rhythm>,
    pub keys: Option<Vec<KeySpan>>,
    pub structure: Option<Structure>,
    /// By group: `vocal`, `drum`, `bass`, `other`.
    pub instruments: Option<BTreeMap<String, InstrumentActivity>>,
    pub loudness: Option<Loudness>,
    /// Events per minute over spans.
    pub pace: Option<Vec<SpanValue>>,
}

impl MusicAnalysis {
    /// The longest key span's key, as the track's main key.
    pub fn main_key(&self) -> Option<&KeySpan> {
        self.keys
            .as_ref()?
            .iter()
            .max_by(|a, b| (a.end - a.start).total_cmp(&(b.end - b.start)))
    }

    /// Seconds from the start before the first vocal, or the whole track
    /// when there are no vocals. `None` when activity wasn't analyzed.
    pub fn vocal_free_intro(&self) -> Option<f64> {
        let vocal = self.instruments.as_ref()?.get("vocal");
        let first = vocal.and_then(|v| v.spans.iter().map(|s| s.start).reduce(f64::min));
        first.or(self.duration)
    }

    /// Seconds after the last vocal to the end of the track.
    pub fn vocal_free_outro(&self) -> Option<f64> {
        let duration = self.duration?;
        let vocal = self.instruments.as_ref()?.get("vocal");
        let last = vocal.and_then(|v| v.spans.iter().map(|s| s.end).reduce(f64::max));
        Some(last.map_or(duration, |end| (duration - end).max(0.0)))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Params<'a> {
    path: &'a str,
    #[serde(flatten)]
    options: &'a AnalyzeOptions,
}

/// Analyzes the audio file at `path` with a running helper.
pub fn analyze(
    helper: &mut HelperProcess,
    path: &Path,
    options: &AnalyzeOptions,
) -> Result<MusicAnalysis, HelperError> {
    let path = path
        .to_str()
        .ok_or_else(|| HelperError::Protocol(format!("{} isn't valid UTF-8", path.display())))?;
    helper.request(
        "musicUnderstanding.analyze",
        &Params { path, options },
        ANALYZE_TIMEOUT,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"osBuild":"26B131","duration":233.0,
        "rhythm":{"beats":[0.2,0.66],"bars":[0.2],"bpm":132},
        "keys":[{"start":0,"end":30,"pitchClass":7,"tonic":"G","minor":false},
                {"start":30,"end":233,"pitchClass":4,"tonic":"E","minor":true}],
        "instruments":{"vocal":{"spans":[{"start":22.5,"end":49},{"start":144,"end":209.5}],"activity":{"start":0,"interval":0.1,"values":[]}},
                       "drum":{"spans":[{"start":0,"end":232}],"activity":{"start":0,"interval":0.1,"values":[0.9]}}},
        "loudness":{"integrated":-10.7,"peak":-0.0003,"shortTerm":{"start":0.1,"interval":0.1,"values":[-70,-20.5]}}}"#;

    #[test]
    fn decodes_the_helpers_answer() {
        let analysis: MusicAnalysis = serde_json::from_str(SAMPLE).unwrap();
        assert_eq!(analysis.rhythm.as_ref().unwrap().bpm, Some(132.0));
        assert!(analysis.structure.is_none());
        let key = analysis.main_key().unwrap();
        assert_eq!((key.pitch_class, key.minor), (4, true));
        assert_eq!(analysis.vocal_free_intro(), Some(22.5));
        assert_eq!(analysis.vocal_free_outro(), Some(23.5));
        let loudness = analysis.loudness.unwrap();
        assert_eq!(loudness.short_term.unwrap().values, vec![-70.0, -20.5]);
    }

    #[test]
    fn instrumental_tracks_are_vocal_free_throughout() {
        let mut analysis: MusicAnalysis = serde_json::from_str(SAMPLE).unwrap();
        analysis.instruments.as_mut().unwrap().remove("vocal");
        assert_eq!(analysis.vocal_free_intro(), Some(233.0));
        assert_eq!(analysis.vocal_free_outro(), Some(233.0));
    }

    #[test]
    fn options_serialize_in_the_helpers_shape() {
        let options = AnalyzeOptions {
            analyses: Some(vec![Analysis::Rhythm, Analysis::InstrumentActivity]),
            curve_interval: None,
        };
        let json = serde_json::to_value(Params {
            path: "/a.flac",
            options: &options,
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({"path": "/a.flac", "analyses": ["rhythm", "instrumentActivity"]})
        );
    }
}
