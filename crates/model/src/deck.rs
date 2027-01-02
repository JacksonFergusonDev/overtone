//! The deck view's controls: where each one is drawn ([`DeckLayout`]) and
//! where it stands at one instant ([`DeckPose`]).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::DeckSide;

/// A kind of control on the deck view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DeckControl {
    Platter,
    /// The loop length display of a deck.
    Loop,
    Tempo,
    High,
    Mid,
    Low,
    Filter,
    Echo,
    Reverb,
    /// A channel fader.
    Fader,
    /// The mixer's crossfader, which belongs to neither deck.
    Crossfader,
}

impl DeckControl {
    pub const COUNT: usize = 11;

    pub const ALL: [Self; Self::COUNT] = [
        Self::Platter,
        Self::Loop,
        Self::Tempo,
        Self::High,
        Self::Mid,
        Self::Low,
        Self::Filter,
        Self::Echo,
        Self::Reverb,
        Self::Fader,
        Self::Crossfader,
    ];
}

/// One control: which deck it belongs to, if any, and what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeckControlId {
    pub deck: Option<DeckSide>,
    pub control: DeckControl,
}

/// A rectangle in the picture, from its top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LayoutRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Where a control is drawn, and where its text label goes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeckLayoutItem {
    pub id: DeckControlId,
    pub rect: LayoutRect,
    /// The page draws the control's name here. Absent for unnamed controls.
    pub label: Option<LayoutRect>,
}

/// Where everything in the deck view is, for one picture size.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeckLayout {
    /// The chassis of Deck A, the mixer, and Deck B.
    pub panels: Vec<LayoutRect>,
    pub controls: Vec<DeckLayoutItem>,
    /// The empty space left and right of the hardware, which is where
    /// captions can go when the picture is wide.
    pub margins: Vec<LayoutRect>,
}

/// Where one deck's controls stand. Indexed by [`DeckControl`].
///
/// A knob's value is its angle in degrees clockwise from noon, from `-150` to
/// `150`. A fader's is `0.0..=1.0`. The tempo slider's is `-1.0..=1.0` of its
/// range, the platter's is its mark's angle in degrees clockwise from the top,
/// and the loop display's is the loop length in beats, `0` without a loop.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ChannelPose {
    pub value: [f32; DeckControl::COUNT],
    /// How much each control is moving right now, `0.0..=1.0`.
    pub lit: [f32; DeckControl::COUNT],
}

impl ChannelPose {
    pub fn value(&self, control: DeckControl) -> f32 {
        self.value[control as usize]
    }

    pub fn lit(&self, control: DeckControl) -> f32 {
        self.lit[control as usize]
    }
}

/// Both decks and the crossfader at one instant.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DeckPose {
    pub a: ChannelPose,
    pub b: ChannelPose,
}

impl DeckPose {
    /// A mixer at rest: everything flat, sends off, and both faders down.
    pub fn neutral() -> Self {
        let mut channel = ChannelPose::default();
        channel.value[DeckControl::Echo as usize] = -150.0;
        channel.value[DeckControl::Reverb as usize] = -150.0;
        channel.value[DeckControl::Crossfader as usize] = 0.5;
        Self {
            a: channel,
            b: channel,
        }
    }

    pub fn channel(&self, side: DeckSide) -> &ChannelPose {
        match side {
            DeckSide::A => &self.a,
            DeckSide::B => &self.b,
        }
    }
}
