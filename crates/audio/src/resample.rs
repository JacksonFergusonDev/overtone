//! Converting decoded audio to the output device's stereo stream: downmixing
//! more than two channels, and band-limited resampling with `rubato` when
//! the file's rate differs from the device's (a 44.1 kHz file on a 48 kHz
//! Mac speaker). See `engineering/decisions/playback-resampling.md`.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Async, Fft, FixedAsync, FixedSync, Indexing, Resampler, SincInterpolationParameters,
    SincInterpolationType, WindowFunction,
};

/// Input frames per `rubato` call. Small enough that the first sound after a
/// seek isn't held back, large enough that call overhead doesn't matter.
const CHUNK_FRAMES: usize = 1024;
/// The FFT resampler's smallest block is `src / gcd(src, dst)` frames (147
/// for 44.1 to 48 kHz). Beyond this, as for odd rates like 44,101 Hz, the
/// blocks get long and the sinc resampler takes over.
const MAX_FFT_BLOCK: usize = 2048;
/// Sinc filter taps. With Blackman-Harris and cubic interpolation of a 256x
/// oversampled table this keeps images and aliasing below about -130 dB.
const SINC_LEN: usize = 256;

/// -3 dB, the ITU-R BS.775 weight for center and surround channels.
const MINUS_3_DB: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Appends `input` (interleaved, `channels` wide) to `out` as mono by
/// averaging all channels per frame.
pub(crate) fn downmix_to_mono(input: &[f32], channels: usize, out: &mut Vec<f32>) {
    match channels {
        0 => {}
        1 => out.extend_from_slice(input),
        2 => {
            let (pairs, _) = input.as_chunks::<2>();
            out.reserve(pairs.len());
            for &[l, r] in pairs {
                out.push(f32::midpoint(l, r));
            }
        }
        n => {
            let scale = 1.0 / n as f32;
            out.reserve(input.len() / n);
            for frame in input.chunks_exact(n) {
                out.push(frame.iter().sum::<f32>() * scale);
            }
        }
    }
}

/// Appends `input` (interleaved, `channels` wide) to `out` as interleaved
/// stereo. Mono is copied to both sides. More than two channels are mixed
/// down with the BS.775 weights, assuming the channel order WAV, FLAC,
/// Symphonia, and ffmpeg use for that count, and scaled so the mix can't clip.
/// LFE is left out, as ffmpeg's default downmix does.
pub(crate) fn downmix_to_stereo(input: &[f32], channels: usize, out: &mut Vec<f32>) {
    if channels == 0 {
        return;
    }
    let frames = input.len() / channels;
    let input = &input[..frames * channels];
    out.reserve(frames * 2);
    match channels {
        1 => {
            for &s in input {
                out.push(s);
                out.push(s);
            }
        }
        2 => out.extend_from_slice(input),
        _ => {
            let (left, right) = downmix_weights(channels);
            let left_scale = 1.0 / left.iter().map(|w| w.abs()).sum::<f32>().max(1.0);
            let right_scale = 1.0 / right.iter().map(|w| w.abs()).sum::<f32>().max(1.0);
            for frame in input.chunks_exact(channels) {
                let mut l = 0.0;
                let mut r = 0.0;
                for ((&s, &wl), &wr) in frame.iter().zip(&left).zip(&right) {
                    l += s * wl;
                    r += s * wr;
                }
                out.push(l * left_scale);
                out.push(r * right_scale);
            }
        }
    }
}

/// Left and right weights for each input channel, by channel count.
fn downmix_weights(channels: usize) -> (Vec<f32>, Vec<f32>) {
    // Each channel's role in ffmpeg's default layout for that count.
    #[derive(Clone, Copy)]
    enum Role {
        Left,
        Right,
        Center,
        Lfe,
    }
    use Role::{Center, Left, Lfe, Right};
    let roles: &[Role] = match channels {
        3 => &[Left, Right, Center],
        // Quad: FL FR BL BR.
        4 => &[Left, Right, Left, Right],
        5 => &[Left, Right, Center, Left, Right],
        6 => &[Left, Right, Center, Lfe, Left, Right],
        // 6.1: FL FR FC LFE BC SL SR.
        7 => &[Left, Right, Center, Lfe, Center, Left, Right],
        // 7.1: FL FR FC LFE BL BR SL SR.
        8 => &[Left, Right, Center, Lfe, Left, Right, Left, Right],
        // No standard layout: keep the first two channels.
        _ => &[Left, Right],
    };
    let mut left = vec![0.0; channels];
    let mut right = vec![0.0; channels];
    for (i, role) in roles.iter().enumerate() {
        // The front pair is full weight; everything else is at -3 dB.
        let weight = if i < 2 { 1.0 } else { MINUS_3_DB };
        match role {
            Left => left[i] = weight,
            Right => right[i] = weight,
            Center => {
                left[i] = weight;
                right[i] = weight;
            }
            Lfe => {}
        }
    }
    (left, right)
}

/// Streams interleaved stereo from one sample rate to another. The output
/// starts exactly where the input does (the filter's delay is trimmed) and,
/// after [`StereoResampler::finish`], has exactly `round(input * dst / src)`
/// frames, so positions and seeks stay sample-accurate.
pub(crate) struct StereoResampler {
    src_rate: u32,
    dst_rate: u32,
    stream: Option<Stream>,
}

struct Stream {
    inner: Box<dyn Resampler<f32>>,
    /// Input frames per call.
    chunk: usize,
    /// Stereo input waiting for a whole chunk.
    pending: Vec<f32>,
    out_buf: Vec<f32>,
    /// Output frames still to drop for the filter's delay.
    skip: usize,
    in_frames: u64,
    out_frames: u64,
}

impl StereoResampler {
    pub(crate) fn new(src_rate: u32, dst_rate: u32) -> Self {
        let src_rate = src_rate.max(1);
        let dst_rate = dst_rate.max(1);
        Self {
            src_rate,
            dst_rate,
            stream: Stream::new(src_rate, dst_rate),
        }
    }

    /// Switches to a new source rate mid-stream (rare: chained Ogg streams),
    /// flushing what the old rate had buffered into `out` first.
    pub(crate) fn set_source_rate(&mut self, src_rate: u32, out: &mut Vec<f32>) {
        if src_rate == 0 || src_rate == self.src_rate {
            return;
        }
        self.finish(out);
        *self = Self::new(src_rate, self.dst_rate);
    }

    /// Resamples interleaved stereo `input`, appending what's ready to `out`.
    pub(crate) fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let input = &input[..input.len() & !1];
        match self.stream.as_mut() {
            Some(stream) => stream.push(input, out),
            None => out.extend_from_slice(input),
        }
    }

    /// Flushes the end of the stream into `out`.
    pub(crate) fn finish(&mut self, out: &mut Vec<f32>) {
        if let Some(stream) = self.stream.as_mut() {
            stream.finish(self.src_rate, self.dst_rate, out);
        }
    }
}

/// The FFT resampler, for rate pairs with a short block: every common pair.
/// It measured as clean as the sinc one and six times faster.
fn fft(src_rate: u32, dst_rate: u32) -> Option<Box<dyn Resampler<f32>>> {
    let (src, dst) = (src_rate as usize, dst_rate as usize);
    let mut a = src;
    let mut b = dst;
    while b != 0 {
        (a, b) = (b, a % b);
    }
    if src / a > MAX_FFT_BLOCK {
        return None;
    }
    let inner = Fft::<f32>::new(src, dst, CHUNK_FRAMES, 2, FixedSync::Input).ok()?;
    Some(Box::new(inner))
}

/// The asynchronous sinc resampler, which takes any ratio.
fn sinc(src_rate: u32, dst_rate: u32) -> Option<Box<dyn Resampler<f32>>> {
    let window = WindowFunction::BlackmanHarris2;
    let params = SincInterpolationParameters {
        sinc_len: SINC_LEN,
        f_cutoff: None,
        interpolation: SincInterpolationType::Cubic,
        oversampling_factor: 256,
        window,
    };
    let ratio = f64::from(dst_rate) / f64::from(src_rate);
    let inner =
        Async::<f32>::new_sinc(ratio, 1.0, &params, CHUNK_FRAMES, 2, FixedAsync::Input).ok()?;
    Some(Box::new(inner))
}

impl Stream {
    /// `None` when the rates match, or if `rubato` refuses the ratio, which
    /// it does only for rates far outside what audio files use.
    fn new(src_rate: u32, dst_rate: u32) -> Option<Self> {
        if src_rate == dst_rate {
            return None;
        }
        let inner = fft(src_rate, dst_rate).or_else(|| sinc(src_rate, dst_rate))?;
        let chunk = inner.input_frames_next();
        let out_buf = vec![0.0; inner.output_frames_max() * 2];
        let skip = inner.output_delay();
        Some(Self {
            inner,
            chunk,
            pending: Vec::with_capacity(chunk * 2),
            out_buf,
            skip,
            in_frames: 0,
            out_frames: 0,
        })
    }

    fn push(&mut self, mut input: &[f32], out: &mut Vec<f32>) {
        self.in_frames += (input.len() / 2) as u64;
        let chunk = self.chunk * 2;
        while !input.is_empty() {
            if self.pending.is_empty() && input.len() >= chunk {
                let (head, tail) = input.split_at(chunk);
                self.run(head, None, out);
                input = tail;
            } else {
                let take = (chunk - self.pending.len()).min(input.len());
                self.pending.extend_from_slice(&input[..take]);
                input = &input[take..];
                if self.pending.len() == chunk {
                    let pending = std::mem::take(&mut self.pending);
                    self.run(&pending, None, out);
                    self.pending = pending;
                    self.pending.clear();
                }
            }
        }
    }

    fn finish(&mut self, src_rate: u32, dst_rate: u32, out: &mut Vec<f32>) {
        let expected = (u128::from(self.in_frames) * u128::from(dst_rate)
            + u128::from(src_rate) / 2)
            / u128::from(src_rate);
        let expected = u64::try_from(expected).unwrap_or(u64::MAX);
        // The partial last chunk, then silence until the filter has let out
        // everything it holds.
        let mut pending = std::mem::take(&mut self.pending);
        let valid = pending.len() / 2;
        pending.resize(self.chunk * 2, 0.0);
        let mut partial = Some(valid);
        let mut guard = 0;
        while self.out_frames < expected && guard < 64 {
            self.run(&pending, partial.or(Some(0)), out);
            partial = Some(0);
            guard += 1;
        }
        if self.out_frames > expected {
            let extra = usize::try_from(self.out_frames - expected).unwrap_or(usize::MAX);
            out.truncate(out.len().saturating_sub(extra * 2));
            self.out_frames = expected;
        }
        self.in_frames = 0;
    }

    /// One `rubato` call on a whole chunk (of which only `partial` frames
    /// are real, if given), appending the output past the filter delay.
    fn run(&mut self, chunk: &[f32], partial: Option<usize>, out: &mut Vec<f32>) {
        let Ok(input) = InterleavedSlice::new(chunk, 2, self.chunk) else {
            return;
        };
        let frames_out = self.inner.output_frames_next();
        let Ok(mut output) = InterleavedSlice::new_mut(&mut self.out_buf, 2, frames_out) else {
            return;
        };
        let indexing = partial.map(|n| Indexing {
            input_offset: 0,
            output_offset: 0,
            partial_len: Some(n),
            active_channels_mask: None,
        });
        let Ok((_, written)) =
            self.inner
                .process_into_buffer(&input, &mut output, indexing.as_ref())
        else {
            return;
        };
        let skip = self.skip.min(written);
        self.skip -= skip;
        out.extend_from_slice(&self.out_buf[skip * 2..written * 2]);
        self.out_frames += (written - skip) as u64;
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    fn stereo_sine(freq: f64, rate: u32, frames: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|n| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
                let s = (TAU * freq * n as f64 / f64::from(rate)).sin() as f32 * 0.5;
                [s, s]
            })
            .collect()
    }

    /// Resamples `input` in uneven blocks, as decoders deliver it.
    fn resample(input: &[f32], src: u32, dst: u32) -> Vec<f32> {
        let mut r = StereoResampler::new(src, dst);
        let mut out = Vec::new();
        for block in input.chunks(2 * 1_153) {
            r.push(block, &mut out);
        }
        r.finish(&mut out);
        out
    }

    /// Power left after fitting a `freq` sine of any phase to the left
    /// channel of `out` (away from the edges), relative to the sine, in dB:
    /// the images, aliasing, and noise the resampler added.
    fn distortion_db(out: &[f32], freq: f64, rate: u32) -> f64 {
        let edge = 4_000;
        let left: Vec<f64> = out.iter().step_by(2).map(|&s| f64::from(s)).collect();
        let w = TAU * freq / f64::from(rate);
        let range = edge..left.len() - edge;
        #[allow(clippy::cast_precision_loss)]
        let basis = |n: usize| ((w * n as f64).sin(), (w * n as f64).cos());
        // Least squares for a*sin + b*cos.
        let (mut ss, mut cc, mut sc, mut ys, mut yc) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for n in range.clone() {
            let (sn, cs) = basis(n);
            ss += sn * sn;
            cc += cs * cs;
            sc += sn * cs;
            ys += left[n] * sn;
            yc += left[n] * cs;
        }
        let det = ss * cc - sc * sc;
        let a = (ys * cc - yc * sc) / det;
        let b = (yc * ss - ys * sc) / det;
        let (mut signal, mut residual) = (0.0, 0.0);
        for n in range {
            let (sn, cs) = basis(n);
            let fit = a * sn + b * cs;
            signal += fit * fit;
            residual += (left[n] - fit).powi(2);
        }
        10.0 * (residual / signal).log10()
    }

    #[test]
    fn output_length_matches_the_rate_ratio_exactly() {
        for (src, dst, frames) in [
            (44_100, 48_000, 44_100),
            (48_000, 44_100, 48_000),
            (96_000, 48_000, 12_345),
            (44_100, 96_000, 777),
            // An odd rate takes the sinc resampler.
            (44_101, 48_000, 44_101),
        ] {
            let out = resample(&vec![0.25; frames * 2], src, dst);
            let expected = (frames as u64 * u64::from(dst) + u64::from(src) / 2) / u64::from(src);
            assert_eq!(out.len() as u64, expected * 2, "{src} -> {dst}");
        }
    }

    #[test]
    fn matching_rates_pass_audio_through_untouched() {
        let input = stereo_sine(1_000.0, 44_100, 10_000);
        assert_eq!(resample(&input, 44_100, 44_100), input);
    }

    #[test]
    fn high_frequencies_come_through_clean() {
        // A 15 kHz tone, where the old linear interpolation left images
        // about 30 dB down.
        for (src, dst) in [
            (44_100, 48_000),
            (48_000, 44_100),
            (96_000, 48_000),
            (44_101, 48_000),
        ] {
            let input = stereo_sine(15_000.0, src, src as usize);
            let out = resample(&input, src, dst);
            let db = distortion_db(&out, 15_000.0, dst);
            assert!(db < -90.0, "{src} -> {dst}: distortion {db:.1} dB");
        }
    }

    #[test]
    fn the_filter_delay_is_trimmed() {
        // A click at input frame 5000 comes out where 5000 frames of the
        // source rate end at the output rate, within a frame.
        for (src, dst) in [
            (44_100_u32, 48_000_u32),
            (48_000, 44_100),
            (44_100, 96_000),
            (44_101, 48_000),
        ] {
            let input: Vec<f32> = (0..20_000)
                .flat_map(|n| if n == 5_000 { [1.0, 1.0] } else { [0.0, 0.0] })
                .collect();
            let out = resample(&input, src, dst);
            let peak = out
                .iter()
                .step_by(2)
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(i, _)| i)
                .expect("output");
            let expected = 5_000.0 * f64::from(dst) / f64::from(src);
            #[allow(clippy::cast_precision_loss)]
            let off = (peak as f64 - expected).abs();
            assert!(
                off <= 1.5,
                "{src} -> {dst}: click at {peak}, expected {expected:.1}"
            );
        }
    }

    #[test]
    fn surround_mixes_down_without_clipping() {
        // 5.1 at full scale on every channel: FL FR FC LFE BL BR.
        let mut out = Vec::new();
        downmix_to_stereo(&[1.0; 6], 6, &mut out);
        assert_eq!(out.len(), 2);
        assert!((out[0] - 1.0).abs() < 1e-6 && (out[1] - 1.0).abs() < 1e-6);

        // Center alone lands equally in both sides; LFE is left out.
        let mut out = Vec::new();
        downmix_to_stereo(&[0.0, 0.0, 1.0, 1.0, 0.0, 0.0], 6, &mut out);
        assert!(out[0] > 0.2 && (out[0] - out[1]).abs() < 1e-6);
        let mut lfe = Vec::new();
        downmix_to_stereo(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0], 6, &mut lfe);
        assert_eq!(lfe, [0.0, 0.0]);

        // A left surround stays on the left.
        let mut out = Vec::new();
        downmix_to_stereo(&[0.0, 0.0, 0.0, 0.0, 1.0, 0.0], 6, &mut out);
        assert!(out[0] > 0.0 && out[1] == 0.0);

        // Mono goes to both sides; stereo is unchanged.
        let mut out = Vec::new();
        downmix_to_stereo(&[0.5, -0.5], 1, &mut out);
        assert_eq!(out, [0.5, 0.5, -0.5, -0.5]);
        let mut out = Vec::new();
        downmix_to_stereo(&[0.1, 0.2, 0.3, 0.4], 2, &mut out);
        assert_eq!(out, [0.1, 0.2, 0.3, 0.4]);
    }
}
