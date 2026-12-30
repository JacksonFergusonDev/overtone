//! In-process real-time audio analysis frames for `overtone-visualizer`.

/// Number of log-spaced spectrum bins in each [`VisualizerFrame`].
pub const SPECTRUM_BINS: usize = 128;
/// Number of time-domain waveform samples in each [`VisualizerFrame`].
pub const WAVEFORM_SAMPLES: usize = 128;
/// Frequency bands the audio is split into (sub-bass, bass, mids, highs).
pub const DECON_BANDS: usize = 4;
/// Dominant Fourier sine partials reported per [`VisualizerFrame`], one per frequency zone.
pub const PARTIALS: usize = 5;
/// Loudness reported for silence, pauses, and before the meter has 400 ms of audio.
pub const SILENT_LUFS: f32 = -70.0;

/// Real-time audio analysis frame produced by `overtone-audio` and consumed
/// in-process by `overtone-visualizer`.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualizerFrame {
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

impl Default for VisualizerFrame {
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
