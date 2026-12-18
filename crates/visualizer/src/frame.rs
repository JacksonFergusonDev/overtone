//! The audio frame `overtone_audio::visualizer` packs, and the beat grid.

use crate::music::MusicState;
use overtone_model::{BeatStructure, SectionKind};

const VERSION: f32 = 5.0;
const HEADER_FLOATS: usize = 23;
pub const SPECTRUM_BINS: usize = 128;
pub const WAVEFORM_SAMPLES: usize = 128;
/// Bands the audio is split into, from sub-bass to treble, with crossovers at
/// 140 Hz, 550 Hz, and 2.2 kHz.
pub const DECON_BANDS: usize = 4;
/// Sine partials the audio engine reports, one per frequency zone.
pub const PARTIALS: usize = 5;
const PARTIALS_START: usize =
    HEADER_FLOATS + SPECTRUM_BINS + WAVEFORM_SAMPLES + DECON_BANDS * WAVEFORM_SAMPLES;
/// Length of one packed frame.
pub const FRAME_BYTES: usize = (PARTIALS_START + PARTIALS * 3) * 4;

/// Loudness reported for silence, pauses, and the meter's first 400 ms.
const SILENT_LUFS: f32 = -70.0;

/// What the visualizers read from one packed frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub playing: bool,
    pub position: f32,
    pub duration: f32,
    pub sub_bass: f32,
    pub bass: f32,
    pub mids: f32,
    pub highs: f32,
    /// Strongest attack of each drum since the last frame, 0 to 1 against
    /// that voice's own recent peak.
    pub kick_hit: f32,
    pub snare_hit: f32,
    pub hat_hit: f32,
    pub momentary_lufs: f32,
    /// Short-term (3 s) loudness in LUFS, with the same floor.
    pub short_term_lufs: f32,
    /// Smoothed level of the left and right channels, 0 to 1.
    pub rms: [f32; 2],
    /// Peak of the left and right channels, 0 to 1.
    pub peak: [f32; 2],
    /// Stereo correlation: 1 is mono, 0 wide, and -1 out of phase.
    pub correlation: f32,
    /// Smoothed spectral flux: how much new sound just arrived.
    pub onset_flux: f32,
    /// Spectral centroid, smoothed: how bright the sound is.
    pub centroid: f32,
    /// Low-end and treble attack estimates of the mix, which `kick_hit` and
    /// `hat_hit` refine per voice.
    pub kick: f32,
    pub hi_hat: f32,
    /// The playback reached the end of the track.
    pub ended: bool,
    /// The lowest strong partial: cycles in the 1,024-sample window, then
    /// amplitude.
    pub bass_partial: [f32; 2],
    /// The strongest sine in each of five frequency zones, lowest zone first
    /// (25 to 120, 120 to 280, 280 to 650, 650 to 1,500, and 1,500 to
    /// 3,400 Hz): cycles, amplitude, and phase in radians of each.
    pub partials: [[f32; 3]; PARTIALS],
    /// Level of each band from low to high, 0 to 1.
    pub spectrum: [f32; SPECTRUM_BINS],
    /// The latest stretch of the signal, about -1 to 1.
    pub waveform: [f32; WAVEFORM_SAMPLES],
    /// The same stretch split into `DECON_BANDS` bands that add up to it.
    pub band_waves: [[f32; WAVEFORM_SAMPLES]; DECON_BANDS],
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            playing: false,
            position: 0.0,
            duration: 0.0,
            sub_bass: 0.0,
            bass: 0.0,
            mids: 0.0,
            highs: 0.0,
            kick_hit: 0.0,
            snare_hit: 0.0,
            hat_hit: 0.0,
            momentary_lufs: SILENT_LUFS,
            short_term_lufs: SILENT_LUFS,
            rms: [0.0; 2],
            peak: [0.0; 2],
            correlation: 1.0,
            onset_flux: 0.0,
            centroid: 0.0,
            kick: 0.0,
            hi_hat: 0.0,
            ended: false,
            bass_partial: [0.0; 2],
            partials: [[0.0; 3]; PARTIALS],
            spectrum: [0.0; SPECTRUM_BINS],
            waveform: [0.0; WAVEFORM_SAMPLES],
            band_waves: [[0.0; WAVEFORM_SAMPLES]; DECON_BANDS],
        }
    }
}

impl Frame {
    /// Reads a packed frame, or `None` if it has another layout.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != FRAME_BYTES {
            return None;
        }
        let at = |i: usize| {
            let value = f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap_or_default());
            if value.is_finite() { value } else { 0.0 }
        };
        // Versions are small whole numbers, so this comparison is exact.
        if (at(0) - VERSION).abs() > f32::EPSILON {
            return None;
        }
        Some(Self {
            playing: at(1) > 0.5,
            position: at(2),
            duration: at(3),
            sub_bass: at(9),
            bass: at(10),
            mids: at(11),
            highs: at(12),
            momentary_lufs: at(16),
            short_term_lufs: at(17),
            rms: [at(4), at(5)],
            peak: [at(6), at(7)],
            correlation: at(8),
            onset_flux: at(13),
            centroid: at(14),
            ended: at(15) > 0.5,
            kick: at(18),
            hi_hat: at(19),
            kick_hit: at(20),
            snare_hit: at(21),
            hat_hit: at(22),
            bass_partial: [at(PARTIALS_START), at(PARTIALS_START + 1)],
            partials: std::array::from_fn(|p| {
                std::array::from_fn(|k| at(PARTIALS_START + p * 3 + k))
            }),
            spectrum: std::array::from_fn(|i| at(HEADER_FLOATS + i)),
            waveform: std::array::from_fn(|i| at(HEADER_FLOATS + SPECTRUM_BINS + i)),
            band_waves: std::array::from_fn(|band| {
                let start = HEADER_FLOATS + SPECTRUM_BINS + WAVEFORM_SAMPLES * (band + 1);
                std::array::from_fn(|i| at(start + i))
            }),
        })
    }
}

/// Where the playhead sits in the track's structure, and what the track's
/// music map says about the moment (`music`).
///
/// `at` works everything out from the position alone, so it is right at once
/// after a seek, through a pause, and across tempo changes: nothing counts
/// time between frames. The page counts bars the same way
/// (`evaluateBeatState` in `beatState.ts`) to know when to change visualizer;
/// the two should change together.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BeatState {
    /// The bar playing now, counted from 1; `None` without a usable grid.
    pub bar: Option<usize>,
    /// Index and kind of the section playing now, and when it ends.
    pub section: Option<(usize, SectionKind, f32)>,
    /// How far through the bar the playhead is, 0 up to 1. `None` before the
    /// first downbeat and without a usable grid.
    pub phase: Option<f32>,
    /// Length of the bar playing now, which follows tempo changes. `None`
    /// exactly when `phase` is.
    pub bar_seconds: Option<f32>,
    /// Beat of the bar, 1 to 4; `None` without beats.
    pub beat_in_bar: Option<u8>,
    /// 1 on a beat, decaying over about 0.4 s. Not zeroed while paused;
    /// `Conductor` does that.
    pub beat_pulse: f32,
    /// 1 on a downbeat, decaying over about 0.9 s.
    pub downbeat_pulse: f32,
    /// What the music map says about the playhead. Empty until the
    /// `Conductor` fills it in.
    pub music: MusicState,
    /// Where the playhead sits between beats, for what has to land on one.
    /// `None` where `bar` is, and after the last downbeat.
    pub clock: Option<Countdown>,
}

/// Seconds around the playhead, for transitions that land on the music.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Countdown {
    /// Seconds between the beats around the playhead.
    pub beat: f32,
    /// Seconds until the next beat.
    pub to_beat: f32,
    /// Seconds until the next downbeat.
    pub to_downbeat: f32,
}

/// Gaps between downbeats outside 40 to 240 BPM aren't bars.
const BAR_SECONDS: std::ops::RangeInclusive<f32> = 1.0..=6.0;

/// The last index whose time is at or before `at`.
fn last_at_or_before(times: &[f32], at: f32) -> Option<usize> {
    times.partition_point(|&time| time <= at).checked_sub(1)
}

/// The countdown to the next beat and downbeat. `length` is the length of the
/// bar the playhead is in, which exists only while a downbeat follows, so after
/// the last downbeat there is none.
fn countdown(
    structure: &BeatStructure,
    passed: usize,
    position: f32,
    length: Option<f32>,
) -> Option<Countdown> {
    let to_downbeat = structure.downbeats.get(passed)? - position;
    let bar = length?;
    let beats = &structure.beats;
    let next = beats.partition_point(|&at| at <= position);
    // A grid may have downbeats and no beats.
    let (beat, to_beat) = beats.get(next).map_or((bar / 4.0, to_downbeat), |&at| {
        let beat = next
            .checked_sub(1)
            .map_or(60.0 / structure.bpm.max(1.0), |last| at - beats[last]);
        (beat, at - position)
    });
    (passed > 0 && (0.1..=3.0).contains(&beat)).then_some(Countdown {
        beat,
        to_beat: to_beat.min(to_downbeat),
        to_downbeat,
    })
}

impl BeatState {
    pub fn at(structure: Option<&BeatStructure>, position: f32) -> Self {
        let Some(structure) = structure else {
            return Self::default();
        };
        let downbeats = &structure.downbeats;
        let passed = downbeats.partition_point(|&at| at <= position);
        // The last bar has no following downbeat, so it borrows the one
        // before.
        let length = (passed > 0 && downbeats.len() > 1)
            .then(|| {
                let from = (passed - 1).min(downbeats.len() - 2);
                downbeats[from + 1] - downbeats[from]
            })
            .filter(|length| BAR_SECONDS.contains(length));
        let bar = length.map(|_| passed);
        let (phase, bar_seconds) = match length {
            Some(length) => (
                Some(((position - downbeats[passed - 1]) / length) % 1.0),
                Some(length),
            ),
            None => (None, None),
        };
        let section = structure
            .sections
            .iter()
            .enumerate()
            .find(|(_, s)| position >= s.start_sec && position <= s.end_sec)
            .map(|(i, s)| (i, s.kind, s.end_sec));

        let beats = &structure.beats;
        let beat = last_at_or_before(beats, position);
        let down = last_at_or_before(downbeats, position);
        let since =
            |times: &[f32], index: Option<usize>| index.map_or(99.0, |i| position - times[i]);
        let (beat_dt, down_dt) = (since(beats, beat), since(downbeats, down));
        let in_bar = |count: usize| u8::try_from(count % 4).unwrap_or(0) + 1;
        let beat_in_bar = match (beat, down) {
            (Some(beat), Some(down)) => {
                Some(match last_at_or_before(beats, downbeats[down] + 0.03) {
                    Some(on_downbeat) if beat >= on_downbeat => in_bar(beat - on_downbeat),
                    // A downbeat the beats never reach counts from 1.
                    _ => 1,
                })
            }
            (Some(beat), None) => Some(in_bar(beat)),
            (None, _) => None,
        };
        Self {
            bar,
            section,
            phase,
            bar_seconds,
            beat_in_bar,
            beat_pulse: if (0.0..0.45).contains(&beat_dt) {
                (-beat_dt * 11.0).exp()
            } else {
                0.0
            },
            downbeat_pulse: if (0.0..0.9).contains(&down_dt) {
                (-down_dt * 5.2).exp()
            } else {
                0.0
            },
            music: MusicState::default(),
            clock: countdown(structure, passed, position, length),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use overtone_audio::visualizer as dsp;

    #[test]
    fn values_that_are_not_finite_read_as_zero() {
        let mut bytes = dsp::VisualizerDsp::new(48_000).compute_frame(true, 1.0, 180.0, false);
        for (index, value) in [(9, f32::NAN), (16, f32::NEG_INFINITY), (3, f32::INFINITY)] {
            bytes[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        let frame = Frame::parse(&bytes).unwrap();
        assert_eq!(
            [frame.sub_bass, frame.momentary_lufs, frame.duration],
            [0.0; 3]
        );
    }

    #[test]
    fn reads_the_frames_the_audio_engine_packs() {
        assert_eq!(FRAME_BYTES, dsp::FRAME_BYTES);
        let mut analyzer = dsp::VisualizerDsp::new(48_000);
        let tone: Vec<f32> = (0..48_000)
            .flat_map(|i| {
                let x = (i as f32 * 55.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5;
                [x, x]
            })
            .collect();
        analyzer.push_interleaved_stereo(&tone);
        let frame = Frame::parse(&analyzer.compute_frame(true, 12.5, 180.0, false)).unwrap();
        assert!(frame.playing);
        assert!((frame.position - 12.5).abs() < 1e-3);
        assert!((frame.duration - 180.0).abs() < 1e-3);
        assert!(frame.sub_bass > frame.highs);
        assert!(frame.momentary_lufs > -30.0);
        // 55 Hz turns 1.17 times in 1,024 samples at 48 kHz.
        assert!((frame.bass_partial[0] - 1.17).abs() < 0.25);
        assert_eq!(frame.partials[0][..2], frame.bass_partial);
        assert!(frame.spectrum[..8].iter().any(|&level| level > 0.1));
        assert!(frame.waveform.iter().any(|&sample| sample.abs() > 0.1));
        // A 55 Hz tone is all sub-bass, and the bands add up to the signal.
        let rms =
            |wave: &[f32]| (wave.iter().map(|x| x * x).sum::<f32>() / wave.len() as f32).sqrt();
        assert!(rms(&frame.band_waves[0]) > 10.0 * rms(&frame.band_waves[3]));
        for (i, &sample) in frame.waveform.iter().enumerate() {
            let sum: f32 = frame.band_waves.iter().map(|band| band[i]).sum();
            assert!((sum - sample).abs() < 1e-3);
        }
    }

    #[test]
    fn reads_every_partial_from_a_packed_frame() {
        let mut floats = vec![0.0_f32; FRAME_BYTES / 4];
        floats[0] = VERSION;
        for p in 0..PARTIALS {
            for k in 0..3 {
                floats[PARTIALS_START + p * 3 + k] = (p * 10 + k + 1) as f32;
            }
        }
        let bytes: Vec<u8> = floats.iter().flat_map(|f| f.to_le_bytes()).collect();
        let frame = Frame::parse(&bytes).unwrap();
        for (p, partial) in frame.partials.iter().enumerate() {
            let at = (p * 10) as f32;
            assert_eq!(*partial, [at + 1.0, at + 2.0, at + 3.0]);
        }
        assert_eq!(frame.bass_partial, [1.0, 2.0]);
    }

    #[test]
    fn refuses_other_layouts() {
        assert_eq!(Frame::parse(&[0; 12]), None);
        assert_eq!(Frame::parse(&vec![0; FRAME_BYTES]), None);
    }

    #[test]
    fn finds_the_bar_and_section() {
        let structure = BeatStructure {
            bpm: 120.0,
            beats: vec![],
            downbeats: vec![1.0, 3.0, 5.0],
            phrase_boundaries: vec![],
            sections: vec![overtone_model::TrackSection {
                start_sec: 1.0,
                end_sec: 5.0,
                kind: SectionKind::Drop,
                energy: 1.0,
            }],
            duration_sec: 8.0,
            model_used: "test".into(),
            grid_review: None,
        };
        let at = |t| BeatState::at(Some(&structure), t);
        assert_eq!(at(0.5).bar, None);
        assert_eq!(at(3.2).bar, Some(2));
        assert_eq!(at(7.0).bar, Some(3));
        assert_eq!(at(3.2).section, Some((0, SectionKind::Drop, 5.0)));
        assert_eq!(at(6.0).section, None);
        assert_eq!(BeatState::at(None, 2.0), BeatState::default());
    }

    fn grid(downbeats: Vec<f32>, beats: Vec<f32>) -> BeatStructure {
        BeatStructure {
            bpm: 120.0,
            beats,
            downbeats,
            phrase_boundaries: vec![],
            sections: vec![],
            duration_sec: 60.0,
            model_used: "test".into(),
            grid_review: None,
        }
    }

    fn close(value: Option<f32>, expected: f32) -> bool {
        value.is_some_and(|value| (value - expected).abs() < 1e-4)
    }

    #[test]
    fn bar_phase_follows_the_playhead_with_no_warm_up() {
        // 2 s bars from 1 s, beats every half second.
        let structure = grid(
            (0..10).map(|i| 1.0 + i as f32 * 2.0).collect(),
            (0..40).map(|i| 1.0 + i as f32 * 0.5).collect(),
        );
        let at = |t| BeatState::at(Some(&structure), t);
        // Before the first downbeat there is no bar.
        assert_eq!((at(0.5).phase, at(0.5).bar_seconds), (None, None));
        assert!(close(at(1.0).phase, 0.0));
        assert!(close(at(2.0).phase, 0.5));
        // A seek lands on the right phase and bar at the first frame.
        assert!(close(at(13.5).phase, 0.25));
        assert_eq!(at(13.5).bar, Some(7));
        assert!(close(at(13.5).bar_seconds, 2.0));
        // A pause is the same position again, however many frames it lasts,
        // so nothing here can drift: the phase is still the one it paused on.
        let paused = BeatState::at(Some(&structure), 13.5);
        assert_eq!((paused.phase, paused.bar), (at(13.5).phase, at(13.5).bar));
        assert!(close(paused.phase, 0.25));
        // The last bar borrows the length of the one before, then wraps.
        assert!(close(at(19.5).phase, 0.25));
        assert!(close(at(21.0).phase, 0.0));
    }

    #[test]
    fn bar_length_follows_a_tempo_change() {
        // Two bars of 2 s, then bars of 1.5 s.
        let structure = grid(vec![0.0, 2.0, 4.0, 5.5, 7.0, 8.5], vec![0.0, 0.5]);
        let at = |t| BeatState::at(Some(&structure), t);
        assert!(close(at(3.0).bar_seconds, 2.0));
        assert!(close(at(3.0).phase, 0.5));
        assert!(close(at(4.75).bar_seconds, 1.5));
        assert!(close(at(4.75).phase, 0.5));
        assert!(close(at(6.25).phase, 0.5));
    }

    #[test]
    fn a_confused_grid_has_no_bars() {
        // A gap of 8 s is a beatless intro, not a bar.
        let structure = grid(vec![0.0, 8.0, 10.0], vec![]);
        let at = |t| BeatState::at(Some(&structure), t);
        assert_eq!(
            (at(3.0).bar, at(3.0).phase, at(3.0).bar_seconds),
            (None, None, None)
        );
        assert!(close(at(9.0).phase, 0.5));
        let alone = grid(vec![1.0], vec![]);
        assert_eq!(BeatState::at(Some(&alone), 2.0).phase, None);
    }

    #[test]
    fn counts_beats_and_pulses_like_the_page() {
        let structure = grid(
            vec![1.0, 3.0],
            (0..8).map(|i| 1.0 + i as f32 * 0.5).collect(),
        );
        let at = |t| BeatState::at(Some(&structure), t);
        assert_eq!(at(0.5).beat_in_bar, None);
        assert_eq!(at(1.0).beat_in_bar, Some(1));
        assert_eq!(at(2.6).beat_in_bar, Some(4));
        assert_eq!(at(3.1).beat_in_bar, Some(1));
        assert!((at(1.0).beat_pulse - 1.0).abs() < 1e-6);
        assert!((at(1.0).downbeat_pulse - 1.0).abs() < 1e-6);
        assert!(at(1.2).beat_pulse < 0.2 && at(1.2).beat_pulse > 0.0);
        assert!(at(1.6).downbeat_pulse > 0.0);
        assert!(at(1.95).downbeat_pulse.abs() < 1e-6);
    }

    #[test]
    fn reads_every_header_slot_where_the_audio_engine_puts_it() {
        // Every float is its own index, so a field read from the wrong slot
        // shows as the wrong number. The version is the one exception.
        let mut bytes = Vec::with_capacity(FRAME_BYTES);
        for i in 0..FRAME_BYTES / 4 {
            let value = if i == 0 { VERSION } else { i as f32 };
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let frame = Frame::parse(&bytes).expect("a frame");
        assert!(frame.playing);
        assert_eq!((frame.position, frame.duration), (2.0, 3.0));
        assert_eq!(frame.rms, [4.0, 5.0]);
        assert_eq!(frame.peak, [6.0, 7.0]);
        assert_eq!(frame.correlation, 8.0);
        assert_eq!(
            (frame.sub_bass, frame.bass, frame.mids, frame.highs),
            (9.0, 10.0, 11.0, 12.0)
        );
        assert_eq!((frame.onset_flux, frame.centroid), (13.0, 14.0));
        assert!(frame.ended);
        assert_eq!((frame.momentary_lufs, frame.short_term_lufs), (16.0, 17.0));
        assert_eq!((frame.kick, frame.hi_hat), (18.0, 19.0));
        assert_eq!(
            (frame.kick_hit, frame.snare_hit, frame.hat_hit),
            (20.0, 21.0, 22.0)
        );
        assert_eq!(frame.spectrum[0], HEADER_FLOATS as f32);
        assert_eq!(frame.partials[1][0], (PARTIALS_START + 3) as f32);
    }

    #[test]
    fn counts_down_to_the_next_beat_and_downbeat() {
        let structure = BeatStructure {
            bpm: 120.0,
            beats: vec![1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 4.5, 5.0],
            downbeats: vec![1.0, 3.0, 5.0],
            phrase_boundaries: vec![],
            sections: vec![],
            duration_sec: 8.0,
            model_used: "test".into(),
            grid_review: None,
        };
        let clock = BeatState::at(Some(&structure), 3.25).clock.unwrap();
        assert!((clock.beat - 0.5).abs() < 1e-6);
        assert!((clock.to_beat - 0.25).abs() < 1e-6);
        assert!((clock.to_downbeat - 1.75).abs() < 1e-6);
        // No downbeat follows the last one, and none comes before the first.
        assert_eq!(BeatState::at(Some(&structure), 5.5).clock, None);
        assert_eq!(BeatState::at(Some(&structure), 0.5).clock, None);
    }
}
