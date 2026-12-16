//! A clock that setting the time does not move.
//!
//! A queued edit's age decides whether it beats another device's edit. Taken
//! from the wall clock, the age is wrong if the time was corrected between the
//! edit and the sync. The time since the device started has no such jumps, and
//! it goes on while the device sleeps, but it starts over with the device, so a
//! reading also says which start it belongs to.

use overtone_model::UnixMillis;

/// A moment on the device's steady clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteadyTime {
    /// Names the start of the device this is counted from.
    pub boot_id: String,
    pub since_boot_ms: i64,
}

impl SteadyTime {
    /// The time now, or `None` where the system has no such clock or does not
    /// say which start it counts from. Only Linux and Android are asked:
    /// phones are where edits wait for days.
    #[must_use]
    pub fn now() -> Option<Self> {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            let boot_id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
            let time = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
            Some(Self {
                boot_id: boot_id.trim().to_owned(),
                since_boot_ms: time.tv_sec * 1000 + time.tv_nsec / 1_000_000,
            })
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        None
    }
}

/// When something happened, as a time on the wall clock as it is set now.
/// `recorded` is what the wall clock said then. It is only used when the steady
/// clock can't tell, because it was not read or the device restarted since.
#[must_use]
pub fn on_todays_clock(
    recorded: UnixMillis,
    then: Option<&SteadyTime>,
    wall_now: UnixMillis,
    steady_now: Option<&SteadyTime>,
) -> UnixMillis {
    match (then, steady_now) {
        (Some(then), Some(now))
            if then.boot_id == now.boot_id && then.since_boot_ms <= now.since_boot_ms =>
        {
            wall_now.saturating_sub(now.since_boot_ms - then.since_boot_ms)
        }
        _ => recorded,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    fn at(boot: &str, ms: i64) -> SteadyTime {
        SteadyTime {
            boot_id: boot.to_owned(),
            since_boot_ms: ms,
        }
    }

    #[test]
    fn an_edit_keeps_its_age_when_the_clock_is_corrected() {
        // Two hours ago, on a clock three hours fast that is right again now.
        let now = 100 * HOUR;
        let recorded = now + HOUR;
        let (then, later) = (at("a", 5 * HOUR), at("a", 7 * HOUR));
        assert_eq!(
            on_todays_clock(recorded, Some(&then), now, Some(&later)),
            now - 2 * HOUR
        );
        // Not knowable after a restart, or without a steady clock.
        for (then, later) in [
            (Some(at("a", 5 * HOUR)), Some(at("b", 7 * HOUR))),
            (Some(at("a", 5 * HOUR)), Some(at("a", HOUR))),
            (None, Some(at("a", HOUR))),
            (Some(at("a", HOUR)), None),
        ] {
            assert_eq!(
                on_todays_clock(recorded, then.as_ref(), now, later.as_ref()),
                recorded
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_has_a_steady_clock() {
        let first = SteadyTime::now().expect("a steady clock");
        let second = SteadyTime::now().expect("a steady clock");
        assert!(!first.boot_id.is_empty() && first.boot_id == second.boot_id);
        assert!(first.since_boot_ms > 0 && first.since_boot_ms <= second.since_boot_ms);
    }
}
