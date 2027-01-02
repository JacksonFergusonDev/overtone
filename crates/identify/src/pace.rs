//! Keeps requests to a service few and spaced out, and leaves the service
//! alone after it refuses one.
//!
//! The state is plain data for the caller to store, so the limits hold
//! across restarts and between the app and the CLI.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The longest pause after a refusal, unless the service asks for more.
const MAX_BACKOFF: Duration = Duration::from_hours(24);
/// The longest pause a service can ask for.
const MAX_RETRY_AFTER: Duration = Duration::from_hours(7 * 24);
const MIN_RETRY_AFTER: Duration = Duration::from_mins(1);

const HOUR: Duration = Duration::from_hours(1);
const DAY: Duration = Duration::from_hours(24);

/// How often a service may be asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The shortest time between two requests.
    pub gap: Duration,
    pub per_hour: usize,
    pub per_day: usize,
}

/// Why a request can't go out yet, and for how long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// The hourly or daily limit is used up.
    Limit(Duration),
    /// The service refused a request, and the pause after it isn't over.
    ServiceBusy(Duration),
}

/// Recent requests and the current pause. Times are Unix milliseconds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pace {
    requests: Vec<i64>,
    /// Refusals since the last answer.
    refusals: u32,
    paused_until: i64,
}

fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

fn until(time: i64, now: i64) -> Duration {
    Duration::from_millis(u64::try_from(time.saturating_sub(now)).unwrap_or(0))
}

impl Pace {
    /// Claims the next request and returns how long to wait before sending
    /// it, which is at most one gap for each request already claimed.
    pub fn claim(&mut self, limits: &Limits, now: i64) -> Result<Duration, Wait> {
        // A clock that was ahead and got corrected must not block requests
        // for longer than a real pause or gap would.
        self.paused_until = self
            .paused_until
            .min(now.saturating_add(millis(MAX_RETRY_AFTER)));
        let day_ago = now.saturating_sub(millis(DAY));
        let ahead = now.saturating_add(millis(Duration::from_mins(1)));
        self.requests.retain(|&t| t > day_ago && t <= ahead);

        if self.paused_until > now {
            return Err(Wait::ServiceBusy(until(self.paused_until, now)));
        }
        for (count, window) in [(limits.per_day, DAY), (limits.per_hour, HOUR)] {
            // The request that has to age out of the window first.
            let oldest = self
                .requests
                .len()
                .checked_sub(count)
                .and_then(|index| self.requests.get(index));
            if let Some(oldest) = oldest {
                let free = oldest.saturating_add(millis(window));
                if free > now {
                    return Err(Wait::Limit(until(free, now)));
                }
            }
        }
        let send_at = self
            .requests
            .last()
            .map_or(now, |last| last.saturating_add(millis(limits.gap)).max(now));
        self.requests.push(send_at);
        Ok(until(send_at, now))
    }

    /// How much of the pause after a refusal is left.
    pub fn pause_left(&self, now: i64) -> Duration {
        until(self.paused_until, now)
    }

    /// The service answered normally.
    pub fn answered(&mut self) {
        self.refusals = 0;
    }

    /// The service refused a request with `status`. It is left alone for as
    /// long as it asked, or for four times longer after each refusal in a
    /// row.
    pub fn refused(&mut self, status: u16, retry_after: Option<Duration>, now: i64) {
        let first = match status {
            401 | 403 | 451 => HOUR,
            500 | 502 | 504 => Duration::from_mins(1),
            _ => Duration::from_mins(5),
        };
        let backoff = first
            .saturating_mul(4u32.saturating_pow(self.refusals))
            .min(MAX_BACKOFF);
        let pause = retry_after.map_or(backoff, |asked| {
            asked.clamp(MIN_RETRY_AFTER, MAX_RETRY_AFTER)
        });
        self.refusals = self.refusals.saturating_add(1);
        self.paused_until = self.paused_until.max(now.saturating_add(millis(pause)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        gap: Duration::from_secs(3),
        per_hour: 4,
        per_day: 6,
    };
    const NOW: i64 = 1_800_000_000_000;
    const MINUTE: i64 = 60_000;

    #[test]
    fn spaces_requests_claimed_together() {
        let mut pace = Pace::default();
        assert_eq!(pace.claim(&LIMITS, NOW), Ok(Duration::ZERO));
        assert_eq!(pace.claim(&LIMITS, NOW), Ok(Duration::from_secs(3)));
        assert_eq!(pace.claim(&LIMITS, NOW + 1_000), Ok(Duration::from_secs(5)));
        assert_eq!(pace.claim(&LIMITS, NOW + 60_000), Ok(Duration::ZERO));
    }

    #[test]
    fn stops_at_the_hourly_and_daily_limits() {
        let mut pace = Pace::default();
        for i in 0..4 {
            assert!(pace.claim(&LIMITS, NOW + i * MINUTE).is_ok());
        }
        assert_eq!(
            pace.claim(&LIMITS, NOW + 10 * MINUTE),
            Err(Wait::Limit(Duration::from_mins(50)))
        );
        assert!(pace.claim(&LIMITS, NOW + 60 * MINUTE).is_ok());
        assert!(pace.claim(&LIMITS, NOW + 61 * MINUTE).is_ok());
        assert_eq!(
            pace.claim(&LIMITS, NOW + 23 * 60 * MINUTE),
            Err(Wait::Limit(Duration::from_hours(1)))
        );
        assert!(pace.claim(&LIMITS, NOW + 24 * 60 * MINUTE).is_ok());
    }

    #[test]
    fn a_refusal_pauses_and_repeats_pause_longer() {
        let mut pace = Pace::default();
        pace.refused(429, None, NOW);
        assert_eq!(
            pace.claim(&LIMITS, NOW),
            Err(Wait::ServiceBusy(Duration::from_mins(5)))
        );
        let later = NOW + 5 * MINUTE;
        assert!(pace.claim(&LIMITS, later).is_ok());
        pace.refused(429, None, later);
        assert_eq!(
            pace.claim(&LIMITS, later),
            Err(Wait::ServiceBusy(Duration::from_mins(20)))
        );
        for _ in 0..40 {
            pace.refused(429, None, later);
        }
        assert_eq!(
            pace.claim(&LIMITS, later),
            Err(Wait::ServiceBusy(MAX_BACKOFF))
        );

        let mut pace = Pace::default();
        pace.refused(429, None, NOW);
        pace.answered();
        pace.refused(429, None, NOW + 10 * MINUTE);
        assert_eq!(
            pace.claim(&LIMITS, NOW + 10 * MINUTE),
            Err(Wait::ServiceBusy(Duration::from_mins(5)))
        );
    }

    #[test]
    fn waits_as_long_as_the_service_asks() {
        let mut pace = Pace::default();
        pace.refused(429, Some(Duration::from_hours(30)), NOW);
        assert_eq!(
            pace.claim(&LIMITS, NOW),
            Err(Wait::ServiceBusy(Duration::from_hours(30)))
        );
        let mut pace = Pace::default();
        pace.refused(429, Some(Duration::ZERO), NOW);
        assert_eq!(
            pace.claim(&LIMITS, NOW),
            Err(Wait::ServiceBusy(MIN_RETRY_AFTER))
        );
    }

    #[test]
    fn a_corrected_clock_does_not_block_requests() {
        let mut pace = Pace::default();
        for _ in 0..4 {
            let _ = pace.claim(&LIMITS, NOW + 300 * 24 * 60 * MINUTE);
        }
        assert_eq!(pace.claim(&LIMITS, NOW), Ok(Duration::ZERO));
    }

    #[test]
    fn survives_storage() {
        let mut pace = Pace::default();
        let _ = pace.claim(&LIMITS, NOW);
        pace.refused(403, None, NOW);
        let json = serde_json::to_string(&pace).expect("json");
        assert_eq!(serde_json::from_str::<Pace>(&json).expect("parse"), pace);
        assert_eq!(
            serde_json::from_str::<Pace>("{}").expect("parse"),
            Pace::default()
        );
    }
}
