//! Planned sets as a paired phone shows them: read only, and complete without
//! the tracks, blocks, and transitions they were made from.

use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer, Serialize};
use ts_rs::TS;

use crate::{EnergyLevel, MixPoint, SetPlanId, TrackSection};

/// A planned set with everything needed to draw it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SetSheet {
    /// The host's ID for the set. Only unique among that host's sets.
    pub id: SetPlanId,
    pub name: String,
    pub notes: String,
    pub blocks: Vec<SheetBlock>,
}

/// A block of a planned set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SheetBlock {
    pub name: String,
    pub notes: String,
    pub tracks: Vec<SheetTrack>,
}

/// A track at its place in a planned set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SheetTrack {
    /// The title tag, or the file name when the file has none.
    pub title: String,
    pub artist: Option<String>,
    #[ts(type = "number | null")]
    pub duration_ms: Option<u64>,
    pub bpm: Option<f64>,
    /// In Camelot notation, such as `8A`.
    pub camelot: Option<String>,
    pub energy: Option<EnergyLevel>,
    /// From the track's map. Empty without one. A phone leaves out a section it
    /// can't read, such as one of a kind added later.
    #[serde(deserialize_with = "readable_sections")]
    pub sections: Vec<TrackSection>,
    /// The mix into the next track of the set, also across blocks.
    pub mix: Option<SheetMix>,
}

fn readable_sections<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<TrackSection>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Section {
        Readable(TrackSection),
        Other(IgnoredAny),
    }
    let sections = Vec::<Section>::deserialize(deserializer)?;
    Ok(sections
        .into_iter()
        .filter_map(|section| match section {
            Section::Readable(section) => Some(section),
            Section::Other(_) => None,
        })
        .collect())
}

/// What the DJ saved about the mix from one track into the next.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SheetMix {
    /// `None` while only notes were made.
    pub setup: Option<SheetSetup>,
    pub notes: String,
    pub practiced: bool,
}

/// The two places a saved transition lines up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SheetSetup {
    /// The name of a [`crate::DoubleTransitionPreset`], as text so that a
    /// phone can still read a set that uses one added later.
    pub preset: String,
    /// In the track that is playing.
    pub point_a: MixPoint,
    /// In the track that comes in.
    pub point_b: MixPoint,
}
