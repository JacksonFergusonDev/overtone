//! Spectrogram image rendering.
//!
//! The image reuses the analysis pass's FFT frames, so it costs no second
//! decode. Each frame's power spectrum is folded into `height` rows
//! (linear 0 Hz to Nyquist like Spek, or logarithmic from 20 Hz), and
//! frames are averaged in the power domain into time slots. When the slot
//! list reaches twice the image width, neighbouring slots merge, so memory
//! is bounded without knowing the track length in advance.
//!
//! The image is meant to read like Spek's, because DJs compare the two when
//! judging a transcode. Levels map 0 to -120 dB onto a 256-entry palette
//! (Spek's default SoX palette), and the level scale
//! is shifted so broadband noise reads what Spek shows for it (see
//! [`level_offset_db`]). The file is an 8-bit indexed PNG: a third the size
//! of RGB and exact, because the palette is the colormap. Rows run from the
//! highest frequency at the top. Rulers and cutoff markers are left to the
//! UI so the PNG stays pure data.
//!
//! The palette functions are ported from Spek (`src/spek-palette.cc`,
//! <https://github.com/alexkay/spek>, GPL-3.0, Alexander Kojevnikov). Its
//! SoX palette is by Rob Sykes. See `THIRD-PARTY-NOTICES.md`.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel and bin index conversions on bounded, non-negative values"
)]

use std::path::{Path, PathBuf};

use rayon::prelude::*;
use realfft::RealFftPlanner;

use super::spectrum::{fft_len, to_db};
use super::window::blackman_harris;
use crate::AudioError;

/// Top of the colour scale, in dBFS.
pub const SPECTROGRAM_TOP_DB: f32 = 0.0;
/// Bottom of the colour scale, in dBFS.
pub const SPECTROGRAM_BOTTOM_DB: f32 = -120.0;
const LOG_LOW_HZ: f32 = 20.0;

/// Spek's FFT length (2^11) and Hann window power gain: Spek reports
/// `10 log10(|X|^2 / n^2)` with an unnormalised Hann window, so white noise of
/// unit power reads `0.375 / 2048` per bin.
const SPEK_FFT_LEN: f32 = 2048.0;
const SPEK_HANN_NOISE_GAIN: f32 = 0.375;
/// Equivalent noise bandwidth of the analysis window (4-term Blackman-Harris)
/// in bins.
const BLACKMAN_HARRIS_ENBW: f32 = 2.0044;
/// Spek averages each bin in dB, and the mean of the log of an exponentially
/// distributed periodogram value sits `10 log10(e) * gamma` = 2.51 dB under
/// the log of its mean, which is what this module averages.
const LOG_AVERAGING_DB: f32 = 2.51;

fn to_byte(value: f64) -> u8 {
    (value * 255.0 + 0.5) as u8
}

/// Port of Spek's `sox`: the default palette of SoX, by Rob Sykes. `level` runs
/// from 0 (silence) to 1 (full scale).
fn sox(level: f64) -> [u8; 3] {
    use std::f64::consts::{FRAC_PI_2, PI};
    let mut r = 0.0;
    if (0.13..0.73).contains(&level) {
        r = ((level - 0.13) / 0.60 * FRAC_PI_2).sin();
    } else if level >= 0.73 {
        r = 1.0;
    }
    let mut g = 0.0;
    if (0.6..0.91).contains(&level) {
        g = ((level - 0.6) / 0.31 * FRAC_PI_2).sin();
    } else if level >= 0.91 {
        g = 1.0;
    }
    let mut b = 0.0;
    if level < 0.60 {
        b = 0.5 * (level / 0.6 * PI).sin();
    } else if level >= 0.78 {
        b = (level - 0.78) / 0.22;
    }
    [to_byte(r), to_byte(g), to_byte(b)]
}

/// Decibels to add to Overtone's tonal dBFS scale (a full-scale sine reads 0
/// dB, one-sided) so that broadband noise reads what Spek shows for it, for
/// an analysis FFT of `fft_len` samples. A full-scale sine then reads about
/// -14.5 dB rather than Spek's -12, which matters little: judging a transcode
/// means reading the broadband noise-like treble.
pub(crate) fn level_offset_db(fft_len: usize) -> f32 {
    let ours = 4.0 * BLACKMAN_HARRIS_ENBW / fft_len as f32;
    let spek = SPEK_HANN_NOISE_GAIN / SPEK_FFT_LEN;
    10.0 * (spek / ours).log10() - LOG_AVERAGING_DB
}

/// Asks [`super::analyze`] to also write a spectrogram PNG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpectrogramOptions {
    /// Where to write the PNG. Written atomically through `overtone-fs`, so
    /// protected folders are refused.
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    /// Logarithmic frequency axis from 20 Hz instead of linear from 0 Hz.
    pub log_frequency: bool,
}

impl SpectrogramOptions {
    /// A 1600 x 512 linear-frequency image at `path`.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            width: 1600,
            height: 512,
            log_frequency: false,
        }
    }
}

/// Precomputed `(lo_bin, hi_bin, 1.0 / bin_count)` per output row, top row first.
fn build_rows(
    height: usize,
    bins: usize,
    bin_hz: f32,
    log_frequency: bool,
) -> Vec<(usize, usize, f32)> {
    let height = height.max(1);
    let nyquist = bin_hz * (bins - 1) as f32;
    (0..height)
        .map(|r| {
            let j = (height - 1 - r) as f32;
            let (f_lo, f_hi) = if log_frequency {
                let ratio = (nyquist / LOG_LOW_HZ).max(1.0);
                (
                    LOG_LOW_HZ * ratio.powf(j / height as f32),
                    LOG_LOW_HZ * ratio.powf((j + 1.0) / height as f32),
                )
            } else {
                (
                    nyquist * j / height as f32,
                    nyquist * (j + 1.0) / height as f32,
                )
            };
            let lo = ((f_lo / bin_hz).floor() as usize).min(bins - 1);
            let hi = ((f_hi / bin_hz).ceil() as usize).clamp(lo + 1, bins);
            (lo, hi, 1.0 / (hi - lo) as f32)
        })
        .collect()
}

pub(crate) struct SpectrogramBuilder {
    options: SpectrogramOptions,
    /// `(lo, hi, inv_len)` bin range per row, top row first.
    rows: Vec<(usize, usize, f32)>,
    slots: Vec<f32>,
    slot_counts: Vec<u32>,
    current: Vec<f32>,
    current_frames: u32,
    frames_per_slot: u32,
    offset_db: f32,
}

impl SpectrogramBuilder {
    pub fn new(options: SpectrogramOptions, bins: usize, bin_hz: f32) -> Self {
        let height = options.height.max(1) as usize;
        let rows = build_rows(height, bins, bin_hz, options.log_frequency);
        Self {
            rows,
            slots: Vec::new(),
            slot_counts: Vec::new(),
            current: vec![0.0; height],
            current_frames: 0,
            frames_per_slot: 1,
            offset_db: level_offset_db(2 * (bins - 1)),
            options,
        }
    }

    pub fn push(&mut self, power: &[f32]) {
        for (value, &(lo, hi, inv_len)) in self.current.iter_mut().zip(&self.rows) {
            let band = &power[lo.min(power.len())..hi.min(power.len())];
            if !band.is_empty() {
                *value += band.iter().sum::<f32>() * inv_len;
            }
        }
        self.current_frames += 1;
        if self.current_frames == self.frames_per_slot {
            self.flush_current();
        }
    }

    fn flush_current(&mut self) {
        self.slots.extend_from_slice(&self.current);
        self.slot_counts.push(self.current_frames);
        self.current.iter_mut().for_each(|v| *v = 0.0);
        self.current_frames = 0;
        let width = self.options.width.max(1) as usize;
        if self.slot_counts.len() >= width * 2 {
            let height = self.rows.len();
            let pairs = self.slot_counts.len() / 2;
            let mut slots = Vec::with_capacity(self.slots.len() / 2 + height);
            let mut counts = Vec::with_capacity(pairs + 1);
            for pair in 0..pairs {
                let a = &self.slots[2 * pair * height..(2 * pair + 1) * height];
                let b = &self.slots[(2 * pair + 1) * height..(2 * pair + 2) * height];
                slots.extend(a.iter().zip(b).map(|(x, y)| x + y));
                counts.push(self.slot_counts[2 * pair] + self.slot_counts[2 * pair + 1]);
            }
            if self.slot_counts.len() % 2 == 1 {
                slots.extend_from_slice(&self.slots[2 * pairs * height..]);
                counts.push(self.slot_counts[2 * pairs]);
            }
            self.slots = slots;
            self.slot_counts = counts;
            self.frames_per_slot *= 2;
        }
    }

    /// Renders and writes the PNG.
    pub fn finish(mut self) -> Result<(), AudioError> {
        if self.current_frames > 0 {
            self.flush_current();
        }
        let width = self.options.width.max(1) as usize;
        let height = self.rows.len();
        let slots = self.slot_counts.len();
        let mut pixels = vec![0_u8; width * height];
        if slots > 0 {
            for x in 0..width {
                let (lo, hi) = if slots >= width {
                    let lo = x * slots / width;
                    (lo, ((x + 1) * slots / width).max(lo + 1))
                } else {
                    let s = x * slots / width;
                    (s, s + 1)
                };
                let frames: u32 = self.slot_counts[lo..hi].iter().sum();
                for row in 0..height {
                    let power: f32 = (lo..hi).map(|s| self.slots[s * height + row]).sum();
                    pixels[row * width + x] =
                        level_index(to_db(power / frames.max(1) as f32) + self.offset_db);
                }
            }
        }
        let bytes = encode_png(&self.options.path, &pixels, (width, height))?;
        overtone_fs::write_atomic(&self.options.path, &bytes)?;
        Ok(())
    }
}

/// Renders a spectrogram PNG directly from decoded mono PCM in parallel across
/// CPU cores, computing one window-aligned FFT per output column.
///
/// On typical 3 to 8 minute tracks at `width = 3200`, the 8192-sample window
/// (~186 ms at 44.1 kHz) overlaps adjacent columns. On very long recordings
/// (such as multi-hour DJ mixes), columns step farther apart than one window,
/// so isolated sub-second transients between column centers can be skipped.
pub(crate) fn render_mono_spectrogram(
    mono: &[f32],
    sample_rate: u32,
    options: &SpectrogramOptions,
) -> Result<(), AudioError> {
    let width = options.width.max(1) as usize;
    let height = options.height.max(1) as usize;
    let n = fft_len(sample_rate);
    let bins = n / 2 + 1;
    let bin_hz = sample_rate as f32 / n as f32;
    let window = blackman_harris(n);
    let window_sum: f64 = window.iter().map(|&v| f64::from(v)).sum();
    let scale = (4.0 / (window_sum * window_sum)) as f32;
    let rows: Vec<(usize, usize, f32)> = build_rows(height, bins, bin_hz, options.log_frequency)
        .into_iter()
        .map(|(lo, hi, inv_len)| (lo, hi, inv_len * scale))
        .collect();
    let offset_db = level_offset_db(n);

    let mut planner = RealFftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(n);

    // Compute into a column-major buffer so every rayon worker writes
    // contiguous bytes per column without false sharing, then tile-transpose.
    let mut col_pixels = vec![0_u8; width * height];
    let total = mono.len();
    if total == 0 {
        let pixels = vec![0_u8; width * height];
        let bytes = encode_png(&options.path, &pixels, (width, height))?;
        overtone_fs::write_atomic(&options.path, &bytes)?;
        return Ok(());
    }

    if total <= n {
        let mut input = fft.make_input_vec();
        let mut output = fft.make_output_vec();
        let mut scratch = fft.make_scratch_vec();
        for (dst, (&sample, &w)) in input.iter_mut().zip(mono.iter().zip(&window)) {
            *dst = sample * w;
        }
        let _ = fft.process_with_scratch(&mut input, &mut output, &mut scratch);
        let mut single_col = vec![0_u8; height];
        fold_column(&output, &rows, offset_db, &mut single_col);
        for col in col_pixels.chunks_exact_mut(height) {
            col.copy_from_slice(&single_col);
        }
    } else {
        let max_start = total - n;
        let denom = (width - 1).max(1) as u64;
        col_pixels
            .par_chunks_exact_mut(height)
            .enumerate()
            .for_each_init(
                || {
                    (
                        fft.make_input_vec(),
                        fft.make_output_vec(),
                        fft.make_scratch_vec(),
                    )
                },
                |(input, output, scratch), (x, col)| {
                    let start = if width <= 1 {
                        0
                    } else {
                        ((x as u64 * max_start as u64) / denom) as usize
                    };
                    let slice = &mono[start..start + n];
                    for (dst, (&sample, &w)) in input.iter_mut().zip(slice.iter().zip(&window)) {
                        *dst = sample * w;
                    }
                    let _ = fft.process_with_scratch(input, output, scratch);
                    fold_column(output, &rows, offset_db, col);
                },
            );
    }

    let pixels = transpose_columns(&col_pixels, width, height);
    let bytes = encode_png(&options.path, &pixels, (width, height))?;
    overtone_fs::write_atomic(&options.path, &bytes)?;
    Ok(())
}

fn fold_column(
    output: &[realfft::num_complex::Complex<f32>],
    rows: &[(usize, usize, f32)],
    offset_db: f32,
    col: &mut [u8],
) {
    for (pixel, &(lo, hi, row_scale)) in col.iter_mut().zip(rows) {
        let mut sum = 0.0_f32;
        for c in &output[lo..hi] {
            sum += c.norm_sqr();
        }
        *pixel = level_index(to_db(sum * row_scale) + offset_db);
    }
}

/// Cache-blocked transpose from column-major `[width][height]` to row-major
/// `[height][width]`.
fn transpose_columns(col_pixels: &[u8], width: usize, height: usize) -> Vec<u8> {
    const TILE: usize = 32;
    let mut pixels = vec![0_u8; width * height];
    for row_base in (0..height).step_by(TILE) {
        let row_end = (row_base + TILE).min(height);
        for col_base in (0..width).step_by(TILE) {
            let col_end = (col_base + TILE).min(width);
            for x in col_base..col_end {
                let src_col = &col_pixels[x * height..];
                for y in row_base..row_end {
                    pixels[y * width + x] = src_col[y];
                }
            }
        }
    }
    pixels
}

fn level_index(db: f32) -> u8 {
    let t = (db - SPECTROGRAM_BOTTOM_DB) / (SPECTROGRAM_TOP_DB - SPECTROGRAM_BOTTOM_DB);
    (t.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn palette_bytes() -> Vec<u8> {
    (0..256).flat_map(|i| sox(f64::from(i) / 255.0)).collect()
}

fn encode_png(
    path: &Path,
    pixels: &[u8],
    (width, height): (usize, usize),
) -> Result<Vec<u8>, AudioError> {
    let image_error = |err: png::EncodingError| AudioError::Image {
        path: path.to_path_buf(),
        message: err.to_string(),
    };
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(
        &mut bytes,
        u32::try_from(width).unwrap_or(u32::MAX),
        u32::try_from(height).unwrap_or(u32::MAX),
    );
    encoder.set_color(png::ColorType::Indexed);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_palette(palette_bytes());
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(image_error)?;
    writer.write_image_data(pixels).map_err(image_error)?;
    writer.finish().map_err(image_error)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sox_palette_matches_spek_at_known_levels() {
        // Values from Spek's `sox()` at these levels: black, navy, purple,
        // crimson, orange, pale yellow, white.
        let expected = [
            (0.0, [0, 0, 0]),
            (0.1, [0, 0, 64]),
            (0.3, [110, 0, 128]),
            (0.5, [210, 0, 64]),
            (0.7, [254, 124, 0]),
            (0.85, [255, 243, 81]),
            (1.0, [255, 255, 255]),
        ];
        for (level, rgb) in expected {
            assert_eq!(sox(level), rgb, "level {level}");
        }
    }

    #[test]
    fn palette_has_256_entries_from_black_to_white() {
        let bytes = palette_bytes();
        assert_eq!(bytes.len(), 256 * 3);
        assert_eq!(bytes[..3], [0, 0, 0]);
        assert_eq!(bytes[255 * 3..], [255, 255, 255]);
    }

    #[test]
    fn level_index_spans_the_spek_range() {
        assert_eq!(level_index(0.0), 255);
        assert_eq!(level_index(-120.0), 0);
        assert_eq!(level_index(-60.0), 128);
        assert_eq!(level_index(10.0), 255);
        assert_eq!(level_index(-200.0), 0);
    }

    #[test]
    fn noise_calibration_matches_spek() {
        // 8192-point Blackman-Harris against Spek's 2048-point Hann: 7.3 dB
        // lower, plus 2.5 dB for Spek's averaging in dB; a 16384-point FFT
        // 4.3 dB plus 2.5 dB.
        assert!((level_offset_db(8192) + 9.79).abs() < 0.05);
        assert!((level_offset_db(16384) + 6.78).abs() < 0.05);
    }

    #[test]
    fn fast_parallel_renderer_matches_builder_on_a_steady_tone() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let sample_rate = 44_100_u32;
        let len = sample_rate as usize * 2;
        // Exact FFT bin frequency (bin 743 at N=8192) so the windowed
        // spectrum is phase-invariant across different column start offsets.
        let freq = 743.0_f32 * (sample_rate as f32 / 8192.0);
        let mono: Vec<f32> = (0..len)
            .map(|i| {
                (std::f64::consts::TAU * f64::from(freq) * i as f64 / f64::from(sample_rate)).sin()
                    as f32
                    * 0.5
            })
            .collect();

        for log in [false, true] {
            let fast_path = dir.path().join(format!("fast-{log}.png"));
            let ref_path = dir.path().join(format!("ref-{log}.png"));
            let fast_opts = SpectrogramOptions {
                path: fast_path.clone(),
                width: 64,
                height: 128,
                log_frequency: log,
            };
            render_mono_spectrogram(&mono, sample_rate, &fast_opts).expect("fast render");

            let mut welch = super::super::spectrum::Welch::new(sample_rate);
            let mut builder = SpectrogramBuilder::new(
                SpectrogramOptions {
                    path: ref_path.clone(),
                    width: 64,
                    height: 128,
                    log_frequency: log,
                },
                welch.bins(),
                welch.bin_hz(),
            );
            welch.push(&mono, &mut |power| builder.push(power));
            builder.finish().expect("builder render");

            let decode = |p: &Path| {
                let decoder = png::Decoder::new(std::io::BufReader::new(
                    std::fs::File::open(p).expect("open"),
                ));
                let mut reader = decoder.read_info().expect("info");
                let mut buf = vec![0_u8; reader.output_buffer_size().expect("size")];
                let info = reader.next_frame(&mut buf).expect("frame");
                (info.width, info.height, buf[..info.buffer_size()].to_vec())
            };
            let (fw, fh, fbuf) = decode(&fast_path);
            let (rw, rh, rbuf) = decode(&ref_path);
            assert_eq!((fw, fh), (64, 128));
            assert_eq!((fw, fh), (rw, rh));
            let (mut max_diff, mut at_idx, mut fa, mut rb) = (0_u8, 0_usize, 0_u8, 0_u8);
            for (idx, (&a, &b)) in fbuf.iter().zip(&rbuf).enumerate() {
                let d = a.abs_diff(b);
                if d > max_diff {
                    max_diff = d;
                    at_idx = idx;
                    fa = a;
                    rb = b;
                }
            }
            assert!(
                max_diff <= 1,
                "log={log}: max palette diff {max_diff} at (x={}, y={}) fast={fa} ref={rb}",
                at_idx % 64,
                at_idx / 64,
            );
        }
    }

    #[test]
    fn fast_parallel_renderer_handles_short_and_empty_audio() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        for (name, mono) in [("empty", vec![]), ("short", vec![0.25_f32; 512])] {
            let path = dir.path().join(format!("{name}.png"));
            let opts = SpectrogramOptions {
                path: path.clone(),
                width: 32,
                height: 32,
                log_frequency: false,
            };
            render_mono_spectrogram(&mono, 44_100, &opts).expect("render");
            assert!(path.exists());
        }
    }
}
