//! Saved transitions and blocks: short chains of tracks that mix well.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    DeckSide, DoubleStretchMode, DoubleTransitionConfig, TrackId, UnixMillis, VibePath,
    VibePathError,
};

/// Stable database identifier for a saved transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(transparent)]
pub struct TransitionId(pub i64);

/// Stable database identifier for a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(transparent)]
pub struct BlockId(pub i64);

/// The drop or cue a track is lined up at.
///
/// The label and time are kept beside the anchor id because ids such as
/// `drop-2` name a different place once a track is analyzed again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MixPoint {
    pub anchor_id: String,
    pub label: String,
    /// In seconds from the start of the original track.
    pub position_sec: f32,
}

/// Everything Quick Double needs to set a transition up again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TransitionSettings {
    pub point_a: MixPoint,
    pub point_b: MixPoint,
    pub transition: DoubleTransitionConfig,
    pub bass_owner: DeckSide,
    pub stretch_mode: DoubleStretchMode,
    pub bar_offset_b: i32,
    pub nudge_ms: f32,
    pub post_drop_bars: u32,
}

/// Which saved transition a save writes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SaveTarget {
    /// The one saved for the same two places, or else the pair's notes.
    #[default]
    SamePlaces,
    /// The one being edited, wherever its places have moved to.
    Transition(TransitionId),
    /// A second one beside any saved before.
    New,
}

/// A transition from one track into another: a setup worked out in Quick
/// Double, the DJ's notes, or both.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SavedTransition {
    pub id: TransitionId,
    pub track_a: TrackId,
    pub track_b: TrackId,
    /// `None` while only notes were made.
    pub settings: Option<TransitionSettings>,
    pub notes: String,
    /// The DJ marked it as practiced.
    pub practiced: bool,
    pub created_at: UnixMillis,
    pub updated_at: UnixMillis,
}

/// One track in a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BlockTrack {
    pub track_id: TrackId,
    /// The saved transition chosen for the mix into the next track. `None`
    /// stands for the newest one saved for the two tracks, if any.
    pub transition_id: Option<TransitionId>,
}

/// A short chain of tracks that mix well, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Block {
    pub id: BlockId,
    pub name: String,
    pub notes: String,
    pub tracks: Vec<BlockTrack>,
    pub created_at: UnixMillis,
    pub updated_at: UnixMillis,
}

/// Stable database identifier for a planned set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(transparent)]
pub struct SetPlanId(pub i64);

/// Blocks in the order they are meant to be played.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SetPlan {
    pub id: SetPlanId,
    pub name: String,
    pub notes: String,
    pub blocks: Vec<BlockId>,
    pub created_at: UnixMillis,
    pub updated_at: UnixMillis,
}

/// Checks a block's or planned set's name, which becomes a crate and playlist name. It follows
/// the rules for one level of a vibe; a `/` is not allowed.
pub fn block_name(input: &str) -> Result<VibePath, BlockNameError> {
    let path = VibePath::parse(input).map_err(|err| match err {
        VibePathError::Empty => BlockNameError::Empty,
        VibePathError::EmptySegment => BlockNameError::Forbidden("/".to_owned()),
        VibePathError::TooLong => BlockNameError::TooLong,
        VibePathError::ForbiddenText(text) => BlockNameError::Forbidden(text),
    })?;
    if path.depth() > 1 {
        return Err(BlockNameError::Forbidden("/".to_owned()));
    }
    Ok(path)
}

/// Why a block's name was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BlockNameError {
    #[error("the name is empty")]
    Empty,
    #[error("the name is too long")]
    TooLong,
    #[error("names can't contain {0:?}")]
    Forbidden(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_names_are_one_crate_level() {
        assert_eq!(
            block_name("  Peak   time ").expect("name").name(),
            "Peak time"
        );
        assert_eq!(block_name(" "), Err(BlockNameError::Empty));
        for name in ["Peak/Late", "/Peak", "a%%b", "a:b", "#1"] {
            assert!(
                matches!(block_name(name), Err(BlockNameError::Forbidden(_))),
                "{name}"
            );
        }
    }
}
