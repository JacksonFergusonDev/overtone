//! The moves of a Quick Double transition, as a DJ would name them.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{DeckControlId, DeckSide};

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
}
