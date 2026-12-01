//! A windowed MDCT of the AAC long-block size (2048 samples in, 1024 lines
//! out), with the two long windows AAC-LC can signal (ISO/IEC 14496-3,
//! 4.6.11.3.2): sine, used by Apple's encoder, and Kaiser-Bessel-derived
//! with alpha 4, used by ffmpeg's.
//!
//! The MDCT is folded onto a DCT-IV, which runs as a complex FFT of a
//! quarter of the window length.

use std::f64::consts::PI;
use std::sync::Arc;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

/// Input length of a long block.
pub(super) const WINDOW: usize = 2048;
/// Lines out, and the hop between frames.
pub(super) const HOP: usize = WINDOW / 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WindowShape {
    Sine,
    Kbd,
}

pub(super) struct Mdct {
    window: Vec<f32>,
    pre: Vec<Complex<f32>>,
    post: Vec<Complex<f32>>,
    fft: Arc<dyn Fft<f32>>,
    folded: Vec<f32>,
    buffer: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    /// RMS of a line for 16-bit rounding noise at the input.
    pub noise_rms: f32,
}

impl Mdct {
    pub fn new(shape: WindowShape) -> Self {
        let window: Vec<f32> = match shape {
            WindowShape::Sine => (0..WINDOW)
                .map(|n| (PI * (n as f64 + 0.5) / WINDOW as f64).sin() as f32)
                .collect(),
            WindowShape::Kbd => kbd(WINDOW, 4.0),
        };
        let quarter = HOP / 2;
        // exp(-i pi/M (2n + 1/2)(2k + 1/2)) = FFT kernel * pre(n) * post(k).
        let twiddle = |phase: f64| {
            let angle = -PI * phase / HOP as f64;
            Complex::new(angle.cos() as f32, angle.sin() as f32)
        };
        let pre = (0..quarter).map(|n| twiddle(n as f64 + 0.25)).collect();
        let post = (0..quarter).map(|k| twiddle(k as f64)).collect();
        let fft = FftPlanner::new().plan_fft_forward(quarter);
        let scratch = vec![Complex::default(); fft.get_inplace_scratch_len()];
        // Power-complementary windows have sum(w^2) = HOP, and the cosine
        // contributes a factor 1/2.
        let lsb_rms = (1.0 / 32_768.0) / 12.0_f64.sqrt();
        let noise_rms = (lsb_rms * (HOP as f64 / 2.0).sqrt()) as f32;
        Self {
            window,
            pre,
            post,
            fft,
            folded: vec![0.0; HOP],
            buffer: vec![Complex::default(); quarter],
            scratch,
            noise_rms,
        }
    }

    /// `out[k] = sum_n x[n] w[n] cos(pi / HOP (n + 1/2 + HOP/2)(k + 1/2))`.
    pub fn run(&mut self, x: &[f32], out: &mut [f32]) {
        debug_assert!(x.len() >= WINDOW && out.len() >= HOP);
        let half = HOP / 2;
        let w = &self.window;
        // MDCT of (a, b, c, d) = DCT-IV of (-c_r - d, a - b_r), quarters of
        // HOP / 2 samples.
        for n in 0..half {
            let c_r = HOP + half - 1 - n;
            let d = HOP + half + n;
            self.folded[n] = -x[c_r] * w[c_r] - x[d] * w[d];
            let b_r = HOP - 1 - n;
            self.folded[half + n] = x[n] * w[n] - x[b_r] * w[b_r];
        }
        // DCT-IV of length HOP through a complex FFT of length HOP / 2.
        let v = &self.folded;
        for (n, slot) in self.buffer.iter_mut().enumerate() {
            *slot = Complex::new(v[2 * n], v[HOP - 1 - 2 * n]) * self.pre[n];
        }
        self.fft
            .process_with_scratch(&mut self.buffer, &mut self.scratch);
        for (k, value) in self.buffer.iter().enumerate() {
            let u = value * self.post[k];
            out[2 * k] = u.re;
            out[HOP - 1 - 2 * k] = -u.im;
        }
    }
}

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let mut k = 1.0;
    loop {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        if term < 1e-12 * sum {
            return sum;
        }
        k += 1.0;
    }
}

/// Kaiser-Bessel-derived window of length `n`.
fn kbd(n: usize, alpha: f64) -> Vec<f32> {
    let half = n / 2;
    let kaiser: Vec<f64> = (0..=half)
        .map(|i| {
            let r = 2.0 * i as f64 / half as f64 - 1.0;
            bessel_i0(PI * alpha * (1.0 - r * r).max(0.0).sqrt())
        })
        .collect();
    let total: f64 = kaiser.iter().sum();
    let mut out = vec![0.0; n];
    let mut acc = 0.0;
    for i in 0..half {
        acc += kaiser[i];
        let value = (acc / total).sqrt() as f32;
        out[i] = value;
        out[n - 1 - i] = value;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct(x: &[f32], w: &[f32], k: usize) -> f64 {
        (0..WINDOW)
            .map(|n| {
                f64::from(x[n] * w[n])
                    * (PI / HOP as f64 * (n as f64 + 0.5 + HOP as f64 / 2.0) * (k as f64 + 0.5))
                        .cos()
            })
            .sum()
    }

    #[test]
    fn fast_mdct_matches_definition() {
        let x: Vec<f32> = (0..WINDOW)
            .map(|i| ((i * 7919 % 1009) as f32 / 1009.0) - 0.5)
            .collect();
        for shape in [WindowShape::Sine, WindowShape::Kbd] {
            let mut mdct = Mdct::new(shape);
            let mut out = vec![0.0; HOP];
            mdct.run(&x, &mut out);
            for k in [0, 1, 2, 100, 511, 512, 1000, HOP - 1] {
                let want = direct(&x, &mdct.window, k);
                assert!(
                    (f64::from(out[k]) - want).abs() < 1e-3,
                    "{shape:?} k {k}: {} vs {want}",
                    out[k]
                );
            }
        }
    }

    #[test]
    fn windows_are_power_complementary() {
        for shape in [WindowShape::Sine, WindowShape::Kbd] {
            let w = Mdct::new(shape).window;
            for n in 0..HOP {
                let sum = w[n] * w[n] + w[n + HOP] * w[n + HOP];
                assert!((sum - 1.0).abs() < 1e-4, "{shape:?} n {n}: {sum}");
            }
        }
    }
}
