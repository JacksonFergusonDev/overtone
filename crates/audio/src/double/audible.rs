//! How much you would hear a move being left out, worked out from the gains
//! that reach the output, without rendering any audio.
//!
//! Each deck is taken to have the same level at every frequency of
//! [`FREQUENCIES`] and to be unrelated to the other, so their powers add. At
//! each instant of the move with a bar either side, the difference leaving it
//! out makes is compared with the whole mix at that frequency, which is what
//! would mask it. A move's figure is the largest difference that lasts half a
//! beat.
//!
//! An echo or reverb counts by what is sent into it. Its tail comes out
//! quieter than that, but is heard in the gaps between hits.

use overtone_model::{Comparison, DeckMove, DeckMoveKind, DeckSide, DoubleLiveControls};

use super::dsp::{DeckGains, isolator_gain};
use super::fx::StereoTptSvf;
use super::platter::DeckSource;
use super::skip::LiveMix;
use super::transition::DeckAutomation;

/// Kick, bassline, voices, presence and hats.
pub(super) const FREQUENCIES: [f64; 5] = [55.0, 150.0, 1_000.0, 5_000.0, 9_000.0];
const SAMPLE_RATE: f64 = 48_000.0;
/// Only the ramps that keep a cut from clicking depend on the tempo.
const BAR_SEC: f32 = 2.0;
const STEPS_PER_BAR: f32 = 32.0;
/// Half a beat of steps: anything shorter goes by unnoticed.
const LASTING: usize = 4;
/// The least mix a difference is compared with, as power: one deck 10 dB down.
const QUIETEST_MIX: f64 = 0.1;
/// A difference this far below the mix (-18 dB, about 1 dB of level) can't be
/// heard in music.
pub(super) const INAUDIBLE: f64 = 0.126;
/// One below this (-8 dB, about 3 dB of level) is small.
pub(super) const SUBTLE: f64 = 0.398;
/// A bassline at least this loud (-12 dB) is there to clash with another.
const BASS_THERE: f64 = 0.25;

/// One deck at one frequency: what its fader passes and what its sends take.
#[derive(Clone, Copy)]
struct Level {
    dry: f64,
    sent: f64,
}

fn level(deck: &DeckAutomation, hz: f64) -> Level {
    let gains = DeckGains {
        low: deck.low,
        mid: deck.mid,
        high: deck.high,
        fader: 1.0,
    };
    let channel = isolator_gain(hz, gains, SAMPLE_RATE)
        * StereoTptSvf::gain(hz, deck.filter, deck.filter_res, SAMPLE_RATE);
    // Sends are taken before the fader.
    Level {
        dry: channel * f64::from(deck.fader),
        sent: channel * f64::from(deck.echo_send + deck.reverb_send),
    }
}

/// Whether a platter or loop has the two reading different audio.
fn reads_elsewhere(a: DeckSource, b: DeckSource) -> bool {
    a != b && (a != DeckSource::NORMAL || b != DeckSource::NORMAL)
}

/// How different `m` left out sounds, given what it would hold, and for a bass
/// swap with only one bassline to hear, whose.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
pub(super) fn compare(
    controls: DoubleLiveControls,
    m: &DeckMove,
    pre_roll_bars: u32,
    post_drop_bars: u32,
) -> (Comparison, Option<DeckSide>) {
    let played = LiveMix::holding(controls, &[]);
    let left_out = LiveMix::holding(controls, &m.held);
    // What Loop move repeats.
    let from = (m.start_bar - 1.0).max(-(pre_roll_bars as f32));
    let to = (m.end_bar + 1.0).min(post_drop_bars as f32);
    let steps = ((to - from) * STEPS_PER_BAR).max(0.0) as u32;

    let mut differences = Vec::with_capacity(steps as usize + 1);
    let mut basses_together = 0;
    let mut bass_change = [0.0_f64; 2];
    for i in 0..=steps {
        let bar = from + i as f32 / STEPS_PER_BAR;
        let was = played.evaluate(bar, BAR_SEC, 0.0, 0.0);
        let is = left_out.evaluate(bar, BAR_SEC, 0.0, 0.0);
        let decks = [(was.deck_a, is.deck_a), (was.deck_b, is.deck_b)];
        let mut loudest = 0.0_f64;
        for (f, hz) in FREQUENCIES.into_iter().enumerate() {
            let (mut mix_was, mut mix_is, mut difference) = (0.0, 0.0, 0.0);
            let mut basses = [0.0; 2];
            for (side, (was, is)) in decks.iter().enumerate() {
                let (a, b) = (level(was, hz), level(is, hz));
                mix_was += a.dry * a.dry;
                mix_is += b.dry * b.dry;
                let mut change = (a.dry - b.dry).powi(2) + (a.sent - b.sent).powi(2);
                if reads_elsewhere(was.source, is.source) {
                    change = change.max(a.dry.max(b.dry).powi(2));
                }
                difference += change;
                basses[side] = b.dry;
                if f == 0 {
                    bass_change[side] = bass_change[side].max(change);
                }
            }
            if f == 0 && basses.iter().all(|&bass| bass >= BASS_THERE) {
                basses_together += 1;
            }
            loudest = loudest.max(difference / mix_was.max(mix_is).max(QUIETEST_MIX));
        }
        differences.push(loudest.sqrt());
    }
    differences.sort_by(|a, b| b.total_cmp(a));
    let lasting = differences.get(LASTING - 1).copied().unwrap_or(0.0);
    let verdict = if lasting < INAUDIBLE {
        Comparison::TooQuiet
    } else if lasting < SUBTLE {
        Comparison::Subtle
    } else {
        Comparison::Clear
    };
    let lone = (m.kind == DeckMoveKind::BassSwap && basses_together < LASTING).then_some(
        if bass_change[0] > bass_change[1] {
            DeckSide::A
        } else {
            DeckSide::B
        },
    );
    (verdict, lone)
}

#[cfg(test)]
mod tests;
