//! Finds the frame grid a lossy encoder leaves in decoded audio: a second
//! signal beside the spectrum, for files whose spectrum looks full-band
//! (LAME V0, 256 kbps AAC) or whose cutoff could be the master's own.
//!
//! A lossy encoder splits audio into frames on a fixed grid (576 samples per
//! MP3 granule, 1024 per AAC frame), transforms each frame, and quantizes
//! the coefficients, many of them to exactly zero. Decoding inverts the
//! transform, so running the encoder's own transform on the decoded audio
//! at the original alignment gives the quantized coefficients back: every
//! zero reads at the 16-bit rounding floor. One sample off, the zeros fill
//! in with leakage from their neighbours. So a decoded lossy file has one
//! phase (sample offset modulo the frame length) at which an unusual share
//! of coefficients vanish, the same phase all through the track. Genuine
//! audio has no such phase. This is the "inverse decoder" idea (Moehrs,
//! Herre and Geiger, AES 2002) as used for MP3 double-compression forensics
//! (Yang, Shi and Huang, 2009).
//!
//! The search runs on short segments captured while the analysis streams
//! (up to [`MAX_SEGMENTS`] of [`SEGMENT_LEN`] samples spread over the
//! track). Two segments are scanned at every phase for each codec; the
//! strongest phase becomes a candidate, which every segment then confirms
//! or not against control phases. A grid counts only when at least
//! [`MIN_HITS`] segments, and a third of all checked segments, confirm it.
//!
//! What it can't see: lossy audio that was resampled, time-stretched, mixed,
//! or otherwise processed after decoding (the grid is gone); codecs other
//! than MP3 and AAC-LC long blocks (Opus, Vorbis); and MP3 or AAC files
//! themselves, where the grid is expected, so it only runs on lossless
//! containers at 48 kHz or below.
//!
//! The method and calibration are in
//! `engineering/decisions/audio-quality-analysis.md`.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "sample offsets and counts are small and non-negative"
)]

mod hybrid;
mod iso_window;
mod mdct;
mod resample;

use hybrid::{FIRST_ROW, GRANULE, Hybrid};
use mdct::{Mdct, WindowShape};

/// Samples per captured segment (0.19 s at 44.1 kHz): room for a scan at
/// every phase plus the verification frames.
pub const SEGMENT_LEN: usize = 8192;
/// Samples kept per segment, so that [`SEGMENT_LEN`] remain after converting
/// between 44.1 and 48 kHz (which needs up to 160/147 as many, an aligned
/// start, and the resampling filter's edges).
const CAPTURE_LEN: usize = 9_600;
/// Most segments kept. When more arrive, every other one is dropped and the
/// spacing doubles, so they stay spread over the whole track.
pub const MAX_SEGMENTS: usize = 16;
/// Spacing of the first segments, in samples (1.5 s at 44.1 kHz).
const FIRST_INTERVAL: u64 = 1 << 16;
/// Segments quieter than this mean square (-50 dBFS) are skipped.
const SEGMENT_MIN_POWER: f64 = 1.0e-5;
/// Lossy codecs at higher rates are rare, and a hi-res file made from a
/// lossy one was resampled, which erases the grid.
pub const MAX_SAMPLE_RATE_HZ: u32 = 48_000;
/// Fewer usable segments than this and the search doesn't run.
pub const MIN_SEGMENTS: u32 = 4;
/// Segments scanned at every phase to find a candidate.
const SCAN_SEGMENTS: usize = 2;
/// A coefficient counts as zero below this many times the RMS that 16-bit
/// rounding noise alone produces.
const ZERO_NOISE_MULTIPLE: f32 = 4.0;
/// Coefficients from here up to [`BAND_HI_HZ`] are counted.
const BAND_LO_HZ: f32 = 500.0;
const BAND_HI_HZ: f32 = 16_000.0;
/// A scanned phase must stand this many robust standard deviations above
/// the segment's other phases to become a candidate.
pub const SCAN_MIN_Z: f32 = 8.0;
/// A segment confirms the candidate when its zero share stands this many
/// standard deviations above the control phases...
pub const HIT_MIN_Z: f32 = 4.0;
/// ...and is at least this many times their mean.
pub const HIT_MIN_RATIO: f32 = 1.5;
/// Fewest confirming segments for a grid...
pub const MIN_HITS: u32 = 3;
/// ...and at least one in this many of the segments checked. On `local/`
/// a chance candidate never confirmed in more than 2 segments, while
/// decoded files confirmed in 5 to 16.
pub const MAX_SEGMENTS_PER_HIT: u32 = 3;

/// The lossy codec whose frame grid was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LossyCodec {
    Mp3,
    Aac,
}

impl LossyCodec {
    pub fn name(self) -> &'static str {
        match self {
            Self::Mp3 => "MP3",
            Self::Aac => "AAC",
        }
    }
}

/// The strongest frame-grid candidate in a track.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameGrid {
    pub codec: LossyCodec,
    /// Offset of the grid in samples, modulo the frame length.
    pub phase: u32,
    /// Segments in which the candidate phase stood out from the controls.
    pub hits: u32,
    /// Center timestamps of confirming segments, in seconds.
    pub hit_times_sec: Vec<f32>,
    /// Mean share of zero coefficients at the candidate phase, over the
    /// confirming segments.
    pub zero_share: f32,
    /// Mean share at the control phases in those segments.
    pub control_share: f32,
    /// The rate the audio was converted to before the grid showed, when it
    /// didn't at the file's own rate.
    pub resampled_to_hz: Option<u32>,
}

/// Result of the frame-grid search.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum FrameGridCheck {
    /// Not searched: a lossy or hi-res container, or too few audible
    /// segments.
    #[default]
    NotRun,
    /// Searched over `segments` audible segments. `strongest` is the best
    /// candidate found, if any, whether or not it counts as a grid.
    Searched {
        segments: u32,
        strongest: Option<FrameGrid>,
    },
}

impl FrameGridCheck {
    /// The grid, when the evidence is strong enough to count.
    pub fn found(&self) -> Option<&FrameGrid> {
        match self {
            Self::Searched {
                segments,
                strongest: Some(grid),
            } if grid.hits >= MIN_HITS && grid.hits * MAX_SEGMENTS_PER_HIT >= *segments => {
                Some(grid)
            }
            _ => None,
        }
    }

    /// Searched and found nothing.
    pub fn clean(&self) -> bool {
        matches!(self, Self::Searched { .. }) && self.found().is_none()
    }
}

struct Segment {
    /// Index of the first sample in the track.
    start: u64,
    samples: Vec<f32>,
}

/// Collects segments of the mono mix while the analysis streams.
pub(crate) struct GridCapture {
    interval: u64,
    next_start: u64,
    position: u64,
    filling: Option<Segment>,
    done: Vec<Segment>,
}

impl GridCapture {
    pub fn new() -> Self {
        Self {
            interval: FIRST_INTERVAL,
            next_start: FIRST_INTERVAL / 2,
            position: 0,
            filling: None,
            done: Vec::new(),
        }
    }

    pub fn push(&mut self, mono: &[f32]) {
        let mut offset = 0;
        while offset < mono.len() {
            let at = self.position + offset as u64;
            if let Some(segment) = self.filling.as_mut() {
                let take = (CAPTURE_LEN - segment.samples.len()).min(mono.len() - offset);
                segment
                    .samples
                    .extend_from_slice(&mono[offset..offset + take]);
                offset += take;
                if segment.samples.len() == CAPTURE_LEN {
                    let full = self.filling.take().expect("checked above");
                    self.done.push(full);
                    if self.done.len() > MAX_SEGMENTS {
                        self.thin();
                    }
                }
            } else if at < self.next_start {
                offset += ((self.next_start - at) as usize).min(mono.len() - offset);
            } else {
                self.filling = Some(Segment {
                    start: at,
                    samples: Vec::with_capacity(CAPTURE_LEN),
                });
                self.next_start = at + self.interval;
            }
        }
        self.position += mono.len() as u64;
    }

    fn thin(&mut self) {
        let mut index = 0;
        self.done.retain(|_| {
            index += 1;
            index % 2 == 1
        });
        self.interval *= 2;
        if let Some(last) = self.done.last() {
            self.next_start = last.start + self.interval;
        }
    }

    /// Searches the captured segments. `sample_rate` sets the band counted.
    pub fn finish(mut self, sample_rate: u32) -> FrameGridCheck {
        // A last segment cut short by the end of the track still counts when
        // it holds enough to search.
        if let Some(last) = self.filling.take()
            && last.samples.len() >= SEGMENT_LEN
        {
            self.done.push(last);
            if self.done.len() > MAX_SEGMENTS {
                self.thin();
            }
        }
        let segments: Vec<Segment> = self
            .done
            .into_iter()
            .filter(|s| {
                let head = &s.samples[..SEGMENT_LEN];
                let power = head
                    .iter()
                    .map(|&v| f64::from(v) * f64::from(v))
                    .sum::<f64>()
                    / head.len() as f64;
                power >= SEGMENT_MIN_POWER
            })
            .collect();
        if segments.len() < MIN_SEGMENTS as usize || sample_rate == 0 {
            return FrameGridCheck::NotRun;
        }
        let count = segments.len() as u32;
        let mut check = FrameGridCheck::Searched {
            segments: count,
            strongest: strongest(&segments, sample_rate),
        };
        // A decode that was then converted between 44.1 and 48 kHz has its
        // grid at the rate it was encoded at.
        if check.found().is_none()
            && let Some(other) = resample::other_rate(sample_rate)
        {
            let converted = resample::convert(&segments, sample_rate, other);
            if converted.len() >= MIN_SEGMENTS as usize {
                let count = converted.len() as u32;
                let mut grid = strongest(&converted, other);
                if let Some(grid) = grid.as_mut() {
                    grid.resampled_to_hz = Some(other);
                }
                let resampled = FrameGridCheck::Searched {
                    segments: count,
                    strongest: grid,
                };
                if resampled.found().is_some() {
                    check = resampled;
                }
            }
        }
        check
    }
}

/// The best candidate of every codec's search over `segments`.
fn strongest(segments: &[Segment], sample_rate: u32) -> Option<FrameGrid> {
    let mut searches: [Box<dyn Lattice>; 3] = [
        Box::new(Mp3Lattice::new(sample_rate)),
        Box::new(AacLattice::new(sample_rate, WindowShape::Sine)),
        Box::new(AacLattice::new(sample_rate, WindowShape::Kbd)),
    ];
    searches
        .iter_mut()
        .filter_map(|lattice| search(lattice.as_mut(), segments, sample_rate))
        .max_by(|a, b| {
            a.hits
                .cmp(&b.hits)
                .then(a.zero_share.total_cmp(&b.zero_share))
        })
}

/// One codec's transform, scored by its share of zero coefficients.
trait Lattice {
    fn codec(&self) -> LossyCodec;
    /// Zero share at every phase (indexed by absolute phase).
    fn scan(&mut self, segment: &Segment, shares: &mut Vec<f32>, lines: &mut usize);
    /// Zero share at `phase` and at control phases, with the line count
    /// behind each share.
    fn verify(&mut self, segment: &Segment, phase: usize) -> (f32, Vec<f32>, usize);
}

fn search(lattice: &mut dyn Lattice, segments: &[Segment], sample_rate: u32) -> Option<FrameGrid> {
    let n = segments.len();
    let mut candidate: Option<(usize, f32)> = None;
    let mut shares = Vec::new();
    for pick in 1..=SCAN_SEGMENTS {
        let segment = &segments[pick * n / (SCAN_SEGMENTS + 1)];
        let mut lines = 0;
        lattice.scan(segment, &mut shares, &mut lines);
        let mut sorted = shares.clone();
        sorted.sort_by(f32::total_cmp);
        let median = sorted[sorted.len() / 2];
        let mut deviations: Vec<f32> = sorted.iter().map(|v| (v - median).abs()).collect();
        deviations.sort_by(f32::total_cmp);
        let spread = (1.4826 * deviations[deviations.len() / 2]).max(binomial_sd(median, lines));
        let (phase, best) = shares
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        let z = (best - median) / spread;
        if z >= SCAN_MIN_Z && candidate.is_none_or(|(_, top)| z > top) {
            candidate = Some((phase, z));
        }
    }
    let (phase, _) = candidate?;
    let mut hits = 0;
    let mut hit_times_sec = Vec::new();
    let mut zero_sum = 0.0;
    let mut control_sum = 0.0;
    let sr = sample_rate as f32;
    for segment in segments {
        let (share, controls, lines) = lattice.verify(segment, phase);
        let mean = controls.iter().sum::<f32>() / controls.len() as f32;
        let sd = (controls.iter().map(|c| (c - mean).powi(2)).sum::<f32>() / controls.len() as f32)
            .sqrt()
            .max(binomial_sd(mean, lines));
        if (share - mean) / sd >= HIT_MIN_Z && share >= HIT_MIN_RATIO * mean {
            hits += 1;
            hit_times_sec.push((segment.start as f32 + SEGMENT_LEN as f32 * 0.5) / sr);
            zero_sum += share;
            control_sum += mean;
        }
    }
    (hits > 0).then(|| FrameGrid {
        codec: lattice.codec(),
        phase: phase as u32,
        hits,
        hit_times_sec,
        zero_share: zero_sum / hits as f32,
        control_share: control_sum / hits as f32,
        resampled_to_hz: None,
    })
}

/// Standard deviation of a share `p` measured over `n` coefficients, with
/// `p` floored at one coefficient.
fn binomial_sd(p: f32, n: usize) -> f32 {
    let n = n.max(1) as f32;
    let p = p.max(1.0 / n);
    (p * (1.0 - p) / n).sqrt()
}

fn count_zeros(lines: &[f32], threshold: f32) -> usize {
    lines.iter().filter(|v| v.abs() < threshold).count()
}

/// The `[lo, hi)` range of lines counted, for `lines` lines spanning 0 Hz
/// to Nyquist.
fn band(sample_rate: u32, lines: usize) -> (usize, usize) {
    let line_hz = sample_rate as f32 / 2.0 / lines as f32;
    let lo = (BAND_LO_HZ / line_hz).ceil() as usize;
    let hi = ((BAND_HI_HZ / line_hz) as usize).min(lines);
    (lo.min(hi), hi)
}

// --- MP3 --------------------------------------------------------------------

/// Granules per phase in a scan, and per verification.
const MP3_SCAN_GRANULES: usize = 4;
const MP3_VERIFY_GRANULES: usize = 8;
/// Granule starts per 576 samples (one per 32-sample polyphase row).
const MP3_ROW_PHASES: usize = GRANULE / 32;

struct Mp3Lattice {
    hybrid: Hybrid,
    lo: usize,
    hi: usize,
    threshold: f32,
    rows: Vec<[f32; 32]>,
    granule: Box<[f32; GRANULE]>,
}

impl Mp3Lattice {
    fn new(sample_rate: u32) -> Self {
        let hybrid = Hybrid::new();
        let (lo, hi) = band(sample_rate, GRANULE);
        let threshold = ZERO_NOISE_MULTIPLE * hybrid.noise_rms;
        Self {
            hybrid,
            lo,
            hi,
            threshold,
            rows: Vec::new(),
            granule: Box::new([0.0; GRANULE]),
        }
    }

    /// Absolute phase of the granule starting at `rows[t]` for a polyphase
    /// run starting `p` samples into `segment`.
    fn phase(segment: &Segment, p: usize, t: usize) -> usize {
        ((segment.start + (p + 32 * (FIRST_ROW + t) + 31) as u64) % GRANULE as u64) as usize
    }

    /// Zeros over `granules` granules starting at `rows[t]`.
    fn zeros(&mut self, t: usize, granules: usize) -> usize {
        let bands = self.hi.div_ceil(18);
        let mut zeros = 0;
        for g in 0..granules {
            self.hybrid
                .granule(&self.rows, t + 18 * g, bands, &mut self.granule);
            zeros += count_zeros(&self.granule[self.lo..self.hi], self.threshold);
        }
        zeros
    }
}

impl Lattice for Mp3Lattice {
    fn codec(&self) -> LossyCodec {
        LossyCodec::Mp3
    }

    fn scan(&mut self, segment: &Segment, shares: &mut Vec<f32>, lines: &mut usize) {
        shares.clear();
        shares.resize(GRANULE, 0.0);
        *lines = MP3_SCAN_GRANULES * (self.hi - self.lo);
        for p in 0..32 {
            let mut rows = std::mem::take(&mut self.rows);
            self.hybrid
                .polyphase(&segment.samples[p..SEGMENT_LEN], &mut rows);
            self.rows = rows;
            for t in 0..MP3_ROW_PHASES {
                let zeros = self.zeros(t, MP3_SCAN_GRANULES);
                shares[Self::phase(segment, p, t)] = zeros as f32 / *lines as f32;
            }
        }
    }

    fn verify(&mut self, segment: &Segment, phase: usize) -> (f32, Vec<f32>, usize) {
        // Find p and t with phase(segment, p, t) == phase.
        let base = ((segment.start + (32 * FIRST_ROW + 31) as u64) % GRANULE as u64) as usize;
        let local = (phase + GRANULE - base) % GRANULE;
        let (p, t) = (local % 32, local / 32);
        let mut rows = std::mem::take(&mut self.rows);
        self.hybrid
            .polyphase(&segment.samples[p..SEGMENT_LEN], &mut rows);
        self.rows = rows;
        let lines = MP3_VERIFY_GRANULES * (self.hi - self.lo);
        let mut share = 0.0;
        let mut controls = Vec::with_capacity(MP3_ROW_PHASES - 1);
        // Controls share the polyphase run: the same sub-32 offset, granule
        // starts shifted by whole rows.
        for other in 0..MP3_ROW_PHASES {
            let value = self.zeros(other, MP3_VERIFY_GRANULES) as f32 / lines as f32;
            if other == t {
                share = value;
            } else {
                controls.push(value);
            }
        }
        (share, controls, lines)
    }
}

// --- AAC --------------------------------------------------------------------

const AAC_SCAN_FRAMES: usize = 3;
const AAC_VERIFY_FRAMES: usize = 6;
/// Control phases per verification, spread evenly over the frame.
const AAC_CONTROLS: usize = 16;

struct AacLattice {
    mdct: Mdct,
    lo: usize,
    hi: usize,
    threshold: f32,
    out: Vec<f32>,
}

impl AacLattice {
    fn new(sample_rate: u32, shape: WindowShape) -> Self {
        let mdct = Mdct::new(shape);
        let (lo, hi) = band(sample_rate, mdct::HOP);
        let threshold = ZERO_NOISE_MULTIPLE * mdct.noise_rms;
        Self {
            mdct,
            lo,
            hi,
            threshold,
            out: vec![0.0; mdct::HOP],
        }
    }

    fn zeros(&mut self, samples: &[f32], local: usize, frames: usize) -> usize {
        let mut zeros = 0;
        for f in 0..frames {
            let at = local + f * mdct::HOP;
            self.mdct
                .run(&samples[at..at + mdct::WINDOW], &mut self.out);
            zeros += count_zeros(&self.out[self.lo..self.hi], self.threshold);
        }
        zeros
    }
}

impl Lattice for AacLattice {
    fn codec(&self) -> LossyCodec {
        LossyCodec::Aac
    }

    fn scan(&mut self, segment: &Segment, shares: &mut Vec<f32>, lines: &mut usize) {
        shares.clear();
        shares.resize(mdct::HOP, 0.0);
        *lines = AAC_SCAN_FRAMES * (self.hi - self.lo);
        for local in 0..mdct::HOP {
            let zeros = self.zeros(&segment.samples, local, AAC_SCAN_FRAMES);
            let phase = ((segment.start + local as u64) % mdct::HOP as u64) as usize;
            shares[phase] = zeros as f32 / *lines as f32;
        }
    }

    fn verify(&mut self, segment: &Segment, phase: usize) -> (f32, Vec<f32>, usize) {
        let hop = mdct::HOP;
        let local = (phase + hop - (segment.start % hop as u64) as usize) % hop;
        let lines = AAC_VERIFY_FRAMES * (self.hi - self.lo);
        let share = self.zeros(&segment.samples, local, AAC_VERIFY_FRAMES) as f32 / lines as f32;
        let controls = (1..=AAC_CONTROLS)
            .map(|j| {
                // Odd multiples of a prime step keep controls off the
                // candidate and off each other.
                let other = (local + j * 61) % hop;
                self.zeros(&segment.samples, other, AAC_VERIFY_FRAMES) as f32 / lines as f32
            })
            .collect();
        (share, controls, lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_keeps_segments_spread_over_the_track() {
        let mut capture = GridCapture::new();
        let block = vec![0.1_f32; 4096];
        // 20 minutes at 44.1 kHz.
        for _ in 0..(20 * 60 * 44_100 / 4096) {
            capture.push(&block);
        }
        let starts: Vec<u64> = capture.done.iter().map(|s| s.start).collect();
        assert!(starts.len() > MAX_SEGMENTS / 2 && starts.len() <= MAX_SEGMENTS);
        assert!(capture.done.iter().all(|s| s.samples.len() == CAPTURE_LEN));
        let gaps: Vec<u64> = starts.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.windows(2).all(|w| w[0] == w[1]), "{gaps:?}");
        let total = 20 * 60 * 44_100_u64;
        assert!(*starts.last().expect("segments") > total / 2, "{starts:?}");
    }

    #[test]
    fn silence_is_not_searched() {
        let mut capture = GridCapture::new();
        capture.push(&vec![0.0; 44_100 * 60]);
        assert_eq!(capture.finish(44_100), FrameGridCheck::NotRun);
    }

    #[test]
    fn noise_has_no_grid() {
        let mut capture = GridCapture::new();
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let noise: Vec<f32> = (0..44_100 * 40)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let v = (seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
                (v * 0.5 * 32_768.0).round() / 32_768.0
            })
            .collect();
        capture.push(&noise);
        let check = capture.finish(44_100);
        assert!(check.clean(), "{check:?}");
    }
}
