//! Audio control thread: owns the `cpal` stream, manages single-track and
//! Quick Double decks, handles transport commands, and feeds the playback ring.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::double::{DeckTimeline, DoubleMixer, DoubleSession, LiveMix};

use super::decode_session::DecodeSession;
use super::stream::{ActiveStream, PLAYBACK_RING_SAMPLES, open_output_stream};
use super::{EngineCmd, EngineReply, EngineRequest, SharedState, TransportMode, VisualizerTap};

/// Target lookahead buffered in `playback_ring` for Quick Double (~42 ms)
/// so live bass swaps (`X`), solos (`A`/`B`), and micro-nudges respond almost immediately
/// while preserving enough headroom at high sample rates (96-192 kHz).
const DOUBLE_TARGET_BUFFERED_SEC: f64 = 0.042;
/// How long the output stream keeps running after playback pauses or ends.
/// A running stream keeps the Mac from idle sleep, so it closes after this;
/// until then, resuming is instant and Bluetooth headphones, which take a
/// moment to wake, don't clip the first second.
pub(super) const IDLE_RELEASE: Duration = Duration::from_secs(45);

struct SingleTrack {
    path: PathBuf,
    session: Option<DecodeSession>,
    /// Output frame to (re)start decoding at once this batch of commands is
    /// handled, so a burst of seeks while scrubbing opens the file once.
    pending_start: Option<u64>,
}

struct DoubleDeck {
    mixer: DoubleMixer,
    scratch: Vec<f32>,
}

/// Mutually exclusive transport source owned by the control thread.
#[derive(Default)]
enum ActiveDeck {
    #[default]
    Idle,
    Single(SingleTrack),
    Double(Box<DoubleDeck>),
}

impl ActiveDeck {
    fn is_double(&self) -> bool {
        matches!(self, Self::Double(_))
    }

    fn matches_mode(&self, mode: TransportMode) -> bool {
        match mode {
            TransportMode::Single => !self.is_double(),
            TransportMode::Double => self.is_double(),
        }
    }

    fn can_play(&self, mode: TransportMode) -> bool {
        matches!(
            (mode, self),
            (TransportMode::Single, Self::Single(_)) | (TransportMode::Double, Self::Double(_))
        )
    }
}

/// What the control thread is playing and which output device it targets.
#[derive(Default)]
struct Transport {
    /// The chosen output device's id, or `None` for the system default.
    device: Option<String>,
    deck: ActiveDeck,
}

impl Transport {
    fn clear_deck(&mut self) {
        self.deck = ActiveDeck::Idle;
    }
}

/// Tracks how long playback has been stopped, to close an idle stream.
#[derive(Debug, Default)]
pub(super) struct IdleTimer {
    since: Option<Instant>,
}

impl IdleTimer {
    /// Whether an open stream has been idle for `IDLE_RELEASE` as of `now`.
    pub(super) fn expired(&mut self, playing: bool, now: Instant) -> bool {
        if playing {
            self.since = None;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        now.duration_since(since) >= IDLE_RELEASE
    }
}

pub(super) fn audio_control_loop(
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
                shared.deck_changed();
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
            shared.deck_changed();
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
        if let ActiveDeck::Single(single) = &mut transport.deck
            && let Some(start_frame) = single.pending_start.take()
            && let Some(stream) = active_stream.as_ref()
        {
            single.session = Some(DecodeSession::start(
                &single.path,
                start_frame,
                stream.sample_rate,
            ));
        }
        for reply in replies {
            match reply {
                EngineReply::Single(tx) => {
                    let _ = tx.send(shared.snapshot());
                }
                EngineReply::Double(tx) => {
                    let _ = tx.send(shared.double_snapshot());
                }
            }
        }

        // Feed the lock-free playback ring from the active source.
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

        match &mut transport.deck {
            ActiveDeck::Idle => {}
            ActiveDeck::Double(deck) => feed_double(deck, stream, shared),
            ActiveDeck::Single(single) => feed_single(single, stream, shared),
        }
    }
}

fn feed_double(deck: &mut DoubleDeck, stream: &mut ActiveStream, shared: &SharedState) {
    if deck.mixer.output_sample_rate() != stream.sample_rate {
        deck.mixer.set_output_sample_rate(stream.sample_rate);
    }
    let free_ring = stream.playback_tx.slots() & !1;
    let queued = PLAYBACK_RING_SAMPLES.saturating_sub(stream.playback_tx.slots());
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let max_buffered = (((DOUBLE_TARGET_BUFFERED_SEC * f64::from(stream.sample_rate.max(8_000)))
        .round() as usize)
        * 2)
    .clamp(2_048, PLAYBACK_RING_SAMPLES)
        & !1;
    let room = max_buffered.saturating_sub(queued) & !1;
    let want_samples = free_ring.min(room);
    if want_samples >= 2 && !deck.mixer.is_finished() {
        deck.scratch.clear();
        let frames_rendered = deck
            .mixer
            .render_frames(want_samples / 2, &mut deck.scratch);
        let samples_rendered = frames_rendered * 2;
        if samples_rendered > 0
            && let Ok(mut out) = stream.playback_tx.write_chunk(samples_rendered)
        {
            let (out_a, out_b) = out.as_mut_slices();
            let split = out_a.len();
            out_a.copy_from_slice(&deck.scratch[..split]);
            out_b.copy_from_slice(&deck.scratch[split..samples_rendered]);
            out.commit_all();
        }
    } else if deck.mixer.is_finished()
        && shared.played_frames.load(Ordering::Relaxed) + 256 >= deck.mixer.total_output_frames()
    {
        shared.playing.store(false, Ordering::Relaxed);
        shared.ended.store(true, Ordering::Relaxed);
    }
}

fn feed_single(single: &mut SingleTrack, stream: &mut ActiveStream, shared: &SharedState) {
    let Some(session) = single.session.as_mut() else {
        return;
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
            if transport.deck.matches_mode(mode) {
                transport.clear_deck();
                shared.double_active.store(false, Ordering::Release);
                shared.playing.store(false, Ordering::Relaxed);
                shared.ended.store(false, Ordering::Relaxed);
                shared.played_frames.store(0, Ordering::Relaxed);
                shared.flush_gen.fetch_add(1, Ordering::AcqRel);
            }
            false
        }
        EngineCmd::Play(mode) => {
            if transport.deck.can_play(mode) {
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
            if transport.deck.matches_mode(mode) {
                shared.playing.store(false, Ordering::Relaxed);
            }
            false
        }
        EngineCmd::Seek(mode, seconds) => {
            if transport.deck.matches_mode(mode) {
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
            transport.clear_deck();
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
            transport.deck = ActiveDeck::Single(SingleTrack {
                path,
                session: None,
                pending_start: Some(start_frame),
            });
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
            if !transport.deck.is_double() && shared.playing.load(Ordering::Relaxed) {
                return false;
            }
            load_double_deck(
                *session,
                start_sec,
                autoplay,
                shared,
                tap,
                active_stream,
                transport,
            );
            false
        }
        EngineCmd::SetDoubleControls(controls) => {
            // The mixer works out a move to leave out on this thread, never in
            // the audio callback. Without a double there is no move to leave.
            let mix = if let ActiveDeck::Double(deck) = &mut transport.deck {
                deck.mixer.set_controls(controls);
                deck.mixer.live_mix()
            } else {
                LiveMix::resolve(controls, 0, 0)
            };
            if let Ok(mut guard) = shared.double_controls.lock() {
                *guard = mix;
            }
            false
        }
    }
}

fn load_double_deck(
    session: DoubleSession,
    start_sec: f64,
    autoplay: bool,
    shared: &Arc<SharedState>,
    tap: &Mutex<VisualizerTap>,
    active_stream: &mut Option<ActiveStream>,
    transport: &mut Transport,
) {
    transport.clear_deck();
    // Hidden from the deck view until its position is there too, or it would
    // draw the new pair at the old time.
    if let Ok(mut guard) = shared.double_deck.lock() {
        *guard = None;
    }
    shared.playing.store(false, Ordering::Relaxed);
    shared.ended.store(false, Ordering::Relaxed);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let dur_ms = (session.duration_sec() * 1000.0).round() as u64;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let drop_ms = (session.drop_sec() * 1000.0).round() as u64;
    shared.duration_ms.store(dur_ms, Ordering::Relaxed);
    shared.double_drop_ms.store(drop_ms, Ordering::Relaxed);
    if let Ok(mut guard) = shared.double_controls.lock() {
        *guard = session.live_mix(session.initial_controls);
    }
    let timeline = Arc::new(DeckTimeline::of(&session));
    shared.double_active.store(true, Ordering::Release);

    let mut stream_err = None;
    if active_stream.is_none() {
        match open_output_stream(shared, tap, transport.device.as_deref()) {
            Ok(stream) => {
                adopt_rate(shared, stream.sample_rate);
                *active_stream = Some(stream);
            }
            Err(err) => {
                // Still instantiate the mixer at the fallback rate so transport state,
                // seeks, and control updates stay testable on headless runners.
                stream_err = Some(err);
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
    let mut mixer = DoubleMixer::new(session, sr);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let start_frame = (start_sec * f64::from(sr)).round() as u64;
    mixer.seek_output_frame(start_frame);
    shared
        .played_frames
        .store(mixer.cursor_output_frames(), Ordering::Relaxed);
    shared.flush_gen.fetch_add(1, Ordering::AcqRel);
    if let Ok(mut guard) = shared.double_deck.lock() {
        *guard = Some(timeline);
    }
    transport.deck = ActiveDeck::Double(Box::new(DoubleDeck {
        mixer,
        scratch: Vec::new(),
    }));

    if let Some(err) = stream_err {
        shared.set_error(Some(err));
    } else if autoplay {
        shared.playing.store(true, Ordering::Relaxed);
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
pub(super) fn adopt_rate(shared: &SharedState, rate: u32) -> u64 {
    let old_rate = u128::from(shared.sample_rate.swap(rate, Ordering::AcqRel).max(1));
    let frame = u128::from(shared.played_frames.load(Ordering::Relaxed));
    u64::try_from(frame * u128::from(rate) / old_rate).unwrap_or(u64::MAX)
}

/// Moves playback to `frame`: stops the current decode session, flushes the
/// playback ring, and starts decoding there once the command batch is done.
fn restart_at(frame: u64, shared: &SharedState, transport: &mut Transport) {
    match &mut transport.deck {
        ActiveDeck::Double(deck) => {
            let sr = shared.sample_rate.load(Ordering::Relaxed).max(8_000);
            deck.mixer.set_output_sample_rate(sr);
            deck.mixer.seek_output_frame(frame);
            shared
                .played_frames
                .store(deck.mixer.cursor_output_frames(), Ordering::Relaxed);
            shared.flush_gen.fetch_add(1, Ordering::AcqRel);
        }
        ActiveDeck::Single(single) => {
            single.session = None;
            shared.played_frames.store(frame, Ordering::Relaxed);
            shared.flush_gen.fetch_add(1, Ordering::AcqRel);
            single.pending_start = Some(frame);
        }
        ActiveDeck::Idle => {
            shared.played_frames.store(frame, Ordering::Relaxed);
            shared.flush_gen.fetch_add(1, Ordering::AcqRel);
        }
    }
}
