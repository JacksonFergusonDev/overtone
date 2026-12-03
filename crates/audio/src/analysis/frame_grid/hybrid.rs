//! The MPEG-1 Layer III encoder's analysis filterbank, written from ISO/IEC
//! 11172-3: a 32-band polyphase filterbank (Annex C.1.3) followed by an
//! 18-line MDCT per band over a 36-sample sine window (long blocks only)
//! and the alias-reduction butterflies (2.4.3.4.10.1, run in the encoder's
//! direction).
//!
//! Run on decoded MP3 audio at the original granule alignment, it gives back
//! the quantized spectrum: every line the encoder quantized to zero reads at
//! the 16-bit noise floor. At any other alignment those zeros fill in.

use std::f32::consts::PI;

use super::iso_window::SYNTHESIS_D;

/// Lines per granule.
pub(super) const GRANULE: usize = 576;
const BANDS: usize = 32;
const LINES: usize = 18;
/// Polyphase rows before the first full 512-sample window.
pub(super) const FIRST_ROW: usize = 15;

pub(super) struct Hybrid {
    /// Analysis window C[i] = D[i] / 32.
    window: [f32; 512],
    /// Matrixing folded onto 32 inputs: `matrix[k][j] = cos((2k+1) j pi / 64)`.
    matrix: Vec<f32>,
    mdct_window: [f32; 36],
    /// 18-point DCT-IV.
    dct4: Vec<f32>,
    cs: [f32; 8],
    ca: [f32; 8],
    /// RMS of a granule line for 16-bit rounding noise at the input.
    pub noise_rms: f32,
}

impl Hybrid {
    pub fn new() -> Self {
        let mut window = [0.0; 512];
        for (c, d) in window.iter_mut().zip(SYNTHESIS_D.iter()) {
            *c = d / 32.0;
        }
        let mut matrix = vec![0.0; BANDS * 32];
        for k in 0..BANDS {
            for j in 0..32 {
                matrix[k * 32 + j] = ((2 * k + 1) as f32 * j as f32 * PI / 64.0).cos();
            }
        }
        let mut mdct_window = [0.0; 36];
        for (i, w) in mdct_window.iter_mut().enumerate() {
            *w = (PI / 36.0 * (i as f32 + 0.5)).sin();
        }
        let mut dct4 = vec![0.0; LINES * LINES];
        for k in 0..LINES {
            for n in 0..LINES {
                dct4[k * LINES + n] =
                    (PI / LINES as f32 * (n as f32 + 0.5) * (k as f32 + 0.5)).cos();
            }
        }
        let mut cs = [0.0; 8];
        let mut ca = [0.0; 8];
        for (i, c) in [
            -0.6,
            -0.535,
            -0.33,
            -0.185,
            -0.095,
            -0.041,
            -0.0142,
            -0.0037_f32,
        ]
        .into_iter()
        .enumerate()
        {
            let norm = (1.0 + c * c).sqrt();
            cs[i] = 1.0 / norm;
            ca[i] = c / norm;
        }
        // White noise of variance s^2 leaves each band with variance s^2
        // times the energy of its impulse response, and the MDCT multiplies
        // that by sum(w^2 cos^2) = 9.
        let mut band_energy = 0.0_f64;
        for k in 0..BANDS {
            for (i, c) in window.iter().enumerate() {
                let m = ((2 * k + 1) as f64 * (i % 64) as f64 - 16.0 * (2 * k + 1) as f64)
                    * std::f64::consts::PI
                    / 64.0;
                band_energy += (f64::from(*c) * m.cos()).powi(2);
            }
        }
        band_energy /= BANDS as f64;
        let lsb_rms = (1.0 / 32_768.0) / 12.0_f64.sqrt();
        let noise_rms = (lsb_rms * (band_energy * 9.0).sqrt()) as f32;
        Self {
            window,
            matrix,
            mdct_window,
            dct4,
            cs,
            ca,
            noise_rms,
        }
    }

    /// Subband samples for `x`: row `r` holds the 32 band outputs once
    /// `x[32 r + 31]` has been read. Rows before [`FIRST_ROW`] (no full
    /// window yet) are left out, so `rows[0]` is row 15.
    pub fn polyphase(&self, x: &[f32], rows: &mut Vec<[f32; BANDS]>) {
        rows.clear();
        let mut y = [0.0_f32; 64];
        let mut folded = [0.0_f32; 32];
        let mut r = FIRST_ROW;
        while 32 * r + 31 < x.len() {
            let newest = 32 * r + 31;
            for (i, slot) in y.iter_mut().enumerate() {
                let mut sum = 0.0;
                for j in 0..8 {
                    let index = i + 64 * j;
                    sum += self.window[index] * x[newest - index];
                }
                *slot = sum;
            }
            // cos((2k+1)(i-16) pi/64) is even in (i-16) and changes sign
            // about 32, so the 64 inputs fold onto 32 (j = 32 has cos 0).
            folded.fill(0.0);
            for (i, &value) in y.iter().enumerate() {
                let j = i.abs_diff(16);
                if j < 32 {
                    folded[j] += value;
                } else if j > 32 {
                    folded[64 - j] -= value;
                }
            }
            let mut row = [0.0_f32; BANDS];
            for (k, out) in row.iter_mut().enumerate() {
                let coeffs = &self.matrix[k * 32..k * 32 + 32];
                *out = coeffs.iter().zip(&folded).map(|(a, b)| a * b).sum();
            }
            rows.push(row);
            r += 1;
        }
    }

    /// The 576 lines of the long-block granule whose 36-sample MDCT window
    /// starts at `rows[t0]`. Needs `rows[t0..t0 + 36]`. Only bands below
    /// `bands` are computed (plus one for the butterflies); the rest are 0.
    pub fn granule(
        &self,
        rows: &[[f32; BANDS]],
        t0: usize,
        bands: usize,
        out: &mut [f32; GRANULE],
    ) {
        let bands = (bands + 1).min(BANDS);
        let mut z = [0.0_f32; 36];
        let mut v = [0.0_f32; LINES];
        for sb in 0..bands {
            for (i, slot) in z.iter_mut().enumerate() {
                let mut sample = rows[t0 + i][sb];
                // The decoder negates odd samples of odd bands after its
                // IMDCT; the encoder does the same before its MDCT.
                if sb % 2 == 1 && i % 2 == 1 {
                    sample = -sample;
                }
                *slot = sample * self.mdct_window[i];
            }
            // MDCT of (a, b, c, d) = DCT-IV of (-c_r - d, a - b_r).
            for n in 0..9 {
                v[n] = -z[26 - n] - z[27 + n];
                v[9 + n] = z[n] - z[17 - n];
            }
            let lines = &mut out[sb * LINES..(sb + 1) * LINES];
            for (k, line) in lines.iter_mut().enumerate() {
                let basis = &self.dct4[k * LINES..(k + 1) * LINES];
                *line = basis.iter().zip(&v).map(|(a, b)| a * b).sum();
            }
        }
        out[bands * LINES..].fill(0.0);
        for sb in 1..bands {
            for i in 0..8 {
                let lower = out[LINES * sb - 1 - i];
                let upper = out[LINES * sb + i];
                out[LINES * sb - 1 - i] = lower * self.cs[i] + upper * self.ca[i];
                out[LINES * sb + i] = upper * self.cs[i] - lower * self.ca[i];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The folded MDCT matches the textbook definition.
    #[test]
    fn granule_matches_direct_mdct() {
        let hybrid = Hybrid::new();
        let rows: Vec<[f32; BANDS]> = (0..36)
            .map(|t| {
                let mut row = [0.0; BANDS];
                for (sb, v) in row.iter_mut().enumerate() {
                    *v = ((t * 7 + sb * 13) % 17) as f32 / 17.0 - 0.5;
                }
                row
            })
            .collect();
        let mut out = [0.0; GRANULE];
        hybrid.granule(&rows, 0, BANDS, &mut out);
        // Undo the butterflies to compare raw MDCT lines.
        for sb in 1..BANDS {
            for i in 0..8 {
                let lower = out[LINES * sb - 1 - i];
                let upper = out[LINES * sb + i];
                out[LINES * sb - 1 - i] = lower * hybrid.cs[i] - upper * hybrid.ca[i];
                out[LINES * sb + i] = upper * hybrid.cs[i] + lower * hybrid.ca[i];
            }
        }
        for sb in [0, 1, 7, 31] {
            for k in 0..LINES {
                let direct: f32 = (0..36)
                    .map(|i| {
                        let mut s = rows[i][sb];
                        if sb % 2 == 1 && i % 2 == 1 {
                            s = -s;
                        }
                        s * hybrid.mdct_window[i]
                            * (PI / 72.0 * (2 * i + 1 + 18) as f32 * (2 * k + 1) as f32).cos()
                    })
                    .sum();
                let got = out[sb * LINES + k];
                assert!(
                    (got - direct).abs() < 1e-4,
                    "sb {sb} k {k}: {got} vs {direct}"
                );
            }
        }
    }

    /// The folded matrixing matches the standard's 32 x 64 matrix.
    #[test]
    fn polyphase_matches_standard_matrixing() {
        let hybrid = Hybrid::new();
        let x: Vec<f32> = (0..600)
            .map(|i| ((i * 31 % 101) as f32 / 101.0) - 0.5)
            .collect();
        let mut rows = Vec::new();
        hybrid.polyphase(&x, &mut rows);
        let newest = 32 * FIRST_ROW + 31;
        for k in [0, 5, 31] {
            let direct: f32 = (0..64)
                .map(|i| {
                    let y: f32 = (0..8)
                        .map(|j| hybrid.window[i + 64 * j] * x[newest - i - 64 * j])
                        .sum();
                    y * ((2 * k + 1) as f32 * (i as f32 - 16.0) * PI / 64.0).cos()
                })
                .sum();
            assert!((rows[0][k] - direct).abs() < 1e-4, "band {k}");
        }
    }
}
