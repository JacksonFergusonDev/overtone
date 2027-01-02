//! Shazam's audio fingerprint: the loudest spectrogram peaks in four
//! frequency bands.
//!
//! Ported from SongRec (<https://github.com/marin-m/SongRec>, GPL-3.0 or
//! later): `src/fingerprinting/algorithm.rs` and `signature_format.rs`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use realfft::RealFftPlanner;
use realfft::num_complex::Complex32;

use crate::CLIP_RATE;

const WINDOW: usize = 2048;
const HOP: usize = 128;
const BINS: usize = WINDOW / 2 + 1;
/// Spectra kept to compare a possible peak with its neighbors in time.
const HISTORY: usize = 256;
/// How many spectra back peaks are looked for.
const PEAK_DELAY: usize = 46;
/// Where a band starts, in Hz, and the end of the last one.
const BAND_EDGES: [u16; 5] = [250, 520, 1450, 3500, 5501];
const HEADER_BYTES: usize = 48;

type Spectrum = [f32; BINS];

struct Peak {
    pass: u32,
    magnitude: u16,
    /// The FFT bin times 64, interpolated between bins.
    bin: u16,
}

/// The last [`HISTORY`] spectra.
struct History {
    spectra: Vec<Spectrum>,
    next: usize,
}

impl History {
    fn new() -> Self {
        Self {
            spectra: vec![[0.0; BINS]; HISTORY],
            next: 0,
        }
    }

    fn push(&mut self, spectrum: &Spectrum) {
        self.spectra[self.next] = *spectrum;
        self.next = (self.next + 1) % HISTORY;
    }

    /// The spectrum `back` pushes ago; 1 is the latest.
    fn back(&self, back: usize) -> &Spectrum {
        &self.spectra[(self.next + HISTORY - back) % HISTORY]
    }

    fn back_mut(&mut self, back: usize) -> &mut Spectrum {
        &mut self.spectra[(self.next + HISTORY - back) % HISTORY]
    }
}

/// The fingerprint of mono audio at [`CLIP_RATE`], as the data URI the
/// service takes. `None` when the audio has no peaks.
pub fn signature_uri(samples: &[i16]) -> Option<String> {
    let bands = find_peaks(samples);
    if bands.iter().all(Vec::is_empty) {
        return None;
    }
    let binary = encode(&bands, u32::try_from(samples.len()).ok()?);
    Some(format!(
        "data:audio/vnd.shazam.sig;base64,{}",
        STANDARD.encode(binary)
    ))
}

fn find_peaks(samples: &[i16]) -> [Vec<Peak>; 4] {
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(WINDOW);
    let mut scratch = fft.make_scratch_vec();
    let mut output = fft.make_output_vec();
    // A Hann window without its zeros at both ends.
    let window: Vec<f32> = (1..=WINDOW)
        .map(|i| {
            let phase = std::f32::consts::TAU * i as f32 / (WINDOW + 1) as f32;
            0.5 * (1.0 - phase.cos())
        })
        .collect();

    let mut recent = [0i16; WINDOW];
    let mut raw = History::new();
    let mut spread = History::new();
    let mut bands: [Vec<Peak>; 4] = Default::default();

    for (index, hop) in samples.as_chunks::<HOP>().0.iter().enumerate() {
        recent.copy_within(HOP.., 0);
        recent[WINDOW - HOP..].copy_from_slice(hop);
        let mut input: Vec<f32> = recent
            .iter()
            .zip(&window)
            .map(|(&sample, weight)| f32::from(sample) * weight)
            .collect();
        fft.process_with_scratch(&mut input, &mut output, &mut scratch)
            .expect("the buffers come from the plan");
        let spectrum = power(&output);
        raw.push(&spectrum);
        spread_peaks(&mut spread, spectrum);
        let passes = index + 1;
        if passes >= PEAK_DELAY {
            let pass = u32::try_from(passes - PEAK_DELAY).unwrap_or(u32::MAX);
            collect_peaks(&raw, &spread, pass, &mut bands);
        }
    }
    bands
}

fn power(bins: &[Complex32]) -> Spectrum {
    std::array::from_fn(|i| (bins[i].norm_sqr() / (1u32 << 17) as f32).max(1e-10))
}

/// Adds `spectrum` with each bin raised to the loudest of the two above it,
/// and raises some earlier spectra to match.
fn spread_peaks(spread: &mut History, mut spectrum: Spectrum) {
    for i in 0..BINS - 2 {
        spectrum[i] = spectrum[i].max(spectrum[i + 1]).max(spectrum[i + 2]);
    }
    spread.push(&spectrum);
    for back in [1, 3, 6] {
        for (earlier, latest) in spread.back_mut(back + 1).iter_mut().zip(&spectrum) {
            *earlier = earlier.max(*latest);
        }
    }
}

fn collect_peaks(raw: &History, spread: &History, pass: u32, bands: &mut [Vec<Peak>; 4]) {
    const NEIGHBOR_BINS: [isize; 8] = [-10, -7, -4, -3, 1, 2, 5, 8];
    // 53 and 45 back, then every seventh around both.
    const NEIGHBOR_PASSES: [usize; 14] = [53, 45, 91, 84, 77, 70, 63, 56, 42, 35, 28, 21, 14, 7];

    let spectrum = raw.back(PEAK_DELAY);
    let near = spread.back(PEAK_DELAY + 3);
    for bin in 10..=1014usize {
        let power = spectrum[bin];
        if power < 1.0 / 64.0 || power < near[bin - 1] {
            continue;
        }
        let louder_bin = NEIGHBOR_BINS
            .iter()
            .any(|&offset| near[bin.saturating_add_signed(offset)] >= power);
        let louder_pass = || {
            NEIGHBOR_PASSES
                .iter()
                .any(|&back| spread.back(back)[bin - 1] >= power)
        };
        if louder_bin || louder_pass() {
            continue;
        }

        let magnitude = |bin: usize| spectrum[bin].ln().max(1.0 / 64.0) * 1477.3 + 6144.0;
        let (before, at, after) = (magnitude(bin - 1), magnitude(bin), magnitude(bin + 1));
        let curve = at * 2.0 - before - after;
        // The quietest peaks are as flat as their neighbors.
        let lean = if curve > 0.0 {
            (after - before) * 32.0 / curve
        } else {
            0.0
        };
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_possible_wrap,
            clippy::cast_sign_loss,
            reason = "bins stay below 1024 * 64 and magnitudes below 65,536"
        )]
        let (bin, magnitude) = ((bin as i32 * 64 + lean as i32) as u16, at as u16);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let hz = (f32::from(bin) * (CLIP_RATE as f32 / 2.0 / 1024.0 / 64.0)) as u16;
        let band = BAND_EDGES
            .windows(2)
            .position(|e| (e[0]..e[1]).contains(&hz));
        if let Some(band) = band {
            bands[band].push(Peak {
                pass,
                magnitude,
                bin,
            });
        }
    }
}

fn encode(bands: &[Vec<Peak>; 4], samples: u32) -> Vec<u8> {
    let mut body = Vec::new();
    for (id, peaks) in (0x6003_0040u32..).zip(bands) {
        if peaks.is_empty() {
            continue;
        }
        let mut data = Vec::new();
        let mut last = 0;
        for peak in peaks {
            if peak.pass - last >= 255 {
                data.push(0xff);
                data.extend(peak.pass.to_le_bytes());
                last = peak.pass;
            }
            data.push(u8::try_from(peak.pass - last).expect("below 255"));
            data.extend(peak.magnitude.to_le_bytes());
            data.extend(peak.bin.to_le_bytes());
            last = peak.pass;
        }
        body.extend(id.to_le_bytes());
        body.extend(u32::try_from(data.len()).expect("short clip").to_le_bytes());
        body.extend(&data);
        body.resize(body.len().next_multiple_of(4), 0);
    }

    // The size of everything after the header, which the body repeats.
    let size = u32::try_from(body.len() + 8).expect("short clip");
    let mut out = Vec::with_capacity(HEADER_BYTES + 8 + body.len());
    for word in [
        0xcafe_2580,
        0, // The checksum, filled in below.
        size,
        0x9411_9c00,
        0,
        0,
        0,
        3 << 27, // 16 kHz.
        0,
        0,
        samples + CLIP_RATE * 24 / 100,
        (15 << 19) + 0x40000,
        0x4000_0000,
        size,
    ] {
        out.extend(u32::to_le_bytes(word));
    }
    out.extend(body);
    let checksum = crc32fast::hash(&out[8..]);
    out[4..8].copy_from_slice(&checksum.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Twelve seconds of short notes over a steady tone.
    fn melody() -> Vec<i16> {
        let mut phase = 0.0f64;
        (0..12 * CLIP_RATE)
            .map(|i| {
                let t = f64::from(i) / f64::from(CLIP_RATE);
                let note = f64::from(i / 3200 * 7 % 24);
                phase += std::f64::consts::TAU * 330.0 * (note / 12.0).exp2() / 16_000.0;
                let fade = (-8.0 * (t * 5.0).fract()).exp();
                let tone = (std::f64::consts::TAU * 2_000.0 * t).sin();
                #[allow(clippy::cast_possible_truncation)]
                let sample = (9_000.0 * fade * phase.sin() + 900.0 * tone) as i16;
                sample
            })
            .collect()
    }

    #[test]
    fn lays_out_the_header_and_checksum() {
        let samples = melody();
        let uri = signature_uri(&samples).expect("peaks");
        let data = uri
            .strip_prefix("data:audio/vnd.shazam.sig;base64,")
            .expect("prefix");
        let bytes = STANDARD.decode(data).expect("base64");
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("word"));
        assert_eq!(word(0), 0xcafe_2580);
        assert_eq!(word(4), crc32fast::hash(&bytes[8..]));
        assert_eq!(word(8) as usize, bytes.len() - HEADER_BYTES);
        assert_eq!(word(52), word(8));
        assert_eq!(word(40), 12 * CLIP_RATE + 3_840);
        assert_eq!(bytes.len() % 4, 0);
    }

    #[test]
    fn finds_peaks_in_every_band_in_time_order() {
        let bands = find_peaks(&melody());
        assert!(bands[..3].iter().all(|peaks| peaks.len() > 10));
        for peaks in &bands {
            assert!(peaks.is_sorted_by_key(|peak| peak.pass));
        }
    }

    #[test]
    fn silence_has_no_signature() {
        assert_eq!(signature_uri(&vec![0; 12 * 16_000]), None);
        assert_eq!(signature_uri(&[]), None);
    }
}
