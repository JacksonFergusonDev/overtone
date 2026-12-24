//! Native Rust audio playback engine built on `cpal` + `rtrb` + `symphonia`.
//!
//! Architecture:
//! - The real-time `cpal` output callback is 100% lock-free and allocation-free.
//!   It reads interleaved stereo `f32` samples from an `rtrb::Consumer<f32>`,
//!   applies click-free smoothed volume/pause gain, and mirrors the exact played
//!   samples into a second `rtrb::Producer<f32>` tap for [`VisualizerDsp`].
//! - A dedicated audio-control thread owns the `cpal::Stream` (which is `!Send`
//!   on some targets) and feeds `playback_ring` from the current decode session.
//! - A background decode thread streams blocks out of Overtone's existing
//!   `Decoder` (`symphonia`, with `overtone-ffmpeg` fallback), mixes it down
//!   to stereo and resamples it to the output device rate with a sinc filter
//!   (see [`crate::resample`]), and keeps at most [`DECODE_AHEAD_SAMPLES`] decoded
//!   ahead of playback, so memory stays at a few MB however long the track is.
//!   Like mpv (which IINA plays through), a seek reopens decoding at the
//!   container position and decodes forward to the exact sample, instead of
//!   holding the whole track decoded in memory.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use overtone_model::{DoubleLiveControls, DoublePlaybackState, OutputDevice, PlaybackState};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::AudioError;
use crate::analysis::decode::Decoder;
use crate::analysis::source::Source;
use crate::double::{DoubleMixer, DoubleSession};
use crate::resample::{StereoResampler, downmix_to_stereo};
use crate::visualizer::VisualizerDsp;

/// ~340 ms of stereo f32 at 48 kHz (must be even).
const PLAYBACK_RING_SAMPLES: usize = 32_768;
/// Target lookahead buffered in `playback_ring` for Quick Double (~42 ms)
/// so live bass swaps (`X`), solos (`A`/`B`), and micro-nudges respond almost immediately
/// while preserving enough headroom at high sample rates (96–192 kHz).
const DOUBLE_TARGET_BUFFERED_SEC: f64 = 0.042;
/// ~340 ms of stereo f32 tap buffer for the visualizer.
const TAP_RING_SAMPLES: usize = 32_768;
/// Smoothing step per stereo frame for click-free play/pause/volume (~2.6 ms at 48 kHz).
const GAIN_RAMP_STEP: f32 = 1.0 / 128.0;
/// Decoded audio buffered ahead of playback: ~5.5 s of stereo f32 at 48 kHz
/// (2 MiB, must be even). Decoding runs far faster than real time, so this
/// only has to cover scheduling hiccups, not the whole track.
const DECODE_AHEAD_SAMPLES: usize = 1 << 19;
/// How long the decode thread waits for room in a full decode-ahead ring.
const DECODE_BACKOFF: Duration = Duration::from_millis(5);
/// How long the output stream keeps running after playback pauses or ends.
/// A running stream keeps the Mac from idle sleep, so it closes after this;
/// until then, resuming is instant and Bluetooth headphones, which take a
/// moment to wake, don't clip the first second.
const IDLE_RELEASE: Duration = Duration::from_secs(45);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransportMode {
    Single,
    Double,
}

#[derive(Debug)]
enum EngineCmd {
    Load {
        path: PathBuf,
        autoplay: bool,
        start_sec: f64,
    },
    LoadDouble {
        session: Box<DoubleSession>,
        start_sec: f64,
        autoplay: bool,
    },
    SetDoubleControls(DoubleLiveControls),
    Play(TransportMode),
    Pause(TransportMode),
    Seek(TransportMode, f64),
    /// Plays through the device with this id, or the system default.
    SetDevice(Option<String>),
    Stop(TransportMode),
    Shutdown,
}

struct EngineRequest {
    command: EngineCmd,
    reply: Option<mpsc::Sender<PlaybackState>>,
}

struct SharedState {
    playing: AtomicBool,
    ended: AtomicBool,
    double_active: AtomicBool,
    double_drop_ms: AtomicU64,
    double_controls: Mutex<DoubleLiveControls>,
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
    /// Set by the stream's error callback when the output device went away
    /// with no default to fall back to. cpal reroutes to a new default on its
    /// own (like mpv's `audio-device=auto` in IINA); this is the case it can't.
    stream_lost: AtomicBool,
    /// Set by the stream's error callback when the stream has to be opened
    /// again but the device is still there, for example after another app
    /// changed its sample rate.
    stream_stale: AtomicBool,
    error: Mutex<Option<String>>,
}

impl SharedState {
    fn new() -> Self {
        Self {
            playing: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            double_active: AtomicBool::new(false),
            double_drop_ms: AtomicU64::new(0),
            double_controls: Mutex::new(DoubleLiveControls::default()),
            volume_bits: AtomicU32::new(0.8_f32.to_bits()),
            played_frames: AtomicU64::new(0),
            sample_rate: AtomicU32::new(48_000),
            duration_ms: AtomicU64::new(0),
            flush_gen: AtomicU64::new(0),
            flush_ack: AtomicU64::new(0),
            stream_lost: AtomicBool::new(false),
            stream_stale: AtomicBool::new(false),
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

    fn note_stream_error(&self, kind: cpal::ErrorKind) {
        match kind {
            // CoreAudio reports a changed sample rate this way. Elsewhere it
            // can mean the audio server failed, where reopening at once could
            // fail over and over.
            cpal::ErrorKind::StreamInvalidated if cfg!(target_os = "macos") => {
                self.stream_stale.store(true, Ordering::Release);
            }
            cpal::ErrorKind::StreamInvalidated | cpal::ErrorKind::DeviceNotAvailable => {
                self.stream_lost.store(true, Ordering::Release);
            }
            _ => {}
        }
    }

    fn raw_snapshot(&self) -> PlaybackState {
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

    fn snapshot(&self) -> PlaybackState {
        if self.double_active.load(Ordering::Acquire) {
            // While Quick Double owns the engine, single-track transport reports idle
            // so the single-track player bar never mistakes a finished audition window
            // for the end of a library track.
            return PlaybackState {
                playing: false,
                position_sec: 0.0,
                duration_sec: 0.0,
                volume: self.volume(),
                ended: false,
                error: None,
            };
        }
        self.raw_snapshot()
    }

    fn double_snapshot(&self) -> DoublePlaybackState {
        let active = self.double_active.load(Ordering::Acquire);
        let controls = self
            .double_controls
            .lock()
            .map_or_else(|_| DoubleLiveControls::default(), |g| *g);
        if !active {
            return DoublePlaybackState {
                active: false,
                playing: false,
                position_sec: 0.0,
                duration_sec: 0.0,
                drop_sec: 0.0,
                ended: false,
                transition: controls.transition,
                bass_owner: controls.bass_owner,
                solo: controls.solo,
                nudge_ms: controls.nudge_ms,
                bar_offset_b: controls.bar_offset_b,
                error: None,
            };
        }
        let raw = self.raw_snapshot();
        let drop_sec = (self.double_drop_ms.load(Ordering::Relaxed) as f64) / 1000.0;
        DoublePlaybackState {
            active: true,
            playing: raw.playing,
            position_sec: raw.position_sec,
            duration_sec: raw.duration_sec,
            drop_sec,
            ended: raw.ended,
            transition: controls.transition,
            bass_owner: controls.bass_owner,
            solo: controls.solo,
            nudge_ms: controls.nudge_ms,
            bar_offset_b: controls.bar_offset_b,
            error: raw.error,
        }
    }
}

/// What a decode thread reports back to the control thread.
#[derive(Default)]
struct DecodeStatus {
    /// Stereo frames written to the session's ring so far.
    produced_frames: AtomicU64,
    /// Set (after the last write) when the stream ended or failed.
    finished: AtomicBool,
    error: Mutex<Option<String>>,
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
struct DecodeSession {
    consumer: Consumer<f32>,
    status: Arc<DecodeStatus>,
    cancel: Arc<AtomicBool>,
    /// The output frame the session's first sample plays at.
    start_frame: u64,
}

impl DecodeSession {
    fn start(path: &Path, start_frame: u64, target_sr: u32) -> Self {
        Self::start_with_capacity(path, start_frame, target_sr, DECODE_AHEAD_SAMPLES)
    }

    fn start_with_capacity(path: &Path, start_frame: u64, target_sr: u32, capacity: usize) -> Self {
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
    fn end_frame(&self) -> Option<u64> {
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
        self.load_at(path, autoplay, duration_hint_sec, 0.0)
    }

    pub fn load_at(
        &self,
        path: PathBuf,
        autoplay: bool,
        duration_hint_sec: f64,
        start_sec: f64,
    ) -> PlaybackState {
        self.shared.set_error(None);
        self.shared.ended.store(false, Ordering::Relaxed);
        // 0 means unknown, so a track without a hint never shows the last one's length.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let ms = if duration_hint_sec.is_finite() && duration_hint_sec > 0.0 {
            (duration_hint_sec * 1000.0).round() as u64
        } else {
            0
        };
        self.shared.duration_ms.store(ms, Ordering::Relaxed);
        self.request_state(EngineCmd::Load {
            path,
            autoplay,
            start_sec,
        })
    }

    pub fn play(&self) -> PlaybackState {
        self.request_state(EngineCmd::Play(TransportMode::Single))
    }

    pub fn pause(&self) -> PlaybackState {
        self.request_state(EngineCmd::Pause(TransportMode::Single))
    }

    pub fn seek(&self, seconds: f64) -> PlaybackState {
        if seconds.is_finite() {
            return self.request_state(EngineCmd::Seek(TransportMode::Single, seconds.max(0.0)));
        }
        self.state()
    }

    pub fn stop(&self) {
        self.send(EngineCmd::Stop(TransportMode::Single));
    }

    pub fn set_volume(&self, volume: f32) {
        self.shared.set_volume(volume);
    }

    /// Plays through the output device with `id` from now on, or the system
    /// default with `None`. A playing track moves to it at once. While the
    /// device is disconnected, playback uses the default.
    pub fn set_output_device(&self, id: Option<String>) -> PlaybackState {
        self.request_state(EngineCmd::SetDevice(id))
    }

    pub fn state(&self) -> PlaybackState {
        self.shared.snapshot()
    }

    /// Loads a prepared Quick Double two-deck session into the engine at `start_sec`.
    /// While a single track is playing it keeps the engine, and the returned
    /// state isn't active.
    pub fn load_double(
        &self,
        session: DoubleSession,
        start_sec: f64,
        autoplay: bool,
    ) -> DoublePlaybackState {
        self.shared.set_error(None);
        self.shared.ended.store(false, Ordering::Relaxed);
        let _ = self.request_state(EngineCmd::LoadDouble {
            session: Box::new(session),
            start_sec: if start_sec.is_finite() {
                start_sec.max(0.0)
            } else {
                0.0
            },
            autoplay,
        });
        self.double_state()
    }

    /// Updates Quick Double's live mixer controls (`transition`, `bass_owner`, `solo`,
    /// `nudge_ms`, `bar_offset_b`) without interrupting playback.
    pub fn set_double_controls(&self, controls: DoubleLiveControls) -> DoublePlaybackState {
        let _ = self.request_state(EngineCmd::SetDoubleControls(controls));
        self.double_state()
    }

    pub fn double_play(&self) -> DoublePlaybackState {
        let _ = self.request_state(EngineCmd::Play(TransportMode::Double));
        self.double_state()
    }

    pub fn double_pause(&self) -> DoublePlaybackState {
        let _ = self.request_state(EngineCmd::Pause(TransportMode::Double));
        self.double_state()
    }

    pub fn double_seek(&self, seconds: f64) -> DoublePlaybackState {
        if seconds.is_finite() {
            let _ = self.request_state(EngineCmd::Seek(TransportMode::Double, seconds.max(0.0)));
        }
        self.double_state()
    }

    pub fn double_stop(&self) -> DoublePlaybackState {
        let _ = self.request_state(EngineCmd::Stop(TransportMode::Double));
        self.double_state()
    }

    pub fn double_state(&self) -> DoublePlaybackState {
        self.shared.double_snapshot()
    }

    /// Drains newly played audio from the lock-free visualizer tap, runs
    /// `realfft` NEON DSP, and returns the packed binary frame (`FRAME_BYTES`).
    pub fn visualizer_frame(&self) -> Vec<u8> {
        let state = self.shared.raw_snapshot();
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

/// The connected output devices, and the system default's id.
pub fn output_devices() -> (Vec<OutputDevice>, Option<String>) {
    let host = cpal::default_host();
    let default_id = host
        .default_output_device()
        .and_then(|device| device.id().ok())
        .map(|id| id.to_string());
    let Ok(devices) = host.output_devices() else {
        return (Vec::new(), default_id);
    };
    let devices = devices
        .filter_map(|device| {
            let id = device.id().ok()?.to_string();
            let name = device
                .description()
                .map_or_else(|_| id.clone(), |d| d.name().to_string());
            Some(OutputDevice { id, name })
        })
        .collect();
    (devices, default_id)
}

/// The device with `id` if it's connected, else the system default.
fn output_device(host: &cpal::Host, id: Option<&str>) -> Option<cpal::Device> {
    id.and_then(|id| id.parse::<cpal::DeviceId>().ok())
        .and_then(|id| host.device_by_id(&id))
        .or_else(|| host.default_output_device())
}

struct ActiveStream {
    _stream: cpal::Stream,
    playback_tx: Producer<f32>,
    sample_rate: u32,
}

/// Opens the chosen output device (or the default, if none is chosen or it's
/// disconnected) with a fresh visualizer tap, handing the tap's consumer to
/// `tap` only once the stream is running. A failure loses nothing, so the
/// next load simply tries again. The caller moves the position to the new
/// stream's rate with [`adopt_rate`].
fn open_output_stream(
    shared: &Arc<SharedState>,
    tap: &Mutex<VisualizerTap>,
    device_id: Option<&str>,
) -> Result<ActiveStream, String> {
    let (tap_tx, tap_rx) = RingBuffer::<f32>::new(TAP_RING_SAMPLES);
    let host = cpal::default_host();
    let device = output_device(&host, device_id)
        .ok_or_else(|| "no audio output device available".to_string())?;
    let default_config = device
        .default_output_config()
        .map_err(|err| format!("output device config error: {err}"))?;
    let channels = usize::from(default_config.channels().max(1));
    let sample_rate = default_config.sample_rate();

    let config = cpal::StreamConfig {
        channels: default_config.channels(),
        sample_rate,
        buffer_size: cpal::BufferSize::Default,
    };

    let (playback_tx, mut playback_rx) = RingBuffer::<f32>::new(PLAYBACK_RING_SAMPLES);
    let cb_shared = Arc::clone(shared);
    let err_shared = Arc::clone(shared);
    shared.stream_lost.store(false, Ordering::Release);
    shared.stream_stale.store(false, Ordering::Release);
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
                let frames_consumed = render_output(
                    output,
                    channels,
                    playing,
                    cb_shared.volume(),
                    &mut current_gain,
                    &mut playback_rx,
                    &mut tap_tx,
                );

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
            move |err: cpal::Error| {
                log::warn!("audio output stream error: {err}");
                err_shared.note_stream_error(err.kind());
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

/// Fills one output buffer from the playback ring, ramping the gain so that
/// play, pause, and volume changes don't click. Returns the stereo frames it
/// took from the ring. Runs in the audio callback: no locks, no allocations.
fn render_output(
    output: &mut [f32],
    channels: usize,
    playing: bool,
    volume: f32,
    current_gain: &mut f32,
    playback_rx: &mut Consumer<f32>,
    tap_tx: &mut Producer<f32>,
) -> u64 {
    let target_gain = if playing {
        perceptual_gain(volume)
    } else {
        0.0
    };
    if !playing && *current_gain <= 1e-5 {
        output.fill(0.0);
        return 0;
    }

    let mut frames_consumed = 0_u64;
    for frame in output.chunks_mut(channels) {
        if *current_gain < target_gain {
            *current_gain = (*current_gain + GAIN_RAMP_STEP).min(target_gain);
        } else if *current_gain > target_gain {
            *current_gain = (*current_gain - GAIN_RAMP_STEP).max(target_gain);
        }

        // After a pause, the music keeps coming until the fade reaches zero.
        let audible = playing || *current_gain > 0.0;
        let (l, r) = if audible && playback_rx.slots() >= 2 {
            let s_l = playback_rx.pop().unwrap_or(0.0);
            let s_r = playback_rx.pop().unwrap_or(0.0);
            frames_consumed += 1;
            (s_l, s_r)
        } else {
            (0.0, 0.0)
        };

        let out_l = l * *current_gain;
        let out_r = r * *current_gain;
        frame.fill(0.0);
        if let [left, right, ..] = frame {
            *left = out_l;
            *right = out_r;
        } else {
            frame[0] = f32::midpoint(out_l, out_r);
        }

        // Push pre-volume stereo samples into the visualizer tap so visuals
        // stay lively even at low listening volume (drop if full).
        if audible && tap_tx.slots() >= 2 {
            let _ = tap_tx.push(l);
            let _ = tap_tx.push(r);
        }
    }
    frames_consumed
}

/// Gain for a volume slider position: a cubic curve, as mpv (which IINA
/// plays through) uses, so equal slider steps sound like equal changes in
/// loudness. Half way is about -18 dB rather than linear gain's -6 dB.
fn perceptual_gain(volume: f32) -> f32 {
    volume * volume * volume
}

/// What the control thread is playing.
#[derive(Default)]
struct Transport {
    track: Option<PathBuf>,
    /// The chosen output device's id, or `None` for the system default.
    device: Option<String>,
    session: Option<DecodeSession>,
    /// Output frame to (re)start decoding at once this batch of commands is
    /// handled, so a burst of seeks while scrubbing opens the file once.
    pending_start: Option<u64>,
    /// Active Quick Double in-memory two-deck mixer, mutually exclusive with `track`/`session`.
    double: Option<DoubleMixer>,
    double_scratch: Vec<f32>,
}

/// Tracks how long playback has been stopped, to close an idle stream.
#[derive(Debug, Default)]
struct IdleTimer {
    since: Option<Instant>,
}

impl IdleTimer {
    /// Whether an open stream has been idle for `IDLE_RELEASE` as of `now`.
    fn expired(&mut self, playing: bool, now: Instant) -> bool {
        if playing {
            self.since = None;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        now.duration_since(since) >= IDLE_RELEASE
    }
}

fn audio_control_loop(
    cmd_rx: &mpsc::Receiver<EngineRequest>,
    shared: &Arc<SharedState>,
    tap: &Mutex<VisualizerTap>,
) {
    let mut active_stream: Option<ActiveStream> = None;
    let mut transport = Transport::default();
    let mut idle = IdleTimer::default();

    loop {
        let timeout = if shared.playing.load(Ordering::Relaxed) {
            Duration::from_millis(3)
        } else {
            Duration::from_millis(25)
        };

        // Drain all pending commands before feeding more audio. Replies go
        // out after the batch, once any new decode session has started.
        let mut replies = Vec::new();
        match cmd_rx.recv_timeout(timeout) {
            Ok(first) => {
                for request in std::iter::once(first).chain(cmd_rx.try_iter()) {
                    let shutdown = handle_cmd(
                        request.command,
                        shared,
                        tap,
                        &mut active_stream,
                        &mut transport,
                    );
                    if shutdown {
                        return;
                    }
                    replies.extend(request.reply);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        if shared.stream_lost.swap(false, Ordering::AcqRel) && active_stream.is_some() {
            // Drop the dead stream and pause where we are; the next play
            // reopens output on whatever device is the default by then.
            active_stream = None;
            shared.playing.store(false, Ordering::Relaxed);
            shared.set_error(Some("The audio output device was disconnected".into()));
            let frame = shared.played_frames.load(Ordering::Relaxed);
            restart_at(frame, shared, &mut transport);
        }
        if shared.stream_stale.swap(false, Ordering::AcqRel) && active_stream.is_some() {
            active_stream = None;
            restart_output(shared, tap, &mut active_stream, &mut transport);
        }
        let playing = shared.playing.load(Ordering::Relaxed);
        if active_stream.is_none() {
            idle = IdleTimer::default();
        } else if idle.expired(playing, Instant::now()) {
            // Close the idle stream so the Mac can sleep. Play and load
            // reopen it, at the same position, on the current default device.
            active_stream = None;
            let frame = shared.played_frames.load(Ordering::Relaxed);
            restart_at(frame, shared, &mut transport);
        }
        if let Some(start_frame) = transport.pending_start.take()
            && let (Some(path), Some(stream)) = (transport.track.as_ref(), active_stream.as_ref())
        {
            transport.session = Some(DecodeSession::start(path, start_frame, stream.sample_rate));
        }
        for reply in replies {
            let _ = reply.send(shared.snapshot());
        }

        // Feed the lock-free playback ring from the active source (Quick Double mixer or single-track decode ring).
        if !shared.playing.load(Ordering::Relaxed) {
            continue;
        }
        let Some(stream) = active_stream.as_mut() else {
            continue;
        };

        // Wait for the callback to flush pre-seek samples before writing new ones.
        if shared.flush_ack.load(Ordering::Acquire) != shared.flush_gen.load(Ordering::Acquire) {
            continue;
        }

        if let Some(mixer) = transport.double.as_mut() {
            if mixer.output_sample_rate() != stream.sample_rate {
                mixer.set_output_sample_rate(stream.sample_rate);
            }
            let free_ring = stream.playback_tx.slots() & !1;
            let queued = PLAYBACK_RING_SAMPLES.saturating_sub(stream.playback_tx.slots());
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let max_buffered = (((DOUBLE_TARGET_BUFFERED_SEC
                * f64::from(stream.sample_rate.max(8_000)))
            .round() as usize)
                * 2)
            .clamp(2_048, PLAYBACK_RING_SAMPLES)
                & !1;
            let room = max_buffered.saturating_sub(queued) & !1;
            let want_samples = free_ring.min(room);
            if want_samples >= 2 && !mixer.is_finished() {
                transport.double_scratch.clear();
                let frames_rendered =
                    mixer.render_frames(want_samples / 2, &mut transport.double_scratch);
                let samples_rendered = frames_rendered * 2;
                if samples_rendered > 0
                    && let Ok(mut out) = stream.playback_tx.write_chunk(samples_rendered)
                {
                    let (out_a, out_b) = out.as_mut_slices();
                    let split = out_a.len();
                    out_a.copy_from_slice(&transport.double_scratch[..split]);
                    out_b.copy_from_slice(&transport.double_scratch[split..samples_rendered]);
                    out.commit_all();
                }
            } else if mixer.is_finished()
                && shared.played_frames.load(Ordering::Relaxed) + 256 >= mixer.total_output_frames()
            {
                shared.playing.store(false, Ordering::Relaxed);
                shared.ended.store(true, Ordering::Relaxed);
            }
            continue;
        }

        let Some(session) = transport.session.as_mut() else {
            continue;
        };

        let free_slots = stream.playback_tx.slots() & !1;
        let available = session.consumer.slots() & !1;
        let to_push = available.min(free_slots);
        if to_push > 0 {
            if let (Ok(mut out), Ok(input)) = (
                stream.playback_tx.write_chunk(to_push),
                session.consumer.read_chunk(to_push),
            ) {
                let (out_a, out_b) = out.as_mut_slices();
                let (in_a, in_b) = input.as_slices();
                for (dst, src) in out_a.iter_mut().chain(out_b).zip(in_a.iter().chain(in_b)) {
                    *dst = *src;
                }
                input.commit_all();
                out.commit_all();
            }
        } else if available == 0
            && let Some(end_frame) = session.end_frame()
        {
            // Play out everything decoded before reporting the end or a
            // decode error, waiting until the playback ring drains.
            if shared.played_frames.load(Ordering::Relaxed) + 256 >= end_frame {
                shared.playing.store(false, Ordering::Relaxed);
                let error = session.status.error.lock().ok().and_then(|e| e.clone());
                if let Some(err) = error {
                    shared.set_error(Some(err));
                } else {
                    shared.ended.store(true, Ordering::Relaxed);
                    let sr = f64::from(stream.sample_rate.max(1));
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let actual_ms = ((end_frame as f64) / sr * 1000.0).round() as u64;
                    if end_frame > session.start_frame {
                        shared.duration_ms.store(actual_ms, Ordering::Relaxed);
                    }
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
    transport: &mut Transport,
) -> bool {
    match cmd {
        EngineCmd::Shutdown => {
            *transport = Transport::default();
            shared.playing.store(false, Ordering::Relaxed);
            true
        }
        EngineCmd::Stop(mode) => {
            let matches_mode = match mode {
                TransportMode::Single => transport.double.is_none(),
                TransportMode::Double => transport.double.is_some(),
            };
            if matches_mode {
                *transport = Transport {
                    device: transport.device.take(),
                    ..Transport::default()
                };
                shared.double_active.store(false, Ordering::Release);
                shared.playing.store(false, Ordering::Relaxed);
                shared.ended.store(false, Ordering::Relaxed);
                shared.played_frames.store(0, Ordering::Relaxed);
                shared.flush_gen.fetch_add(1, Ordering::AcqRel);
            }
            false
        }
        EngineCmd::Play(mode) => {
            let matches_mode = match mode {
                TransportMode::Single => transport.track.is_some() && transport.double.is_none(),
                TransportMode::Double => transport.double.is_some(),
            };
            if matches_mode {
                if active_stream.is_none() && !reopen_stream(shared, tap, active_stream, transport)
                {
                    return false;
                }
                if shared.ended.swap(false, Ordering::Relaxed) {
                    restart_at(0, shared, transport);
                }
                shared.playing.store(true, Ordering::Relaxed);
            }
            false
        }
        EngineCmd::SetDevice(id) => {
            if transport.device != id {
                transport.device = id;
                if active_stream.is_some() {
                    // Close the old device's stream. A playing track moves
                    // to the new one at once; a paused one when it resumes.
                    *active_stream = None;
                    restart_output(shared, tap, active_stream, transport);
                }
            }
            false
        }
        EngineCmd::Pause(mode) => {
            let matches_mode = match mode {
                TransportMode::Single => transport.double.is_none(),
                TransportMode::Double => transport.double.is_some(),
            };
            if matches_mode {
                shared.playing.store(false, Ordering::Relaxed);
            }
            false
        }
        EngineCmd::Seek(mode, seconds) => {
            let matches_mode = match mode {
                TransportMode::Single => transport.double.is_none(),
                TransportMode::Double => transport.double.is_some(),
            };
            if matches_mode {
                let sr = f64::from(shared.sample_rate.load(Ordering::Relaxed).max(1));
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let target_frame = (seconds * sr).round().max(0.0) as u64;
                shared.ended.store(false, Ordering::Relaxed);
                restart_at(target_frame, shared, transport);
            }
            false
        }
        EngineCmd::Load {
            path,
            autoplay,
            start_sec,
        } => {
            *transport = Transport {
                device: transport.device.take(),
                ..Transport::default()
            };
            shared.double_active.store(false, Ordering::Release);
            shared.playing.store(false, Ordering::Relaxed);
            shared.ended.store(false, Ordering::Relaxed);
            shared.played_frames.store(0, Ordering::Relaxed);
            shared.flush_gen.fetch_add(1, Ordering::AcqRel);

            // Lazily open the CoreAudio / cpal stream, retrying on every load
            // until it succeeds.
            if active_stream.is_none() {
                match open_output_stream(shared, tap, transport.device.as_deref()) {
                    Ok(stream) => {
                        adopt_rate(shared, stream.sample_rate);
                        *active_stream = Some(stream);
                    }
                    Err(err) => {
                        shared.set_error(Some(err));
                        return false;
                    }
                }
            }

            let sample_rate = f64::from(shared.sample_rate.load(Ordering::Relaxed));
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let start_frame = (start_sec * sample_rate).round().max(0.0) as u64;
            shared.played_frames.store(start_frame, Ordering::Relaxed);
            transport.track = Some(path);
            transport.pending_start = Some(start_frame);
            if autoplay {
                shared.playing.store(true, Ordering::Relaxed);
            }
            false
        }
        EngineCmd::LoadDouble {
            session,
            start_sec,
            autoplay,
        } => {
            // Preparing a double never cuts off a playing track: the caller
            // pauses it first when you press play on the double.
            if transport.double.is_none() && shared.playing.load(Ordering::Relaxed) {
                return false;
            }
            *transport = Transport {
                device: transport.device.take(),
                ..Transport::default()
            };
            shared.playing.store(false, Ordering::Relaxed);
            shared.ended.store(false, Ordering::Relaxed);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let dur_ms = (session.duration_sec() * 1000.0).round() as u64;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let drop_ms = (session.drop_sec() * 1000.0).round() as u64;
            shared.duration_ms.store(dur_ms, Ordering::Relaxed);
            shared.double_drop_ms.store(drop_ms, Ordering::Relaxed);
            if let Ok(mut guard) = shared.double_controls.lock() {
                *guard = session.initial_controls.sanitized();
            }
            shared.double_active.store(true, Ordering::Release);

            if active_stream.is_none() {
                match open_output_stream(shared, tap, transport.device.as_deref()) {
                    Ok(stream) => {
                        adopt_rate(shared, stream.sample_rate);
                        *active_stream = Some(stream);
                    }
                    Err(err) => {
                        // Still instantiate the mixer at the fallback rate so transport state,
                        // seeks, and control updates stay testable on headless runners.
                        let sr = shared.sample_rate.load(Ordering::Relaxed).max(8_000);
                        let mut mixer = DoubleMixer::new(*session, sr);
                        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                        let start_frame = (start_sec * f64::from(sr)).round() as u64;
                        mixer.seek_output_frame(start_frame);
                        shared
                            .played_frames
                            .store(mixer.cursor_output_frames(), Ordering::Relaxed);
                        shared.flush_gen.fetch_add(1, Ordering::AcqRel);
                        transport.double = Some(mixer);
                        shared.set_error(Some(err));
                        return false;
                    }
                }
            }

            let sr = active_stream
                .as_ref()
                .map_or_else(
                    || shared.sample_rate.load(Ordering::Relaxed),
                    |s| s.sample_rate,
                )
                .max(8_000);
            let mut mixer = DoubleMixer::new(*session, sr);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let start_frame = (start_sec * f64::from(sr)).round() as u64;
            mixer.seek_output_frame(start_frame);
            shared
                .played_frames
                .store(mixer.cursor_output_frames(), Ordering::Relaxed);
            shared.flush_gen.fetch_add(1, Ordering::AcqRel);
            transport.double = Some(mixer);
            if autoplay {
                shared.playing.store(true, Ordering::Relaxed);
            }
            false
        }
        EngineCmd::SetDoubleControls(controls) => {
            let sanitized = controls.sanitized();
            if let Ok(mut guard) = shared.double_controls.lock() {
                *guard = sanitized;
            }
            if let Some(mixer) = transport.double.as_mut() {
                mixer.set_controls(sanitized);
            }
            false
        }
    }
}

/// Continues after the output stream was closed on purpose: playing music
/// moves to a new stream at once, paused music when it resumes.
fn restart_output(
    shared: &Arc<SharedState>,
    tap: &Mutex<VisualizerTap>,
    active_stream: &mut Option<ActiveStream>,
    transport: &mut Transport,
) {
    let frame = shared.played_frames.load(Ordering::Relaxed);
    restart_at(frame, shared, transport);
    if shared.playing.load(Ordering::Relaxed)
        && !reopen_stream(shared, tap, active_stream, transport)
    {
        shared.playing.store(false, Ordering::Relaxed);
    }
}

/// Opens an output stream for a track that has none, carrying the position
/// over to the new device's rate. Returns whether it opened.
fn reopen_stream(
    shared: &Arc<SharedState>,
    tap: &Mutex<VisualizerTap>,
    active_stream: &mut Option<ActiveStream>,
    transport: &mut Transport,
) -> bool {
    let stream = match open_output_stream(shared, tap, transport.device.as_deref()) {
        Ok(stream) => stream,
        Err(err) => {
            shared.set_error(Some(err));
            return false;
        }
    };
    let frame = adopt_rate(shared, stream.sample_rate);
    *active_stream = Some(stream);
    shared.set_error(None);
    restart_at(frame, shared, transport);
    true
}

/// Makes `rate` the rate positions are counted in, and returns the current
/// position in it. Only call this once a stream at that rate is running: a
/// failed open must leave the position and its rate as they were.
fn adopt_rate(shared: &SharedState, rate: u32) -> u64 {
    let old_rate = u128::from(shared.sample_rate.swap(rate, Ordering::AcqRel).max(1));
    let frame = u128::from(shared.played_frames.load(Ordering::Relaxed));
    u64::try_from(frame * u128::from(rate) / old_rate).unwrap_or(u64::MAX)
}

/// Moves playback to `frame`: stops the current decode session, flushes the
/// playback ring, and starts decoding there once the command batch is done.
fn restart_at(frame: u64, shared: &SharedState, transport: &mut Transport) {
    transport.session = None;
    if let Some(mixer) = transport.double.as_mut() {
        let sr = shared.sample_rate.load(Ordering::Relaxed).max(8_000);
        mixer.set_output_sample_rate(sr);
        mixer.seek_output_frame(frame);
        shared
            .played_frames
            .store(mixer.cursor_output_frames(), Ordering::Relaxed);
        shared.flush_gen.fetch_add(1, Ordering::AcqRel);
        return;
    }
    shared.played_frames.store(frame, Ordering::Relaxed);
    shared.flush_gen.fetch_add(1, Ordering::AcqRel);
    if transport.track.is_some() {
        transport.pending_start = Some(frame);
    }
}

/// Opens `path` with its first block starting `seconds` into the track.
fn open_source_at(path: &Path, seconds: f64) -> Result<Source, AudioError> {
    match Decoder::open(path) {
        Ok(mut decoder) => {
            if seconds > 0.0 {
                let rate = f64::from(decoder.info().sample_rate_hz);
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                decoder.seek_to_frame((seconds * rate).round() as u64)?;
            }
            Ok(Source::Symphonia(decoder))
        }
        Err(AudioError::UnsupportedCodec { .. }) => {
            let ffmpeg = overtone_ffmpeg::Ffmpeg::locate().map_err(|err| AudioError::Decode {
                path: path.to_path_buf(),
                message: err.to_string(),
            })?;
            let start = (seconds > 0.0).then(|| Duration::from_secs_f64(seconds));
            Source::ffmpeg_from(&ffmpeg, path, start)
        }
        Err(err) => Err(err),
    }
}

/// Runs `decode`, reporting a panic as a decode error. Symphonia can panic on
/// damaged files, and a session that never finishes would leave playback
/// waiting in silence.
fn finish_on_panic(status: &DecodeStatus, decode: impl FnOnce()) {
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
    let mut source = match open_source_at(path, seconds) {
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

#[cfg(test)]
mod tests {
    use overtone_testkit::{Fixture, Signal, write_fixture};
    use tempfile::TempDir;

    use super::*;

    /// Reads a session to its end, checking it never holds more decoded
    /// audio than its ring, however long the track.
    fn drain(mut session: DecodeSession, capacity: usize) -> Vec<f32> {
        let mut out = Vec::new();
        loop {
            let produced = usize::try_from(session.status.produced_frames.load(Ordering::Acquire))
                .expect("fits");
            assert!(
                produced * 2 <= out.len() + capacity,
                "decoded too far ahead"
            );
            let avail = session.consumer.slots();
            if avail > 0 {
                let chunk = session.consumer.read_chunk(avail).expect("chunk");
                let (a, b) = chunk.as_slices();
                out.extend_from_slice(a);
                out.extend_from_slice(b);
                chunk.commit_all();
            } else if session.end_frame().is_some() && session.consumer.slots() == 0 {
                let error = session.status.error.lock().expect("lock").clone();
                assert_eq!(error, None);
                return out;
            } else {
                thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn decode_from(path: &Path, start_frame: u64, capacity: usize) -> Vec<f32> {
        let session = DecodeSession::start_with_capacity(path, start_frame, 44_100, capacity);
        drain(session, capacity)
    }

    #[test]
    fn a_seek_starts_on_the_exact_sample() {
        let dir = TempDir::new().expect("tempdir");
        for fixture in [Fixture::Wav { bits: 24 }, Fixture::Flac { bits: 16 }] {
            let path = dir.path().join(format!("a.{}", fixture.extension()));
            write_fixture(&path, &Signal::cd(16_000.0), fixture).expect("fixture");
            let full = decode_from(&path, 0, DECODE_AHEAD_SAMPLES);
            assert_eq!(full.len(), 44_100 * 2 * 2, "{fixture:?}");
            for start in [1_u64, 4_095, 22_050, 60_001] {
                let tail = decode_from(&path, start, DECODE_AHEAD_SAMPLES);
                let skip = usize::try_from(start).expect("fits") * 2;
                assert_eq!(tail.len(), full.len() - skip, "{fixture:?} from {start}");
                assert_eq!(tail, full[skip..], "{fixture:?} from {start}");
            }
            // Past the end, a session ends at once with nothing to play.
            assert!(decode_from(&path, 1_000_000, DECODE_AHEAD_SAMPLES).is_empty());
        }
    }

    #[test]
    fn lossy_seeks_land_on_the_requested_sample() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        for name in ["noise-128k.mp3", "noise-aac-128k.m4a"] {
            let path = fixtures.join(name);
            let rate = Decoder::open(&path).expect("open").info().sample_rate_hz;
            let session = DecodeSession::start_with_capacity(&path, 0, rate, DECODE_AHEAD_SAMPLES);
            let full = drain(session, DECODE_AHEAD_SAMPLES);
            let start = u64::from(rate) * 3 / 2 + 7;
            let session =
                DecodeSession::start_with_capacity(&path, start, rate, DECODE_AHEAD_SAMPLES);
            let tail = drain(session, DECODE_AHEAD_SAMPLES);
            let skip = usize::try_from(start).expect("fits") * 2;
            assert_eq!(tail.len(), full.len() - skip, "{name}");
            let worst = tail
                .iter()
                .zip(&full[skip..])
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f32, f32::max);
            assert!(
                worst < 1e-4,
                "{name}: differs by {worst} from a full decode"
            );
        }
    }

    #[test]
    fn decoding_stays_a_bounded_distance_ahead() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("a.flac");
        write_fixture(&path, &Signal::noise(16_000.0), Fixture::Flac { bits: 16 })
            .expect("fixture");
        // A ring far smaller than the track and than one decoded block.
        let samples = decode_from(&path, 0, 1_024);
        assert_eq!(samples.len(), 44_100 * 4 * 2);
    }

    #[test]
    fn dropping_a_session_stops_its_decoder() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("a.flac");
        write_fixture(&path, &Signal::noise(16_000.0), Fixture::Flac { bits: 16 })
            .expect("fixture");
        let session = DecodeSession::start_with_capacity(&path, 0, 44_100, 1_024);
        let status = Arc::clone(&session.status);
        drop(session);
        // The decoder thread holds the only other `Arc` clone of `status`, so
        // waiting for the strong count to reach 1 confirms the thread exited
        // cleanly without racing fixed sleeps.
        let deadline = Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(&status) > 1 {
            assert!(
                Instant::now() < deadline,
                "decoder thread did not stop after dropping session"
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!status.finished.load(Ordering::Acquire));
    }

    #[test]
    fn transport_replies_after_the_command_is_applied() {
        let engine = PlaybackEngine::new();
        engine.shared.playing.store(true, Ordering::Relaxed);
        assert!(!engine.pause().playing);
        assert!((engine.seek(2.0).position_sec - 2.0).abs() < 1e-9);
    }

    #[test]
    fn seek_before_decoding_keeps_its_target() {
        let engine = PlaybackEngine::new();
        assert!((engine.seek(120.0).position_sec - 120.0).abs() < 1e-9);
    }

    #[test]
    fn a_disconnected_device_falls_back_to_the_default() {
        let host = cpal::default_host();
        let id = |device: Option<cpal::Device>| device.and_then(|d| d.id().ok());
        let default = id(host.default_output_device());
        assert_eq!(id(output_device(&host, Some("coreaudio:gone"))), default);
        assert_eq!(id(output_device(&host, Some("not an id"))), default);
        assert_eq!(id(output_device(&host, None)), default);
        // Every listed device opens by its id.
        let (devices, _) = output_devices();
        for device in devices {
            let found = id(output_device(&host, Some(&device.id))).map(|id| id.to_string());
            assert_eq!(
                found.as_deref(),
                Some(device.id.as_str()),
                "{}",
                device.name
            );
        }
    }

    #[test]
    fn choosing_a_device_with_nothing_playing_opens_nothing() {
        let engine = PlaybackEngine::new();
        let state = engine.set_output_device(Some("coreaudio:gone".into()));
        assert!(!state.playing);
        assert_eq!(state.error, None);
        assert_eq!(engine.set_output_device(None).error, None);
    }

    #[test]
    fn pausing_fades_the_music_out() {
        let (mut tx, mut rx) = RingBuffer::<f32>::new(4_096);
        let (mut tap, _tap_rx) = RingBuffer::<f32>::new(4_096);
        for _ in 0..4_096 {
            tx.push(1.0).expect("room");
        }
        let mut gain = 1.0;
        let mut output = vec![0.0_f32; 1_024];
        let consumed = render_output(&mut output, 2, false, 1.0, &mut gain, &mut rx, &mut tap);
        let mut last = 1.0_f32;
        for frame in output.as_chunks::<2>().0 {
            assert!(
                (last - frame[0]).abs() <= GAIN_RAMP_STEP + 1e-6,
                "a step from {last} to {} clicks",
                frame[0]
            );
            last = frame[0];
        }
        assert!(last.abs() < 1e-6, "still audible at {last}");
        // Only the faded frames are used up, so resuming continues from there.
        assert!((120..=128).contains(&consumed), "{consumed} frames");
        assert_eq!(rx.slots() as u64, 4_096 - consumed * 2);
    }

    #[test]
    fn a_track_of_unknown_length_does_not_keep_the_last_ones() {
        let engine = PlaybackEngine::new();
        let missing = || PathBuf::from("/nonexistent/track.flac");
        let known = engine.load(missing(), false, 100.0);
        assert!((known.duration_sec - 100.0).abs() < 1e-9, "{known:?}");
        let unknown = engine.load(missing(), false, 0.0);
        assert!(unknown.duration_sec.abs() < 1e-9, "{unknown:?}");
    }

    #[test]
    fn a_crashing_decoder_ends_the_session_with_an_error() {
        let status = DecodeStatus::default();
        finish_on_panic(&status, || panic!("a damaged file"));
        assert!(status.finished.load(Ordering::Acquire));
        assert!(status.error.lock().expect("error").is_some());
    }

    #[test]
    fn a_new_output_rate_keeps_the_position_in_seconds() {
        let shared = SharedState::new();
        shared.played_frames.store(300 * 48_000, Ordering::Relaxed);
        let frame = adopt_rate(&shared, 44_100);
        assert_eq!(frame, 300 * 44_100);
        shared.played_frames.store(frame, Ordering::Relaxed);
        assert!((shared.snapshot().position_sec - 300.0).abs() < 1e-9);
        assert_eq!(adopt_rate(&shared, 44_100), frame);
    }

    #[test]
    fn a_rate_change_is_not_a_disconnection() {
        let shared = SharedState::new();
        shared.note_stream_error(cpal::ErrorKind::StreamInvalidated);
        let stale = cfg!(target_os = "macos");
        assert_eq!(shared.stream_stale.load(Ordering::Relaxed), stale);
        assert_eq!(shared.stream_lost.load(Ordering::Relaxed), !stale);

        let shared = SharedState::new();
        shared.note_stream_error(cpal::ErrorKind::DeviceNotAvailable);
        assert!(shared.stream_lost.load(Ordering::Relaxed));
        assert!(!shared.stream_stale.load(Ordering::Relaxed));
    }

    #[test]
    fn volume_follows_a_cubic_curve() {
        assert!(perceptual_gain(0.0).abs() < f32::EPSILON);
        assert!((perceptual_gain(1.0) - 1.0).abs() < f32::EPSILON);
        let half_db = 20.0 * perceptual_gain(0.5).log10();
        assert!((half_db + 18.06).abs() < 0.01, "{half_db}");
    }

    #[test]
    fn an_idle_stream_closes_after_the_grace_period() {
        let start = Instant::now();
        let mut idle = IdleTimer::default();
        assert!(!idle.expired(true, start));
        assert!(!idle.expired(false, start));
        assert!(!idle.expired(false, start + IDLE_RELEASE / 2));
        // Playing again restarts the countdown.
        assert!(!idle.expired(true, start + IDLE_RELEASE / 2));
        assert!(!idle.expired(false, start + IDLE_RELEASE));
        assert!(!idle.expired(false, start + IDLE_RELEASE * 3 / 2));
        assert!(idle.expired(false, start + IDLE_RELEASE * 2));
    }

    #[test]
    fn preparing_a_double_leaves_a_playing_track_alone() {
        use crate::double::{DoubleDeckAudio, DoubleSession};

        let engine = PlaybackEngine::new();
        // Stands in for a playing track, so the test needs no output device.
        engine.shared.playing.store(true, Ordering::Relaxed);

        let deck = DoubleDeckAudio {
            samples: Arc::new(vec![0.0_f32; 96_000]),
            anchor_frame: 0,
            trim_gain: 1.0,
            vocal_curve: Arc::new(Vec::new()),
        };
        let session = DoubleSession {
            sample_rate: 48_000,
            timeline_frames: 48_000,
            drop_frame: 24_000,
            bar_frames: 12_000,
            curve_step_frames: 4_800,
            deck_a: deck.clone(),
            deck_b: deck,
            initial_controls: DoubleLiveControls::default(),
        };

        let double = engine.load_double(session, 0.0, true);
        assert!(!double.active);
        assert!(engine.state().playing);
    }

    #[test]
    fn double_mode_tracks_controls_seeks_and_isolates_single_track_state() {
        use crate::double::{DoubleDeckAudio, DoubleSession};
        use overtone_model::{DeckSide, DoubleTransitionConfig, DoubleTransitionPreset};

        let engine = PlaybackEngine::new();
        let sr = 48_000_u32;
        let frames = sr as usize * 10;
        let deck = DoubleDeckAudio {
            samples: Arc::new(vec![0.0_f32; frames * 2]),
            anchor_frame: sr as usize * 4,
            trim_gain: 1.0,
            vocal_curve: Arc::new(Vec::new()),
        };
        let session = DoubleSession {
            sample_rate: sr,
            timeline_frames: frames,
            drop_frame: sr as usize * 4,
            bar_frames: sr as usize * 2,
            curve_step_frames: 4_800,
            deck_a: deck.clone(),
            deck_b: deck,
            initial_controls: DoubleLiveControls::default(),
        };

        let st = engine.load_double(session, 2.0, false);
        assert!(st.active);
        assert!(!st.playing);
        assert!((st.position_sec - 2.0).abs() < 0.05);
        assert!((st.duration_sec - 10.0).abs() < 0.05);
        assert!((st.drop_sec - 4.0).abs() < 0.05);

        // Single-track state stays idle while Quick Double is active.
        let single = engine.state();
        assert!(!single.playing);
        assert!(!single.ended);

        let custom_transition =
            DoubleTransitionConfig::for_preset(DoubleTransitionPreset::EchoOutWash);
        let updated = engine.set_double_controls(DoubleLiveControls {
            transition: custom_transition,
            bass_owner: DeckSide::B,
            solo: Some(DeckSide::A),
            nudge_ms: -12.5,
            bar_offset_b: 1,
        });
        assert_eq!(updated.transition, custom_transition);
        assert_eq!(updated.bass_owner, DeckSide::B);
        assert_eq!(updated.solo, Some(DeckSide::A));
        assert!((updated.nudge_ms - (-12.5)).abs() < 1e-4);
        assert_eq!(updated.bar_offset_b, 1);

        let seeked = engine.double_seek(5.5);
        assert!((seeked.position_sec - 5.5).abs() < 0.05);

        let stopped = engine.double_stop();
        assert!(!stopped.active);
    }
}
