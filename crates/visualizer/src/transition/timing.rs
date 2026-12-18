//! When a switch starts and how long its transition lasts.

use std::time::{Duration, Instant};

use super::Kind;
use crate::frame::BeatState;

/// Bars a switch made by Shuffle waits for a downbeat at most.
const MOST_BARS: f32 = 2.0;
/// How long a beat cut's flash takes to die away.
pub const FLASH: Duration = Duration::from_millis(500);
/// A clicked beat cut waits for a downbeat or a beat only if one is this
/// close, in seconds, and otherwise cuts at once, as a click should answer.
const BEAT_WITHIN: f32 = 0.25;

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

/// How long `kind` lasts: shortest, usual, and longest, in seconds. The usual
/// length is for music without a beat grid.
fn span(kind: Kind) -> (f32, f32, f32) {
    match kind {
        Kind::Wipe => (0.6, 0.9, 1.5),
        Kind::Match => (0.8, 1.2, 1.8),
        Kind::Dust | Kind::Burn => (1.0, 1.4, 2.0),
        Kind::Mosh => (0.7, 1.0, 1.5),
        // Set by the cut.
        Kind::Cut => (0.0, 0.0, 0.0),
    }
}

/// How long a transition lasts. A switch you click takes a beat, or the
/// fewest beats that reach the shortest length. One made by Shuffle takes a
/// bar if that fits. Where nothing fits, or there is no beat grid, it takes
/// the kind's usual length.
pub fn length(kind: Kind, shuffled: bool, beat: &BeatState) -> Duration {
    let (shortest, usual, longest) = span(kind);
    let fits = |seconds: f32| (shortest..=longest).contains(&seconds).then_some(seconds);
    let by_grid = beat.clock.and_then(|clock| {
        let bar = shuffled
            .then(|| beat.bar_seconds.and_then(fits))
            .flatten();
        bar.or_else(|| fits(clock.beat * (shortest / clock.beat).ceil().max(1.0)))
    });
    Duration::from_secs_f32(by_grid.unwrap_or(usual))
}

/// How long until a beat cut cuts. Shuffle has waited for the downbeat
/// already, so it cuts at once. A click cuts on the next downbeat or beat if
/// one is within a quarter of a second, and otherwise at once.
pub fn cut_after(shuffled: bool, beat: &BeatState) -> Duration {
    let seconds = match beat.clock {
        Some(clock) if !shuffled => {
            if clock.to_downbeat <= BEAT_WITHIN {
                clock.to_downbeat
            } else if clock.to_beat <= BEAT_WITHIN {
                clock.to_beat
            } else {
                0.0
            }
        }
        _ => 0.0,
    };
    Duration::from_secs_f32(seconds.max(0.0))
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
    fn lengths_follow_the_grid_and_stay_in_range() {
        let click = |kind, beat_s| length(kind, false, &beat(1, beat_s, 0.1, 0.5));
        let secs = |d: Duration| d.as_secs_f32();
        // 120 BPM: a beat is 0.5 s, so a wipe, which lasts at least 0.6 s,
        // takes two.
        assert!((secs(click(Kind::Wipe, 0.5)) - 1.0).abs() < 1e-6);
        // At 75 BPM, one beat of 0.8 s is long enough.
        assert!((secs(click(Kind::Wipe, 0.8)) - 0.8).abs() < 1e-6);
        // Shuffle takes a bar where it fits: 0.4 s beats make 1.6 s bars,
        // too long for a wipe but fine for dust.
        let shuffle = |kind| length(kind, true, &beat(1, 0.4, 0.1, 0.5));
        assert!((secs(shuffle(Kind::Dust)) - 1.6).abs() < 1e-6);
        assert!((secs(shuffle(Kind::Wipe)) - 0.8).abs() < 1e-6);
        // No grid: the usual length.
        let usual = length(Kind::Burn, false, &BeatState::default());
        assert!((secs(usual) - 1.4).abs() < 1e-6);
        for kind in Kind::ALL {
            for beat_s in [0.2, 0.35, 0.5, 0.9, 1.5] {
                let (shortest, _, longest) = span(kind);
                for shuffled in [false, true] {
                    let seconds = secs(length(kind, shuffled, &beat(1, beat_s, 0.1, 0.5)));
                    if kind != Kind::Cut {
                        assert!(
                            (shortest..=longest).contains(&seconds),
                            "{kind:?} {shuffled} {beat_s}: {seconds}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_cut_lands_on_the_downbeat_or_the_next_beat() {
        let secs = |d: Duration| d.as_secs_f32();
        assert!((secs(cut_after(false, &beat(1, 0.5, 0.2, 0.2))) - 0.2).abs() < 1e-6);
        assert!((secs(cut_after(false, &beat(1, 0.5, 0.1, 1.7))) - 0.1).abs() < 1e-6);
        // Too far from either: at once.
        assert!(secs(cut_after(false, &beat(1, 0.5, 0.4, 1.7))).abs() < 1e-6);
        assert!(secs(cut_after(true, &beat(1, 0.5, 0.2, 1.7))).abs() < 1e-6);
        assert!(secs(cut_after(false, &BeatState::default())).abs() < 1e-6);
    }
}
