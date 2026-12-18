//! The audio frame `overtone_audio::visualizer` packs, and the beat grid.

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

/// Where the playhead sits in the track's structure.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BeatState {
    /// The bar playing now, counted from 1; `None` without a usable grid.
    pub bar: Option<usize>,
    /// Index and kind of the section playing now, and when it ends.
    pub section: Option<(usize, SectionKind, f32)>,
}

/// Gaps between downbeats outside 40 to 240 BPM aren't bars.
const BAR_SECONDS: std::ops::RangeInclusive<f32> = 1.0..=6.0;

impl BeatState {
    pub fn at(structure: Option<&BeatStructure>, position: f32) -> Self {
        let Some(structure) = structure else {
            return Self::default();
        };
        let downbeats = &structure.downbeats;
        let passed = downbeats.partition_point(|&at| at <= position);
        let bar = (passed > 0 && downbeats.len() > 1)
            .then(|| {
                // The last bar has no following downbeat, so it borrows the
                // one before.
                let from = (passed - 1).min(downbeats.len() - 2);
                BAR_SECONDS
                    .contains(&(downbeats[from + 1] - downbeats[from]))
                    .then_some(passed)
            })
            .flatten();
        let section = structure
            .sections
            .iter()
            .enumerate()
            .find(|(_, s)| position >= s.start_sec && position <= s.end_sec)
            .map(|(i, s)| (i, s.kind, s.end_sec));
        Self { bar, section }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use overtone_audio::visualizer as dsp;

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
}
