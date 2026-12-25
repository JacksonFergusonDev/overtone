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
use overtone_model::{AudioFormat, ModelOpinion, ModelWindowScore, QualityReport, QualityVerdict};

use super::Analysis;
use super::verdict::HIRES_MIN_RATE_HZ;

// The Core ML backend and the front end that feeds it are macOS only; tract
// runs lossprint's own front end.
#[cfg(target_os = "macos")]
pub mod coreml;
#[cfg(target_os = "macos")]
mod front_end;

/// Name and version stored with each opinion.
pub const MODEL_NAME: &str = "lossprint 1.0";

/// Model probability at which a spectral Warning becomes Suspect.
const AGREE_SUSPECT_PROBABILITY: f32 = 0.9;
/// Confidence kept for a spectral Suspect the model calls clean.
const DISPUTED_SUSPECT_SCALE: f32 = 0.8;

/// tract runs allowed at once. One run holds about 500 MB at its peak, so
/// four audit workers scoring together would hold 2 GB. Core ML runs need
/// about 50 MB and take turns on one shared model instead.
const MAX_CONCURRENT_RUNS: usize = 2;

/// The model's codec families, in its output order, as our codec ids (AAC
/// encoders are one codec here).
const FAMILIES: [&str; FAMILY_COUNT] = ["mp3", "aac", "vorbis", "opus", "wma", "mp2", "musepack"];
const FAMILY_COUNT: usize = 7;
/// lossprint's encoder for each family, to read its pooled scores.
const FAMILY_ENCODERS: [Encoder; FAMILY_COUNT] = [
    Encoder::Mp3,
    Encoder::FfmpegAac,
    Encoder::Vorbis,
    Encoder::Opus,
    Encoder::Wma,
    Encoder::Mp2,
    Encoder::Musepack,
];

/// Whether the model can read files of this format.
pub fn applies_to(format: AudioFormat) -> bool {
    matches!(
        format,
        AudioFormat::Flac | AudioFormat::Wav | AudioFormat::Aiff
    )
}

/// Which runtime runs the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// lossprint's own pipeline on tract: CPU only, the exact reference.
    Tract,
    /// The converted fp16 model on Core ML (macOS). Only full 14.5 s windows
    /// at 44.1 or 48 kHz family rates; [`score_with`] returns `None` for
    /// anything else.
    #[cfg(target_os = "macos")]
    CoreMl,
}

/// The model's outputs for one window.
#[derive(Debug, Clone, Copy)]
pub struct WindowScore {
    transcode_probability: f32,
    family_probabilities: [f32; FAMILY_COUNT],
    bitrate_kbps: f32,
}

impl WindowScore {
    /// Probability that the window was decoded from a lossy file.
    pub fn transcode_probability(&self) -> f32 {
        self.transcode_probability
    }
}

/// Outputs pooled over a track's windows, as lossprint pools them:
/// probabilities averaged, bitrate averaged in log2 space.
#[cfg(target_os = "macos")]
fn pool(scores: &[WindowScore]) -> WindowScore {
    debug_assert!(!scores.is_empty());
    let windows = scores.len() as f32;
    let mut transcode_sum = 0.0_f32;
    let mut family_sums = [0.0_f32; FAMILY_COUNT];
    let mut log2_bitrate_sum = 0.0_f32;
    for score in scores {
        transcode_sum += score.transcode_probability;
        for (sum, probability) in family_sums.iter_mut().zip(score.family_probabilities) {
            *sum += probability;
        }
        log2_bitrate_sum += score.bitrate_kbps.max(1.0).log2();
    }
    WindowScore {
        transcode_probability: transcode_sum / windows,
        family_probabilities: family_sums.map(|sum| sum / windows),
        bitrate_kbps: (log2_bitrate_sum / windows).exp2(),
    }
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

#[cfg(target_os = "macos")]
static COREML_TRANSFORMS: OnceLock<front_end::TransformCache> = OnceLock::new();

/// Per-window (14.5 s) model scores across `path` for spectrogram inspection
/// overlays. Returns an empty list off macOS Core ML or when unreadable.
#[cfg(target_os = "macos")]
pub fn score_windows(path: &Path) -> Vec<ModelWindowScore> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let Ok(clips) = front_end::decode_file(file) else {
        return Vec::new();
    };
    if !clips
        .iter()
        .all(|clip| coreml::FRAME_COUNTS.contains(&front_end::frame_count(clip)))
    {
        return Vec::new();
    }
    let Some(models) = coreml::models() else {
        return Vec::new();
    };
    let transforms = COREML_TRANSFORMS.get_or_init(front_end::TransformCache::default);
    let mut out = Vec::with_capacity(clips.len());
    for clip in &clips {
        let (window, frames) = transforms
            .get(clip.sample_rate)
            .write_window(&clip.channels);
        match coreml::run(models, &window, frames) {
            Ok(score) => out.push(ModelWindowScore {
                start_sec: clip.start_sec,
                end_sec: clip.end_sec,
                transcode_probability: score.transcode_probability,
                bitrate_kbps: score.bitrate_kbps,
            }),
            Err(_) => return Vec::new(),
        }
    }
    out
}

#[cfg(not(target_os = "macos"))]
pub fn score_windows(_path: &Path) -> Vec<ModelWindowScore> {
    Vec::new()
}

/// Scores `path` with the model. `None` when the model couldn't load or
/// couldn't read the file (too short, more than two channels, an unusual
/// sample rate): the spectral verdict then stands alone.
///
/// On macOS, Core ML scores tracks whose windows it takes (any track over
/// 14.5 s at a 44.1 or 48 kHz family rate) and tract the rest.
pub fn score(path: &Path) -> Option<ModelOpinion> {
    #[cfg(target_os = "macos")]
    match score_coreml(path) {
        CoreMlScore::Scored(score) => return Some(opinion(&score)),
        CoreMlScore::Unreadable => return None,
        CoreMlScore::Unsupported => {}
    }
    score_tract(path).map(|score| opinion(&score))
}

/// Scores `path` on one backend only, with no fallback: for comparing the
/// backends.
pub fn score_with(path: &Path, backend: Backend) -> Option<ModelOpinion> {
    let score = match backend {
        Backend::Tract => score_tract(path),
        #[cfg(target_os = "macos")]
        Backend::CoreMl => match score_coreml(path) {
            CoreMlScore::Scored(score) => Some(score),
            CoreMlScore::Unreadable | CoreMlScore::Unsupported => None,
        },
    };
    score.map(|score| opinion(&score))
}

fn score_tract(path: &Path) -> Option<WindowScore> {
    let scanner = scanner()?;
    let file = File::open(path).ok()?;
    let score = {
        let _slot = SLOTS.take();
        scanner.score_file(file).ok()?
    };
    Some(WindowScore {
        transcode_probability: score.transcode_probability(),
        family_probabilities: FAMILY_ENCODERS.map(|encoder| score.encoder_probability(encoder)),
        bitrate_kbps: score.bitrate_kbps(),
    })
}

#[cfg(target_os = "macos")]
enum CoreMlScore {
    Scored(WindowScore),
    /// Neither backend can read the file.
    Unreadable,
    /// Core ML can't take this file's windows, or isn't available; tract can.
    Unsupported,
}

#[cfg(target_os = "macos")]
fn score_coreml(path: &Path) -> CoreMlScore {
    let Ok(file) = File::open(path) else {
        return CoreMlScore::Unreadable;
    };
    let Ok(clips) = front_end::decode_file(file) else {
        return CoreMlScore::Unreadable;
    };
    if !clips
        .iter()
        .all(|clip| coreml::FRAME_COUNTS.contains(&front_end::frame_count(clip)))
    {
        return CoreMlScore::Unsupported;
    }
    let Some(models) = coreml::models() else {
        return CoreMlScore::Unsupported;
    };
    let transforms = COREML_TRANSFORMS.get_or_init(front_end::TransformCache::default);
    let mut scores = Vec::with_capacity(clips.len());
    for clip in &clips {
        let (window, frames) = transforms
            .get(clip.sample_rate)
            .write_window(&clip.channels);
        match coreml::run(models, &window, frames) {
            Ok(score) => scores.push(score),
            Err(error) => {
                log::warn!("Core ML failed on {}, using tract: {error}", path.display());
                return CoreMlScore::Unsupported;
            }
        }
    }
    CoreMlScore::Scored(pool(&scores))
}

fn opinion(score: &WindowScore) -> ModelOpinion {
    let probability = score.transcode_probability;
    let transcode = probability >= ModelOpinion::TRANSCODE_THRESHOLD;
    ModelOpinion {
        model: MODEL_NAME.to_string(),
        transcode_probability: probability,
        encoder: transcode.then(|| most_likely_family(score).to_string()),
        bitrate_kbps: transcode.then_some(score.bitrate_kbps),
    }
}

/// The most likely codec family; the first wins a tie, as in lossprint.
fn most_likely_family(score: &WindowScore) -> &'static str {
    let mut best = 0;
    for (index, &probability) in score.family_probabilities.iter().enumerate() {
        if probability > score.family_probabilities[best] {
            best = index;
        }
    }
    FAMILIES[best]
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

/// Declared bitrate from which an MP3 or AAC file claims to be high quality,
/// so the model's estimate of its source is worth comparing with it.
pub const HIGH_BITRATE_CLAIM_KBPS: u32 = 224;

/// The model's bitrate estimate below which such a file was likely re-encoded
/// from a lower bitrate.
pub const REENCODED_BELOW_KBPS: f32 = 180.0;

/// Whether the model's bitrate estimate is worth having for this lossy file.
pub fn checks_bitrate(format: AudioFormat, declared_kbps: Option<u32>) -> bool {
    matches!(format, AudioFormat::Mp3 | AudioFormat::Aac)
        && declared_kbps.is_some_and(|kbps| kbps >= HIGH_BITRATE_CLAIM_KBPS)
}

/// Weighs a model opinion into the report of `analysis`: its bitrate estimate
/// for a high-bitrate lossy file, its transcode probability otherwise.
pub fn weigh(analysis: &mut Analysis, opinion: ModelOpinion) {
    let (format, declared, sample_rate) = (
        analysis.stream.format,
        analysis.features.bitrate_kbps,
        analysis.sample_rate_hz,
    );
    weigh_report(&mut analysis.report, opinion, format, declared, sample_rate);
}

pub(crate) fn weigh_report(
    report: &mut QualityReport,
    opinion: ModelOpinion,
    format: AudioFormat,
    declared_kbps: Option<u32>,
    sample_rate_hz: u32,
) {
    match declared_kbps {
        Some(kbps) if checks_bitrate(format, declared_kbps) => {
            check_bitrate(report, opinion, kbps);
        }
        _ => combine(report, opinion, sample_rate_hz),
    }
}

/// Weighs the model's bitrate estimate into the report of a lossy file that
/// [`checks_bitrate`]. Every lossy file sounds lossy to the model, so only
/// an estimate far below the declared bitrate says anything; any other
/// leaves the report as it was, without the model's opinion.
fn check_bitrate(report: &mut QualityReport, opinion: ModelOpinion, declared_kbps: u32) {
    let spectral = report.verdict;
    let Some(estimate) = opinion.bitrate_kbps else {
        return;
    };
    if spectral == QualityVerdict::Unchecked
        || !opinion.says_transcode()
        || estimate >= REENCODED_BELOW_KBPS
    {
        return;
    }
    report.spectral_verdict = Some(spectral);
    report.spectral_confidence = report.confidence;
    let p = opinion.transcode_probability;
    match spectral {
        QualityVerdict::Pass | QualityVerdict::Inconclusive => {
            report.verdict = QualityVerdict::Warning;
            report.confidence = Some(p);
        }
        QualityVerdict::Warning => {
            report.verdict = QualityVerdict::Suspect;
            report.confidence = Some(report.confidence.unwrap_or(0.0).max(p));
        }
        QualityVerdict::Suspect | QualityVerdict::Unchecked => {}
    }
    let note = format!(
        "The trained model hears audio of about {estimate:.0} kbps, but this file says \
         {declared_kbps} kbps: likely re-encoded from a lower bitrate"
    );
    report.reason = Some(match report.reason.take() {
        Some(reason) => format!("{}. {note}.", reason.trim_end_matches('.')),
        None => format!("{note}."),
    });
    report.model = Some(opinion);
}

/// Weighs the model's opinion into `report`, whose verdict and confidence
/// are the spectral rules' own, and records both. `sample_rate_hz` is the
/// file's, since a hi-res file's Warning is about upsampling, which the
/// model can't see. An Unchecked report is left alone.
fn combine(report: &mut QualityReport, opinion: ModelOpinion, sample_rate_hz: u32) {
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
    fn families_follow_the_model_columns() {
        let mut score = WindowScore {
            transcode_probability: 0.9,
            family_probabilities: [0.0; FAMILY_COUNT],
            bitrate_kbps: 128.0,
        };
        score.family_probabilities[1] = 0.6;
        assert_eq!(most_likely_family(&score), "aac");
        score.family_probabilities[3] = 0.7;
        assert_eq!(most_likely_family(&score), "opus");
        // Ties go to the first column, as in lossprint.
        score.family_probabilities = [0.5, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0];
        assert_eq!(most_likely_family(&score), "mp3");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pooling_averages_probabilities_and_log_bitrate() {
        let window = |p: f32, kbps: f32| WindowScore {
            transcode_probability: p,
            family_probabilities: [p, 1.0 - p, 0.0, 0.0, 0.0, 0.0, 0.0],
            bitrate_kbps: kbps,
        };
        let pooled = pool(&[window(0.2, 128.0), window(0.8, 512.0)]);
        assert!((pooled.transcode_probability - 0.5).abs() < 1e-6);
        assert!((pooled.family_probabilities[0] - 0.5).abs() < 1e-6);
        // Geometric mean of 128 and 512.
        assert!((pooled.bitrate_kbps - 256.0).abs() < 1e-3);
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

    fn lossy_check(verdict: QualityVerdict, estimate: f32) -> QualityReport {
        let mut report = report(verdict, 0.7);
        let heard = ModelOpinion {
            bitrate_kbps: Some(estimate),
            ..opinion(0.999)
        };
        check_bitrate(&mut report, heard, 320);
        report
    }

    #[test]
    fn a_low_estimate_under_a_high_claim_flags_a_lossy_file() {
        let report = lossy_check(QualityVerdict::Pass, 141.0);
        assert_eq!(report.verdict, QualityVerdict::Warning);
        assert_eq!(report.spectral_verdict, Some(QualityVerdict::Pass));
        assert!(report.model.is_some());
        let reason = report.reason.expect("reason");
        assert!(reason.contains("about 141 kbps"), "{reason}");
        assert!(reason.contains("says 320 kbps"), "{reason}");
        assert_eq!(
            lossy_check(QualityVerdict::Warning, 141.0).verdict,
            QualityVerdict::Suspect
        );
    }

    #[test]
    fn an_estimate_near_the_claim_leaves_a_lossy_file_alone() {
        for verdict in [QualityVerdict::Pass, QualityVerdict::Warning] {
            let untouched = report(verdict, 0.7);
            assert_eq!(lossy_check(verdict, 275.0), untouched);
        }
    }

    #[test]
    fn only_high_bitrate_mp3_and_aac_claims_are_checked() {
        assert!(checks_bitrate(AudioFormat::Mp3, Some(320)));
        assert!(checks_bitrate(AudioFormat::Aac, Some(256)));
        assert!(!checks_bitrate(AudioFormat::Mp3, Some(192)));
        assert!(!checks_bitrate(AudioFormat::Mp3, None));
        assert!(!checks_bitrate(AudioFormat::Opus, Some(320)));
        assert!(!checks_bitrate(AudioFormat::Flac, Some(1_000)));
    }
}
