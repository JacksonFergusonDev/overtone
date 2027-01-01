//! Names the song in a short clip of audio.
//!
//! Callers work with [`SongIdentifier`] and never with a particular service,
//! so adding or replacing one means writing another implementation and
//! listing it in [`provider`]. Providers make one request for each call and
//! never retry by themselves. The caller asks [`Pace`] before every request
//! and tells it how the service answered.
//!
//! See `engineering/decisions/song-identification.md`.

mod http;
mod pace;
mod shazam;

use std::time::Duration;

use overtone_model::IdentifyProvider;
use thiserror::Error;

pub use http::{Post, Reply, UreqPost};
pub use pace::{Limits, Pace, Wait};
pub use shazam::Shazam;

/// Samples per second in a [`Clip`].
pub const CLIP_RATE: u32 = 16_000;

/// Clips quieter than this hold nothing to identify (about -60 dBFS).
const SILENT_PEAK: u16 = 33;

/// Mono 16-bit audio at [`CLIP_RATE`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Clip {
    pub samples: Vec<i16>,
}

impl Clip {
    /// Converts samples in -1.0 to 1.0.
    pub fn from_f32(samples: &[f32]) -> Self {
        #[allow(clippy::cast_possible_truncation, reason = "clamped to the i16 range")]
        let samples = samples
            .iter()
            .map(|s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16)
            .collect();
        Self { samples }
    }

    pub fn is_silent(&self) -> bool {
        self.samples.iter().all(|s| s.unsigned_abs() < SILENT_PEAK)
    }
}

/// What a service says is playing in a clip.
#[derive(Debug, Clone, PartialEq)]
pub struct SongMatch {
    /// The service's ID for the matched recording.
    pub recording: String,
    /// Where in the song the clip starts, in seconds. `None` when the
    /// service doesn't say.
    pub song_sec: Option<f64>,
    pub title: String,
    pub artist: String,
    pub isrc: Option<String>,
    /// The song's page on the service.
    pub url: Option<String>,
    /// How much faster (or slower, below zero) the song plays in the clip
    /// than in its release, in percent.
    pub speed_percent: Option<f64>,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum IdentifyError {
    #[error(
        "Song identification is off. Turn it on in Settings or with `overtone-cli identify on`."
    )]
    Off,
    /// Overtone's own limits, or a pause the service asked for. Nothing was
    /// sent.
    #[error("{}", wait_message(*.provider, *.wait))]
    Wait {
        provider: IdentifyProvider,
        wait: Wait,
    },
    #[error("Couldn't reach {}. Check your internet connection.", .provider.label())]
    Network {
        provider: IdentifyProvider,
        message: String,
    },
    /// The service answered with something other than a result.
    #[error("{} answered with error {status}.", .provider.label())]
    Status {
        provider: IdentifyProvider,
        status: u16,
        retry_after: Option<Duration>,
    },
    #[error("{} sent a response Overtone couldn't read. The service may have changed.", .provider.label())]
    BadResponse {
        provider: IdentifyProvider,
        message: String,
    },
}

/// A wait in words, rounded up so that trying again then works.
fn about(wait: Duration) -> String {
    let (count, unit) = match wait.as_secs_f64().ceil() {
        secs if secs <= 90.0 => return "about a minute".into(),
        secs if secs <= 90.0 * 60.0 => ((secs / 60.0).ceil(), "minutes"),
        secs => ((secs / 3600.0).ceil(), "hours"),
    };
    format!("about {count} {unit}")
}

fn wait_message(provider: IdentifyProvider, wait: Wait) -> String {
    let name = provider.label();
    match wait {
        Wait::Limit(left) => format!(
            "You've reached Overtone's limit for {name} lookups. Try again in {}.",
            about(left)
        ),
        Wait::ServiceBusy(left) => format!(
            "{name} isn't taking requests right now, so Overtone is giving it a break. Try again in {}.",
            about(left)
        ),
    }
}

/// A service that can name a song from a clip.
pub trait SongIdentifier {
    fn provider(&self) -> IdentifyProvider;

    /// How often this service may be asked.
    fn limits(&self) -> Limits;

    /// Seconds of audio the service works best with.
    fn clip_seconds(&self) -> f64;

    /// Asks the service once. `None` when it doesn't know the song.
    fn identify(&self, clip: &Clip) -> Result<Option<SongMatch>, IdentifyError>;
}

/// The implementation of `provider`.
pub fn provider(provider: IdentifyProvider) -> Box<dyn SongIdentifier> {
    match provider {
        IdentifyProvider::Shazam => Box::new(Shazam::new(UreqPost::new())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_when_to_try_again() {
        let text = |wait| {
            IdentifyError::Wait {
                provider: IdentifyProvider::Shazam,
                wait,
            }
            .to_string()
        };
        assert!(text(Wait::Limit(Duration::from_secs(20))).ends_with("in about a minute."));
        assert!(text(Wait::Limit(Duration::from_secs(601))).ends_with("in about 11 minutes."));
        let busy = text(Wait::ServiceBusy(Duration::from_hours(3)));
        assert!(busy.starts_with("Shazam isn't taking requests"), "{busy}");
        assert!(busy.ends_with("in about 3 hours."), "{busy}");
    }

    #[test]
    fn near_silence_counts_as_silent() {
        assert!(Clip::from_f32(&[0.0, 0.0005, -0.0005]).is_silent());
        assert!(!Clip::from_f32(&[0.0, 0.01]).is_silent());
    }
}
