//! A small HTTP seam so providers can be tested against recorded responses.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use overtone_model::Provider;
use serde::de::DeserializeOwned;

use crate::LookupError;

/// Default minimum intervals between requests to the same provider host.
pub const DEFAULT_RATE_LIMITS: &[(&str, Duration)] = &[
    ("musicbrainz.org", Duration::from_millis(1_100)),
    ("api.discogs.com", Duration::from_millis(1_100)),
    ("api.acoustid.org", Duration::from_millis(350)),
];

/// A response: status and body text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

/// Performs GET requests. Implemented by [`UreqHttp`] and by test fakes.
pub trait Http: Send + Sync {
    fn get(&self, url: &str, headers: &[(&str, String)]) -> Result<HttpResponse, String>;
}

/// Fetches `url` with `headers`, verifies HTTP 200, and parses the JSON body.
pub(crate) fn get_json<T: DeserializeOwned>(
    http: &dyn Http,
    provider: Provider,
    url: &str,
    headers: &[(&str, String)],
) -> Result<T, LookupError> {
    let response = http
        .get(url, headers)
        .map_err(|message| LookupError::Network { provider, message })?;
    if response.status != 200 {
        return Err(LookupError::Status {
            provider,
            status: response.status,
            message: response.body.chars().take(200).collect(),
        });
    }
    serde_json::from_str(&response.body).map_err(|err| LookupError::BadResponse {
        provider,
        message: err.to_string(),
    })
}

/// The real client: `ureq` with rustls, a fixed User-Agent, a timeout, and
/// a minimum gap between requests to the same host (MusicBrainz allows one
/// request per second).
pub struct UreqHttp {
    agent: ureq::Agent,
    user_agent: String,
    min_gap: HashMap<String, Duration>,
    last: Mutex<HashMap<String, Instant>>,
}

impl UreqHttp {
    pub fn new(user_agent: String) -> Self {
        Self::with_rate_limits(user_agent, DEFAULT_RATE_LIMITS.iter().copied())
    }

    pub fn with_rate_limits<I, H>(user_agent: String, limits: I) -> Self
    where
        I: IntoIterator<Item = (H, Duration)>,
        H: Into<String>,
    {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self {
            agent,
            user_agent,
            min_gap: limits
                .into_iter()
                .map(|(host, gap)| (host.into(), gap))
                .collect(),
            last: Mutex::new(HashMap::new()),
        }
    }

    fn reserve_wait_with(&self, url: &str, now: impl FnOnce() -> Instant) -> Duration {
        let host = url
            .split("://")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .unwrap_or_default()
            .to_string();
        let gap = self
            .min_gap
            .iter()
            .find(|(h, _)| host.ends_with(h.as_str()))
            .map_or(Duration::ZERO, |(_, gap)| *gap);
        if gap.is_zero() {
            return Duration::ZERO;
        }
        let mut last = self
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now();
        let next_allowed = last.get(&host).map_or(now, |previous| *previous + gap);
        let wake_at = next_allowed.max(now);
        let remaining = wake_at.saturating_duration_since(now);
        last.insert(host, wake_at);
        remaining
    }

    #[cfg(test)]
    fn reserve_wait(&self, url: &str, now: Instant) -> Duration {
        self.reserve_wait_with(url, || now)
    }

    fn wait_for_with(&self, url: &str, sleep: impl FnOnce(Duration)) {
        let remaining = self.reserve_wait_with(url, Instant::now);
        if !remaining.is_zero() {
            sleep(remaining);
        }
    }

    fn wait_for(&self, url: &str) {
        self.wait_for_with(url, std::thread::sleep);
    }
}

impl Http for UreqHttp {
    fn get(&self, url: &str, headers: &[(&str, String)]) -> Result<HttpResponse, String> {
        // Back off and retry after a rate-limit or overload answer
        // (MusicBrainz answers 503 "busy" under load).
        const ATTEMPTS: u32 = 4;
        for attempt in 0..ATTEMPTS {
            self.wait_for(url);
            let mut request = self
                .agent
                .get(url)
                .header("User-Agent", &self.user_agent)
                .header("Accept", "application/json");
            for (name, value) in headers {
                request = request.header(*name, value);
            }
            let mut response = request.call().map_err(|err| err.to_string())?;
            let status = response.status().as_u16();
            if matches!(status, 429 | 503) && attempt + 1 < ATTEMPTS {
                std::thread::sleep(Duration::from_secs(2u64.pow(attempt + 1)));
                continue;
            }
            let body = response
                .body_mut()
                .read_to_string()
                .map_err(|err| err.to_string())?;
            return Ok(HttpResponse { status, body });
        }
        unreachable!("the loop returns on its last attempt")
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use super::{Http, HttpResponse};
    use std::sync::Mutex;

    /// Answers each request with the first canned response whose key is
    /// part of the URL, and records the URLs it was asked for.
    pub struct FakeHttp {
        pub responses: Vec<(&'static str, u16, String)>,
        pub requests: Mutex<Vec<String>>,
    }

    impl FakeHttp {
        pub fn new(responses: Vec<(&'static str, u16, String)>) -> Self {
            Self {
                responses,
                requests: Mutex::new(Vec::new()),
            }
        }
    }

    impl Http for FakeHttp {
        fn get(&self, url: &str, _headers: &[(&str, String)]) -> Result<HttpResponse, String> {
            self.requests.lock().expect("lock").push(url.to_string());
            self.responses
                .iter()
                .find(|(key, _, _)| url.contains(key))
                .map(|(_, status, body)| HttpResponse {
                    status: *status,
                    body: body.clone(),
                })
                .ok_or_else(|| format!("no canned response for {url}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};

    use super::UreqHttp;

    #[test]
    fn reserve_wait_spaces_same_host_and_keeps_hosts_independent() {
        let http = UreqHttp::with_rate_limits(
            "test-agent".into(),
            [
                ("host-a.test", Duration::from_secs(10)),
                ("host-b.test", Duration::from_secs(10)),
            ],
        );
        let t0 = Instant::now();
        assert_eq!(
            http.reserve_wait("https://host-a.test/1", t0),
            Duration::ZERO
        );
        assert_eq!(
            http.reserve_wait("https://host-a.test/2", t0 + Duration::from_secs(2)),
            Duration::from_secs(8)
        );
        assert_eq!(
            http.reserve_wait("https://host-a.test/3", t0 + Duration::from_secs(3)),
            Duration::from_secs(17)
        );
        assert_eq!(
            http.reserve_wait("https://host-b.test/1", t0 + Duration::from_secs(3)),
            Duration::ZERO
        );
    }

    #[test]
    fn sleeping_for_one_host_does_not_block_another_host() {
        let http = Arc::new(UreqHttp::with_rate_limits(
            "test-agent".into(),
            [
                ("host-a.test", Duration::from_secs(60)),
                ("host-b.test", Duration::from_secs(60)),
            ],
        ));
        // Prime host-a so its second request must sleep.
        http.wait_for_with("https://host-a.test/1", |_| {
            panic!("first request to host-a should not sleep");
        });

        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let http_a = Arc::clone(&http);
        let worker = std::thread::spawn(move || {
            http_a.wait_for_with("https://host-a.test/2", |remaining| {
                assert!(!remaining.is_zero());
                entered_tx.send(()).expect("entered");
                release_rx.recv().expect("release");
            });
        });

        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("host-a worker should enter sleep");

        // While host-a is parked in its sleep closure, host-b must acquire the
        // mutex and proceed immediately without deadlocking.
        let (b_done_tx, b_done_rx) = mpsc::channel();
        let http_b = Arc::clone(&http);
        let b_worker = std::thread::spawn(move || {
            http_b.wait_for_with("https://host-b.test/1", |_| {
                panic!("first request to host-b should not sleep");
            });
            b_done_tx.send(()).expect("b done");
        });
        b_done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("host-b must not be blocked while host-a sleeps");

        release_tx.send(()).expect("release");
        worker.join().expect("worker");
        b_worker.join().expect("b worker");
    }
}
