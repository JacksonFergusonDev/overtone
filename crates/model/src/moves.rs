//! The moves of a Quick Double transition, as a DJ would name them.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{DeckControl, DeckControlId, DeckSide};

/// What one move does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DeckMoveKind {
    /// One channel fader rises.
    FaderUp,
    /// One channel fader falls.
    FaderDown,
    /// One channel fader shuts at once.
    FaderCut,
    /// One fader falls while the other rises.
    Crossfade,
    /// The two faders swap at once.
    Cut,
    LowOff,
    LowOn,
    /// The two Low knobs swap: one deck gives up the bass and the other takes it.
    BassSwap,
    MidCut,
    MidRestore,
    HighCut,
    HighRestore,
    MidHighCut,
    MidHighRestore,
    /// A low-pass filter turns back toward noon.
    LowPassOpening,
    /// A low-pass filter turns further left.
    LowPassClosing,
    /// A high-pass filter turns further right.
    HighPassRising,
    /// A high-pass filter turns back toward noon.
    HighPassReleasing,
    EchoThrow,
    ReverbWash,
    Backspin,
    Brake,
    LoopRoll,
}

/// A move to leave out while you listen, named as a [`DeckMove`] is within a
/// list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SkippedMove {
    pub kind: DeckMoveKind,
    pub deck: DeckSide,
    pub nth: u8,
}

impl SkippedMove {
    pub const fn of(m: &DeckMove) -> Self {
        Self {
            kind: m.kind,
            deck: m.deck,
            nth: m.nth,
        }
    }
}

/// A control held still in place of a move that is left out.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HeldControl {
    pub deck: DeckSide,
    pub control: DeckControl,
    /// The bars from Drop 0 it is held between.
    pub from_bar: f32,
    pub to_bar: f32,
    /// A gain for a fader or EQ knob, `-1.0..=1.0` for the filter, a send
    /// level, or the platter's speed.
    pub value: f32,
}

/// Whether hearing a transition without a move is offered, and how different
/// it sounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Comparison {
    /// Not offered: the move brings the new track in, or is on its fader.
    Needed,
    /// Not offered: leaving it out changes too little to hear.
    TooQuiet,
    /// Offered, but the difference is small.
    Subtle,
    Clear,
}

/// One move of a transition. `(kind, deck, nth)` names it within a list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeckMove {
    pub kind: DeckMoveKind,
    /// The deck the move is on. For a joint move ([`DeckMoveKind::Crossfade`],
    /// [`DeckMoveKind::Cut`], [`DeckMoveKind::BassSwap`]), the deck that gains.
    /// Sends that open on both decks at once are one move, given as Deck A's
    /// with both in `targets`.
    pub deck: DeckSide,
    /// How many moves of this kind on this deck come before it.
    pub nth: u8,
    /// The controls that move. The first is the one to point at.
    pub targets: Vec<DeckControlId>,
    /// Bars from Drop 0 where it starts and ends.
    pub start_bar: f32,
    pub end_bar: f32,
    /// The first target's value before and after: a knob's angle in degrees
    /// clockwise from noon, a fader's `0.0..=1.0`, a platter's speed (`1.0`
    /// is normal), or a loop's length in beats. A send reports its peak as
    /// `to`.
    pub from: f32,
    pub to: f32,
    /// Done in one stroke, too fast to follow.
    pub instant: bool,
    /// What is held still to hear the transition without this move. Empty if
    /// it isn't offered, which [`Self::compare`] explains.
    pub held: Vec<HeldControl>,
    pub compare: Comparison,
    /// For a bass swap whose two basslines never play together when it is left
    /// out: the deck whose bass is the audible difference.
    pub lone_bass: Option<DeckSide>,
}
