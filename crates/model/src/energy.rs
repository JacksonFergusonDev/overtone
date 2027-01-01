//! How much energy a track has, as the DJ rates it.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{TrackId, TrackSection};

/// An energy level from 1 (calm) to 5 (peak). Only the DJ sets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export, type = "number")]
#[serde(try_from = "u8", into = "u8")]
pub struct EnergyLevel(u8);

impl EnergyLevel {
    pub const MIN: u8 = 1;
    pub const MAX: u8 = 5;
}

/// A level outside 1 to 5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("energy goes from 1 to 5, not {0}")]
pub struct EnergyLevelError(pub u8);

impl TryFrom<u8> for EnergyLevel {
    type Error = EnergyLevelError;

    fn try_from(level: u8) -> Result<Self, Self::Error> {
        if (Self::MIN..=Self::MAX).contains(&level) {
            Ok(Self(level))
        } else {
            Err(EnergyLevelError(level))
        }
    }
}

impl From<EnergyLevel> for u8 {
    fn from(level: EnergyLevel) -> Self {
        level.0
    }
}

/// The level the DJ gave a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackEnergy {
    pub track_id: TrackId,
    pub level: EnergyLevel,
}

/// The sections in a track's stored map, without the rest of the map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackSections {
    pub track_id: TrackId,
    pub sections: Vec<TrackSection>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_go_from_one_to_five() {
        for level in 1..=5 {
            assert_eq!(EnergyLevel::try_from(level).map(u8::from), Ok(level));
        }
        for level in [0, 6] {
            assert_eq!(EnergyLevel::try_from(level), Err(EnergyLevelError(level)));
            assert!(serde_json::from_str::<EnergyLevel>(&level.to_string()).is_err());
        }
    }
}
