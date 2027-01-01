//! Combines Beat This! and Music Understanding into one beat grid.
//!
//! Each does what it measured best (`engineering/spikes/beat-tracker-agreement.md`,
//! decision in `engineering/decisions/hybrid-beat-grid.md`). Beat This! owns
//! the tempo octave, so it decides whether a track is half time. Music
//! Understanding owns the grid: its beats are gapless and on a constant grid,
//! its bars are always four beats, and its mean beat interval is the more
//! precise tempo. When the two agree the grid is Music Understanding's, put
//! in Beat This!'s octave. When they don't, the Beat This! grid stays and the
//! track is flagged for a person to check, never overridden silently.
//!
//! The functions here are pure: they take the two results and return the
//! grid, the chosen tempo, the measurements behind the choice, and the flag.

// Beat counts are far below f32's exact integer range.
#![allow(clippy::cast_precision_loss)]

use std::path::Path;

use overtone_library::{Analyzed, Analyzer, Library};
use overtone_model::{BeatStructure, GridReview, MusicMap, TrackId};

use crate::CoreError;
use crate::beat_cache::{self, BeatDirs};
use crate::music_map;

/// The analyzed BPM's provenance in `analyzed_key_bpm` when it comes from
/// the fused grid. Bump the version when the policy or a threshold changes:
/// the next library pass then recomputes every flag from cached results.
pub const BPM_ANALYZER: Analyzer<'static> = Analyzer {
    algorithm: "hybrid-beat-grid",
    version: 1,
};

/// Beats within this many seconds of each other are the same beat (70 ms).
pub const MATCH_WINDOW_SEC: f32 = 0.070;
/// Share of beats that must match for the two grids to agree.
pub const MIN_BEAT_MATCH: f32 = 0.9;
/// Share of the beats added between Music Understanding's on a half-time
/// track that must land on a Beat This! beat before they are trusted.
pub const MIN_MIDPOINT_MATCH: f32 = 0.9;
/// Coefficient of variation of Music Understanding's beat intervals above
/// which its constant grid and global tempo are suspect.
pub const MAX_INTERVAL_VARIATION: f32 = 0.10;
/// How far the tempo ratio may be from 1 or 2 and still count as that
/// ratio. Steady tracks agree within 0.5 BPM (0.3% at 174 BPM); a looser
/// ratio only matters for tempo-variable tracks, which the beat match and
/// interval variation tests catch anyway.
pub const TEMPO_RATIO_TOLERANCE: f32 = 0.03;
/// How close a bar start must be to a beat for it to be that beat.
const BAR_SNAP_SEC: f32 = 0.03;

/// How the two sources relate in tempo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TempoRelation {
    /// The same tempo.
    Same,
    /// Music Understanding counts half as fast as Beat This!.
    MusicHalf,
    /// Music Understanding counts twice as fast as Beat This!.
    MusicDouble,
    /// Anything else.
    Different,
}

/// What was measured, for explaining the choice.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Agreement {
    /// Beat This!'s tempo at the octave of its own beat list.
    pub beat_this_bpm: f32,
    /// Music Understanding's mean beat interval as BPM, not folded.
    pub music_bpm: f32,
    pub relation: TempoRelation,
    /// Same tempo: the 70 ms F-measure of the two beat lists. Music half:
    /// the share of Music Understanding's beats on a Beat This! beat.
    /// Otherwise 0.
    pub beat_match: f32,
    /// Music half: the share of added midpoints on a Beat This! beat.
    pub midpoint_match: Option<f32>,
    /// Coefficient of variation of Music Understanding's beat intervals.
    pub interval_variation: f32,
}

/// What [`fuse`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Music Understanding's beats and bars, at the same tempo as Beat This!.
    Fused,
    /// Music Understanding's beats with midpoints added and bars split, to
    /// match Beat This!'s tempo.
    FusedHalfTime,
    /// Both ran and disagree: the Beat This! grid stays, flagged.
    Flagged(GridReview),
    /// One source has no usable grid: the structure is the one source's.
    SingleSource,
}

/// The combined grid and what led to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Fusion {
    /// The structure to show. Beat This!'s own when not fused.
    pub structure: BeatStructure,
    pub outcome: Outcome,
    /// `None` when [`Outcome::SingleSource`].
    pub agreement: Option<Agreement>,
}

impl Fusion {
    /// The fused tempo to save as the track's analyzed BPM, when fused.
    pub fn fused_bpm(&self) -> Option<f32> {
        matches!(self.outcome, Outcome::Fused | Outcome::FusedHalfTime)
            .then_some(self.structure.bpm)
    }

    /// The flag for a person, if the two disagree.
    pub const fn review(&self) -> Option<GridReview> {
        match self.outcome {
            Outcome::Flagged(review) => Some(review),
            _ => None,
        }
    }

    /// Whether both analyses were compared (fused or flagged).
    pub const fn compared(&self) -> bool {
        !matches!(self.outcome, Outcome::SingleSource)
    }

    /// A line saying why, with the numbers, for logs and tests.
    pub fn reason(&self) -> String {
        let Some(a) = self.agreement else {
            return "only one beat analysis available".to_owned();
        };
        let tempos = format!(
            "Beat This! {:.2} BPM, Music Understanding {:.2} BPM",
            a.beat_this_bpm, a.music_bpm
        );
        match self.outcome {
            Outcome::Fused => format!("fused: {tempos}, beat match {:.2}", a.beat_match),
            Outcome::FusedHalfTime => format!(
                "fused at half time: {tempos}, {:.0}% of its beats and {:.0}% of the added midpoints on Beat This! beats",
                a.beat_match * 100.0,
                a.midpoint_match.unwrap_or(0.0) * 100.0
            ),
            Outcome::Flagged(GridReview::TempoDisagrees) => {
                format!("flagged: tempos differ by more than a factor of 2 ({tempos})")
            }
            Outcome::Flagged(GridReview::OctaveDisagrees) => {
                format!("flagged: Music Understanding at double tempo ({tempos})")
            }
            Outcome::Flagged(GridReview::BeatsDisagree) => format!(
                "flagged: beat match {:.2}, midpoints {}, needs {MIN_BEAT_MATCH:.2} ({tempos})",
                a.beat_match,
                a.midpoint_match
                    .map_or_else(|| "n/a".to_owned(), |m| format!("{m:.2}")),
            ),
            Outcome::Flagged(GridReview::TempoVaries) => format!(
                "flagged: beat intervals vary by {:.0}% ({tempos})",
                a.interval_variation * 100.0
            ),
            Outcome::SingleSource => "only one beat analysis available".to_owned(),
        }
    }
}

/// The `model_used` of a grid fused from `beat_this_model` and Music
/// Understanding.
pub fn fused_model(beat_this_model: &str) -> String {
    format!("{beat_this_model}+{}", music_map::BEAT_MODEL)
}

/// Whether `model_used` names a fused grid.
pub fn is_fused(model_used: &str) -> bool {
    model_used.ends_with(&format!("+{}", music_map::BEAT_MODEL))
}

/// Mean beat interval as BPM: 60 over the average gap from first to last.
fn mean_bpm(beats: &[f32]) -> Option<f32> {
    let span = beats.last()? - beats.first()?;
    (beats.len() >= 2 && span.is_finite() && span > 0.0)
        .then(|| 60.0 * (beats.len() - 1) as f32 / span)
}

/// Unfolds `bpm` (which `estimate_bpm` folds into 70-190 BPM) back to the
/// octave of `beats` so the tempo ratio matches the actual beat timestamps
/// being compared.
fn grid_bpm(bpm: f32, beats: &[f32]) -> f32 {
    let mut sum = 0.0_f32;
    let mut count = 0_usize;
    for w in beats.windows(2) {
        let dt = w[1] - w[0];
        if dt > 0.2 && dt < 1.5 {
            sum += dt;
            count += 1;
        }
    }
    if count == 0 {
        return bpm;
    }
    let observed = 60.0 * count as f32 / sum;
    let mut unfolded = bpm;
    while unfolded > observed * 1.5 {
        unfolded *= 0.5;
    }
    while unfolded < observed * 0.75 {
        unfolded *= 2.0;
    }
    unfolded
}

/// Standard deviation of the beat intervals over their mean.
fn interval_variation(beats: &[f32]) -> f32 {
    let intervals: Vec<f32> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    if intervals.is_empty() {
        return 0.0;
    }
    let mean = intervals.iter().sum::<f32>() / intervals.len() as f32;
    if mean <= 0.0 {
        return 0.0;
    }
    let variance =
        intervals.iter().map(|i| (i - mean).powi(2)).sum::<f32>() / intervals.len() as f32;
    variance.sqrt() / mean
}

/// How many of `a`'s times have one of `b`'s within the window, each of
/// `b`'s used once (greedy nearest). Both lists must be sorted.
fn matched(a: &[f32], b: &[f32]) -> usize {
    let mut used = vec![false; b.len()];
    let mut count = 0;
    for &t in a {
        let from = b.partition_point(|&x| x < t - MATCH_WINDOW_SEC);
        let best = (from..b.len())
            .take_while(|&i| b[i] <= t + MATCH_WINDOW_SEC)
            .filter(|&i| !used[i])
            .min_by(|&i, &j| (b[i] - t).abs().total_cmp(&(b[j] - t).abs()));
        if let Some(i) = best {
            used[i] = true;
            count += 1;
        }
    }
    count
}

fn f_measure(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    2.0 * matched(a, b) as f32 / (a.len() + b.len()) as f32
}

fn share(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() {
        0.0
    } else {
        matched(a, b) as f32 / a.len() as f32
    }
}

fn relation(beat_this_bpm: f32, music_bpm: f32) -> TempoRelation {
    let ratio = beat_this_bpm / music_bpm;
    let near = |target: f32| (ratio / target - 1.0).abs() <= TEMPO_RATIO_TOLERANCE;
    if near(1.0) {
        TempoRelation::Same
    } else if near(2.0) {
        TempoRelation::MusicHalf
    } else if near(0.5) {
        TempoRelation::MusicDouble
    } else {
        TempoRelation::Different
    }
}

/// Midpoints between consecutive beats.
fn midpoints(beats: &[f32]) -> Vec<f32> {
    beats
        .windows(2)
        .map(|w| f32::midpoint(w[0], w[1]))
        .collect()
}

/// Music Understanding's beats with a beat added halfway between each pair,
/// and its bars split in two (a bar of four of its beats is two bars of
/// four beats at the doubled tempo).
fn half_time_grid(beats: &[f32], bars: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let mut doubled = Vec::with_capacity(beats.len() * 2);
    for (i, &beat) in beats.iter().enumerate() {
        doubled.push(beat);
        if let Some(&next) = beats.get(i + 1) {
            doubled.push(f32::midpoint(beat, next));
        }
    }
    let mut downbeats = Vec::with_capacity(bars.len() * 2);
    for (bar_idx, &bar) in bars.iter().enumerate() {
        downbeats.push(bar);
        // The second half bar starts two of its beats in. Guard against a
        // shorter-than-4/4 bar so downbeats always stay strictly sorted.
        let i = beats.partition_point(|&b| b < bar - BAR_SNAP_SEC);
        if beats
            .get(i)
            .is_some_and(|&b| (b - bar).abs() <= BAR_SNAP_SEC)
            && let Some(&split) = beats.get(i + 2)
            && bars
                .get(bar_idx + 1)
                .is_none_or(|&next| split < next - BAR_SNAP_SEC)
        {
            downbeats.push(split);
        }
    }
    (doubled, downbeats)
}

/// Combines `beat_this`, a Beat This! result, with Music Understanding's
/// `map`, under the policy in the module documentation.
///
/// `beat_this` is returned unchanged (apart from `grid_review`) unless the
/// two agree. Sections are not touched; use [`combine`] to also take the
/// map's sections.
pub fn fuse(beat_this: &BeatStructure, map: &MusicMap) -> Fusion {
    let unchanged = |outcome: Outcome, agreement: Option<Agreement>, review: Option<GridReview>| {
        let mut structure = beat_this.clone();
        structure.grid_review = review;
        Fusion {
            structure,
            outcome,
            agreement,
        }
    };
    let Some(music_bpm) = mean_bpm(&map.beats).filter(|_| !map.bars.is_empty()) else {
        return unchanged(Outcome::SingleSource, None, None);
    };
    if mean_bpm(&beat_this.beats).is_none() || !beat_this.bpm.is_finite() || beat_this.bpm <= 0.0 {
        return unchanged(Outcome::SingleSource, None, None);
    }

    let beat_this_bpm = grid_bpm(beat_this.bpm, &beat_this.beats);
    let relation = relation(beat_this_bpm, music_bpm);
    let variation = interval_variation(&map.beats);
    let mut agreement = Agreement {
        beat_this_bpm,
        music_bpm,
        relation,
        beat_match: 0.0,
        midpoint_match: None,
        interval_variation: variation,
    };
    let flag = |review: GridReview, agreement: Agreement| {
        unchanged(Outcome::Flagged(review), Some(agreement), Some(review))
    };

    let mut half_grid = None;
    let mut reverse_match = 1.0_f32;
    match relation {
        TempoRelation::Different => return flag(GridReview::TempoDisagrees, agreement),
        TempoRelation::MusicDouble => return flag(GridReview::OctaveDisagrees, agreement),
        TempoRelation::Same => {
            agreement.beat_match = f_measure(&beat_this.beats, &map.beats);
        }
        TempoRelation::MusicHalf => {
            let (doubled, downbeats) = half_time_grid(&map.beats, &map.bars);
            agreement.beat_match = share(&map.beats, &beat_this.beats);
            agreement.midpoint_match = Some(share(&midpoints(&map.beats), &beat_this.beats));
            reverse_match = share(&beat_this.beats, &doubled);
            half_grid = Some((doubled, downbeats));
        }
    }
    let beats_agree = agreement.beat_match >= MIN_BEAT_MATCH
        && agreement
            .midpoint_match
            .is_none_or(|m| m >= MIN_MIDPOINT_MATCH)
        && reverse_match >= MIN_BEAT_MATCH;
    if !beats_agree {
        return flag(GridReview::BeatsDisagree, agreement);
    }
    if variation > MAX_INTERVAL_VARIATION {
        return flag(GridReview::TempoVaries, agreement);
    }

    let half = relation == TempoRelation::MusicHalf;
    let (beats, downbeats) = match half_grid {
        Some(grid) => grid,
        None => (map.beats.clone(), map.bars.clone()),
    };
    let octave = if half { 2.0 } else { 1.0 };
    let mut structure = beat_this.clone();
    structure.bpm = (music_bpm * octave * 100.0).round() / 100.0;
    structure.beats = beats;
    structure.downbeats = downbeats;
    structure.model_used = fused_model(&beat_this.model_used);
    structure.grid_review = None;
    Fusion {
        structure,
        outcome: if half {
            Outcome::FusedHalfTime
        } else {
            Outcome::Fused
        },
        agreement: Some(agreement),
    }
}

/// The structure to show for a track, from its Beat This! result
/// (`is_model_result` false for the DSP placeholder used when the models
/// couldn't load) and its Music Understanding map, if it has one.
///
/// - No map: `beat_this` as it is.
/// - A placeholder: the map's own grid, as before.
/// - Both: [`fuse`], then the map's sections, which follow its bars.
pub fn combine(beat_this: BeatStructure, is_model_result: bool, map: Option<&MusicMap>) -> Fusion {
    let Some(map) = map else {
        return Fusion {
            structure: beat_this,
            outcome: Outcome::SingleSource,
            agreement: None,
        };
    };
    if !is_model_result {
        return Fusion {
            structure: music_map::beat_structure(map),
            outcome: Outcome::SingleSource,
            agreement: None,
        };
    }
    let mut fusion = fuse(&beat_this, map);
    music_map::apply_structure(&mut fusion.structure, map);
    fusion
}

/// Result of resolving Beat This! (from cache or fresh analysis) together with
/// an optional Music Understanding [`MusicMap`].
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedBeats {
    pub fusion: Fusion,
    /// Whether the base beats came from the Beat This! ML model (rather than
    /// the DSP fallback estimator).
    pub model_used: bool,
    /// True when neither the Beat This! ML model nor a [`MusicMap`] provided
    /// the beat grid (so the returned beats are a DSP estimate).
    pub estimated: bool,
}

/// Combines an already-loaded Beat This! result with an optional [`MusicMap`],
/// checking whether the beats came from the ML model automatically.
#[must_use]
pub fn combine_beats(beats: BeatStructure, map: Option<&MusicMap>) -> ResolvedBeats {
    let model_used = overtone_audio::analysis::beats::is_model_result(&beats);
    let estimated = !model_used && map.is_none();
    let fusion = combine(beats, model_used, map);
    ResolvedBeats {
        fusion,
        model_used,
        estimated,
    }
}

/// Loads or analyzes Beat This! beats for `path` (using `dirs` cache keyed by
/// `audio_hash`) and combines them with `map` via [`combine_beats`].
pub fn load_or_analyze_beats(
    dirs: &BeatDirs,
    path: &Path,
    audio_hash: Option<&str>,
    map: Option<&MusicMap>,
) -> Result<ResolvedBeats, String> {
    let beats = beat_cache::beats(dirs, path, audio_hash)?;
    Ok(combine_beats(beats, map))
}

/// Records what comparing the two analyses of `track` found: the fused tempo
/// as its analyzed BPM (ranked below every other source, never written to
/// files or DJ apps) and the review flag, which `None` clears. Does nothing
/// unless both were compared. A flagged track keeps whatever analyzed BPM it
/// had; only the flag is set.
pub fn save(library: &mut Library, track: TrackId, fusion: &Fusion) -> Result<(), CoreError> {
    if !fusion.compared() {
        return Ok(());
    }
    if let Some(bpm) = fusion.fused_bpm() {
        let audio_hash = library.track(track)?.audio_hash;
        library.save_analyzed_bpms(
            BPM_ANALYZER,
            &[Analyzed {
                track_id: track,
                // Round in f64 so f32 widening doesn't leave noise like 128.119995.
                value: Some((f64::from(bpm) * 100.0).round() / 100.0),
                audio_hash,
            }],
        )?;
    }
    library.save_grid_review(track, fusion.review())?;
    library.save_grid_check(track, BPM_ANALYZER.version)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use overtone_library::ScannedTrack;
    use overtone_model::{SectionKind, TrackSection};

    use super::*;

    fn structure(beats: Vec<f32>, downbeats: Vec<f32>, bpm: f32) -> BeatStructure {
        BeatStructure {
            bpm,
            beats,
            downbeats,
            phrase_boundaries: Vec::new(),
            sections: Vec::new(),
            duration_sec: 120.0,
            model_used: "beat_this_small_coreml".to_owned(),
            grid_review: None,
        }
    }

    fn map(beats: Vec<f32>, bars: Vec<f32>) -> MusicMap {
        MusicMap {
            duration_sec: 120.0,
            bpm: Some(60.0),
            beats,
            bars,
            sections: Vec::new(),
            segment_starts: Vec::new(),
            phrase_starts: Vec::new(),
            curve_start_sec: 0.0,
            curve_interval_sec: 0.1,
            instruments: Vec::new(),
            loudness: Vec::new(),
            integrated_lufs: None,
        }
    }

    /// `count` beats from `start`, `interval` apart.
    fn grid(start: f32, interval: f32, count: usize) -> Vec<f32> {
        (0..count).map(|i| start + i as f32 * interval).collect()
    }

    fn every(beats: &[f32], n: usize) -> Vec<f32> {
        beats.iter().copied().step_by(n).collect()
    }

    fn assert_sorted(values: &[f32]) {
        assert!(values.windows(2).all(|w| w[0] < w[1]), "not sorted");
    }

    /// Every bar start is one of the beats.
    fn assert_bars_are_beats(beats: &[f32], bars: &[f32]) {
        for bar in bars {
            assert!(
                beats.iter().any(|b| (b - bar).abs() < 1e-4),
                "bar {bar} is not a beat"
            );
        }
    }

    /// Beat This! at 128 BPM on its 20 ms frames, Music Understanding on
    /// the exact grid.
    fn agreeing() -> (BeatStructure, MusicMap) {
        let exact = grid(0.5, 60.0 / 128.0, 200);
        let snapped: Vec<f32> = exact.iter().map(|b| (b / 0.02).round() * 0.02).collect();
        let bt = structure(snapped.clone(), every(&snapped, 4), 128.1);
        (bt, map(exact.clone(), every(&exact, 4)))
    }

    #[test]
    fn agreeing_grids_use_music_understandings_beats_bars_and_tempo() {
        let (bt, mu) = agreeing();
        let fusion = fuse(&bt, &mu);
        assert_eq!(fusion.outcome, Outcome::Fused, "{}", fusion.reason());
        assert_eq!(fusion.structure.beats, mu.beats);
        assert_eq!(fusion.structure.downbeats, mu.bars);
        // The mean interval, not Beat This!'s 128.1.
        assert!((fusion.structure.bpm - 128.0).abs() < 0.01);
        assert_eq!(fusion.fused_bpm(), Some(fusion.structure.bpm));
        assert_eq!(
            fusion.structure.model_used,
            "beat_this_small_coreml+apple_music_understanding"
        );
        assert!(is_fused(&fusion.structure.model_used));
        assert!(!is_fused("beat_this_small_coreml"));
        assert_eq!(fusion.review(), None);
        assert!(fusion.compared());
        assert_sorted(&fusion.structure.beats);
        assert_bars_are_beats(&fusion.structure.beats, &fusion.structure.downbeats);
    }

    #[test]
    fn half_time_gets_midpoints_and_split_bars() {
        // Beat This! at 174, Music Understanding at 87 on every other hit.
        let bt_beats = grid(1.0, 60.0 / 174.0, 401);
        let bt = structure(bt_beats.clone(), every(&bt_beats, 4), 174.0);
        let mu_beats = every(&bt_beats, 2);
        let mu = map(mu_beats.clone(), every(&mu_beats, 4));
        let fusion = fuse(&bt, &mu);
        assert_eq!(
            fusion.outcome,
            Outcome::FusedHalfTime,
            "{}",
            fusion.reason()
        );
        // The midpoints land on Beat This!'s beats, so the grid is its grid.
        assert_eq!(fusion.structure.beats.len(), bt_beats.len());
        for (fused, original) in fusion.structure.beats.iter().zip(&bt_beats) {
            assert!((fused - original).abs() < 1e-3);
        }
        assert!((fusion.structure.bpm - 174.0).abs() < 0.05);
        // Each bar of Music Understanding's is two bars of four beats.
        for bar in fusion.structure.downbeats.windows(2) {
            let in_bar = fusion
                .structure
                .beats
                .iter()
                .filter(|&&b| b >= bar[0] - 1e-4 && b < bar[1] - 1e-4)
                .count();
            assert_eq!(in_bar, 4);
        }
        // The last bar has no second half to split off.
        assert_eq!(fusion.structure.downbeats.len(), mu.bars.len() * 2 - 1);
        assert_sorted(&fusion.structure.beats);
        assert_sorted(&fusion.structure.downbeats);
        assert_bars_are_beats(&fusion.structure.beats, &fusion.structure.downbeats);
    }

    #[test]
    fn half_time_with_poor_midpoints_is_not_fused() {
        // Music Understanding's beats are on Beat This!'s even beats, but
        // Beat This!'s odd beats are 100 ms late, so no midpoint matches.
        let bt_beats = grid(1.0, 60.0 / 174.0, 400);
        let mu_beats = every(&bt_beats, 2);
        let mut late = bt_beats.clone();
        for beat in late.iter_mut().skip(1).step_by(2) {
            *beat += 0.1;
        }
        let bt = structure(late.clone(), every(&late, 4), 174.0);
        let fusion = fuse(&bt, &map(mu_beats.clone(), every(&mu_beats, 4)));
        assert_eq!(fusion.outcome, Outcome::Flagged(GridReview::BeatsDisagree));
        assert_eq!(fusion.structure.beats, late);
        assert_eq!(fusion.structure.model_used, "beat_this_small_coreml");
        let agreement = fusion.agreement.unwrap();
        assert!(agreement.beat_match >= MIN_BEAT_MATCH);
        assert!(agreement.midpoint_match.unwrap() < MIN_MIDPOINT_MATCH);
        assert_eq!(fusion.fused_bpm(), None);
    }

    #[test]
    fn disagreeing_tempos_keep_beat_this_and_flag() {
        let bt_beats = grid(1.0, 0.5, 200);
        let bt = structure(bt_beats.clone(), every(&bt_beats, 4), 120.0);
        // 3:2 against Beat This!.
        let mu_beats = grid(1.0, 60.0 / 80.0, 130);
        let fusion = fuse(&bt, &map(mu_beats.clone(), every(&mu_beats, 4)));
        assert_eq!(fusion.outcome, Outcome::Flagged(GridReview::TempoDisagrees));
        assert_eq!(fusion.review(), Some(GridReview::TempoDisagrees));
        assert_eq!(fusion.structure.beats, bt_beats);
        assert!((fusion.structure.bpm - 120.0).abs() < f32::EPSILON);
        assert_eq!(
            fusion.structure.grid_review,
            Some(GridReview::TempoDisagrees)
        );
        assert!(fusion.reason().contains("flagged"));
    }

    #[test]
    fn same_tempo_with_shifted_beats_is_flagged() {
        // 120 ms late is past the 70 ms window on every beat.
        let (bt, mut mu) = agreeing();
        for beat in &mut mu.beats {
            *beat += 0.12;
        }
        mu.bars = every(&mu.beats, 4);
        let fusion = fuse(&bt, &mu);
        assert_eq!(fusion.outcome, Outcome::Flagged(GridReview::BeatsDisagree));
        assert_eq!(fusion.structure.downbeats, bt.downbeats);
    }

    #[test]
    fn music_understanding_at_double_tempo_is_flagged() {
        let bt_beats = grid(1.0, 60.0 / 87.0, 100);
        let bt = structure(bt_beats.clone(), every(&bt_beats, 4), 87.0);
        let mu_beats = grid(1.0, 60.0 / 174.0, 200);
        let fusion = fuse(&bt, &map(mu_beats.clone(), every(&mu_beats, 4)));
        assert_eq!(
            fusion.outcome,
            Outcome::Flagged(GridReview::OctaveDisagrees)
        );
    }

    #[test]
    fn variable_tempo_keeps_beat_this_and_flags() {
        // Both follow the tempo closely, but its intervals vary by 15%.
        let mut t = 1.0;
        let beats: Vec<f32> = (0..200)
            .map(|i| {
                t += 0.5 * if i % 2 == 0 { 1.15 } else { 0.85 };
                t
            })
            .collect();
        let bt = structure(beats.clone(), every(&beats, 4), 120.0);
        let fusion = fuse(&bt, &map(beats.clone(), every(&beats, 4)));
        assert_eq!(fusion.outcome, Outcome::Flagged(GridReview::TempoVaries));
        assert_eq!(fusion.structure.beats, beats);
        assert!(fusion.agreement.unwrap().interval_variation > MAX_INTERVAL_VARIATION);
    }

    #[test]
    fn a_missing_source_changes_nothing() {
        let (bt, mu) = agreeing();
        // Music Understanding without beats, or without bars.
        for empty in [
            map(Vec::new(), Vec::new()),
            map(mu.beats.clone(), Vec::new()),
        ] {
            let fusion = fuse(&bt, &empty);
            assert_eq!(fusion.outcome, Outcome::SingleSource);
            assert_eq!(fusion.structure, bt);
            assert!(!fusion.compared());
            assert_eq!(fusion.review(), None);
        }
        // Beat This! without beats.
        let none = structure(Vec::new(), Vec::new(), 0.0);
        let fusion = fuse(&none, &mu);
        assert_eq!(fusion.outcome, Outcome::SingleSource);
        assert_eq!(fusion.structure, none);
    }

    #[test]
    fn combine_covers_each_availability() {
        let (bt, mu) = agreeing();
        // No map: Beat This! as it is.
        let alone = combine(bt.clone(), true, None);
        assert_eq!(alone.structure, bt);
        assert_eq!(alone.outcome, Outcome::SingleSource);
        // A placeholder grid and a map: the map's own grid, as before.
        let placeholder = combine(structure(Vec::new(), Vec::new(), 124.0), false, Some(&mu));
        assert_eq!(placeholder.structure.model_used, music_map::BEAT_MODEL);
        assert_eq!(placeholder.structure.beats, mu.beats);
        // Both: fused.
        assert_eq!(combine(bt, true, Some(&mu)).outcome, Outcome::Fused);
    }

    #[test]
    fn fused_grids_take_the_maps_sections_so_bands_follow_the_bars() {
        let (bt, mut mu) = agreeing();
        mu.sections = vec![TrackSection {
            start_sec: mu.bars[8],
            end_sec: mu.bars[16],
            kind: SectionKind::Drop,
            energy: 1.0,
        }];
        let fusion = combine(bt, true, Some(&mu));
        let start = fusion.structure.sections[0].start_sec;
        assert!(
            fusion
                .structure
                .downbeats
                .iter()
                .any(|&d| (d - start).abs() < 1e-4)
        );
    }

    #[test]
    fn a_cached_structure_without_a_review_still_loads() {
        let (bt, _) = agreeing();
        let mut json = serde_json::to_value(&bt).unwrap();
        json.as_object_mut().unwrap().remove("grid_review");
        let loaded: BeatStructure = serde_json::from_value(json).unwrap();
        assert_eq!(loaded.grid_review, None);
    }

    #[test]
    fn saving_records_the_fused_tempo_or_the_flag() {
        let mut library = Library::open_in_memory().expect("open");
        let (a, _) = library
            .upsert_scanned(&ScannedTrack {
                path: "/m/a.flac".into(),
                audio_hash: Some("hash-a".into()),
                ..ScannedTrack::default()
            })
            .expect("upsert");

        // One source: nothing is saved.
        save(&mut library, a, &combine(agreeing().0, true, None)).expect("save");
        assert_eq!(library.track(a).expect("track").key_bpm.bpm_review, None);

        let (bt, mu) = agreeing();
        save(&mut library, a, &fuse(&bt, &mu)).expect("save fused");
        let key_bpm = library.track(a).expect("track").key_bpm;
        assert_eq!(key_bpm.bpm, Some(128.0));
        assert_eq!(key_bpm.bpm_review, None);

        // Disagreement flags the track and leaves the saved tempo alone.
        let mut shifted = mu;
        for beat in &mut shifted.beats {
            *beat += 0.12;
        }
        save(&mut library, a, &fuse(&bt, &shifted)).expect("save flagged");
        let key_bpm = library.track(a).expect("track").key_bpm;
        assert_eq!(key_bpm.bpm, Some(128.0));
        assert_eq!(key_bpm.bpm_review, Some(GridReview::BeatsDisagree));

        // Agreeing again clears the flag.
        save(&mut library, a, &fuse(&bt, &agreeing().1)).expect("save fused again");
        assert_eq!(library.track(a).expect("track").key_bpm.bpm_review, None);

        // Non-dyadic BPMs round cleanly in f64 without f32 widening artifacts.
        let exact = grid(0.5, 60.0 / 128.12, 200);
        let bt_frac = structure(exact.clone(), every(&exact, 4), 128.1);
        let mu_frac = map(exact.clone(), every(&exact, 4));
        save(&mut library, a, &fuse(&bt_frac, &mu_frac)).expect("save fractional");
        assert_eq!(library.track(a).expect("track").key_bpm.bpm, Some(128.12));
    }

    #[test]
    fn folded_beat_this_bpm_outside_70_to_190_still_fuses_agreeing_grids() {
        // Both agree at 65 BPM; estimate_bpm folded Beat This!'s bpm to 130.
        let slow = grid(0.5, 60.0 / 65.0, 120);
        let bt_slow = structure(slow.clone(), every(&slow, 4), 130.0);
        let mu_slow = map(slow.clone(), every(&slow, 4));
        let slow_fusion = fuse(&bt_slow, &mu_slow);
        assert_eq!(
            slow_fusion.outcome,
            Outcome::Fused,
            "{}",
            slow_fusion.reason()
        );
        assert!((slow_fusion.structure.bpm - 65.0).abs() < 0.05);

        // Both agree at 195 BPM; estimate_bpm folded Beat This!'s bpm to 97.5.
        let fast = grid(0.5, 60.0 / 195.0, 240);
        let bt_fast = structure(fast.clone(), every(&fast, 4), 97.5);
        let mu_fast = map(fast.clone(), every(&fast, 4));
        let fast_fusion = fuse(&bt_fast, &mu_fast);
        assert_eq!(
            fast_fusion.outcome,
            Outcome::Fused,
            "{}",
            fast_fusion.reason()
        );
        assert!((fast_fusion.structure.bpm - 195.0).abs() < 0.05);
    }

    #[test]
    fn half_time_with_partial_music_map_coverage_is_flagged() {
        let bt_beats = grid(1.0, 60.0 / 174.0, 400);
        let bt = structure(bt_beats.clone(), every(&bt_beats, 4), 174.0);
        // Music Understanding only covers the first half of the track.
        let mu_beats = every(&bt_beats[..200], 2);
        let fusion = fuse(&bt, &map(mu_beats.clone(), every(&mu_beats, 4)));
        assert_eq!(fusion.outcome, Outcome::Flagged(GridReview::BeatsDisagree));
    }

    #[test]
    fn half_time_grid_stays_sorted_with_short_bars() {
        let beats = grid(0.0, 0.5, 12);
        // Second bar starts only one beat after the first (a 1-beat / 2/4 bar).
        let bars = vec![beats[0], beats[1], beats[5], beats[9]];
        let (_, downbeats) = half_time_grid(&beats, &bars);
        assert_sorted(&downbeats);
        assert_bars_are_beats(&beats, &downbeats);
    }

    #[test]
    fn combine_beats_marks_estimated_only_when_placeholder_and_no_map() {
        let (bt, mu) = agreeing();
        let model_only = combine_beats(bt.clone(), None);
        assert!(model_only.model_used);
        assert!(!model_only.estimated);

        let placeholder = BeatStructure {
            model_used: "dsp_fallback".to_owned(),
            ..bt
        };
        let estimated = combine_beats(placeholder.clone(), None);
        assert!(!estimated.model_used);
        assert!(estimated.estimated);

        let replaced_by_map = combine_beats(placeholder, Some(&mu));
        assert!(!replaced_by_map.model_used);
        assert!(!replaced_by_map.estimated);
        assert_eq!(replaced_by_map.fusion.structure.beats, mu.beats);
    }
}
