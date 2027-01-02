//! Shazam, through the service its own apps use.
//!
//! The service has no public documentation or terms for other programs, so
//! it can change or stop at any time. Overtone says who it is, sends no
//! location or account, and asks rarely (see [`Shazam::limits`]).

mod signature;

use std::time::Duration;

use overtone_model::{IdentifyProvider, now_millis};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::http::Post;
use crate::{CLIP_RATE, Clip, IdentifyError, Limits, SongIdentifier, SongMatch};

const PROVIDER: IdentifyProvider = IdentifyProvider::Shazam;

pub struct Shazam<P> {
    http: P,
}

impl<P: Post> Shazam<P> {
    pub fn new(http: P) -> Self {
        Self { http }
    }
}

#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    matches: Vec<MatchInfo>,
    track: Option<Track>,
}

#[derive(Deserialize)]
struct MatchInfo {
    id: Option<String>,
    offset: Option<f64>,
    timeskew: Option<f64>,
}

#[derive(Deserialize)]
struct Track {
    title: String,
    /// The artists.
    #[serde(default)]
    subtitle: String,
    isrc: Option<String>,
    url: Option<String>,
}

impl<P: Post> SongIdentifier for Shazam<P> {
    fn provider(&self) -> IdentifyProvider {
        PROVIDER
    }

    /// 150 requests 3 seconds apart drew no refusals on January 1, 2027. The
    /// hourly and daily limits are far below that rate.
    fn limits(&self) -> Limits {
        Limits {
            gap: Duration::from_secs(3),
            per_hour: 60,
            per_day: 200,
        }
    }

    fn clip_seconds(&self) -> f64 {
        12.0
    }

    fn identify(&self, clip: &Clip) -> Result<Option<SongMatch>, IdentifyError> {
        let Some(uri) = signature::signature_uri(&clip.samples) else {
            return Ok(None);
        };
        // The service takes the time as 32 bits.
        let timestamp = now_millis() & 0xffff_ffff;
        let body = json!({
            "signature": {
                "samplems": clip.samples.len() as u64 * 1000 / u64::from(CLIP_RATE),
                "timestamp": timestamp,
                "uri": uri,
            },
            "timestamp": timestamp,
            "timezone": "UTC",
        });
        // Both IDs name this request only.
        let url = format!(
            "https://amp.shazam.com/discovery/v5/en/US/android/-/tag/{}/{}\
             ?sync=true&webv3=true&sampling=true&connected=&shazamapiversion=v3&sharehub=true&video=v3",
            Uuid::new_v4().to_string().to_uppercase(),
            Uuid::new_v4(),
        );
        let reply = self
            .http
            .post(&url, &body)
            .map_err(|message| IdentifyError::Network {
                provider: PROVIDER,
                message,
            })?;
        match reply.status {
            200 => {}
            204 => return Ok(None),
            status => {
                return Err(IdentifyError::Status {
                    provider: PROVIDER,
                    status,
                    retry_after: reply.retry_after,
                });
            }
        }
        let response: Response =
            serde_json::from_str(&reply.body).map_err(|err| IdentifyError::BadResponse {
                provider: PROVIDER,
                message: err.to_string(),
            })?;
        let found = response.matches.into_iter().next();
        let (id, offset, speed) =
            found.map_or((None, None, None), |m| (m.id, m.offset, m.timeskew));
        Ok(response.track.map(|track| SongMatch {
            recording: id.unwrap_or_else(|| format!("{} - {}", track.subtitle, track.title)),
            song_sec: offset,
            title: track.title,
            artist: track.subtitle,
            isrc: track.isrc,
            url: track.url,
            speed_percent: speed.map(|skew| skew * 100.0),
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use serde_json::Value;

    use super::*;
    use crate::http::Reply;

    struct Fake {
        reply: Result<Reply, String>,
        sent: RefCell<Vec<(String, Value)>>,
    }

    impl Post for &Fake {
        fn post(&self, url: &str, body: &Value) -> Result<Reply, String> {
            self.sent.borrow_mut().push((url.into(), body.clone()));
            self.reply.clone()
        }
    }

    fn fake(status: u16, body: &str) -> Fake {
        Fake {
            reply: Ok(Reply {
                status,
                retry_after: Some(Duration::from_secs(90)),
                body: body.into(),
            }),
            sent: RefCell::default(),
        }
    }

    fn clip() -> Clip {
        let samples = (0..12 * 16_000u32)
            .map(|i| {
                let t = f64::from(i) / 16_000.0;
                let hz = 400.0 + 200.0 * f64::from(i / 4_000 % 5);
                #[allow(clippy::cast_possible_truncation)]
                let sample = (8_000.0 * (std::f64::consts::TAU * hz * t).sin()) as i16;
                sample
            })
            .collect();
        Clip { samples }
    }

    #[test]
    fn reads_a_match_and_sends_nothing_about_the_listener() {
        let http = fake(
            200,
            r#"{"matches":[{"id":"1","offset":115.4,"timeskew":0.03,"frequencyskew":0.0299}],
                "track":{"title":"Roots","subtitle":"Myselor","isrc":"GB8KE2610934",
                         "url":"https://www.shazam.com/track/1/roots","hub":{}},"tagid":"x"}"#,
        );
        let found = Shazam::new(&http).identify(&clip()).expect("identify");
        assert_eq!(
            found,
            Some(SongMatch {
                recording: "1".into(),
                song_sec: Some(115.4),
                title: "Roots".into(),
                artist: "Myselor".into(),
                isrc: Some("GB8KE2610934".into()),
                url: Some("https://www.shazam.com/track/1/roots".into()),
                speed_percent: Some(3.0),
            })
        );
        let sent = http.sent.borrow();
        let (_, body) = &sent[0];
        let mut keys: Vec<&String> = body.as_object().expect("object").keys().collect();
        keys.sort();
        assert_eq!(keys, ["signature", "timestamp", "timezone"]);
        assert_eq!(body["timezone"], "UTC");
        assert_eq!(body["signature"]["samplems"], 12_000);
    }

    #[test]
    fn an_unknown_song_is_no_match() {
        for http in [fake(200, r#"{"matches":[],"tagid":"x"}"#), fake(204, "")] {
            assert_eq!(Shazam::new(&http).identify(&clip()), Ok(None));
        }
    }

    #[test]
    fn sends_a_refused_request_only_once() {
        let http = fake(429, "slow down");
        assert_eq!(
            Shazam::new(&http).identify(&clip()),
            Err(IdentifyError::Status {
                provider: PROVIDER,
                status: 429,
                retry_after: Some(Duration::from_secs(90)),
            })
        );
        assert_eq!(http.sent.borrow().len(), 1);
    }

    #[test]
    fn a_changed_response_is_an_error() {
        let http = fake(200, "<html>");
        assert!(matches!(
            Shazam::new(&http).identify(&clip()),
            Err(IdentifyError::BadResponse { .. })
        ));
    }

    #[test]
    fn silence_sends_nothing() {
        let http = fake(200, "{}");
        let silence = Clip {
            samples: vec![0; 192_000],
        };
        assert_eq!(Shazam::new(&http).identify(&silence), Ok(None));
        assert!(http.sent.borrow().is_empty());
    }
}
