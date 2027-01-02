use serde::{Deserialize, Serialize};
use ts_rs::TS;

named_enum! {
    /// A service that names songs by sound.
    IdentifyProvider {
        Shazam => "shazam",
    }
}

impl IdentifyProvider {
    /// The name to show people.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Shazam => "Shazam",
        }
    }
}

/// A song a service recognized in a recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct IdentifiedSong {
    pub provider: IdentifyProvider,
    pub title: String,
    pub artist: String,
    pub isrc: Option<String>,
    /// The song's page on the service.
    pub url: Option<String>,
    /// How much faster (or slower, below zero) it plays than its release, in
    /// percent.
    pub speed_percent: Option<f64>,
    /// Where the matching clip starts in the recording.
    pub heard_at_sec: f64,
}
