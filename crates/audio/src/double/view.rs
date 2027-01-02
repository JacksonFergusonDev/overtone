//! Where every control of the two decks stands at one instant, for the deck
//! view. It asks the same evaluator as the mixer, so the picture can't differ
//! from what you hear.

use std::sync::Arc;

use overtone_model::{ChannelPose, DeckControl, DeckPose, DoubleLiveControls, eq_angle_from_gain};

use super::mixer::{DoubleSession, compute_shift_frames, vocal_at};
use super::platter::DeckSource;
use super::transition::{
    DeckAutomation, TransitionFrameTarget, deck_a_source, evaluate_transition,
};

/// How far a knob turns each way from noon, in degrees.
const KNOB_TRAVEL_DEG: f32 = 150.0;
/// The tempo slider's range, either side of zero, in percent.
const TEMPO_RANGE_PCT: f64 = 16.0;
/// A 12" record at `33 1/3` rpm turns this many degrees a second.
const PLATTER_DEG_PER_SEC: f64 = 200.0;
/// A control counts as moving if it differs this far either side of now.
const MOVING_WINDOW_SEC: f64 = 0.1;
/// The change across the window at which a knob (degrees) or a fader counts as
/// fully moving.
const KNOB_MOVING_DEG: f32 = 0.3;
const FADER_MOVING: f32 = 0.002;

/// Whether the platters turn with the music.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeckMotion {
    #[default]
    Full,
    /// For reduced motion: a platter at normal speed holds still, and its mark
    /// only shows a turntable or loop move pulling it off.
    Reduced,
}

/// What a session's geometry and curves say about the decks, without its audio.
#[derive(Debug, Clone)]
pub struct DeckTimeline {
    sample_rate: u32,
    drop_frame: usize,
    bar_frames: usize,
    curve_step_frames: usize,
    anchor_a: usize,
    anchor_b: usize,
    tempo_ratio_b: f64,
    vocal_a: Arc<Vec<f32>>,
    vocal_b: Arc<Vec<f32>>,
}

/// The evaluator's answer at one instant, with what it was asked.
struct Moment {
    target: TransitionFrameTarget,
    /// Timeline seconds from Drop 0.
    rel_sec: f64,
}

impl DeckTimeline {
    pub fn of(session: &DoubleSession) -> Self {
        Self {
            sample_rate: session.sample_rate.max(8_000),
            drop_frame: session.drop_frame,
            bar_frames: session.bar_frames.max(1),
            curve_step_frames: session.curve_step_frames.max(1),
            anchor_a: session.deck_a.anchor_frame,
            anchor_b: session.deck_b.anchor_frame,
            tempo_ratio_b: session.tempo_ratio_b,
            vocal_a: Arc::clone(&session.deck_a.vocal_curve),
            vocal_b: Arc::clone(&session.deck_b.vocal_curve),
        }
    }

    fn bar_sec(&self) -> f64 {
        self.bar_frames as f64 / f64::from(self.sample_rate)
    }

    /// The mixer's evaluation at `position_sec` on the shared timeline.
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    fn at(&self, controls: DoubleLiveControls, position_sec: f64) -> Moment {
        let src = position_sec.max(0.0) * f64::from(self.sample_rate);
        let from_drop = src - self.drop_frame as f64;
        let bar_rel = from_drop / self.bar_frames as f64;
        let bar_sec = self.bar_sec() as f32;
        // The vocal levels are read where the mixer reads the samples.
        let (vocal_a, vocal_b) = if controls.transition.vocal_ducking {
            let source = deck_a_source(controls.transition, bar_rel, bar_sec, controls.solo);
            let read_a =
                (self.anchor_a as f64 + from_drop + source.offset_bars * self.bar_frames as f64)
                    .round() as isize;
            let shift = compute_shift_frames(self.bar_frames, self.sample_rate, controls);
            let read_b = (self.anchor_b as isize)
                .saturating_add(src.round() as isize - self.drop_frame as isize)
                .saturating_sub(shift);
            (
                vocal_at(&self.vocal_a, read_a, self.curve_step_frames),
                vocal_at(&self.vocal_b, read_b, self.curve_step_frames),
            )
        } else {
            (0.0, 0.0)
        };
        Moment {
            target: evaluate_transition(
                controls.transition,
                bar_rel as f32,
                bar_sec,
                controls.bass_owner,
                controls.solo,
                vocal_a,
                vocal_b,
            ),
            rel_sec: from_drop / f64::from(self.sample_rate),
        }
    }

    /// Both decks at `position_sec` seconds on the shared timeline.
    #[allow(clippy::cast_possible_truncation)]
    pub fn pose(
        &self,
        controls: DoubleLiveControls,
        position_sec: f64,
        motion: DeckMotion,
    ) -> DeckPose {
        let controls = controls.sanitized();
        let now = self.at(controls, position_sec);
        let before = self.at(controls, position_sec - MOVING_WINDOW_SEC);
        let after = self.at(controls, position_sec + MOVING_WINDOW_SEC);
        let bar_rel = now.rel_sec / self.bar_sec();
        let source_a = deck_a_source(
            controls.transition,
            bar_rel,
            self.bar_sec() as f32,
            controls.solo,
        );
        // Deck B's shift by bar offset and nudge, which moves its record too.
        let shift_sec = compute_shift_frames(self.bar_frames, self.sample_rate, controls) as f64
            / f64::from(self.sample_rate);
        let steady = match motion {
            DeckMotion::Full => now.rel_sec,
            DeckMotion::Reduced => 0.0,
        };
        let turn = |sec: f64| (sec * PLATTER_DEG_PER_SEC).rem_euclid(360.0) as f32;

        let mut a = channel(
            &now.target.deck_a,
            &before.target.deck_a,
            &after.target.deck_a,
        );
        place_platter(
            &mut a,
            turn(steady + source_a.offset_bars * self.bar_sec()),
            source_a,
        );

        let mut b = channel(
            &now.target.deck_b,
            &before.target.deck_b,
            &after.target.deck_b,
        );
        place_platter(
            &mut b,
            turn((steady - shift_sec) * self.tempo_ratio_b),
            now.target.deck_b.source,
        );
        b.value[DeckControl::Tempo as usize] =
            (((self.tempo_ratio_b - 1.0) * 100.0 / TEMPO_RANGE_PCT) as f32).clamp(-1.0, 1.0);
        DeckPose { a, b }
    }
}

fn place_platter(pose: &mut ChannelPose, angle: f32, source: DeckSource) {
    pose.value[DeckControl::Platter as usize] = angle;
    pose.value[DeckControl::Loop as usize] = source.loop_bars * 4.0;
    let off_normal = (source.speed - 1.0).abs() > 1e-3 || source.loop_bars > 0.0;
    pose.lit[DeckControl::Platter as usize] = f32::from(u8::from(off_normal));
    pose.lit[DeckControl::Loop as usize] = f32::from(u8::from(source.loop_bars > 0.0));
}

/// Where a deck's knobs and fader stand, as the picture and the list of moves
/// measure them: knobs in degrees clockwise from noon, the fader `0.0..=1.0`.
pub(super) fn readings(deck: &DeckAutomation) -> [(DeckControl, f32); 7] {
    let send = |gain: f32| gain.clamp(0.0, 1.0) * 2.0 * KNOB_TRAVEL_DEG - KNOB_TRAVEL_DEG;
    [
        (DeckControl::High, eq_angle_from_gain(deck.high)),
        (DeckControl::Mid, eq_angle_from_gain(deck.mid)),
        (DeckControl::Low, eq_angle_from_gain(deck.low)),
        (
            DeckControl::Filter,
            deck.filter.clamp(-1.0, 1.0) * KNOB_TRAVEL_DEG,
        ),
        (DeckControl::Echo, send(deck.echo_send)),
        (DeckControl::Reverb, send(deck.reverb_send)),
        (DeckControl::Fader, deck.fader.clamp(0.0, 1.0)),
    ]
}

/// The mixer channel's knobs and fader, and which of them are moving.
fn channel(now: &DeckAutomation, before: &DeckAutomation, after: &DeckAutomation) -> ChannelPose {
    let mut pose = ChannelPose::default();
    for (((control, value), (_, was)), (_, will)) in readings(now)
        .into_iter()
        .zip(readings(before))
        .zip(readings(after))
    {
        let full = if control == DeckControl::Fader {
            FADER_MOVING
        } else {
            KNOB_MOVING_DEG
        };
        pose.value[control as usize] = value;
        pose.lit[control as usize] = ((will - was).abs() / full).min(1.0);
    }
    // Parked: the engine mixes with the channel faders.
    pose.value[DeckControl::Crossfader as usize] = 0.5;
    pose
}

#[cfg(test)]
mod tests;
