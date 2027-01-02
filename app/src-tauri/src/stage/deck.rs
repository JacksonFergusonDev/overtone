//! The deck view on the drawing thread: where the controls are now, and
//! drawing them only when that changes.

use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use overtone_audio::{DeckView, PlaybackEngine, double::DeckMotion};
use overtone_core::model::{DeckControl, DeckPose};
use overtone_visualizer::deck::{DeckColors, DeckPainter};
use overtone_visualizer::stage::{Drawn, Stage};

/// How long to wait before looking again while playing without a frame to
/// draw.
const PLAYING_WAIT: Duration = Duration::from_millis(8);
/// How long to wait before drawing again while the window is covered.
const COVERED_WAIT: Duration = Duration::from_millis(100);
/// How long after a pause to look once more. Longer than any output buffer, so
/// that a callback still in flight can't leave the platter a buffer behind.
const SETTLE: Duration = Duration::from_millis(100);

/// What the drawing thread waits for before the next frame of the deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// Nothing: the display paces each frame.
    Display,
    For(Duration),
    /// Paused, so nothing moves until a seek or a new setting says so.
    Message,
}

/// How fast a knob follows the sound. Short enough that a cut still snaps.
const VALUE_SECONDS: f32 = 0.015;
/// How fast a control's light comes and goes.
const LIGHT_SECONDS: f32 = 0.12;

/// The playback position between the audio engine's updates, which come once
/// per output buffer.
#[derive(Debug, Default)]
struct Clock {
    base: Option<Base>,
}

/// What the clock counts from: the newest report.
#[derive(Debug, Clone, Copy)]
struct Base {
    position: f64,
    when: Instant,
    report: f64,
    /// The latest time given out, which time never goes behind.
    shown: f64,
}

impl Clock {
    /// A report further ahead of the prediction than this is a seek.
    const SEEK_SECONDS: f64 = 0.05;
    /// How long to run on without a new report. Longer than any output
    /// buffer, and then the stream has stalled.
    const HOLD_SECONDS: f64 = 0.15;

    fn at(&mut self, reported: f64, playing: bool, now: Instant) -> f64 {
        if !playing {
            self.base = None;
            return reported;
        }
        let Some(base) = &mut self.base else {
            return self.restart(reported, now);
        };
        let elapsed = now.duration_since(base.when).as_secs_f64();
        let predicted = base.position + elapsed.min(Self::HOLD_SECONDS);
        // Only a new report says anything: between two, the same one stands
        // while time passes.
        if reported.to_bits() == base.report.to_bits() {
            base.shown = base.shown.max(predicted);
            return base.shown;
        }
        // Only a seek takes the reports back, or far ahead.
        if reported < base.report || reported > predicted + Self::SEEK_SECONDS {
            return self.restart(reported, now);
        }
        base.position = if predicted - reported > Self::SEEK_SECONDS {
            // The stream stalled: count from where it is again.
            reported
        } else {
            // Lean toward each report, so the motion stays even.
            predicted + 0.1 * (reported - predicted)
        };
        base.when = now;
        base.report = reported;
        base.shown = base.shown.max(base.position);
        base.shown
    }

    fn restart(&mut self, reported: f64, now: Instant) -> f64 {
        self.base = Some(Base {
            position: reported,
            when: now,
            report: reported,
            shown: reported,
        });
        reported
    }
}

/// `shown` a step of `dt` seconds toward `target`. The platter and the loop
/// display jump, as the sound does.
fn follow(shown: &DeckPose, target: &DeckPose, dt: f32) -> DeckPose {
    let step = |seconds: f32| 1.0 - (-dt / seconds).exp();
    let (value, light) = (step(VALUE_SECONDS), step(LIGHT_SECONDS));
    let mut next = *target;
    for (next, shown) in [(&mut next.a, &shown.a), (&mut next.b, &shown.b)] {
        for control in DeckControl::ALL {
            let i = control as usize;
            let close = |from: f32, to: f32, by: f32| {
                let value = from + (to - from) * by;
                // Arrive, so that a still picture stops being redrawn.
                if (to - value).abs() < 1e-3 { to } else { value }
            };
            if !matches!(control, DeckControl::Platter | DeckControl::Loop) {
                next.value[i] = close(shown.value[i], next.value[i], value);
            }
            next.lit[i] = close(shown.lit[i], next.lit[i], light);
        }
    }
    next
}

/// What was last drawn, which a new frame must differ from.
#[derive(Debug, PartialEq)]
struct Picture {
    pose: DeckPose,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    captions: bool,
}

/// The deck view while it has the stage.
pub struct Deck {
    colors: DeckColors,
    motion: DeckMotion,
    painter: Option<DeckPainter>,
    clock: Clock,
    /// The pose on screen, and when it was worked out.
    shown: Option<(DeckPose, Instant)>,
    drawn: Option<Picture>,
    wait: Wait,
    /// Whether the layout keeps room for captions.
    captions: bool,
    was_playing: bool,
    /// Until when a pause is still settling.
    settle: Option<Instant>,
    /// Pages waiting for the first frame.
    waiting: Vec<Sender<Result<(), String>>>,
}

impl Deck {
    pub fn new(colors: DeckColors, reduced_motion: bool) -> Self {
        Self {
            colors,
            motion: if reduced_motion {
                DeckMotion::Reduced
            } else {
                DeckMotion::Full
            },
            painter: None,
            clock: Clock::default(),
            shown: None,
            drawn: None,
            wait: Wait::Display,
            captions: false,
            was_playing: false,
            settle: None,
            waiting: Vec::new(),
        }
    }

    /// Takes a new request from the page for the view that is already up.
    pub fn ask(
        &mut self,
        colors: DeckColors,
        reduced_motion: bool,
        shown: Sender<Result<(), String>>,
    ) {
        let waiting = std::mem::take(&mut self.waiting);
        let painter = self.painter.take();
        *self = Self::new(colors, reduced_motion);
        self.painter = painter;
        self.waiting = waiting;
        self.waiting.push(shown);
    }

    /// Answers every page that is waiting.
    pub fn answer(&mut self, result: &Result<(), String>) {
        for page in self.waiting.drain(..) {
            let _ = page.send(result.clone());
        }
    }

    pub fn wait(&self) -> Wait {
        self.wait
    }

    /// Keeps room for captions, as the page's layout must then too.
    #[cfg_attr(not(test), expect(dead_code, reason = "no captions yet"))]
    pub fn set_captions(&mut self, captions: bool) {
        self.captions = captions;
        self.wait = Wait::Display;
    }

    /// What to wait for once the picture is up to date.
    fn rest(&mut self, playing: bool, now: Instant) -> Wait {
        if playing {
            self.was_playing = true;
            self.settle = None;
            return Wait::For(PLAYING_WAIT);
        }
        if std::mem::take(&mut self.was_playing) {
            self.settle = Some(now + SETTLE);
        }
        match self.settle {
            Some(at) if now < at => Wait::For(at - now),
            _ => Wait::Message,
        }
    }

    /// The controls as they are now.
    fn pose(&mut self, view: Option<DeckView>, now: Instant) -> (DeckPose, bool) {
        let Some(view) = view else {
            // Playback stopped, or nothing is loaded yet: stay as it was.
            let pose = self.shown.map_or_else(DeckPose::neutral, |(pose, _)| pose);
            return (pose, false);
        };
        let playing = view.playing;
        let position = self.clock.at(view.position_sec, playing, now);
        let target = view.timeline.pose(view.controls, position, self.motion);
        let pose = match &self.shown {
            Some((shown, then)) if playing => {
                follow(shown, &target, now.duration_since(*then).as_secs_f32())
            }
            // Paused, the picture is exact.
            _ => target,
        };
        (pose, playing)
    }

    /// Draws the deck if anything about it changed.
    pub fn draw(&mut self, stage: &mut Stage, player: &PlaybackEngine) -> Option<Drawn> {
        let now = Instant::now();
        let (pose, playing) = self.pose(player.deck_view(), now);
        self.shown = Some((pose, now));
        let picture = Picture {
            pose,
            size: stage.size(),
            format: stage.format(),
            captions: self.captions,
        };
        let rest = self.rest(playing, now);
        if self.drawn.as_ref() == Some(&picture) && self.waiting.is_empty() {
            self.wait = rest;
            return None;
        }
        if self
            .painter
            .as_ref()
            .is_none_or(|painter| painter.format() != picture.format)
        {
            self.painter = Some(DeckPainter::new(stage.device(), picture.format));
        }
        let painter = self.painter.as_mut()?;
        painter.set_captions(picture.captions);
        let colors = self.colors;
        let drawn = stage.paint(|queue, encoder, view| {
            painter.draw(queue, encoder, view, picture.size, &picture.pose, colors);
        });
        match drawn {
            Drawn::Presented => {
                self.drawn = Some(picture);
                // The display paces a moving picture; a still one is done.
                self.wait = if playing { Wait::Display } else { rest };
                self.answer(&Ok(()));
            }
            Drawn::Occluded => {
                self.wait = Wait::For(COVERED_WAIT);
                self.answer(&Ok(()));
            }
            Drawn::Retry => self.wait = Wait::For(PLAYING_WAIT),
            Drawn::Lost => {}
        }
        Some(drawn)
    }

    /// Draws again now, as after the surface or the display changed, even
    /// while paused and asleep.
    pub fn disturb(&mut self) {
        self.drawn = None;
        self.wait = Wait::Display;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f64 = 1.0 / 120.0;

    /// A clock fed by a stream that reports once per `buffer` frames at
    /// 48 kHz, drawn at 120 Hz. `audio` says where the stream is at a time.
    fn run(
        clock: &mut Clock,
        start: Instant,
        frames: std::ops::Range<u32>,
        buffer: u32,
        audio: impl Fn(f64) -> f64,
        mut check: impl FnMut(f64, f64),
    ) {
        let period = f64::from(buffer) / 48_000.0;
        for frame in frames {
            let t = f64::from(frame) * FRAME;
            let reported = audio((t / period).floor() * period);
            let now = start + Duration::from_secs_f64(t);
            check(t, clock.at(reported, true, now));
        }
    }

    #[test]
    fn the_clock_never_goes_back_whatever_the_buffer() {
        for buffer in [512, 2048, 4096] {
            let mut clock = Clock::default();
            let mut last = 0.0;
            let late = f64::from(buffer) / 48_000.0;
            run(
                &mut clock,
                Instant::now(),
                0..1200,
                buffer,
                |t| 10.0 + t,
                |t, shown| {
                    assert!(shown >= last, "{buffer}: {shown} after {last}");
                    assert!(
                        (shown - 10.0 - t).abs() <= late + FRAME,
                        "{buffer}: {shown} at {t}"
                    );
                    last = shown;
                },
            );
        }
    }

    #[test]
    fn a_stalled_stream_holds_and_carries_on() {
        for buffer in [512, 2048, 4096] {
            let mut clock = Clock::default();
            let mut last = 0.0;
            // A second of audio, a second of nothing, then on from there.
            let audio = |t: f64| {
                if t < 1.0 {
                    t
                } else if t < 2.0 {
                    1.0
                } else {
                    t - 1.0
                }
            };
            run(
                &mut clock,
                Instant::now(),
                0..480,
                buffer,
                audio,
                |t, shown| {
                    assert!(shown >= last, "{buffer}: {shown} after {last}");
                    assert!(
                        shown <= audio(t) + Clock::HOLD_SECONDS + 0.1,
                        "{shown} at {t}"
                    );
                    if t > 3.0 {
                        assert!((shown - audio(t)).abs() < 0.11, "{shown} at {t}");
                    }
                    last = shown;
                },
            );
        }
    }

    #[test]
    fn a_seek_or_a_pause_moves_the_clock_at_once() {
        for buffer in [512, 2048, 4096] {
            let mut clock = Clock::default();
            let start = Instant::now();
            run(&mut clock, start, 0..120, buffer, |t| 20.0 + t, |_, _| {});
            let at = |seconds: f64| start + Duration::from_secs_f64(seconds);
            // Forward, backward, and a short hop back.
            assert!((clock.at(42.0, true, at(1.01)) - 42.0).abs() < 1e-9);
            assert!((clock.at(5.0, true, at(1.02)) - 5.0).abs() < 1e-9);
            assert!((clock.at(4.9, true, at(1.03)) - 4.9).abs() < 1e-9);
            // Paused, the report is the truth.
            assert!((clock.at(4.0, false, at(1.04)) - 4.0).abs() < 1e-9);
            assert!((clock.at(4.0, true, at(1.05)) - 4.0).abs() < 1e-9);
        }
    }

    #[test]
    fn a_cut_shows_within_a_few_frames() {
        let from = DeckPose::neutral();
        let mut to = from;
        to.a.value[DeckControl::Fader as usize] = 1.0;
        to.a.value[DeckControl::Platter as usize] = 90.0;
        let mut shown = follow(&from, &to, 1.0 / 60.0);
        assert_eq!(shown.a.value(DeckControl::Platter), 90.0);
        assert!(shown.a.value(DeckControl::Fader) > 0.6);
        shown = follow(&shown, &to, 0.06);
        assert!(shown.a.value(DeckControl::Fader) > 0.98);
        for _ in 0..20 {
            shown = follow(&shown, &to, 0.06);
        }
        assert_eq!(shown, to);
    }

    #[test]
    fn a_pause_is_looked_at_once_more() {
        let colors = DeckColors::default();
        let mut deck = Deck::new(colors, false);
        let start = Instant::now();
        assert_eq!(deck.rest(true, start), Wait::For(PLAYING_WAIT));
        assert_eq!(deck.rest(false, start), Wait::For(SETTLE));
        // Another message soon after doesn't use the last look up.
        let soon = start + SETTLE / 4;
        assert_eq!(deck.rest(false, soon), Wait::For(SETTLE * 3 / 4));
        assert_eq!(deck.rest(false, start + SETTLE), Wait::Message);
    }

    #[test]
    fn turning_captions_on_while_paused_redraws() {
        let mut deck = Deck::new(DeckColors::default(), false);
        deck.wait = Wait::Message;
        let picture = |captions| Picture {
            pose: DeckPose::neutral(),
            size: (1, 1),
            format: wgpu::TextureFormat::Rgba8Unorm,
            captions,
        };
        deck.set_captions(true);
        assert_eq!(deck.wait(), Wait::Display);
        assert_ne!(picture(false), picture(deck.captions));
    }
}
