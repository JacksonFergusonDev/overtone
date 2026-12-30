//! Bounded background decode session streaming resampled stereo PCM into a
//! lock-free ring buffer.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rtrb::{Consumer, Producer, RingBuffer};

use crate::analysis::source::Source;
use crate::resample::{StereoResampler, downmix_to_stereo};

/// Decoded audio buffered ahead of playback: ~5.5 s of stereo f32 at 48 kHz
/// (2 MiB, must be even). Decoding runs far faster than real time, so this
/// only has to cover scheduling hiccups, not the whole track.
pub(super) const DECODE_AHEAD_SAMPLES: usize = 1 << 19;
/// How long the decode thread waits for room in a full decode-ahead ring.
const DECODE_BACKOFF: Duration = Duration::from_millis(5);

/// What a decode thread reports back to the control thread.
#[derive(Default)]
pub(super) struct DecodeStatus {
    /// Stereo frames written to the session's ring so far.
    pub(super) produced_frames: AtomicU64,
    /// Set (after the last write) when the stream ended or failed.
    pub(super) finished: AtomicBool,
    pub(super) error: Mutex<Option<String>>,
}

impl DecodeStatus {
    fn finish(&self, error: Option<String>) {
        if let Ok(mut guard) = self.error.lock() {
            *guard = error;
        }
        self.finished.store(true, Ordering::Release);
    }
}

/// One run of the decode thread, from a start position to the end of the
/// track. A seek replaces the session; dropping it stops its thread.
pub(super) struct DecodeSession {
    pub(super) consumer: Consumer<f32>,
    pub(super) status: Arc<DecodeStatus>,
    cancel: Arc<AtomicBool>,
    /// The output frame the session's first sample plays at.
    pub(super) start_frame: u64,
}

impl DecodeSession {
    pub(super) fn start(path: &Path, start_frame: u64, target_sr: u32) -> Self {
        Self::start_with_capacity(path, start_frame, target_sr, DECODE_AHEAD_SAMPLES)
    }

    pub(super) fn start_with_capacity(
        path: &Path,
        start_frame: u64,
        target_sr: u32,
        capacity: usize,
    ) -> Self {
        let (producer, consumer) = RingBuffer::<f32>::new(capacity);
        let status = Arc::new(DecodeStatus::default());
        let cancel = Arc::new(AtomicBool::new(false));
        let path = path.to_path_buf();
        let bg_status = Arc::clone(&status);
        let bg_cancel = Arc::clone(&cancel);
        let spawned = thread::Builder::new()
            .name("overtone-decode".into())
            .spawn(move || {
                finish_on_panic(&bg_status, || {
                    decode_session(
                        &path,
                        start_frame,
                        target_sr,
                        producer,
                        &bg_status,
                        &bg_cancel,
                    );
                });
            });
        if let Err(err) = spawned {
            status.finish(Some(format!("couldn't start decoding: {err}")));
        }
        Self {
            consumer,
            status,
            cancel,
            start_frame,
        }
    }

    /// Output frame just past the session's last sample, once it has finished.
    pub(super) fn end_frame(&self) -> Option<u64> {
        self.status
            .finished
            .load(Ordering::Acquire)
            .then(|| self.start_frame + self.status.produced_frames.load(Ordering::Acquire))
    }
}

impl Drop for DecodeSession {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Runs `decode`, reporting a panic as a decode error. Symphonia can panic on
/// damaged files, and a session that never finishes would leave playback
/// waiting in silence.
pub(super) fn finish_on_panic(status: &DecodeStatus, decode: impl FnOnce()) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(decode)).is_err() {
        status.finish(Some("the decoder crashed on this file".into()));
    }
}

/// Decodes `path` from `start_frame` (at `target_sr`) to the end into
/// `producer`, waiting whenever the ring is full.
fn decode_session(
    path: &Path,
    start_frame: u64,
    target_sr: u32,
    mut producer: Producer<f32>,
    status: &DecodeStatus,
    cancel: &AtomicBool,
) {
    #[allow(clippy::cast_precision_loss)]
    let seconds = start_frame as f64 / f64::from(target_sr.max(1));
    let mut source = match Source::open_with_fallback(path, Some(seconds)) {
        Ok(s) => s,
        Err(err) => {
            status.finish(Some(err.to_string()));
            return;
        }
    };

    let mut resampler = StereoResampler::new(source.info().sample_rate_hz.max(1), target_sr);
    let mut stereo = Vec::with_capacity(16_384);
    let mut local_chunk = Vec::with_capacity(16_384);

    loop {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        local_chunk.clear();
        let error = match source.next_block() {
            Ok(Some(block)) => {
                if block.sample_rate > 0 {
                    resampler.set_source_rate(block.sample_rate, &mut local_chunk);
                }
                stereo.clear();
                downmix_to_stereo(block.samples, block.channels, &mut stereo);
                resampler.push(&stereo, &mut local_chunk);
                if !push_frames(&mut producer, &local_chunk, status, cancel) {
                    return;
                }
                continue;
            }
            Ok(None) => None,
            Err(err) => Some(err.to_string()),
        };
        // Play out what the resampler still holds before finishing.
        resampler.finish(&mut local_chunk);
        if !push_frames(&mut producer, &local_chunk, status, cancel) {
            return;
        }
        status.finish(error);
        return;
    }
}

/// Writes `samples` into `producer` and counts them as produced. Returns
/// `false` if the session was cancelled first.
fn push_frames(
    producer: &mut Producer<f32>,
    samples: &[f32],
    status: &DecodeStatus,
    cancel: &AtomicBool,
) -> bool {
    if !push_all(producer, samples, cancel) {
        return false;
    }
    status
        .produced_frames
        .fetch_add((samples.len() / 2) as u64, Ordering::Release);
    true
}

/// Writes all of `samples` (an even count) into `producer`, waiting for room.
/// Returns `false` if the session was cancelled first.
fn push_all(producer: &mut Producer<f32>, mut samples: &[f32], cancel: &AtomicBool) -> bool {
    while !samples.is_empty() {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let n = (producer.slots() & !1).min(samples.len());
        if n == 0 {
            thread::sleep(DECODE_BACKOFF);
            continue;
        }
        if let Ok(mut chunk) = producer.write_chunk(n) {
            let (a, b) = chunk.as_mut_slices();
            let split = a.len();
            a.copy_from_slice(&samples[..split]);
            b.copy_from_slice(&samples[split..n]);
            chunk.commit_all();
            samples = &samples[n..];
        }
    }
    true
}
