//! Native Rust audio playback engine built on `cpal` + `rtrb` + `symphonia`.
//!
//! Architecture:
//! - The real-time `cpal` output callback is 100% lock-free and allocation-free.
//!   It reads interleaved stereo `f32` samples from an `rtrb::Consumer<f32>`,
//!   applies click-free smoothed volume/pause gain, and mirrors the exact played
//!   samples into a second `rtrb::Producer<f32>` tap for [`VisualizerDsp`].
//! - A dedicated audio-control thread owns the `cpal::Stream` (which is `!Send`
//!   on some targets) and feeds `playback_ring` from the decoded track buffer.
//! - A background decode thread streams blocks out of Overtone's existing
//!   `Decoder` (`symphonia`, with `overtone-ffmpeg` fallback), resamples to the
//!   output device rate, and appends them to the track buffer so playback starts
//!   within milliseconds while random seeks become instant.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::thread;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use overtone_model::PlaybackState;
use rtrb::{Consumer, Producer, RingBuffer};

use crate::AudioError;
use crate::analysis::decode::Decoder;
use crate::analysis::source::Source;
use crate::visualizer::VisualizerDsp;

/// ~340 ms of stereo f32 at 48 kHz (must be even).
const PLAYBACK_RING_SAMPLES: usize = 32_768;
/// ~340 ms of stereo f32 tap buffer for the visualizer.
const TAP_RING_SAMPLES: usize = 32_768;
/// Smoothing step per stereo frame for click-free play/pause/volume (~2.6 ms at 48 kHz).
const GAIN_RAMP_STEP: f32 = 1.0 / 128.0;
/// Samples per decoded-buffer chunk (~0.7 s of stereo at 48 kHz, must be even).
/// Fixed-size chunks mean appending never copies earlier audio while holding
/// the buffer's write lock, so the feed loop is never stalled by a reallocation.
const CHUNK_SAMPLES: usize = 65_536;

#[derive(Debug)]
enum EngineCmd {
    Load { path: PathBuf, autoplay: bool },
    Play,
    Pause,
    Seek(f64),
    Stop,
    Shutdown,
}

struct EngineRequest {
    command: EngineCmd,
    reply: Option<mpsc::Sender<PlaybackState>>,
}

struct SharedState {
    playing: AtomicBool,
    ended: AtomicBool,
    volume_bits: AtomicU32,
    played_frames: AtomicU64,
    sample_rate: AtomicU32,
    duration_ms: AtomicU64,
    /// Incremented on seek/load so the audio callback flushes stale ring samples.
    flush_gen: AtomicU64,
    /// The last `flush_gen` the audio callback has flushed. The control thread
    /// writes no new samples until this catches up, so a flush can never
    /// discard audio from after the seek.
    flush_ack: AtomicU64,
    error: Mutex<Option<String>>,
}

impl SharedState {
    fn new() -> Self {
        Self {
            playing: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            volume_bits: AtomicU32::new(0.8_f32.to_bits()),
            played_frames: AtomicU64::new(0),
            sample_rate: AtomicU32::new(48_000),
            duration_ms: AtomicU64::new(0),
            flush_gen: AtomicU64::new(0),
            flush_ack: AtomicU64::new(0),
            error: Mutex::new(None),
        }
    }

    fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }

    fn set_volume(&self, volume: f32) {
        let clamped = volume.clamp(0.0, 1.0);
        self.volume_bits.store(clamped.to_bits(), Ordering::Relaxed);
    }

    fn set_error(&self, msg: Option<String>) {
        if let Ok(mut guard) = self.error.lock() {
            *guard = msg;
        }
    }

    fn snapshot(&self) -> PlaybackState {
        let sr = f64::from(self.sample_rate.load(Ordering::Relaxed).max(1));
        let frames = self.played_frames.load(Ordering::Relaxed);
        let duration_sec = (self.duration_ms.load(Ordering::Relaxed) as f64) / 1000.0;
        let position_sec = ((frames as f64) / sr).min(if duration_sec > 0.0 {
            duration_sec
        } else {
            f64::MAX
        });
        let error = self.error.lock().ok().and_then(|g| g.clone());
        PlaybackState {
            playing: self.playing.load(Ordering::Relaxed),
            position_sec,
            duration_sec,
            volume: self.volume(),
            ended: self.ended.load(Ordering::Relaxed),
            error,
        }
    }
}

struct DecodedBuffer {
    /// Interleaved stereo `f32` at the output device's sample rate, in chunks
    /// of at most [`CHUNK_SAMPLES`] that are allocated once and never grow.
    chunks: Vec<Vec<f32>>,
    len: usize,
    finished: bool,
    error: Option<String>,
}

impl DecodedBuffer {
    fn new() -> Self {
        Self {
            chunks: Vec::new(),
            len: 0,
            finished: false,
            error: None,
        }
    }

    fn len(&self) -> usize {
        self.len
    }

    fn extend(&mut self, mut samples: &[f32]) {
        while !samples.is_empty() {
            if self.chunks.last().is_none_or(|c| c.len() == CHUNK_SAMPLES) {
                self.chunks.push(Vec::with_capacity(CHUNK_SAMPLES));
            }
            let Some(chunk) = self.chunks.last_mut() else {
                return;
            };
            let take = (CHUNK_SAMPLES - chunk.len()).min(samples.len());
            chunk.extend_from_slice(&samples[..take]);
            self.len += take;
            samples = &samples[take..];
        }
    }

    /// Copies `out.len()` samples starting at `start`; the caller keeps the
    /// range within [`Self::len`].
    fn copy_to(&self, mut start: usize, out: &mut [f32]) {
        let mut written = 0;
        while written < out.len() {
            let chunk = &self.chunks[start / CHUNK_SAMPLES];
            let offset = start % CHUNK_SAMPLES;
            let take = (chunk.len() - offset).min(out.len() - written);
            out[written..written + take].copy_from_slice(&chunk[offset..offset + take]);
            written += take;
            start += take;
        }
    }
}

struct VisualizerTap {
    consumer: Consumer<f32>,
    dsp: VisualizerDsp,
    scratch: Vec<f32>,
    last_flush_gen: u64,
}

/// Thread-safe handle to the native Rust audio playback engine.
pub struct PlaybackEngine {
    cmd_tx: Mutex<mpsc::Sender<EngineRequest>>,
    shared: Arc<SharedState>,
    /// Shared with the control thread, which swaps in a fresh tap consumer
    /// whenever it opens an output stream.
    tap: Arc<Mutex<VisualizerTap>>,
}

impl std::fmt::Debug for PlaybackEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaybackEngine")
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

impl PlaybackEngine {
    /// Starts the background audio-control thread (the `cpal` output stream
    /// itself is opened lazily on the first `load`, so headless tests never
    /// fail if no audio hardware is attached).
    pub fn new() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        // Placeholder until the first output stream opens with its own tap.
        let (_, tap_rx) = RingBuffer::<f32>::new(2);
        let shared = Arc::new(SharedState::new());
        let tap = Arc::new(Mutex::new(VisualizerTap {
            consumer: tap_rx,
            dsp: VisualizerDsp::new(48_000),
            scratch: Vec::with_capacity(4096),
            last_flush_gen: 0,
        }));

        let thread_shared = Arc::clone(&shared);
        let thread_tap = Arc::clone(&tap);
        let _ = thread::Builder::new()
            .name("overtone-audio-ctrl".into())
            .spawn(move || audio_control_loop(&cmd_rx, &thread_shared, &thread_tap));

        Self {
            cmd_tx: Mutex::new(cmd_tx),
            shared,
            tap,
        }
    }

    pub fn load(&self, path: PathBuf, autoplay: bool, duration_hint_sec: f64) -> PlaybackState {
        self.shared.set_error(None);
        self.shared.ended.store(false, Ordering::Relaxed);
        if duration_hint_sec.is_finite() && duration_hint_sec > 0.0 {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let ms = (duration_hint_sec * 1000.0).round() as u64;
            self.shared.duration_ms.store(ms, Ordering::Relaxed);
        }
        self.request_state(EngineCmd::Load { path, autoplay })
    }

    pub fn play(&self) -> PlaybackState {
        self.request_state(EngineCmd::Play)
    }

    pub fn pause(&self) -> PlaybackState {
        self.request_state(EngineCmd::Pause)
    }

    pub fn seek(&self, seconds: f64) -> PlaybackState {
        if seconds.is_finite() {
            return self.request_state(EngineCmd::Seek(seconds.max(0.0)));
        }
        self.state()
    }

    pub fn stop(&self) {
        self.send(EngineCmd::Stop);
    }

    pub fn set_volume(&self, volume: f32) {
        self.shared.set_volume(volume);
    }

    pub fn state(&self) -> PlaybackState {
        self.shared.snapshot()
    }

    /// Drains newly played audio from the lock-free visualizer tap, runs
    /// `realfft` NEON DSP, and returns the packed binary frame (`1096` bytes).
    pub fn visualizer_frame(&self) -> Vec<u8> {
        let state = self.shared.snapshot();
        let sr = self.shared.sample_rate.load(Ordering::Relaxed);
        let flush_gen = self.shared.flush_gen.load(Ordering::Acquire);

        let Ok(mut tap_guard) = self.tap.lock() else {
            return vec![0; crate::visualizer::FRAME_BYTES];
        };
        let tap = &mut *tap_guard;

        tap.dsp.set_sample_rate(sr);
        if tap.last_flush_gen != flush_gen {
            tap.last_flush_gen = flush_gen;
            // Drain any stale samples from before the seek/load.
            let avail = tap.consumer.slots();
            if avail > 0
                && let Ok(chunk) = tap.consumer.read_chunk(avail)
            {
                chunk.commit_all();
            }
            tap.dsp.reset();
        }

        let avail = tap.consumer.slots();
        // Keep stereo pairs aligned.
        let to_read = avail & !1;
        if to_read > 0
            && let Ok(chunk) = tap.consumer.read_chunk(to_read)
        {
            tap.scratch.clear();
            let (first, second) = chunk.as_slices();
            tap.scratch.extend_from_slice(first);
            tap.scratch.extend_from_slice(second);
            chunk.commit_all();
            let samples = std::mem::take(&mut tap.scratch);
            tap.dsp.push_interleaved_stereo(&samples);
            tap.scratch = samples;
        }

        tap.dsp.compute_frame(
            state.playing,
            state.position_sec,
            state.duration_sec,
            state.ended,
        )
    }

    // Read the snapshot on the control thread after the command is applied.
    fn request_state(&self, command: EngineCmd) -> PlaybackState {
        let (reply, response) = mpsc::channel();
        self.send_request(EngineRequest {
            command,
            reply: Some(reply),
        });
        response
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| {
                let mut state = self.state();
                state.error = Some("The audio engine did not acknowledge the command".into());
                state
            })
    }

    fn send(&self, command: EngineCmd) {
        self.send_request(EngineRequest {
            command,
            reply: None,
        });
    }

    fn send_request(&self, request: EngineRequest) {
        if let Ok(tx) = self.cmd_tx.lock() {
            let _ = tx.send(request);
        }
    }
}

impl Default for PlaybackEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for PlaybackEngine {
    fn drop(&mut self) {
        self.send(EngineCmd::Shutdown);
    }
}

struct ActiveStream {
    _stream: cpal::Stream,
    playback_tx: Producer<f32>,
    sample_rate: u32,
}

/// Opens the default output device with a fresh visualizer tap, handing the
/// tap's consumer to `tap` only once the stream is running. A failure loses
/// nothing, so the next load simply tries again.
fn open_output_stream(
    shared: &Arc<SharedState>,
    tap: &Mutex<VisualizerTap>,
) -> Result<ActiveStream, String> {
    let (tap_tx, tap_rx) = RingBuffer::<f32>::new(TAP_RING_SAMPLES);
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "no audio output device available".to_string())?;
    let default_config = device
        .default_output_config()
        .map_err(|err| format!("output device config error: {err}"))?;
    let channels = usize::from(default_config.channels().max(1));
    let sample_rate = default_config.sample_rate();
    shared.sample_rate.store(sample_rate, Ordering::Release);

    let config = cpal::StreamConfig {
        channels: default_config.channels(),
        sample_rate,
        buffer_size: cpal::BufferSize::Default,
    };

    let (playback_tx, mut playback_rx) = RingBuffer::<f32>::new(PLAYBACK_RING_SAMPLES);
    let cb_shared = Arc::clone(shared);
    let mut tap_tx = tap_tx;
    let mut current_gain = 0.0_f32;
    let mut seen_flush_gen = cb_shared.flush_gen.load(Ordering::Acquire);
    // The new ring is empty, so everything up to now counts as flushed.
    shared.flush_ack.store(seen_flush_gen, Ordering::Release);

    let stream = device
        .build_output_stream(
            config,
            move |output: &mut [f32], _| {
                // Real-time audio callback: zero locks, zero allocations.
                let flush_gen = cb_shared.flush_gen.load(Ordering::Acquire);
                if flush_gen != seen_flush_gen {
                    seen_flush_gen = flush_gen;
                    let avail = playback_rx.slots();
                    if avail > 0
                        && let Ok(chunk) = playback_rx.read_chunk(avail)
                    {
                        chunk.commit_all();
                    }
                    // Only now may the control thread write post-seek samples.
                    cb_shared.flush_ack.store(flush_gen, Ordering::Release);
                }

                let playing = cb_shared.playing.load(Ordering::Relaxed);
                let target_gain = if playing { cb_shared.volume() } else { 0.0 };
                let frames = output.len() / channels;

                if !playing && current_gain <= 1e-5 {
                    output.fill(0.0);
                    return;
                }

                let mut frames_consumed = 0_u64;
                for frame_idx in 0..frames {
                    // Smooth gain ramp to avoid clicks on play/pause/volume change.
                    if current_gain < target_gain {
                        current_gain = (current_gain + GAIN_RAMP_STEP).min(target_gain);
                    } else if current_gain > target_gain {
                        current_gain = (current_gain - GAIN_RAMP_STEP).max(target_gain);
                    }

                    let (l, r) = if playing && playback_rx.slots() >= 2 {
                        let s_l = playback_rx.pop().unwrap_or(0.0);
                        let s_r = playback_rx.pop().unwrap_or(0.0);
                        frames_consumed += 1;
                        (s_l, s_r)
                    } else {
                        (0.0, 0.0)
                    };

                    let out_l = l * current_gain;
                    let out_r = r * current_gain;
                    let base = frame_idx * channels;
                    if channels == 1 {
                        output[base] = f32::midpoint(out_l, out_r);
                    } else {
                        output[base] = out_l;
                        output[base + 1] = out_r;
                        for ch in 2..channels {
                            output[base + ch] = 0.0;
                        }
                    }

                    // Push pre-volume stereo samples into the visualizer tap so visuals
                    // stay lively even at low listening volume (drop if full).
                    if playing && tap_tx.slots() >= 2 {
                        let _ = tap_tx.push(l);
                        let _ = tap_tx.push(r);
                    }
                }

                // A seek or load during this callback reset the position, so
                // these frames belong to the old position and aren't counted.
                if frames_consumed > 0
                    && cb_shared.flush_gen.load(Ordering::Acquire) == seen_flush_gen
                {
                    cb_shared
                        .played_frames
                        .fetch_add(frames_consumed, Ordering::Relaxed);
                }
            },
            move |err| {
                eprintln!("overtone audio output stream error: {err}");
            },
            None,
        )
        .map_err(|err| format!("failed to build audio output stream: {err}"))?;

    stream
        .play()
        .map_err(|err| format!("failed to start audio output stream: {err}"))?;

    if let Ok(mut guard) = tap.lock() {
        guard.consumer = tap_rx;
        guard.dsp.reset();
    }

    Ok(ActiveStream {
        _stream: stream,
        playback_tx,
        sample_rate,
    })
}

fn audio_control_loop(
    cmd_rx: &mpsc::Receiver<EngineRequest>,
    shared: &Arc<SharedState>,
    tap: &Mutex<VisualizerTap>,
) {
    let mut active_stream: Option<ActiveStream> = None;
    let mut decoded: Option<Arc<RwLock<DecodedBuffer>>> = None;
    let mut decode_cancel: Option<Arc<AtomicBool>> = None;
    let mut read_cursor: usize = 0; // sample index (stereo interleaved, always even)

    loop {
        let timeout = if shared.playing.load(Ordering::Relaxed) {
            Duration::from_millis(3)
        } else {
            Duration::from_millis(25)
        };

        // Drain all pending commands before feeding more audio.
        match cmd_rx.recv_timeout(timeout) {
            Ok(first) => {
                for request in std::iter::once(first).chain(cmd_rx.try_iter()) {
                    let shutdown = handle_cmd(
                        request.command,
                        shared,
                        tap,
                        &mut active_stream,
                        &mut decoded,
                        &mut decode_cancel,
                        &mut read_cursor,
                    );
                    if let Some(reply) = request.reply {
                        let _ = reply.send(shared.snapshot());
                    }
                    if shutdown {
                        return;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }

        // Feed the lock-free playback ring from the decoded stereo buffer.
        if !shared.playing.load(Ordering::Relaxed) {
            continue;
        }
        let (Some(stream), Some(buf_arc)) = (active_stream.as_mut(), decoded.as_ref()) else {
            continue;
        };

        // Wait for the callback to flush pre-seek samples before writing new ones.
        if shared.flush_ack.load(Ordering::Acquire) != shared.flush_gen.load(Ordering::Acquire) {
            continue;
        }

        let free_slots = stream.playback_tx.slots() & !1;
        if free_slots == 0 {
            continue;
        }

        let Ok(buf) = buf_arc.read() else {
            continue;
        };

        let len = buf.len();
        let available = len.saturating_sub(read_cursor) & !1;
        let to_push = available.min(free_slots);
        if to_push > 0 {
            if let Ok(mut chunk) = stream.playback_tx.write_chunk(to_push) {
                let (first, second) = chunk.as_mut_slices();
                let first_len = first.len();
                buf.copy_to(read_cursor, first);
                buf.copy_to(read_cursor + first_len, second);
                chunk.commit_all();
                read_cursor += to_push;
            }
        } else if buf.finished && read_cursor >= len {
            // Play out everything decoded before reporting the end or a
            // decode error, waiting until the ring drains.
            let total_frames = (len / 2) as u64;
            if shared.played_frames.load(Ordering::Relaxed) + 256 >= total_frames {
                shared.playing.store(false, Ordering::Relaxed);
                if let Some(err) = &buf.error {
                    shared.set_error(Some(err.clone()));
                } else {
                    shared.ended.store(true, Ordering::Relaxed);
                }
            }
        }
    }
}

fn handle_cmd(
    cmd: EngineCmd,
    shared: &Arc<SharedState>,
    tap: &Mutex<VisualizerTap>,
    active_stream: &mut Option<ActiveStream>,
    decoded: &mut Option<Arc<RwLock<DecodedBuffer>>>,
    decode_cancel: &mut Option<Arc<AtomicBool>>,
    read_cursor: &mut usize,
) -> bool {
    match cmd {
        EngineCmd::Shutdown => {
            if let Some(cancel) = decode_cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            shared.playing.store(false, Ordering::Relaxed);
            true
        }
        EngineCmd::Stop => {
            if let Some(cancel) = decode_cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            shared.playing.store(false, Ordering::Relaxed);
            shared.played_frames.store(0, Ordering::Relaxed);
            shared.flush_gen.fetch_add(1, Ordering::AcqRel);
            *read_cursor = 0;
            false
        }
        EngineCmd::Play => {
            if decoded.is_some() {
                if shared.ended.swap(false, Ordering::Relaxed) {
                    *read_cursor = 0;
                    shared.played_frames.store(0, Ordering::Relaxed);
                    shared.flush_gen.fetch_add(1, Ordering::AcqRel);
                }
                shared.playing.store(true, Ordering::Relaxed);
            }
            false
        }
        EngineCmd::Pause => {
            shared.playing.store(false, Ordering::Relaxed);
            false
        }
        EngineCmd::Seek(seconds) => {
            let sr = f64::from(shared.sample_rate.load(Ordering::Relaxed).max(1));
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let target_frame = (seconds * sr).round().max(0.0) as u64;
            // Only clamp once the whole track is decoded: a seek beyond the
            // decoded part waits there for the decoder to catch up.
            let max_frame = decoded
                .as_ref()
                .and_then(|d| {
                    d.read()
                        .ok()
                        .filter(|b| b.finished)
                        .map(|b| (b.len() / 2) as u64)
                })
                .unwrap_or(target_frame);
            let clamped = target_frame.min(max_frame);
            #[allow(clippy::cast_possible_truncation)]
            {
                *read_cursor = (clamped as usize) * 2;
            }
            shared.played_frames.store(clamped, Ordering::Relaxed);
            shared.ended.store(false, Ordering::Relaxed);
            shared.flush_gen.fetch_add(1, Ordering::AcqRel);
            false
        }
        EngineCmd::Load { path, autoplay } => {
            // Stop previous decode immediately.
            if let Some(cancel) = decode_cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            *decoded = None;
            shared.playing.store(false, Ordering::Relaxed);
            shared.ended.store(false, Ordering::Relaxed);
            shared.played_frames.store(0, Ordering::Relaxed);
            shared.flush_gen.fetch_add(1, Ordering::AcqRel);
            *read_cursor = 0;

            // Lazily open the CoreAudio / cpal stream, retrying on every load
            // until it succeeds.
            if active_stream.is_none() {
                match open_output_stream(shared, tap) {
                    Ok(stream) => *active_stream = Some(stream),
                    Err(err) => {
                        shared.set_error(Some(err));
                        return false;
                    }
                }
            }

            let Some(stream) = active_stream.as_ref() else {
                shared.set_error(Some("audio output stream unavailable".into()));
                return false;
            };

            let target_sr = stream.sample_rate;
            let buf = Arc::new(RwLock::new(DecodedBuffer::new()));
            let cancel = Arc::new(AtomicBool::new(false));
            *decoded = Some(Arc::clone(&buf));
            *decode_cancel = Some(Arc::clone(&cancel));

            let bg_buf = Arc::clone(&buf);
            let bg_cancel = Arc::clone(&cancel);
            let bg_shared = Arc::clone(shared);

            let _ = thread::Builder::new()
                .name("overtone-decode".into())
                .spawn(move || {
                    decode_into_buffer(&path, target_sr, &bg_buf, &bg_cancel, &bg_shared);
                });

            if autoplay {
                shared.playing.store(true, Ordering::Relaxed);
            }
            false
        }
    }
}

fn open_source(path: &Path) -> Result<Source, AudioError> {
    match Decoder::open(path) {
        Ok(d) => Ok(Source::Symphonia(d)),
        Err(AudioError::UnsupportedCodec { .. }) => {
            let ffmpeg = overtone_ffmpeg::Ffmpeg::locate().map_err(|err| AudioError::Decode {
                path: path.to_path_buf(),
                message: err.to_string(),
            })?;
            Source::ffmpeg(&ffmpeg, path)
        }
        Err(err) => Err(err),
    }
}

fn decode_into_buffer(
    path: &Path,
    target_sr: u32,
    buf: &Arc<RwLock<DecodedBuffer>>,
    cancel: &Arc<AtomicBool>,
    shared: &Arc<SharedState>,
) {
    let mut source = match open_source(path) {
        Ok(s) => s,
        Err(err) => {
            if let Ok(mut guard) = buf.write() {
                guard.error = Some(err.to_string());
                guard.finished = true;
            }
            return;
        }
    };

    let mut resampler = StereoResampler::new(source.info().sample_rate_hz.max(1), target_sr);
    let mut local_chunk = Vec::with_capacity(16_384);

    loop {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        match source.next_block() {
            Ok(Some(block)) => {
                if block.sample_rate > 0 {
                    resampler.set_source_rate(block.sample_rate);
                }
                local_chunk.clear();
                resampler.push_interleaved(block.samples, block.channels, &mut local_chunk);
                if !local_chunk.is_empty()
                    && let Ok(mut guard) = buf.write()
                {
                    guard.extend(&local_chunk);
                }
            }
            Ok(None) => {
                if let Ok(mut guard) = buf.write() {
                    guard.finished = true;
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let actual_ms = ((guard.len() as f64 / 2.0) / f64::from(target_sr.max(1))
                        * 1000.0)
                        .round() as u64;
                    if actual_ms > 0 {
                        shared.duration_ms.store(actual_ms, Ordering::Relaxed);
                    }
                }
                return;
            }
            Err(err) => {
                if let Ok(mut guard) = buf.write() {
                    guard.error = Some(err.to_string());
                    guard.finished = true;
                }
                return;
            }
        }
    }
}

/// Fast, stateful linear stereo resampler so 44.1 kHz, 48 kHz, 88.2 kHz, and
/// 96 kHz tracks all play at exact pitch on any CoreAudio output device.
struct StereoResampler {
    src_rate: u32,
    dst_rate: u32,
    frac: f64,
    prev_l: f32,
    prev_r: f32,
    has_prev: bool,
}

impl StereoResampler {
    fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self {
            src_rate: src_rate.max(1),
            dst_rate: dst_rate.max(1),
            frac: 0.0,
            prev_l: 0.0,
            prev_r: 0.0,
            has_prev: false,
        }
    }

    fn set_source_rate(&mut self, src_rate: u32) {
        if src_rate > 0 {
            self.src_rate = src_rate;
        }
    }

    fn push_interleaved(&mut self, input: &[f32], channels: usize, out: &mut Vec<f32>) {
        if channels == 0 || input.len() < channels {
            return;
        }
        let frames = input.len() / channels;

        // Fast path: sample rates already match.
        if self.src_rate == self.dst_rate {
            out.reserve(frames * 2);
            if channels == 2 {
                out.extend_from_slice(&input[..frames * 2]);
            } else if channels == 1 {
                for &s in &input[..frames] {
                    out.push(s);
                    out.push(s);
                }
            } else {
                for f in 0..frames {
                    let base = f * channels;
                    out.push(input[base]);
                    out.push(input[base + 1]);
                }
            }
            return;
        }

        let step = f64::from(self.src_rate) / f64::from(self.dst_rate);
        let sample_at = |idx: usize| -> (f32, f32) {
            let base = idx * channels;
            if channels == 1 {
                let s = input[base];
                (s, s)
            } else {
                (input[base], input[base + 1])
            }
        };

        if !self.has_prev {
            let (l, r) = sample_at(0);
            self.prev_l = l;
            self.prev_r = r;
            self.has_prev = true;
        }

        // Virtual stream: index -1 is (prev_l, prev_r), 0..frames are `input`.
        while self.frac < (frames as f64) {
            #[allow(clippy::cast_possible_truncation)]
            let pos = self.frac.floor() as isize;
            #[allow(clippy::cast_possible_truncation)]
            let t = (self.frac - (pos as f64)) as f32;
            let (l0, r0) = if pos < 0 {
                (self.prev_l, self.prev_r)
            } else {
                #[allow(clippy::cast_sign_loss)]
                sample_at((pos as usize).min(frames - 1))
            };
            #[allow(clippy::cast_sign_loss)]
            let (l1, r1) = sample_at(((pos + 1).max(0) as usize).min(frames - 1));
            out.push(l0 + (l1 - l0) * t);
            out.push(r0 + (r1 - r0) * t);
            self.frac += step;
        }

        let (last_l, last_r) = sample_at(frames - 1);
        self.prev_l = last_l;
        self.prev_r = last_r;
        self.frac -= frames as f64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_replies_after_the_command_is_applied() {
        let engine = PlaybackEngine::new();
        engine.shared.playing.store(true, Ordering::Relaxed);
        assert!(!engine.pause().playing);
        assert!((engine.seek(2.0).position_sec - 2.0).abs() < 1e-9);
    }

    #[test]
    fn decoded_buffer_copies_across_chunk_boundaries() {
        let mut buf = DecodedBuffer::new();
        #[allow(clippy::cast_precision_loss)]
        let samples: Vec<f32> = (0..CHUNK_SAMPLES * 2 + 10).map(|i| i as f32).collect();
        // Append in odd-sized pieces so chunks fill unevenly.
        for piece in samples.chunks(7_777) {
            buf.extend(piece);
        }
        assert_eq!(buf.len(), samples.len());
        assert!(buf.chunks.iter().all(|c| c.capacity() == CHUNK_SAMPLES));
        let start = CHUNK_SAMPLES - 3;
        let mut out = vec![0.0; CHUNK_SAMPLES + 8];
        buf.copy_to(start, &mut out);
        assert_eq!(out, samples[start..start + out.len()]);
    }

    #[test]
    fn seek_before_decoding_keeps_its_target() {
        let engine = PlaybackEngine::new();
        assert!((engine.seek(120.0).position_sec - 120.0).abs() < 1e-9);
    }

    #[test]
    fn resampler_preserves_length_ratio() {
        let mut r = StereoResampler::new(44_100, 48_000);
        let input = vec![0.5_f32; 44_100 * 2]; // 1 second stereo @ 44.1 kHz
        let mut out = Vec::new();
        r.push_interleaved(&input, 2, &mut out);
        let out_frames = out.len() / 2;
        assert!(
            (47_990..=48_010).contains(&out_frames),
            "expected ~48000 frames, got {out_frames}"
        );
    }
}
