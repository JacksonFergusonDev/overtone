//! A trained model's second opinion on lossless files, from
//! [lossprint](https://github.com/maxdjohnson/lossprint) (MIT code and
//! weights), and how it is weighed against the spectral rules.
//!
//! The model reads WAV, AIFF, and FLAC (not ALAC) and returns the probability
//! that the audio was decoded from a lossy file, with the likely codec and
//! bitrate. On `local/` it agreed with every spectral Suspect, cleared the
//! steep 20 kHz walls the rules leave as Warnings, and caught soft 16 kHz
//! shelves the rules pass; see "Analyzer version 6" in
//! `engineering/decisions/audio-quality-analysis.md`.
//!
//! It can't say why, so it never decides alone: a model flag on a file the
//! rules pass makes it a Warning, and only a model flag that agrees with a
//! spectral Warning makes it Suspect.

use std::fs::File;
use std::path::Path;
use std::sync::{Condvar, Mutex, OnceLock};

use lossprint::{Encoder, Scanner};
use overtone_model::{AudioFormat, ModelOpinion, QualityReport, QualityVerdict};

use super::verdict::HIRES_MIN_RATE_HZ;

/// Name and version stored with each opinion.
pub const MODEL_NAME: &str = "lossprint 1.0";

/// Model probability at which a spectral Warning becomes Suspect.
const AGREE_SUSPECT_PROBABILITY: f32 = 0.9;
/// Confidence kept for a spectral Suspect the model calls clean.
const DISPUTED_SUSPECT_SCALE: f32 = 0.8;

/// Model runs allowed at once. One run holds about 500 MB at its peak, so
/// four audit workers scoring together would hold 2 GB.
const MAX_CONCURRENT_RUNS: usize = 2;

/// Whether the model can read files of this format.
pub fn applies_to(format: AudioFormat) -> bool {
    matches!(
        format,
        AudioFormat::Flac | AudioFormat::Wav | AudioFormat::Aiff
    )
}

fn scanner() -> Option<&'static Scanner> {
    static SCANNER: OnceLock<Option<Scanner>> = OnceLock::new();
    SCANNER.get_or_init(|| Scanner::new().ok()).as_ref()
}

/// A counting semaphore over model runs.
struct Slots {
    free: Mutex<usize>,
    freed: Condvar,
}

struct Slot<'a>(&'a Slots);

impl Slots {
    fn take(&self) -> Slot<'_> {
        let mut free = self
            .free
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while *free == 0 {
            free = self
                .freed
                .wait(free)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        *free -= 1;
        Slot(self)
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        *self
            .0
            .free
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
        self.0.freed.notify_one();
    }
}

static SLOTS: Slots = Slots {
    free: Mutex::new(MAX_CONCURRENT_RUNS),
    freed: Condvar::new(),
};

/// Scores `path` with the model. `None` when the model couldn't load or
/// couldn't read the file (too short, more than two channels, an unusual
/// sample rate): the spectral verdict then stands alone.
pub fn score(path: &Path) -> Option<ModelOpinion> {
    let scanner = scanner()?;
    let file = File::open(path).ok()?;
    let score = {
        let _slot = SLOTS.take();
        scanner.score_file(file).ok()?
    };
    let probability = score.transcode_probability();
    let transcode = probability >= ModelOpinion::TRANSCODE_THRESHOLD;
    Some(ModelOpinion {
        model: MODEL_NAME.to_string(),
        transcode_probability: probability,
        encoder: transcode.then(|| codec_id(score.most_likely_encoder().0).to_string()),
        bitrate_kbps: transcode.then(|| score.bitrate_kbps()),
    })
}

/// Our identifier for a model encoder: AAC encoders are one codec here.
fn codec_id(encoder: Encoder) -> &'static str {
    match encoder {
        Encoder::FfmpegAac | Encoder::AacAt | Encoder::FdkAac => "aac",
        other => other.as_str(),
    }
}

fn codec_label(id: &str) -> &str {
    match id {
        "mp3" => "MP3",
        "aac" => "AAC",
        "opus" => "Opus",
        "vorbis" => "Vorbis",
        "wma" => "WMA",
        "mp2" => "MP2",
        "musepack" => "Musepack",
        other => other,
    }
}

/// A probability as a percentage that doesn't round a near-certain 99.6%
/// up to 100% or a slight 0.3% down to 0%.
fn percent(probability: f32) -> String {
    let p = probability * 100.0;
    if p > 99.0 && p < 100.0 || p > 0.0 && p < 1.0 {
        // Clamped so 99.97% doesn't round to "100.0%" or 0.03% to "0.0%".
        format!("{:.1}%", p.clamp(0.1, 99.9))
    } else {
        format!("{p:.0}%")
    }
}

fn source_phrase(opinion: &ModelOpinion) -> String {
    let codec = opinion
        .encoder
        .as_deref()
        .map_or("a lossy codec", codec_label);
    match opinion.bitrate_kbps {
        Some(kbps) => format!("{codec} at about {kbps:.0} kbps"),
        None => codec.to_string(),
    }
}

/// Weighs the model's opinion into `report`, whose verdict and confidence
/// are the spectral rules' own, and records both. `sample_rate_hz` is the
/// file's, since a hi-res file's Warning is about upsampling, which the
/// model can't see. An Unchecked report is left alone.
pub fn combine(report: &mut QualityReport, opinion: ModelOpinion, sample_rate_hz: u32) {
    let spectral = report.verdict;
    if spectral == QualityVerdict::Unchecked {
        return;
    }
    report.spectral_verdict = Some(spectral);
    report.spectral_confidence = report.confidence;
    let p = opinion.transcode_probability;
    let mut note = None;
    if opinion.says_transcode() {
        let source = source_phrase(&opinion);
        match spectral {
            QualityVerdict::Pass | QualityVerdict::Inconclusive => {
                report.verdict = QualityVerdict::Warning;
                report.confidence = Some(p);
                note = Some(format!(
                    "The spectral rules found nothing, but the trained model disagrees: it rates \
                     this {} likely to be decoded from {source}. Look in the spectrogram for a \
                     soft shelf, often near 16 kHz, that loud content still crosses",
                    percent(p)
                ));
            }
            QualityVerdict::Warning if p >= AGREE_SUSPECT_PROBABILITY => {
                report.verdict = QualityVerdict::Suspect;
                report.confidence = Some(report.confidence.unwrap_or(0.0).max(p));
                note = Some(format!(
                    "The trained model agrees: it rates this {} likely to be decoded from \
                     {source}, so both checks point to a lossy source",
                    percent(p)
                ));
            }
            QualityVerdict::Warning | QualityVerdict::Suspect => {
                note = Some(format!(
                    "The trained model agrees: {} likely decoded from {source}",
                    percent(p)
                ));
            }
            QualityVerdict::Unchecked => {}
        }
    } else {
        let clean = percent(1.0 - p);
        match spectral {
            QualityVerdict::Warning if sample_rate_hz >= HIRES_MIN_RATE_HZ => {
                note = Some(format!(
                    "The trained model finds no sign of a lossy source ({clean} clean), though it \
                     can't tell whether the file was upsampled"
                ));
            }
            QualityVerdict::Warning => {
                note = Some(format!(
                    "The trained model finds no sign of a lossy source ({clean} clean), which \
                     points to a genuine master with a steep low-pass"
                ));
            }
            QualityVerdict::Suspect => {
                report.confidence = report.confidence.map(|c| c * DISPUTED_SUSPECT_SCALE);
                note = Some(format!(
                    "The trained model disagrees and finds no sign of a lossy source ({clean} \
                     clean). The spectral evidence above is specific, so trust it unless the \
                     spectrogram says otherwise"
                ));
            }
            QualityVerdict::Pass | QualityVerdict::Inconclusive | QualityVerdict::Unchecked => {}
        }
    }
    if let Some(note) = note {
        report.reason = Some(match report.reason.take() {
            Some(reason) => format!("{}. {note}.", reason.trim_end_matches('.')),
            None => format!("{note}."),
        });
    }
    report.model = Some(opinion);
}

#[cfg(test)]
mod tests {
    use overtone_model::ReviewStatus;

    use super::*;

    fn report(verdict: QualityVerdict, confidence: f32) -> QualityReport {
        QualityReport {
            verdict,
            cutoff_hz: None,
            confidence: Some(confidence),
            reason: Some("Spectral reason".into()),
            analyzer_version: 6,
            analyzed_at: 0,
            review: ReviewStatus::Unreviewed,
            reviewed_at: None,
            spectral_verdict: None,
            spectral_confidence: None,
            model: None,
        }
    }

    fn opinion(p: f32) -> ModelOpinion {
        let transcode = p >= 0.5;
        ModelOpinion {
            model: MODEL_NAME.into(),
            transcode_probability: p,
            encoder: transcode.then(|| "mp3".into()),
            bitrate_kbps: transcode.then_some(283.4),
        }
    }

    fn combined(verdict: QualityVerdict, p: f32) -> QualityReport {
        let mut report = report(verdict, 0.7);
        combine(&mut report, opinion(p), 44_100);
        report
    }

    #[test]
    fn model_flag_on_a_pass_makes_a_warning() {
        let report = combined(QualityVerdict::Pass, 0.997);
        assert_eq!(report.verdict, QualityVerdict::Warning);
        assert_eq!(report.spectral_verdict, Some(QualityVerdict::Pass));
        assert_eq!(report.spectral_confidence, Some(0.7));
        assert_eq!(report.confidence, Some(0.997));
        let reason = report.reason.expect("reason");
        assert!(reason.starts_with("Spectral reason. "), "{reason}");
        assert!(reason.contains("99.7% likely"), "{reason}");
        assert!(reason.contains("MP3 at about 283 kbps"), "{reason}");
    }

    #[test]
    fn agreement_with_a_warning_makes_a_suspect_only_when_strong() {
        assert_eq!(
            combined(QualityVerdict::Warning, 0.95).verdict,
            QualityVerdict::Suspect
        );
        assert_eq!(
            combined(QualityVerdict::Warning, 0.7).verdict,
            QualityVerdict::Warning
        );
    }

    #[test]
    fn a_clean_model_never_lowers_a_verdict() {
        let warning = combined(QualityVerdict::Warning, 0.0);
        assert_eq!(warning.verdict, QualityVerdict::Warning);
        assert!(warning.reason.expect("reason").contains("genuine master"));

        let suspect = combined(QualityVerdict::Suspect, 0.02);
        assert_eq!(suspect.verdict, QualityVerdict::Suspect);
        assert!((suspect.confidence.expect("confidence") - 0.56).abs() < 1e-6);
        assert!(suspect.reason.expect("reason").contains("98% clean"));

        let pass = combined(QualityVerdict::Pass, 0.1);
        assert_eq!(pass.verdict, QualityVerdict::Pass);
        assert_eq!(pass.reason.as_deref(), Some("Spectral reason"));
        assert!(pass.model.is_some());
    }

    #[test]
    fn a_clean_model_on_a_hires_warning_leaves_upsampling_open() {
        let mut hires = report(QualityVerdict::Warning, 0.4);
        combine(&mut hires, opinion(0.01), 96_000);
        let reason = hires.reason.expect("reason");
        assert!(reason.contains("upsampled"), "{reason}");
        assert!(!reason.contains("steep low-pass"), "{reason}");
    }

    #[test]
    fn an_unchecked_report_is_left_alone() {
        let mut unchecked = report(QualityVerdict::Unchecked, 0.0);
        combine(&mut unchecked, opinion(0.99), 44_100);
        assert_eq!(unchecked.verdict, QualityVerdict::Unchecked);
        assert!(unchecked.model.is_none());
        assert!(unchecked.spectral_verdict.is_none());
    }

    #[test]
    fn aac_encoders_share_one_codec_id() {
        assert_eq!(codec_id(Encoder::FfmpegAac), "aac");
        assert_eq!(codec_id(Encoder::AacAt), "aac");
        assert_eq!(codec_id(Encoder::Opus), "opus");
    }

    #[test]
    fn percentages_keep_near_certain_values_apart() {
        assert_eq!(percent(0.997), "99.7%");
        assert_eq!(percent(1.0), "100%");
        assert_eq!(percent(0.68), "68%");
        assert_eq!(percent(0.003), "0.3%");
        assert_eq!(percent(0.9997), "99.9%");
        assert_eq!(percent(0.0001), "0.1%");
        assert_eq!(percent(0.0), "0%");
    }
}
