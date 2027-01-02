//! Hearing a transition with one move left out: what each kind of move would
//! have turned, and the one place that holds those controls still.
//!
//! [`held`] decides what "without" means. [`LiveMix`] is the live controls
//! with that already worked out, small and `Copy`, so the mixer and the deck
//! view apply it without searching, allocating, or locking.

use overtone_model::{
    DeckControl, DeckMove, DeckMoveKind, DeckSide, DoubleLiveControls, HeldControl, SkippedMove,
};

use super::dsp::db_to_linear;
use super::moves::deck_moves;
use super::platter::DeckSource;
use super::transition::{
    DeckAutomation, TransitionFrameTarget, deck_a_source, duck_vocals, evaluate_moves,
};

/// A bar before any timeline starts, and one after any ends.
pub const FROM_THE_START: f32 = -1000.0;
pub const TO_THE_END: f32 = 1000.0;
/// How far before a move its controls are read. Move edges are rounded to
/// 1/32 of a bar, so this is before the change itself.
const BEFORE_BARS: f32 = 1.0 / 32.0;
/// The most controls one move holds: two Lows, Mid and High, or two sends.
const MOST_HELD: usize = 2;

/// The controls `moves[index]` would have turned, each held where it belongs
/// without that move. Empty for a move that can't be left out.
///
/// `moves` are all of `controls`' moves, in order. A hold ends where a later
/// move on the same control starts.
pub(super) fn held(
    controls: DoubleLiveControls,
    moves: &[DeckMove],
    index: usize,
    bar_sec: f32,
) -> Vec<HeldControl> {
    let this = &moves[index];
    let on = |m: &DeckMove, deck: DeckSide, control: DeckControl| {
        m.targets
            .iter()
            .any(|t| t.deck == Some(deck) && t.control == control)
    };
    let before = |deck: DeckSide, control: DeckControl| {
        let target = evaluate_moves(
            controls.transition,
            this.start_bar - BEFORE_BARS,
            bar_sec,
            controls.bass_owner,
            controls.solo,
        );
        let channel = match deck {
            DeckSide::A => target.deck_a,
            DeckSide::B => target.deck_b,
        };
        value_of(&channel, control)
    };
    this.targets
        .iter()
        .filter_map(|target| {
            let (deck, control) = (target.deck?, target.control);
            // Since the move before this one on the same control.
            let since = moves[..index]
                .iter()
                .rev()
                .find(|m| on(m, deck, control))
                .map_or(FROM_THE_START, |m| m.end_bar);
            let just_before = || (before(deck, control), this.start_bar - BEFORE_BARS);
            let (value, from_bar) = match this.kind {
                // As if you never touched the EQ: both basslines play.
                DeckMoveKind::BassSwap => (1.0, since),
                // The knob stays where it was.
                DeckMoveKind::LowOff
                | DeckMoveKind::LowOn
                | DeckMoveKind::MidCut
                | DeckMoveKind::MidRestore
                | DeckMoveKind::HighCut
                | DeckMoveKind::HighRestore
                | DeckMoveKind::MidHighCut
                | DeckMoveKind::MidHighRestore => just_before(),
                // No filter, and no send.
                DeckMoveKind::LowPassOpening
                | DeckMoveKind::LowPassClosing
                | DeckMoveKind::HighPassRising
                | DeckMoveKind::HighPassReleasing
                | DeckMoveKind::EchoThrow
                | DeckMoveKind::ReverbWash => (0.0, since),
                // The platter plays on at its normal speed.
                DeckMoveKind::Backspin | DeckMoveKind::Brake | DeckMoveKind::LoopRoll => {
                    (1.0, since)
                }
                // The outgoing track keeps playing. The incoming one would
                // just stay up or never be heard, which teaches nothing.
                DeckMoveKind::FaderDown | DeckMoveKind::FaderCut if this.deck == DeckSide::A => {
                    just_before()
                }
                // Without these the new track never arrives.
                DeckMoveKind::FaderDown
                | DeckMoveKind::FaderCut
                | DeckMoveKind::FaderUp
                | DeckMoveKind::Crossfade
                | DeckMoveKind::Cut => return None,
            };
            let to_bar = moves[index + 1..]
                .iter()
                .find(|m| on(m, deck, control))
                .map_or(TO_THE_END, |m| m.start_bar);
            Some(HeldControl {
                deck,
                control,
                from_bar,
                to_bar,
                value,
            })
        })
        .collect()
}

/// A channel's setting in the evaluator's own units, as a hold gives it.
fn value_of(deck: &DeckAutomation, control: DeckControl) -> f32 {
    match control {
        DeckControl::High => deck.high,
        DeckControl::Mid => deck.mid,
        DeckControl::Low => deck.low,
        DeckControl::Filter => deck.filter,
        DeckControl::Echo => deck.echo_send,
        DeckControl::Reverb => deck.reverb_send,
        DeckControl::Fader => deck.fader,
        DeckControl::Platter | DeckControl::Loop => deck.source.speed,
        DeckControl::Tempo | DeckControl::Crossfader => 0.0,
    }
}

/// The live controls with the move to leave out already worked out.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LiveMix {
    controls: DoubleLiveControls,
    held: [Option<HeldControl>; MOST_HELD],
}

impl LiveMix {
    /// Works out [`DoubleLiveControls::without`] on a timeline with
    /// `pre_roll_bars` before Drop 0 and `post_drop_bars` after it. A move
    /// that these controls don't make, or that can't be left out, is cleared
    /// from [`Self::controls`] rather than guessed at.
    ///
    /// Lists the moves when something is to be left out, so not for the audio
    /// callback.
    pub fn resolve(controls: DoubleLiveControls, pre_roll_bars: u32, post_drop_bars: u32) -> Self {
        let mut controls = controls.sanitized();
        if let Some(skipped) = controls.without {
            let found = deck_moves(controls, pre_roll_bars, post_drop_bars)
                .into_iter()
                .find(|m| SkippedMove::of(m) == skipped);
            match found {
                Some(m) if !m.held.is_empty() => return Self::holding(controls, &m.held),
                _ => controls.without = None,
            }
        }
        Self::holding(controls, &[])
    }

    /// `controls` with `held` held, whether or not it can be heard.
    pub(super) fn holding(controls: DoubleLiveControls, held: &[HeldControl]) -> Self {
        let mut slots = [None; MOST_HELD];
        for (slot, &control) in slots.iter_mut().zip(held) {
            *slot = Some(control);
        }
        Self {
            controls,
            held: slots,
        }
    }

    pub fn controls(&self) -> DoubleLiveControls {
        self.controls
    }

    /// Both channels at `bar_rel` bars from Drop 0, with the vocal levels the
    /// decks are playing there. Everything not held is exactly as the
    /// transition has it, Vocal Duck included.
    pub fn evaluate(
        &self,
        bar_rel: f32,
        bar_sec: f32,
        vocal_a: f32,
        vocal_b: f32,
    ) -> TransitionFrameTarget {
        let mut target = evaluate_moves(
            self.controls.transition,
            bar_rel,
            bar_sec,
            self.controls.bass_owner,
            self.controls.solo,
        );
        // Decided by the faders of the whole transition, so leaving a move
        // out never starts or stops a duck.
        let ducked = duck_vocals(&mut target, self.controls.transition, vocal_a, vocal_b);
        for hold in self.held.iter().flatten() {
            if bar_rel < hold.from_bar || bar_rel >= hold.to_bar {
                continue;
            }
            let channel = match hold.deck {
                DeckSide::A => &mut target.deck_a,
                DeckSide::B => &mut target.deck_b,
            };
            match hold.control {
                DeckControl::High => channel.high = hold.value,
                DeckControl::Mid => {
                    channel.mid = hold.value
                        * if ducked == Some(hold.deck) {
                            db_to_linear(-3.5)
                        } else {
                            1.0
                        };
                }
                DeckControl::Low => channel.low = hold.value,
                DeckControl::Filter => channel.filter = hold.value,
                DeckControl::Echo => channel.echo_send = hold.value,
                DeckControl::Reverb => channel.reverb_send = hold.value,
                DeckControl::Fader => channel.fader = hold.value,
                DeckControl::Platter | DeckControl::Loop => channel.source = DeckSource::NORMAL,
                DeckControl::Tempo | DeckControl::Crossfader => {}
            }
        }
        target
    }

    /// Where Deck A's platter or loop has it reading, as [`Self::evaluate`]
    /// reports it, with the bar position in `f64` for placing samples.
    pub fn deck_a_source(&self, bar_rel: f64, bar_sec: f32) -> DeckSource {
        #[allow(clippy::cast_possible_truncation)]
        let bar = bar_rel as f32;
        let held = self.held.iter().flatten().any(|hold| {
            hold.deck == DeckSide::A
                && matches!(hold.control, DeckControl::Platter | DeckControl::Loop)
                && bar >= hold.from_bar
                && bar < hold.to_bar
        });
        if held {
            DeckSource::NORMAL
        } else {
            deck_a_source(
                self.controls.transition,
                bar_rel,
                bar_sec,
                self.controls.solo,
            )
        }
    }
}

#[cfg(test)]
mod tests;
