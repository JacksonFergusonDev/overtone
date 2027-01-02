//! Native Rust audio playback engine built on `cpal` + `rtrb` + `symphonia`.
//!
//! Architecture:
//! - The real-time `cpal` output callback is 100% lock-free and allocation-free.
//!   It reads interleaved stereo `f32` samples from an `rtrb::Consumer<f32>`,
//!   applies click-free smoothed volume/pause gain, and mirrors the exact played
//!   samples into a second `rtrb::Producer<f32>` tap for [`VisualizerDsp`].
//! - A dedicated audio-control thread owns the `cpal::Stream` (which is `!Send`
//!   on some targets) and feeds `playback_ring` from the current decode session
//!   or Quick Double mixer.
//! - A background decode thread streams blocks out of Overtone's existing
//!   `Decoder` (`symphonia`, with `overtone-ffmpeg` fallback), mixes it down
//!   to stereo and resamples it to the output device rate with a sinc filter
//!   (see [`crate::resample`]), and keeps at most a bounded decode-ahead ring
//!   ahead of playback, so memory stays at a few MB however long the track is.

mod control;
mod decode_session;
mod stream;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait};
use overtone_model::{
    DoubleLiveControls, DoublePlaybackState, OutputDevice, PlaybackState, VisualizerFrame,
};
use rtrb::{Consumer, RingBuffer};

use crate::double::{DeckTimeline, DoubleSession, LiveMix};
use crate::visualizer::VisualizerDsp;

use control::audio_control_loop;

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

enum EngineReply {
    Single(mpsc::Sender<PlaybackState>),
    Double(mpsc::Sender<DoublePlaybackState>),
}

struct EngineRequest {
    command: EngineCmd,
    reply: Option<EngineReply>,
}

/// Told that the deck view's picture may be out of date.
type DeckListener = Arc<dyn Fn() + Send + Sync>;

struct SharedState {
    playing: AtomicBool,
    ended: AtomicBool,
    double_active: AtomicBool,
    double_drop_ms: AtomicU64,
    double_controls: Mutex<LiveMix>,
    /// What the deck view needs from the loaded double. Never touched by the
    /// audio callback.
    double_deck: Mutex<Option<Arc<DeckTimeline>>>,
    /// Called after anything the deck view shows may have changed.
    deck_listener: Mutex<Option<DeckListener>>,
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
    fn deck_changed(&self) {
        let listener = self
            .deck_listener
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        if let Some(listener) = listener {
            listener();
        }
    }

    fn new() -> Self {
        Self {
            playing: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            double_active: AtomicBool::new(false),
            double_drop_ms: AtomicU64::new(0),
            double_controls: Mutex::new(LiveMix::default()),
            double_deck: Mutex::new(None),
            deck_listener: Mutex::new(None),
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
            .map_or_else(|_| DoubleLiveControls::default(), |g| g.controls());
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
                without: controls.without,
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
            without: controls.without,
            error: raw.error,
        }
    }
}

struct VisualizerTap {
    consumer: Consumer<f32>,
    dsp: VisualizerDsp,
    scratch: Vec<f32>,
    last_flush_gen: u64,
}

/// The loaded double as it stands now, for drawing its decks.
#[derive(Debug, Clone)]
pub struct DeckView {
    pub timeline: Arc<DeckTimeline>,
    pub controls: LiveMix,
    /// What the output device has taken, as `DoublePlaybackState` counts it.
    pub position_sec: f64,
    pub playing: bool,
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
        self.request_double_state(EngineCmd::LoadDouble {
            session: Box::new(session),
            start_sec: if start_sec.is_finite() {
                start_sec.max(0.0)
            } else {
                0.0
            },
            autoplay,
        })
    }

    /// Updates Quick Double's live mixer controls (`transition`, `bass_owner`, `solo`,
    /// `nudge_ms`, `bar_offset_b`) without interrupting playback.
    pub fn set_double_controls(&self, controls: DoubleLiveControls) -> DoublePlaybackState {
        self.request_double_state(EngineCmd::SetDoubleControls(controls))
    }

    pub fn double_play(&self) -> DoublePlaybackState {
        self.request_double_state(EngineCmd::Play(TransportMode::Double))
    }

    pub fn double_pause(&self) -> DoublePlaybackState {
        self.request_double_state(EngineCmd::Pause(TransportMode::Double))
    }

    pub fn double_seek(&self, seconds: f64) -> DoublePlaybackState {
        if seconds.is_finite() {
            return self
                .request_double_state(EngineCmd::Seek(TransportMode::Double, seconds.max(0.0)));
        }
        self.double_state()
    }

    pub fn double_stop(&self) -> DoublePlaybackState {
        self.request_double_state(EngineCmd::Stop(TransportMode::Double))
    }

    pub fn double_state(&self) -> DoublePlaybackState {
        self.shared.double_snapshot()
    }

    /// Calls `listener` whenever something [`Self::deck_view`] reports may
    /// have changed, other than the position moving on while it plays. It
    /// replaces any earlier one, and is never called from the audio callback.
    pub fn on_deck_change(&self, listener: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut guard) = self.shared.deck_listener.lock() {
            *guard = Some(Arc::new(listener));
        }
    }

    /// The loaded double for the deck view, or `None` while Quick Double
    /// doesn't hold the engine. Cheap enough to call every frame, and it
    /// never waits for the audio callback.
    pub fn deck_view(&self) -> Option<DeckView> {
        if !self.shared.double_active.load(Ordering::Acquire) {
            return None;
        }
        // Held while the rest is read, so a load can't swap the pair in between.
        let deck = self.shared.double_deck.lock().ok()?;
        let timeline = Arc::clone(deck.as_ref()?);
        let controls = *self.shared.double_controls.lock().ok()?;
        let rate = f64::from(self.shared.sample_rate.load(Ordering::Relaxed).max(1));
        Some(DeckView {
            timeline,
            controls,
            position_sec: self.shared.played_frames.load(Ordering::Relaxed) as f64 / rate,
            playing: self.shared.playing.load(Ordering::Relaxed),
        })
    }

    /// Drains newly played audio from the lock-free visualizer tap, runs
    /// `realfft` NEON DSP, and returns the typed [`VisualizerFrame`].
    pub fn visualizer_frame(&self) -> VisualizerFrame {
        let state = self.shared.raw_snapshot();
        let sr = self.shared.sample_rate.load(Ordering::Relaxed);
        let flush_gen = self.shared.flush_gen.load(Ordering::Acquire);

        let Ok(mut tap_guard) = self.tap.lock() else {
            return VisualizerFrame::default();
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
            reply: Some(EngineReply::Single(reply)),
        });
        response
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| {
                let mut state = self.state();
                state.error = Some("The audio engine did not acknowledge the command".into());
                state
            })
    }

    fn request_double_state(&self, command: EngineCmd) -> DoublePlaybackState {
        let (reply, response) = mpsc::channel();
        self.send_request(EngineRequest {
            command,
            reply: Some(EngineReply::Double(reply)),
        });
        response
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| {
                let mut state = self.double_state();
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

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Instant;

    use overtone_testkit::{Fixture, Signal, write_fixture};
    use tempfile::TempDir;

    use super::control::{IDLE_RELEASE, IdleTimer, adopt_rate};
    use super::decode_session::{
        DECODE_AHEAD_SAMPLES, DecodeSession, DecodeStatus, finish_on_panic,
    };
    use super::stream::{GAIN_RAMP_STEP, output_device, perceptual_gain, render_output};
    use super::*;
    use crate::analysis::decode::Decoder;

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
            tempo_ratio_b: 1.0,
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
            tempo_ratio_b: 1.0,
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
            without: None,
        });
        assert_eq!(updated.transition, custom_transition);
        assert_eq!(updated.bass_owner, DeckSide::B);
        assert_eq!(updated.solo, Some(DeckSide::A));
        assert!((updated.nudge_ms - (-12.5)).abs() < 1e-4);
        assert_eq!(updated.bar_offset_b, 1);

        // The deck view is told, so it can sleep while nothing changes.
        let told = Arc::new(AtomicU64::new(0));
        let count = Arc::clone(&told);
        engine.on_deck_change(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        let seeked = engine.double_seek(5.5);
        assert!((seeked.position_sec - 5.5).abs() < 0.05);
        assert!(told.load(Ordering::SeqCst) > 0);

        // The deck view reads the same position and controls.
        let view = engine.deck_view().expect("a double is loaded");
        assert!(!view.playing);
        assert!((view.position_sec - 5.5).abs() < 0.05);
        assert_eq!(view.controls.controls().solo, Some(DeckSide::A));

        let stopped = engine.double_stop();
        assert!(!stopped.active);
        assert!(engine.deck_view().is_none());
    }
}
