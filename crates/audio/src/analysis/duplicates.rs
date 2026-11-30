//! Full-track acoustic evidence for library duplicate review.

use std::ops::Range;
use std::path::Path;

use overtone_ffmpeg::Ffmpeg;
use rusty_chromaprint::Fingerprinter;

use super::decode::Decoder;
use super::fingerprint::{config, start_error, to_i16};
use super::source::Source;
use super::{check_full_length, guarded};
use crate::AudioError;

const RATE: usize = 6_000;
const MIN_SECONDS: usize = 20;
const MAX_SECONDS: usize = 30 * 60;
const EDGE: usize = RATE * 2;
const MIN_EXTENSION: usize = RATE * 8;
const WINDOW: usize = RATE / 2;
const SILENT_RMS: f64 = 0.0025;

pub struct Recording {
    fingerprint: Vec<u32>,
    waveform: Vec<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcousticMatch {
    SameRecording,
    PossibleExtendedEdit,
}

pub fn recording(path: &Path, fallback: Option<&Ffmpeg>) -> Result<Recording, AudioError> {
    let first = guarded(path, || read(path, Source::Symphonia(Decoder::open(path)?)));
    if let (Err(_), Some(ffmpeg)) = (&first, fallback) {
        return guarded(path, || read(path, Source::ffmpeg(ffmpeg, path)?)).or(first);
    }
    first
}

fn read(path: &Path, mut source: Source) -> Result<Recording, AudioError> {
    let error = |message: &str| AudioError::Decode {
        path: path.to_path_buf(),
        message: message.into(),
    };
    let sample_rate = source.info().sample_rate_hz;
    let rate = sample_rate as usize;
    let channels = usize::from(source.info().channels);
    if rate < RATE || channels == 0 {
        return Err(error(
            "unknown channel layout or unsupported sample rate for comparison",
        ));
    }
    let config = config();
    let mut printer = Fingerprinter::new(&config);
    // Feed both stages the same mono stream. Keep the actual signal's sign and
    // phase for the waveform check, unlike peak envelopes or averaged spectra.
    printer
        .start(sample_rate, 1)
        .map_err(|e| start_error(path, e))?;
    let mut mono = Vec::new();
    let mut samples = Vec::new();
    let mut waveform = Vec::new();
    let mut phase = 0;
    let mut sum = 0.0;
    let mut count = 0;
    while let Some(block) = source.next_block()? {
        if block.sample_rate != sample_rate || block.channels != channels {
            return Err(error("audio format changes within the file"));
        }
        mono.clear();
        for frame in block.samples.chunks_exact(channels) {
            let sample = frame.iter().sum::<f32>() / channels as f32;
            if !sample.is_finite() {
                return Err(error("non-finite sample"));
            }
            mono.push(sample);
            // Average each output interval at a common rate, carrying phase
            // across blocks (including 44.1 kHz inputs).
            sum += sample;
            count += 1;
            phase += RATE;
            if phase >= rate {
                phase -= rate;
                waveform.push(sum / count as f32);
                sum = 0.0;
                count = 0;
            }
        }
        if waveform.len() > MAX_SECONDS * RATE {
            return Err(error(
                "acoustic comparison supports tracks up to 30 minutes",
            ));
        }
        to_i16(&mono, &mut samples);
        printer.consume(&samples);
    }
    if !source.decoded_by_ffmpeg() {
        check_full_length(path, source.info(), source.decoded_frames())?;
    }
    if waveform.is_empty() || source.skipped_packets() != 0 {
        return Err(error("empty audio or damaged packets"));
    }
    printer.finish();
    Ok(Recording {
        fingerprint: printer.fingerprint().to_vec(),
        waveform,
    })
}

/// Offsets express the longer track's sample index for sample zero in the
/// shorter track. A small negative offset permits encoder delay or edge trims.
pub fn compare(a: &Recording, b: &Recording) -> Option<AcousticMatch> {
    let (short, long) = if a.waveform.len() <= b.waveform.len() {
        (a, b)
    } else {
        (b, a)
    };
    let audible_short = audible_bounds(&short.waveform)?;
    let audible_long = audible_bounds(&long.waveform)?;
    let short_len = audible_short.len();
    let long_len = audible_long.len();
    if short_len < MIN_SECONDS * RATE || long_len < MIN_SECONDS * RATE {
        return None;
    }

    let matcher = Matcher {
        short,
        long,
        audible_short,
        audible_long,
    };
    for lag in matcher.align(0..short.fingerprint.len(), &matcher.audible_short) {
        if let Some(kind) = matcher.classify(lag, lag)
            && good_coverage(&matcher.windows(lag), 24)
        {
            return Some(kind);
        }
    }
    matcher
        .insertion()
        .then_some(AcousticMatch::PossibleExtendedEdit)
}

fn audible_bounds(samples: &[f32]) -> Option<Range<usize>> {
    let block = RATE / 10;
    let mut active = samples.chunks(block).enumerate().filter_map(|(i, chunk)| {
        let rms =
            (chunk.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / chunk.len() as f64).sqrt();
        (rms >= SILENT_RMS).then_some(i)
    });
    let first = active.next()?;
    let last = active.next_back().unwrap_or(first);
    Some(first * block..((last + 1) * block).min(samples.len()))
}

/// Try the best full-span chroma alignments before comparing waveforms.
/// Chroma alone can match instrumental versions, covers or remixes.
fn fingerprint_offsets(short: &[u32], long: &[u32], span: Range<usize>) -> Vec<isize> {
    // Use signed offsets because either file may have the longer fingerprint
    // after resampling and codec delay.
    let short_len = isize::try_from(short.len()).expect("bounded duration");
    let long_len = isize::try_from(long.len()).expect("bounded duration");
    let edge = 18; // Just over two seconds of Chromaprint algorithm 2.
    let mut found = Vec::new();
    for offset in -edge..=(long_len - short_len + edge) {
        let start = span.start.max(offset.min(0).unsigned_abs());
        let end = span
            .end
            .min(usize::try_from((long_len - offset).max(0)).expect("nonnegative"));
        if end <= start || (end - start) * 100 < span.len() * 82 || end - start < 48 {
            continue;
        }
        let Some(b) = shifted(long, start, end - start, offset) else {
            continue;
        };
        let a = &short[start..end];
        let errors: u32 = a
            .iter()
            .zip(b)
            .step_by(3)
            .map(|(x, y)| (x ^ y).count_ones())
            .sum();
        let similarity = 1.0 - f64::from(errors) / (a.len().div_ceil(3) as f64 * 32.0);
        if similarity >= 0.80 {
            found.push((offset, similarity));
        }
    }
    found.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut distinct: Vec<isize> = Vec::new();
    for (offset, _) in found {
        if distinct.iter().all(|&chosen| chosen.abs_diff(offset) > 2) {
            distinct.push(offset);
        }
        if distinct.len() == 4 {
            break;
        }
    }
    distinct
}

fn shifted<T>(samples: &[T], start: usize, len: usize, lag: isize) -> Option<&[T]> {
    let start = start.checked_add_signed(lag)?;
    samples.get(start..start.checked_add(len)?)
}

fn correlation(a: &[f32], b: &[f32], stride: usize) -> Option<f64> {
    let mut aa = 0.0;
    let mut bb = 0.0;
    let mut ab = 0.0;
    for (&x, &y) in a.iter().zip(b).step_by(stride) {
        let (x, y) = (f64::from(x), f64::from(y));
        aa += x * x;
        bb += y * y;
        ab += x * y;
    }
    let audible = SILENT_RMS.powi(2) * a.len().div_ceil(stride) as f64;
    if aa.max(bb) < audible {
        return None; // Both quiet. Silence is never positive evidence.
    }
    Some(if aa.min(bb) <= f64::EPSILON {
        0.0
    } else {
        ab / (aa * bb).sqrt()
    })
}

fn refine_offset(
    short: &[f32],
    long: &[f32],
    audible: &Range<usize>,
    predicted: isize,
) -> Option<isize> {
    let probe_len = RATE / 3;
    let probes = [1, 2, 3].map(|part| audible.start + audible.len() * part / 4);
    // Cover a little more than one chroma frame in each direction.
    let radius = isize::try_from(RATE / 6).expect("small constant");
    (predicted - radius..=predicted + radius)
        .filter_map(|lag| {
            let mut sum = 0.0;
            let mut count = 0;
            for start in probes {
                if let Some(b) = shifted(long, start, probe_len, lag)
                    && let Some(score) = correlation(&short[start..start + probe_len], b, 5)
                {
                    sum += score;
                    count += 1;
                }
            }
            (count >= 2 && sum / f64::from(count) >= 0.86).then(|| (lag, sum / f64::from(count)))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(lag, _)| lag)
}

struct Matcher<'a> {
    short: &'a Recording,
    long: &'a Recording,
    audible_short: Range<usize>,
    audible_long: Range<usize>,
}

impl Matcher<'_> {
    fn align(&self, span: Range<usize>, probes: &Range<usize>) -> impl Iterator<Item = isize> + '_ {
        let step = f64::from(config().item_duration_in_seconds()) * RATE as f64;
        let probes = probes.clone();
        fingerprint_offsets(&self.short.fingerprint, &self.long.fingerprint, span)
            .into_iter()
            .filter_map(move |offset| {
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "bounded by waveform length"
                )]
                let predicted = (offset as f64 * step).round() as isize;
                refine_offset(
                    &self.short.waveform,
                    &self.long.waveform,
                    &probes,
                    predicted,
                )
            })
    }

    fn classify(&self, start_lag: isize, end_lag: isize) -> Option<AcousticMatch> {
        let start = isize::try_from(self.audible_short.start).ok()? + start_lag;
        let end = isize::try_from(self.audible_short.end).ok()? + end_lag;
        let intro = start - isize::try_from(self.audible_long.start).ok()?;
        let outro = isize::try_from(self.audible_long.end).ok()? - end;
        let edge = isize::try_from(EDGE).ok()?;
        if intro < -edge || outro < -edge {
            return None;
        }
        let middle = end_lag.abs_diff(start_lag);
        if middle == 0 && intro <= edge && outro <= edge {
            Some(AcousticMatch::SameRecording)
        } else if intro.max(0).unsigned_abs() + middle + outro.max(0).unsigned_abs()
            >= MIN_EXTENSION
            && self.audible_short.len() * 100 >= self.audible_long.len() * 45
        {
            Some(AcousticMatch::PossibleExtendedEdit)
        } else {
            None
        }
    }

    fn windows(&self, lag: isize) -> Vec<Window> {
        // Allow fades and encoder padding at either edge. Check every half
        // second of the interior so a shared drop can't carry the score.
        let start = self.audible_short.start + EDGE;
        let end = self.audible_short.end - EDGE;
        (start..=end - WINDOW)
            .step_by(WINDOW)
            .map(|at| {
                let Some(b) = shifted(&self.long.waveform, at, WINDOW, lag) else {
                    return Window::Different;
                };
                match correlation(&self.short.waveform[at..at + WINDOW], b, 1) {
                    Some(score) if score >= 0.96 => Window::Matching,
                    Some(_) => Window::Different,
                    None => Window::Quiet,
                }
            })
            .collect()
    }

    fn insertion(&self) -> bool {
        if self.audible_long.len() < self.audible_short.len() + MIN_EXTENSION - EDGE {
            return false;
        }
        // Try one forward jump. Both ends must align and the intervening
        // waveform must account for the rest of the shorter track.
        let start = self.audible_short.start;
        let end = self.audible_short.end;
        let span = self.audible_short.len() / 4;
        let fingerprint_len = self.short.fingerprint.len();
        let part = fingerprint_len / 4;
        let early = self.align(0..part, &(start..start + span));
        let late: Vec<_> = self
            .align(fingerprint_len - part..fingerprint_len, &(end - span..end))
            .map(|lag| (lag, self.windows(lag)))
            .collect();
        if late.is_empty() {
            return false;
        }
        for first in early {
            let early_windows = self.windows(first);
            for (last, late_windows) in &late {
                let jump = *last - first;
                if jump >= isize::try_from(EDGE * 2).expect("small constant")
                    && self.classify(first, *last).is_some()
                    && splice_matches(&early_windows, late_windows)
                {
                    return true;
                }
            }
        }
        false
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Window {
    Matching,
    Different,
    Quiet,
}

fn good_coverage(windows: &[Window], minimum: usize) -> bool {
    let mut matched = 0;
    let mut different = 0;
    let mut run = 0;
    for window in windows {
        match window {
            Window::Matching => {
                matched += 1;
                run = 0;
            }
            Window::Different => {
                different += 1;
                run += 1;
                if run > 2 {
                    return false;
                }
            }
            Window::Quiet => run = 0,
        }
    }
    matched >= minimum && different * 25 <= matched + different
}

fn splice_matches(early: &[Window], late: &[Window]) -> bool {
    const MIN_WINDOWS: usize = 16;
    if early.len() <= 2 * MIN_WINDOWS {
        return false;
    }
    // Find the cut with the fewest mismatches in one pass. Exclude the
    // window containing the splice, then check both sides independently.
    let different = |window| usize::from(window == Window::Different);
    let mut errors_after: usize = late.iter().copied().map(different).sum();
    let mut errors_before = 0;
    let mut best = None;
    for at in 0..early.len() {
        errors_after -= different(late[at]);
        if at >= MIN_WINDOWS && early.len() - at > MIN_WINDOWS {
            let errors = errors_before + errors_after;
            if best.is_none_or(|(_, fewest)| errors < fewest) {
                best = Some((at, errors));
            }
        }
        errors_before += different(early[at]);
    }
    best.is_some_and(|(cut, _)| {
        good_coverage(&early[..cut], MIN_WINDOWS) && good_coverage(&late[cut + 1..], MIN_WINDOWS)
    })
}
