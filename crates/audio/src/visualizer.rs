//! Real-time Apple Silicon NEON DSP for the 3D audio visualizer.
//!
//! Consumes stereo `f32` samples from a lock-free `rtrb` tap fed by the native
//! audio callback, runs a 2048-point windowed real FFT via `realfft` (NEON
//! SIMD on `aarch64`), and packs a compact little-endian `f32` binary frame
//! for `crates/visualizer`, which draws from it.
//!
//! Loudness comes from an EBU R128 meter (`ebur128`, the same crate the
//! audit uses): K-weighted momentary (400 ms) and short-term (3 s) loudness
//! in LUFS, which follows perceived loudness far better than raw RMS.

use std::f32::consts::PI;
use std::sync::Arc;

use overtone_model::VisualizerFrame;
pub use overtone_model::{DECON_BANDS, PARTIALS, SILENT_LUFS, SPECTRUM_BINS, WAVEFORM_SAMPLES};
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex, num_complex::Complex};

/// FFT window size. At 48 kHz this is ~42.7 ms (~23.4 Hz bin spacing),
/// taking ~2 µs per frame on Apple Silicon NEON.
pub const FFT_SIZE: usize = 2048;
/// Number of dominant Fourier sine partials exported (`[cycles, amp, phase]` each).
pub const FOURIER_PARTIALS: usize = PARTIALS;
/// Number of floats per Fourier partial (`cycles`, `amplitude`, `phase`).
pub const PARTIAL_FLOATS: usize = 3;

/// Kick, snare/clap, and hat ranges (Hz) for [`DrumHits`].
const DRUM_BANDS_HZ: [(f32, f32); DRUM_VOICES] =
    [(35.0, 160.0), (1_000.0, 3_000.0), (6_000.0, 16_000.0)];
const DRUM_VOICES: usize = 3;
/// Seconds over which a drum voice's reference peak falls by a factor of e.
const DRUM_PEAK_DECAY_SEC: f32 = 5.0;
/// Attacks below this amplitude never count as hits, however quiet the mix.
const DRUM_PEAK_FLOOR: f32 = 0.004;

const MIN_FREQ_HZ: f32 = 20.0;
const MAX_FREQ_HZ: f32 = 20_000.0;
const DB_FLOOR: f32 = -72.0;
const DB_CEIL: f32 = -4.0;
/// Center 1024-sample slice of the 2048-point Hann window (`512..1536`),
/// where the window gain is >= 0.5 and can be divided out cleanly.
const WAVE_WINDOW_START: usize = FFT_SIZE / 4;
const WAVE_STRIDE: usize = (FFT_SIZE / 2) / WAVEFORM_SAMPLES;
/// Crossover frequencies (Hz) for the 4 additive IFFT deconstruction bands:
/// Sub (0-140), Bass (140-550), Mids (550-2200), Highs (2200-Nyquist).
const DECON_CROSSOVERS_HZ: [f32; DECON_BANDS - 1] = [140.0, 550.0, 2_200.0];
/// Musical frequency zones (Hz) for selecting the 5 dominant Fourier sine partials.
const PARTIAL_ZONES_HZ: [(f32, f32); FOURIER_PARTIALS] = [
    (25.0, 120.0),
    (120.0, 280.0),
    (280.0, 650.0),
    (650.0, 1_500.0),
    (1_500.0, 3_400.0),
];

/// Attack strength of the kick, snare/clap, and hats, each relative to that
/// voice's own strongest attack over the last few seconds.
///
/// Dividing by the band's current energy, as the mix-wide `percussion` values
/// do, makes any change look like a hit. Against the recent peak, a kick's
/// click barely registers as a snare because real snares are far louder there.
#[derive(Debug, Default)]
struct DrumHits {
    peaks: [f32; DRUM_VOICES],
    /// Strongest hit per voice since the last frame was read.
    hits: [f32; DRUM_VOICES],
}

impl DrumHits {
    /// `attack_power` is the summed squared positive flux of each band.
    fn update(&mut self, attack_power: &[f32; DRUM_VOICES], peak_decay: f32) {
        for ((peak, hit), power) in self.peaks.iter_mut().zip(&mut self.hits).zip(attack_power) {
            let attack = power.sqrt();
            *peak = (*peak * peak_decay).max(attack).max(DRUM_PEAK_FLOOR);
            *hit = hit.max(attack / *peak);
        }
    }

    fn take(&mut self) -> [f32; DRUM_VOICES] {
        std::mem::take(&mut self.hits)
    }
}

/// Stateful, zero-allocation-per-frame DSP analyzer for live playback.
pub struct VisualizerDsp {
    sample_rate: f32,
    fft: Arc<dyn RealToComplex<f32>>,
    ifft: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    fft_in: Vec<f32>,
    fft_out: Vec<Complex<f32>>,
    fft_scratch: Vec<Complex<f32>>,
    ifft_in: Vec<Complex<f32>>,
    ifft_out: Vec<f32>,
    ifft_scratch: Vec<Complex<f32>>,
    prev_mags: Vec<f32>,
    /// Ring buffer of recent left/right samples (length `FFT_SIZE`).
    ring_l: Vec<f32>,
    ring_r: Vec<f32>,
    ring_pos: usize,
    hop_samples: usize,
    until_analysis: usize,
    /// Precomputed `(start_bin, end_bin)` ranges for the 128 log-spaced bars.
    bin_ranges: Vec<(usize, usize)>,
    /// Precomputed partition-of-unity frequency masks for exact IFFT band deconstruction.
    decon_masks: [Vec<f32>; DECON_BANDS],
    /// Center-window composite waveform (`WAVEFORM_SAMPLES`) aligned with `band_waves`.
    composite_wave: [f32; WAVEFORM_SAMPLES],
    /// Exact additive IFFT band waveforms (`sum_b band_waves[b][i] == composite_wave[i]`).
    band_waves: [[f32; WAVEFORM_SAMPLES]; DECON_BANDS],
    /// Dominant Fourier sine partials: `[cycles_per_window, amplitude, phase_at_window_start]`.
    partials: [[f32; PARTIAL_FLOATS]; FOURIER_PARTIALS],
    /// Smoothed outputs for liquid animation.
    smoothed_bins: [f32; SPECTRUM_BINS],
    smoothed_bands: [f32; 4],
    smoothed_rms: [f32; 2],
    smoothed_peak: [f32; 2],
    smoothed_corr: f32,
    smoothed_flux: f32,
    percussion: [f32; 2],
    drums: DrumHits,
    smoothed_centroid: f32,
    /// K-weighted EBU R128 meter (momentary and short-term windows only).
    meter: Option<ebur128::EbuR128>,
}

impl std::fmt::Debug for VisualizerDsp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VisualizerDsp")
            .field("sample_rate", &self.sample_rate)
            .finish_non_exhaustive()
    }
}

impl VisualizerDsp {
    pub fn new(sample_rate: u32) -> Self {
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let ifft = planner.plan_fft_inverse(FFT_SIZE);
        let fft_out = fft.make_output_vec();
        let fft_scratch = fft.make_scratch_vec();
        let ifft_in = ifft.make_input_vec();
        let ifft_out = ifft.make_output_vec();
        let ifft_scratch = ifft.make_scratch_vec();
        let window = hann_window(FFT_SIZE);
        let sr = (sample_rate.max(8_000)) as f32;
        let bin_ranges = compute_log_bin_ranges(sr);
        let decon_masks = compute_decon_masks(sr);

        Self {
            sample_rate: sr,
            fft,
            ifft,
            window,
            fft_in: vec![0.0; FFT_SIZE],
            fft_out,
            fft_scratch,
            ifft_in,
            ifft_out,
            ifft_scratch,
            prev_mags: vec![0.0; FFT_SIZE / 2 + 1],
            ring_l: vec![0.0; FFT_SIZE],
            ring_r: vec![0.0; FFT_SIZE],
            ring_pos: 0,
            hop_samples: analysis_hop(sample_rate),
            until_analysis: analysis_hop(sample_rate),
            bin_ranges,
            decon_masks,
            composite_wave: [0.0; WAVEFORM_SAMPLES],
            band_waves: [[0.0; WAVEFORM_SAMPLES]; DECON_BANDS],
            partials: [[0.0; PARTIAL_FLOATS]; FOURIER_PARTIALS],
            smoothed_bins: [0.0; SPECTRUM_BINS],
            smoothed_bands: [0.0; 4],
            smoothed_rms: [0.0; 2],
            smoothed_peak: [0.0; 2],
            smoothed_corr: 1.0,
            smoothed_flux: 0.0,
            percussion: [0.0; 2],
            drums: DrumHits::default(),
            smoothed_centroid: 0.0,
            meter: loudness_meter(sr),
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = (sample_rate.max(8_000)) as f32;
        if (sr - self.sample_rate).abs() > 1.0 {
            self.sample_rate = sr;
            self.bin_ranges = compute_log_bin_ranges(sr);
            self.decon_masks = compute_decon_masks(sr);
            self.hop_samples = analysis_hop(sample_rate);
            self.meter = loudness_meter(sr);
            self.reset();
        }
    }

    /// Resets ring buffers (e.g. on track change or seek).
    pub fn reset(&mut self) {
        self.ring_l.fill(0.0);
        self.ring_r.fill(0.0);
        self.prev_mags.fill(0.0);
        self.ring_pos = 0;
        self.until_analysis = self.hop_samples;
        self.composite_wave.fill(0.0);
        for band in &mut self.band_waves {
            band.fill(0.0);
        }
        for partial in &mut self.partials {
            partial.fill(0.0);
        }
        self.percussion.fill(0.0);
        self.drums = DrumHits::default();
        self.smoothed_bands.fill(0.0);
        self.smoothed_bins.fill(0.0);
        self.smoothed_rms.fill(0.0);
        self.smoothed_peak.fill(0.0);
        self.smoothed_flux = 0.0;
        self.smoothed_corr = 1.0;
        self.smoothed_centroid = 0.0;
        if let Some(meter) = &mut self.meter {
            meter.reset();
        }
    }

    /// Feeds interleaved stereo `f32` samples from the audio tap.
    pub fn push_interleaved_stereo(&mut self, samples: &[f32]) {
        let mut had_non_finite = false;
        for &[l, r] in samples.as_chunks::<2>().0 {
            if !l.is_finite() || !r.is_finite() {
                had_non_finite = true;
            }
            self.ring_l[self.ring_pos] = finite_f32(l);
            self.ring_r[self.ring_pos] = finite_f32(r);
            self.ring_pos = (self.ring_pos + 1) % FFT_SIZE;
            self.until_analysis -= 1;
            if self.until_analysis == 0 {
                self.analyze_ring();
                self.until_analysis = self.hop_samples;
            }
        }
        let frames = samples.len() & !1;
        if let Some(meter) = &mut self.meter {
            let ok = if had_non_finite {
                let clean: Vec<f32> = samples[..frames].iter().copied().map(finite_f32).collect();
                meter.add_frames_f32(&clean).is_ok()
            } else {
                meter.add_frames_f32(&samples[..frames]).is_ok()
            };
            if !ok {
                // A meter error only costs loudness; keep the rest of the frame.
                self.meter = None;
            }
        }
    }

    /// Momentary (400 ms) and short-term (3 s) loudness in LUFS, floored at
    /// [`SILENT_LUFS`] so silence never becomes `-inf` on the wire.
    #[allow(clippy::cast_possible_truncation)]
    fn loudness(&self) -> (f32, f32) {
        let Some(meter) = &self.meter else {
            return (SILENT_LUFS, SILENT_LUFS);
        };
        let lufs = |value: Result<f64, ebur128::Error>| {
            value
                .ok()
                .filter(|v| v.is_finite())
                .map_or(SILENT_LUFS, |v| (v as f32).clamp(SILENT_LUFS, 0.0))
        };
        (
            lufs(meter.loudness_momentary()),
            lufs(meter.loudness_shortterm()),
        )
    }

    /// Computes the latest DSP frame.
    #[allow(clippy::cast_possible_truncation)]
    pub fn compute_frame(
        &mut self,
        playing: bool,
        position_sec: f64,
        duration_sec: f64,
        ended: bool,
    ) -> VisualizerFrame {
        if !playing {
            self.decay_to_idle();
        }

        let (momentary_lufs, short_term_lufs) = if playing {
            self.loudness()
        } else {
            (SILENT_LUFS, SILENT_LUFS)
        };
        let [kick, hi_hat] = self.percussion;
        self.percussion.fill(0.0);
        let [kick_hit, snare_hit, hat_hit] = self.drums.take();

        let (waveform, band_waves, partials) = if playing {
            (
                self.composite_wave.map(finite_f32),
                self.band_waves.map(|band| band.map(finite_f32)),
                self.partials.map(|partial| partial.map(finite_f32)),
            )
        } else {
            (
                [0.0; WAVEFORM_SAMPLES],
                [[0.0; WAVEFORM_SAMPLES]; DECON_BANDS],
                [[0.0; 3]; PARTIALS],
            )
        };

        VisualizerFrame {
            playing,
            position: finite_f32(position_sec as f32),
            duration: finite_f32(duration_sec as f32),
            sub_bass: finite_f32(self.smoothed_bands[0]),
            bass: finite_f32(self.smoothed_bands[1]),
            mids: finite_f32(self.smoothed_bands[2]),
            highs: finite_f32(self.smoothed_bands[3]),
            kick_hit: finite_f32(kick_hit),
            snare_hit: finite_f32(snare_hit),
            hat_hit: finite_f32(hat_hit),
            momentary_lufs: finite_f32(momentary_lufs),
            short_term_lufs: finite_f32(short_term_lufs),
            rms: [
                finite_f32(self.smoothed_rms[0]),
                finite_f32(self.smoothed_rms[1]),
            ],
            peak: [
                finite_f32(self.smoothed_peak[0]),
                finite_f32(self.smoothed_peak[1]),
            ],
            correlation: finite_f32(self.smoothed_corr),
            onset_flux: finite_f32(self.smoothed_flux),
            centroid: finite_f32(self.smoothed_centroid),
            kick: finite_f32(kick),
            hi_hat: finite_f32(hi_hat),
            ended,
            bass_partial: [partials[0][0], partials[0][1]],
            partials,
            spectrum: self.smoothed_bins.map(finite_f32),
            waveform,
            band_waves,
        }
    }

    fn analyze_ring(&mut self) {
        // 1. Copy ring in chronological order, compute RMS/peak/correlation, and apply Hann window.
        let mut sum_l2 = 0.0_f32;
        let mut sum_r2 = 0.0_f32;
        let mut sum_lr = 0.0_f32;
        let mut peak_l = 0.0_f32;
        let mut peak_r = 0.0_f32;

        let first_len = FFT_SIZE - self.ring_pos;
        for i in 0..FFT_SIZE {
            let src = if i < first_len {
                self.ring_pos + i
            } else {
                i - first_len
            };
            let l = self.ring_l[src];
            let r = self.ring_r[src];
            sum_l2 += l * l;
            sum_r2 += r * r;
            sum_lr += l * r;
            peak_l = peak_l.max(l.abs());
            peak_r = peak_r.max(r.abs());
            let mono = f32::midpoint(l, r);
            if i >= WAVE_WINDOW_START && (i - WAVE_WINDOW_START).is_multiple_of(WAVE_STRIDE) {
                let sample_idx = (i - WAVE_WINDOW_START) / WAVE_STRIDE;
                if sample_idx < WAVEFORM_SAMPLES {
                    self.composite_wave[sample_idx] = mono;
                }
            }
            self.fft_in[i] = mono * self.window[i];
        }

        let inv_n = 1.0 / (FFT_SIZE as f32);
        let rms_l = (sum_l2 * inv_n).sqrt().clamp(0.0, 1.0);
        let rms_r = (sum_r2 * inv_n).sqrt().clamp(0.0, 1.0);
        let denom = (sum_l2 * sum_r2).sqrt();
        let corr = if denom > 1e-7 {
            (sum_lr / denom).clamp(-1.0, 1.0)
        } else {
            1.0
        };

        self.smoothed_rms[0] = smooth_ar(self.smoothed_rms[0], rms_l, 0.55, 0.22);
        self.smoothed_rms[1] = smooth_ar(self.smoothed_rms[1], rms_r, 0.55, 0.22);
        self.smoothed_peak[0] =
            smooth_ar(self.smoothed_peak[0], peak_l.clamp(0.0, 1.0), 0.85, 0.14);
        self.smoothed_peak[1] =
            smooth_ar(self.smoothed_peak[1], peak_r.clamp(0.0, 1.0), 0.85, 0.14);
        self.smoothed_corr = smooth_ar(self.smoothed_corr, corr, 0.25, 0.25);

        // 2. Run NEON-accelerated real FFT.
        if self
            .fft
            .process_with_scratch(&mut self.fft_in, &mut self.fft_out, &mut self.fft_scratch)
            .is_err()
        {
            return;
        }

        // 3. Magnitudes, positive spectral flux (onset), and spectral centroid.
        let norm = 2.0 / (FFT_SIZE as f32);
        let bin_hz = self.sample_rate / (FFT_SIZE as f32);
        let mut flux_sum = 0.0_f32;
        let mut mag_sum = 0.0_f32;
        let mut weighted_freq_sum = 0.0_f32;

        // 4 band accumulators: sub (20-120), bass (120-400), mids (400-4k), highs (4k-16k).
        let mut band_sum = [0.0_f32; 4];
        // Positive spectral flux relative to current energy in each percussion range.
        // Summing power keeps broadband hats from gaining merely by spanning more bins.
        let mut attack_power = [0.0_f32; 2];
        let mut band_power = [0.0_f32; 2];
        let mut band_cnt = [0_u32; 4];
        let mut drum_power = [0.0_f32; DRUM_VOICES];

        for (bin, c) in self.fft_out.iter().enumerate() {
            let mag = (c.re * c.re + c.im * c.im).sqrt() * norm;
            let diff = mag - self.prev_mags[bin];
            if diff > 0.0 {
                flux_sum += diff;
            }
            self.prev_mags[bin] = mag;

            let hz = bin as f32 * bin_hz;
            let percussion_band = if (35.0..160.0).contains(&hz) {
                Some(0)
            } else if (6_000.0..16_000.0).contains(&hz) {
                Some(1)
            } else {
                None
            };
            if let Some(i) = percussion_band {
                attack_power[i] += diff.max(0.0).powi(2);
                band_power[i] += mag * mag;
            }
            for (power, &(low, high)) in drum_power.iter_mut().zip(&DRUM_BANDS_HZ) {
                if (low..high).contains(&hz) {
                    *power += diff.max(0.0).powi(2);
                }
            }
            if (MIN_FREQ_HZ..=16_000.0).contains(&hz) {
                mag_sum += mag;
                weighted_freq_sum += mag * hz;
                let db_norm = mag_to_unit(mag);
                let band_idx = if hz < 120.0 {
                    0
                } else if hz < 400.0 {
                    1
                } else if hz < 4_000.0 {
                    2
                } else {
                    3
                };
                band_sum[band_idx] += db_norm;
                band_cnt[band_idx] += 1;
            }
        }

        for i in 0..2 {
            // A soft amplitude floor prevents tiny spectral fluctuations in quiet passages
            // from looking like full-scale hits. A steady tone has zero positive flux.
            let attack = attack_power[i].sqrt() / (0.012 + band_power[i].sqrt());
            self.percussion[i] = self.percussion[i].max(attack);
        }

        let hop_sec = self.hop_samples as f32 / self.sample_rate;
        self.drums
            .update(&drum_power, (-hop_sec / DRUM_PEAK_DECAY_SEC).exp());

        for i in 0..4 {
            let avg = if band_cnt[i] > 0 {
                band_sum[i] / (band_cnt[i] as f32)
            } else {
                0.0
            };
            self.smoothed_bands[i] = smooth_ar(self.smoothed_bands[i], avg, 0.72, 0.24);
        }

        // Normalize flux and centroid to 0..1.
        let flux_norm = (flux_sum * 1.4).clamp(0.0, 1.0);
        self.smoothed_flux = smooth_ar(self.smoothed_flux, flux_norm, 0.85, 0.22);

        let centroid_hz = if mag_sum > 1e-6 {
            weighted_freq_sum / mag_sum
        } else {
            0.0
        };
        let centroid_norm = ((centroid_hz.max(MIN_FREQ_HZ) / MIN_FREQ_HZ).ln()
            / (16_000.0 / MIN_FREQ_HZ).ln())
        .clamp(0.0, 1.0);
        self.smoothed_centroid = smooth_ar(self.smoothed_centroid, centroid_norm, 0.35, 0.20);

        // 4. 128 log-spaced spectrum bins.
        for (i, &(start, end)) in self.bin_ranges.iter().enumerate() {
            let mut max_mag = 0.0_f32;
            for b in start..=end {
                if let Some(&m) = self.prev_mags.get(b) {
                    max_mag = max_mag.max(m);
                }
            }
            let unit = mag_to_unit(max_mag);
            self.smoothed_bins[i] = smooth_ar(self.smoothed_bins[i], unit, 0.72, 0.22);
        }

        // 5. Exact 4-band inverse FFT decomposition over the center 1024-sample window.
        // Dividing out the Hann window (which is >= 0.5 on 512..1536) preserves exact
        // additivity: sum_b band_waves[b][i] == composite_wave[i].
        let ifft_scale = 1.0 / (FFT_SIZE as f32);
        for band in 0..DECON_BANDS {
            let mask = &self.decon_masks[band];
            for (dst, (&src, &gain)) in self
                .ifft_in
                .iter_mut()
                .zip(self.fft_out.iter().zip(mask.iter()))
            {
                *dst = Complex::new(src.re * gain, src.im * gain);
            }
            // realfft requires strictly real DC and Nyquist bins on inverse transforms.
            self.ifft_in[0].im = 0.0;
            if let Some(nyquist) = self.ifft_in.last_mut() {
                nyquist.im = 0.0;
            }
            if self
                .ifft
                .process_with_scratch(
                    &mut self.ifft_in,
                    &mut self.ifft_out,
                    &mut self.ifft_scratch,
                )
                .is_ok()
            {
                for sample_idx in 0..WAVEFORM_SAMPLES {
                    let pos = WAVE_WINDOW_START + sample_idx * WAVE_STRIDE;
                    self.band_waves[band][sample_idx] =
                        (self.ifft_out[pos] * ifft_scale) / self.window[pos];
                }
            }
        }

        // 6. Dominant Fourier sine partials: strongest parabolic-interpolated spectral peak
        // in each of the 5 musical frequency zones.
        let max_bin = FFT_SIZE / 2 - 1;
        for (p, &(lo_hz, hi_hz)) in PARTIAL_ZONES_HZ.iter().enumerate() {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let b0 = ((lo_hz / bin_hz).floor() as usize).clamp(1, max_bin);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let b1 = ((hi_hz / bin_hz).ceil() as usize).clamp(b0, max_bin);

            let mut best_bin = b0;
            let mut best_mag = -1.0_f32;
            let mut found_local_max = false;
            for b in b0..=b1 {
                let m = self.prev_mags[b];
                let is_peak = m >= self.prev_mags[b - 1] && m >= self.prev_mags[b + 1];
                if (is_peak && (!found_local_max || m > best_mag))
                    || (!found_local_max && m > best_mag)
                {
                    best_bin = b;
                    best_mag = m;
                    if is_peak {
                        found_local_max = true;
                    }
                }
            }

            if best_mag <= 1e-5 {
                self.partials[p] = [0.0, 0.0, 0.0];
                continue;
            }

            let m_prev = self.prev_mags[best_bin - 1];
            let m_curr = self.prev_mags[best_bin];
            let m_next = self.prev_mags[best_bin + 1];
            let denom = m_prev - 2.0 * m_curr + m_next;
            let delta = if denom.abs() > 1e-9 {
                (0.5 * (m_prev - m_next) / denom).clamp(-0.5, 0.5)
            } else {
                0.0
            };
            let interp_bin = (best_bin as f32) + delta;
            // Hann coherent gain is 0.5 and `prev_mags` already applied `2.0 / FFT_SIZE`,
            // so multiplying the interpolated peak by 2.0 recovers the true sinusoid peak.
            let peak_mag = (m_curr - 0.25 * (m_prev - m_next) * delta).max(m_curr);
            let amplitude = (peak_mag * 2.0).clamp(0.0, 1.5);
            // Cycles across the displayed 1024-sample window (= FFT_SIZE / 2).
            let cycles = interp_bin * 0.5;
            // Phase at WAVE_WINDOW_START (N/4), compensating for Hann symmetry phase shift.
            let c = self.fft_out[best_bin];
            let phase = c.im.atan2(c.re) + (PI * 0.5) * (best_bin as f32) - (PI * 0.5) * delta;
            self.partials[p] = [cycles, amplitude, phase.rem_euclid(2.0 * PI)];
        }
    }

    fn decay_to_idle(&mut self) {
        for b in &mut self.smoothed_bins {
            *b *= 0.86;
            if *b < 0.001 {
                *b = 0.0;
            }
        }
        for b in &mut self.smoothed_bands {
            *b *= 0.86;
        }
        for r in &mut self.smoothed_rms {
            *r *= 0.82;
        }
        for p in &mut self.smoothed_peak {
            *p *= 0.82;
        }
        self.smoothed_flux *= 0.80;
        self.percussion.fill(0.0);
        self.drums.take();
    }
}

fn finite_f32(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn loudness_meter(sample_rate: f32) -> Option<ebur128::EbuR128> {
    ebur128::EbuR128::new(
        2,
        sample_rate.round() as u32,
        ebur128::Mode::M | ebur128::Mode::S,
    )
    .ok()
}

// Use an audio clock so rendering at 30 or 120 Hz sees the same attacks.
// Keep the strongest attack between polls and overlap adjacent FFT windows.
fn analysis_hop(sample_rate: u32) -> usize {
    ((sample_rate.max(8_000) / 100) as usize).min(FFT_SIZE / 2)
}

fn hann_window(size: usize) -> Vec<f32> {
    let denom = (size - 1) as f32;
    (0..size)
        .map(|i| 0.5 * (1.0 - (2.0 * PI * (i as f32) / denom).cos()))
        .collect()
}

fn mag_to_unit(mag: f32) -> f32 {
    let db = 20.0 * mag.max(1e-7).log10();
    ((db - DB_FLOOR) / (DB_CEIL - DB_FLOOR)).clamp(0.0, 1.0)
}

fn smooth_ar(prev: f32, target: f32, attack: f32, release: f32) -> f32 {
    let coeff = if target > prev { attack } else { release };
    prev + (target - prev) * coeff
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn compute_log_bin_ranges(sample_rate: f32) -> Vec<(usize, usize)> {
    let nyquist = (sample_rate * 0.5).min(MAX_FREQ_HZ);
    let max_bin = FFT_SIZE / 2;
    let bin_hz = sample_rate / (FFT_SIZE as f32);
    let log_min = MIN_FREQ_HZ.ln();
    let log_max = nyquist.max(MIN_FREQ_HZ + 1.0).ln();

    (0..SPECTRUM_BINS)
        .map(|i| {
            let t0 = (i as f32) / (SPECTRUM_BINS as f32);
            let t1 = ((i + 1) as f32) / (SPECTRUM_BINS as f32);
            let f0 = (log_min + t0 * (log_max - log_min)).exp();
            let f1 = (log_min + t1 * (log_max - log_min)).exp();
            let b0 = ((f0 / bin_hz).floor() as usize).clamp(1, max_bin);
            let b1 = ((f1 / bin_hz).ceil() as usize).clamp(b0, max_bin);
            (b0, b1)
        })
        .collect()
}

fn compute_decon_masks(sample_rate: f32) -> [Vec<f32>; DECON_BANDS] {
    let num_bins = FFT_SIZE / 2 + 1;
    let bin_hz = sample_rate / (FFT_SIZE as f32);
    let mut masks = std::array::from_fn(|_| vec![0.0_f32; num_bins]);

    for bin in 0..num_bins {
        let hz = (bin as f32) * bin_hz;
        // Raised-cosine crossovers (~±18% around each boundary) keep time-domain
        // band traces smooth while guaranteeing sum_b masks[b][bin] == 1.0.
        let mut remaining = 1.0_f32;
        for (band, &fc) in DECON_CROSSOVERS_HZ.iter().enumerate() {
            let lo = fc * 0.82;
            let hi = fc * 1.18;
            let high_pass = if hz <= lo {
                0.0
            } else if hz >= hi {
                1.0
            } else {
                let t = (hz - lo) / (hi - lo);
                0.5 - 0.5 * (PI * t).cos()
            };
            let low_pass = 1.0 - high_pass;
            masks[band][bin] = remaining * low_pass;
            remaining *= high_pass;
        }
        masks[DECON_BANDS - 1][bin] = remaining;
    }

    masks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_sine_wave_in_expected_band() {
        let sr = 48_000_u32;
        let mut dsp = VisualizerDsp::new(sr);
        // Generate a 100 Hz stereo sine wave (sub-bass band: 20-120 Hz).
        let mut samples = Vec::with_capacity(FFT_SIZE * 2);
        for i in 0..FFT_SIZE {
            let t = (i as f32) / (sr as f32);
            let s = (2.0 * PI * 100.0 * t).sin() * 0.8;
            samples.push(s);
            samples.push(s);
        }
        dsp.push_interleaved_stereo(&samples);
        let frame = dsp.compute_frame(true, 1.0, 180.0, false);

        assert!(frame.playing);
        assert!(
            frame.rms[0] > 0.25,
            "rms_left should be strong: {}",
            frame.rms[0]
        );
        assert!(
            frame.sub_bass > frame.highs,
            "sub_bass ({}) should exceed highs ({})",
            frame.sub_bass,
            frame.highs
        );
        assert!(
            frame.correlation > 0.9,
            "mono sine should have ~1.0 correlation: {}",
            frame.correlation
        );
    }

    fn sine(sr: u32, seconds: f32, amplitude: f32) -> Vec<f32> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let frames = (sr as f32 * seconds) as usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = (2.0 * PI * 1_000.0 * (i as f32) / (sr as f32)).sin() * amplitude;
            samples.push(s);
            samples.push(s);
        }
        samples
    }

    #[test]
    fn separates_hat_attacks_from_a_sustained_sub() {
        let sr = 48_000;
        let mut dsp = VisualizerDsp::new(sr);
        let block = |start, hat| {
            (start..start + 4800)
                .flat_map(|i| {
                    let phase = 2.0 * PI * i as f32 / sr as f32;
                    let sample = 0.5 * (60.0 * phase).sin() + hat * (9000.0 * phase).sin();
                    [sample, sample]
                })
                .collect::<Vec<f32>>()
        };
        dsp.push_interleaved_stereo(&block(0, 0.0));
        let kick = dsp.compute_frame(true, 0.1, 10.0, false);
        assert!(kick.kick > 0.15 && kick.hi_hat < 0.02);
        dsp.push_interleaved_stereo(&block(4800, 0.4));
        let hat = dsp.compute_frame(true, 0.2, 10.0, false);
        assert!(hat.hi_hat > 0.15 && hat.kick < 0.03);
        let repoll = dsp.compute_frame(true, 0.2, 10.0, false);
        assert_eq!([repoll.kick, repoll.hi_hat], [0.0, 0.0]);
    }

    #[test]
    fn tells_kicks_claps_and_hats_apart() {
        let sr = 48_000_u32;
        let mut dsp = VisualizerDsp::new(sr);
        // A short burst of `hz` every half second, with the voice's click
        // `bleed` at 2 kHz standing in for a kick's beater.
        let mut burst = |hz: f32, amplitude: f32, bleed: f32| {
            let mut samples = Vec::with_capacity(48_000);
            for i in 0..24_000_u32 {
                let t = i as f32 / sr as f32;
                let envelope = (-t * 40.0).exp();
                let s = envelope
                    * (amplitude * (2.0 * PI * hz * t).sin()
                        + bleed * (2.0 * PI * 2_000.0 * t).sin());
                samples.extend([s, s]);
            }
            dsp.push_interleaved_stereo(&samples);
            let frame = dsp.compute_frame(true, 1.0, 10.0, false);
            [frame.kick_hit, frame.snare_hit, frame.hat_hit]
        };
        // One bar teaches each voice its peak; the second bar is checked.
        for _ in 0..2 {
            burst(60.0, 0.8, 0.05);
            burst(1_800.0, 0.4, 0.0);
            burst(9_000.0, 0.2, 0.0);
        }
        let kick = burst(60.0, 0.8, 0.05);
        assert!(kick[0] > 0.9 && kick[1] < 0.4 && kick[2] < 0.3, "{kick:?}");
        let clap = burst(1_800.0, 0.4, 0.0);
        assert!(clap[1] > 0.9 && clap[0] < 0.3 && clap[2] < 0.3, "{clap:?}");
        let hat = burst(9_000.0, 0.2, 0.0);
        assert!(hat[2] > 0.9 && hat[0] < 0.3 && hat[1] < 0.3, "{hat:?}");
    }

    #[test]
    fn reports_k_weighted_loudness_in_lufs() {
        let sr = 48_000_u32;
        let mut dsp = VisualizerDsp::new(sr);
        // A 1 kHz stereo sine at -20 dBFS reads about -20 LUFS (K-weighting is
        // ~0 dB at 1 kHz; two channels add about +3 dB, minus 3 dB for the RMS
        // of a sine).
        let amplitude = 10_f32.powf(-20.0 / 20.0);
        dsp.push_interleaved_stereo(&sine(sr, 3.5, amplitude));
        let frame = dsp.compute_frame(true, 3.5, 180.0, false);
        assert!(
            (frame.momentary_lufs + 20.0).abs() < 0.5,
            "momentary: {}",
            frame.momentary_lufs
        );
        assert!(
            (frame.short_term_lufs + 20.0).abs() < 0.5,
            "short-term: {}",
            frame.short_term_lufs
        );

        let quieter = 10_f32.powf(-32.0 / 20.0);
        dsp.push_interleaved_stereo(&sine(sr, 0.5, quieter));
        let frame = dsp.compute_frame(true, 4.0, 180.0, false);
        assert!(
            (frame.momentary_lufs + 32.0).abs() < 0.5,
            "momentary: {}",
            frame.momentary_lufs
        );
    }

    #[test]
    fn floors_loudness_for_silence_pauses_and_resets() {
        let sr = 44_100_u32;
        let mut dsp = VisualizerDsp::new(sr);
        let frame = dsp.compute_frame(true, 0.0, 180.0, false);
        assert!((frame.momentary_lufs - SILENT_LUFS).abs() < 1e-6);

        dsp.push_interleaved_stereo(&sine(sr, 1.0, 0.3));
        let paused = dsp.compute_frame(false, 1.0, 180.0, false);
        assert!((paused.momentary_lufs - SILENT_LUFS).abs() < 1e-6);

        dsp.reset();
        let reset = dsp.compute_frame(true, 1.0, 180.0, false);
        assert!((reset.momentary_lufs - SILENT_LUFS).abs() < 1e-6);
        assert!(reset.short_term_lufs.is_finite());
        assert!(reset.spectrum.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn ifft_band_waves_sum_exactly_to_composite_waveform() {
        let sr = 48_000_u32;
        let mut dsp = VisualizerDsp::new(sr);
        let mut samples = Vec::with_capacity(FFT_SIZE * 2);
        for i in 0..FFT_SIZE {
            let t = (i as f32) / (sr as f32);
            let s = 0.35 * (2.0 * PI * 70.0 * t).sin()
                + 0.25 * (2.0 * PI * 300.0 * t).sin()
                + 0.20 * (2.0 * PI * 1_100.0 * t).sin()
                + 0.15 * (2.0 * PI * 4_500.0 * t).sin();
            samples.push(s);
            samples.push(s);
        }
        dsp.push_interleaved_stereo(&samples);
        let frame = dsp.compute_frame(true, 0.5, 180.0, false);

        let mut band_energy = [0.0_f32; DECON_BANDS];
        for i in 0..WAVEFORM_SAMPLES {
            let composite = frame.waveform[i];
            let mut sum = 0.0_f32;
            for b in 0..DECON_BANDS {
                let v = frame.band_waves[b][i];
                sum += v;
                band_energy[b] += v * v;
            }
            assert!(
                (sum - composite).abs() < 1e-4,
                "sample {i}: band sum {sum} != composite {composite}"
            );
        }
        for (b, &e) in band_energy.iter().enumerate() {
            assert!(e > 0.1, "band {b} should carry energy: {e}");
        }
    }

    #[test]
    fn fourier_partials_recover_known_sinusoids() {
        let sr = 48_000_u32;
        let mut dsp = VisualizerDsp::new(sr);
        // Three pure tones in zones 0 (25-120), 2 (280-650), and 3 (650-1500).
        let freqs = [(70.3125_f32, 0.4_f32), (421.875, 0.3), (1_031.25, 0.2)];
        let mut samples = Vec::with_capacity(FFT_SIZE * 2);
        for i in 0..FFT_SIZE {
            let t = (i as f32) / (sr as f32);
            let s: f32 = freqs
                .iter()
                .map(|&(f, a)| a * (2.0 * PI * f * t + 0.7).cos())
                .sum();
            samples.push(s);
            samples.push(s);
        }
        dsp.push_interleaved_stereo(&samples);
        let frame = dsp.compute_frame(true, 0.5, 180.0, false);

        let read_partial = |p: usize| {
            let [c, a, ph] = frame.partials[p];
            (c, a, ph)
        };
        let (c0, a0, _) = read_partial(0);
        let (c2, a2, _) = read_partial(2);
        let (c3, a3, _) = read_partial(3);

        let window_sec = (FFT_SIZE / 2) as f32 / (sr as f32);
        assert!(
            (c0 / window_sec - 70.3125).abs() < 3.0,
            "zone 0 freq: {}",
            c0 / window_sec
        );
        assert!((a0 - 0.4).abs() < 0.05, "zone 0 amp: {a0}");
        assert!(
            (c2 / window_sec - 421.875).abs() < 3.0,
            "zone 2 freq: {}",
            c2 / window_sec
        );
        assert!((a2 - 0.3).abs() < 0.05, "zone 2 amp: {a2}");
        assert!(
            (c3 / window_sec - 1_031.25).abs() < 3.0,
            "zone 3 freq: {}",
            c3 / window_sec
        );
        assert!((a3 - 0.2).abs() < 0.05, "zone 3 amp: {a3}");

        // Verify phase alignment: summing the 3 extracted partials reproduces the composite wave.
        let active = [read_partial(0), read_partial(2), read_partial(3)];
        let mut max_err = 0.0_f32;
        for (i, &sample) in frame.waveform.iter().enumerate() {
            let u = (i as f32) / (WAVEFORM_SAMPLES as f32);
            let recon: f32 = active
                .iter()
                .map(|&(cycles, amp, phase)| amp * (phase + 2.0 * PI * cycles * u).cos())
                .sum();
            let err = (recon - sample).abs();
            max_err = max_err.max(err);
        }
        assert!(
            max_err < 0.06,
            "reconstructed sum drifted from composite: {max_err}"
        );
    }

    #[test]
    fn sanitizes_non_finite_samples_across_every_frame_field() {
        let mut dsp = VisualizerDsp::new(48_000);
        let mut bad = vec![0.0_f32; FFT_SIZE * 2];
        for (i, sample) in bad.iter_mut().enumerate() {
            *sample = match i % 5 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                2 => f32::NEG_INFINITY,
                _ => 0.25,
            };
        }
        dsp.push_interleaved_stereo(&bad);
        let frame = dsp.compute_frame(true, f64::NAN, f64::INFINITY, false);
        let scalars = [
            frame.position,
            frame.duration,
            frame.sub_bass,
            frame.bass,
            frame.mids,
            frame.highs,
            frame.kick_hit,
            frame.snare_hit,
            frame.hat_hit,
            frame.momentary_lufs,
            frame.short_term_lufs,
            frame.rms[0],
            frame.rms[1],
            frame.peak[0],
            frame.peak[1],
            frame.correlation,
            frame.onset_flux,
            frame.centroid,
            frame.kick,
            frame.hi_hat,
            frame.bass_partial[0],
            frame.bass_partial[1],
        ];
        assert!(scalars.iter().all(|v| v.is_finite()), "{scalars:?}");
        assert!(frame.spectrum.iter().all(|v| v.is_finite()));
        assert!(frame.waveform.iter().all(|v| v.is_finite()));
        assert!(frame.band_waves.iter().flatten().all(|v| v.is_finite()));
        assert!(frame.partials.iter().flatten().all(|v| v.is_finite()));
    }
}
