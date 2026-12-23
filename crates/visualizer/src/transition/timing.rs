//! When a switch starts and how long its transition lasts.

use std::time::{Duration, Instant};

use crate::frame::BeatState;

/// Bars a switch made by Shuffle waits for a downbeat at most.
const MOST_BARS: f32 = 2.0;

/// A switch made by Shuffle waits for the next downbeat, so the change lands
/// with the music. The page asks for one on the first frame after a downbeat,
/// so a request that arrives within a beat after one is for that downbeat and
/// has nothing to wait for. Only the bar counting on by one ends the wait, so
/// a seek in the meantime neither ends it early nor makes it longer than the
/// cap.
#[derive(Debug, Clone, Copy)]
pub struct Wait {
    bar: Option<usize>,
    until: Instant,
}

impl Wait {
    /// Starts waiting at `now`. With no beat grid, or with the music paused,
    /// there is nothing to wait for.
    pub fn new(now: Instant, beat: &BeatState, playing: bool) -> Self {
        // `bar_seconds` is the length of the bar playing, and exists wherever
        // the clock does, since both need a downbeat on each side.
        let longest = match (beat.clock, beat.bar_seconds, playing) {
            (Some(clock), Some(bar), true) if bar - clock.to_downbeat <= clock.beat => 0.0,
            (Some(_), Some(bar), true) => bar * MOST_BARS,
            _ => 0.0,
        };
        Self {
            bar: beat.bar,
            until: now + Duration::from_secs_f32(longest),
        }
    }

    /// Whether the downbeat came, or waiting any longer is no use.
    pub fn over(&self, now: Instant, beat: &BeatState, playing: bool) -> bool {
        !playing
            || now >= self.until
            || self
                .bar
                .is_some_and(|bar| beat.bar == Some(bar.wrapping_add(1)))
    }
}

/// How long a clicked switch lasts.
const CLICKED: f32 = 0.45;
/// How long one made by Shuffle lasts: shortest, usual, and longest, in
/// seconds. The usual length is for music without a beat grid.
const SHUFFLED: (f32, f32, f32) = (1.2, 1.8, 3.0);

/// A clicked switch is quick, as a click should answer. One made by Shuffle
/// takes a bar if that fits, or half of one or two, so that it ends on a beat.
pub fn length(shuffled: bool, beat: &BeatState) -> Duration {
    if !shuffled {
        return Duration::from_secs_f32(CLICKED);
    }
    let (shortest, usual, longest) = SHUFFLED;
    let bar = beat.clock.and(beat.bar_seconds);
    let fits = bar.and_then(|bar| {
        [bar, bar * 2.0, bar * 0.5]
            .into_iter()
            .find(|seconds| (shortest..=longest).contains(seconds))
    });
    Duration::from_secs_f32(fits.unwrap_or(usual))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Countdown;

    fn beat(bar: usize, beat: f32, to_beat: f32, to_downbeat: f32) -> BeatState {
        BeatState {
            bar: Some(bar),
            bar_seconds: Some(beat * 4.0),
            clock: Some(Countdown {
                beat,
                to_beat,
                to_downbeat,
            }),
            ..BeatState::default()
        }
    }

    #[test]
    fn shuffle_waits_for_the_next_downbeat() {
        let start = Instant::now();
        let at = |s: f32| start + Duration::from_secs_f32(s);
        // 120 BPM: a bar is 2 seconds.
        let wait = Wait::new(start, &beat(3, 0.5, 0.2, 1.4), true);
        assert!(!wait.over(at(0.5), &beat(3, 0.5, 0.2, 0.9), true));
        assert!(!wait.over(at(1.39), &beat(3, 0.5, 0.2, 0.01), true));
        // The bar counter turned over: that is the downbeat.
        assert!(wait.over(at(1.41), &beat(4, 0.5, 0.4, 1.99), true));
    }

    #[test]
    fn shuffle_does_not_wait_a_bar_for_a_downbeat_that_just_came() {
        let start = Instant::now();
        // 0.1 s after the downbeat that the page fired on: no wait.
        let wait = Wait::new(start, &beat(4, 0.5, 0.4, 1.9), true);
        assert!(wait.over(start, &beat(4, 0.5, 0.4, 1.9), true));
        // A whole beat after, it is for the next one.
        let wait = Wait::new(start, &beat(4, 0.5, 0.4, 1.4), true);
        assert!(!wait.over(start, &beat(4, 0.5, 0.4, 1.4), true));
    }

    #[test]
    fn a_seek_while_waiting_does_not_end_the_wait() {
        let start = Instant::now();
        let at = |s: f32| start + Duration::from_secs_f32(s);
        let wait = Wait::new(start, &beat(3, 0.5, 0.2, 1.4), true);
        assert!(!wait.over(at(0.3), &beat(40, 0.5, 0.2, 1.0), true));
        assert!(!wait.over(at(0.3), &beat(0, 0.5, 0.2, 1.0), true));
        assert!(wait.over(at(4.0), &beat(40, 0.5, 0.2, 1.0), true));
    }

    #[test]
    fn shuffle_waits_two_bars_at_most() {
        let start = Instant::now();
        let at = |s: f32| start + Duration::from_secs_f32(s);
        // A counter that never turns over, as when the playhead is stuck.
        let wait = Wait::new(start, &beat(3, 0.5, 0.2, 1.4), true);
        assert!(!wait.over(at(3.9), &beat(3, 0.5, 0.2, 1.4), true));
        assert!(wait.over(at(4.0), &beat(3, 0.5, 0.2, 1.4), true));
    }

    #[test]
    fn shuffle_does_not_wait_without_a_grid_or_music() {
        let start = Instant::now();
        let none = BeatState::default();
        assert!(Wait::new(start, &none, true).over(start, &none, true));
        let wait = Wait::new(start, &beat(3, 0.5, 0.2, 1.4), false);
        assert!(wait.over(start, &beat(3, 0.5, 0.2, 1.4), false));
        // Pausing while it waits ends the wait.
        let wait = Wait::new(start, &beat(3, 0.5, 0.2, 1.4), true);
        assert!(wait.over(start, &beat(3, 0.5, 0.2, 1.4), false));
    }

    #[test]
    fn a_click_is_quick_and_shuffle_takes_a_bar() {
        let secs = |shuffled, beat_s| length(shuffled, &beat(1, beat_s, 0.1, 0.5)).as_secs_f32();
        for beat_s in [0.2, 0.35, 0.5, 0.9, 1.5] {
            assert!((secs(false, beat_s) - CLICKED).abs() < 1e-6);
            let shuffled = secs(true, beat_s);
            assert!((SHUFFLED.0..=SHUFFLED.2).contains(&shuffled), "{shuffled}");
        }
        // 120 BPM: one bar. 250 BPM: two. 60 BPM: half of one.
        assert!((secs(true, 0.5) - 2.0).abs() < 1e-6);
        assert!((secs(true, 0.24) - 1.92).abs() < 1e-6);
        assert!((secs(true, 1.0) - 2.0).abs() < 1e-6);
        // No grid: the usual length.
        let usual = length(true, &BeatState::default()).as_secs_f32();
        assert!((usual - SHUFFLED.1).abs() < 1e-6);
    }
}
