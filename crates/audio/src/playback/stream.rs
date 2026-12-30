//! Lock-free `cpal` output stream setup and real-time audio callback.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rtrb::{Consumer, Producer, RingBuffer};

use super::{SharedState, VisualizerTap};

/// ~340 ms of stereo f32 at 48 kHz (must be even).
pub(super) const PLAYBACK_RING_SAMPLES: usize = 32_768;
/// ~340 ms of stereo f32 tap buffer for the visualizer.
const TAP_RING_SAMPLES: usize = 32_768;
/// Smoothing step per stereo frame for click-free play/pause/volume (~2.6 ms at 48 kHz).
pub(super) const GAIN_RAMP_STEP: f32 = 1.0 / 128.0;

pub(super) struct ActiveStream {
    _stream: cpal::Stream,
    pub(super) playback_tx: Producer<f32>,
    pub(super) sample_rate: u32,
}

/// The device with `id` if it's connected, else the system default.
pub(super) fn output_device(host: &cpal::Host, id: Option<&str>) -> Option<cpal::Device> {
    id.and_then(|id| id.parse::<cpal::DeviceId>().ok())
        .and_then(|id| host.device_by_id(&id))
        .or_else(|| host.default_output_device())
}

/// Opens the chosen output device (or the default, if none is chosen or it's
/// disconnected) with a fresh visualizer tap, handing the tap's consumer to
/// `tap` only once the stream is running. A failure loses nothing, so the
/// next load simply tries again. The caller moves the position to the new
/// stream's rate with `adopt_rate`.
pub(super) fn open_output_stream(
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
pub(super) fn render_output(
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
pub(super) fn perceptual_gain(volume: f32) -> f32 {
    volume * volume * volume
}
