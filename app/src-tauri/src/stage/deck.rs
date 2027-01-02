//! The deck view on the drawing thread: where the controls are now, and
//! drawing them only when that changes.

use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use overtone_audio::{DeckView, PlaybackEngine, double::DeckMotion};
use overtone_core::model::{DeckControl, DeckPose};
use overtone_visualizer::deck::{DeckColors, DeckPainter};
use overtone_visualizer::stage::{Drawn, Stage};

/// How long to wait before looking again when nothing moved: a frame while
/// playing, and a couple while paused, where only a seek or a new setting can
/// change anything.
const PLAYING_WAIT: Duration = Duration::from_millis(8);
const PAUSED_WAIT: Duration = Duration::from_millis(33);
/// How fast a knob follows the sound. Short enough that a cut still snaps.
const VALUE_SECONDS: f32 = 0.015;
/// How fast a control's light comes and goes.
const LIGHT_SECONDS: f32 = 0.12;

/// The playback position between the audio engine's updates, which come once
/// per output buffer.
#[derive(Debug, Default)]
struct Clock {
    /// A position, when it was true, and the report it came from.
    base: Option<(f64, Instant, f64)>,
}

impl Clock {
    /// A jump further than this is a seek, not drift.
    const SEEK_SECONDS: f64 = 0.05;

    fn at(&mut self, reported: f64, playing: bool, now: Instant) -> f64 {
        if !playing {
            self.base = None;
            return reported;
        }
        if let Some((position, when, last)) = self.base {
            let predicted = position + now.duration_since(when).as_secs_f64();
            if (reported - predicted).abs() < Self::SEEK_SECONDS {
                if reported.to_bits() == last.to_bits() {
                    return predicted;
                }
                // Lean toward each new report, so the motion stays even.
                let corrected = predicted + 0.1 * (reported - predicted);
                self.base = Some((corrected, now, reported));
                return corrected;
            }
        }
        self.base = Some((reported, now, reported));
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
    /// How long the thread may sleep before the next look.
    wait: Option<Duration>,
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
            wait: None,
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

    /// How long the thread may wait for a message before the next frame;
    /// nothing while each frame is paced by the display.
    pub fn wait(&self) -> Option<Duration> {
        self.wait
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
        };
        let rest = Some(if playing { PLAYING_WAIT } else { PAUSED_WAIT });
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
        let painter = self.painter.as_ref()?;
        let colors = self.colors;
        let drawn = stage.paint(|queue, encoder, view| {
            painter.draw(queue, encoder, view, picture.size, &picture.pose, colors);
        });
        match drawn {
            Drawn::Presented => {
                self.drawn = Some(picture);
                // The display paces a moving picture; a still one is done.
                self.wait = (!playing).then_some(PAUSED_WAIT);
                self.answer(&Ok(()));
            }
            Drawn::Occluded => {
                self.wait = Some(Duration::from_millis(100));
                self.answer(&Ok(()));
            }
            Drawn::Retry => self.wait = Some(PLAYING_WAIT),
            Drawn::Lost => {}
        }
        Some(drawn)
    }

    /// Draws again next time, as after the surface was replaced.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn disturb(&mut self) {
        self.drawn = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_millis(5);

    #[test]
    fn the_clock_moves_between_reports_and_snaps_on_a_seek() {
        let mut clock = Clock::default();
        let start = Instant::now();
        assert!((clock.at(10.0, true, start) - 10.0).abs() < 1e-9);
        // The same report again: time goes on.
        assert!((clock.at(10.0, true, start + STEP) - 10.005).abs() < 1e-9);
        // A report a little ahead is leaned toward.
        let leaned = clock.at(10.02, true, start + 2 * STEP);
        assert!(leaned > 10.01 && leaned < 10.02, "{leaned}");
        assert!((clock.at(42.0, true, start + 3 * STEP) - 42.0).abs() < 1e-9);
        // Paused, the report is the truth.
        assert!((clock.at(41.0, false, start + 4 * STEP) - 41.0).abs() < 1e-9);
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
}
