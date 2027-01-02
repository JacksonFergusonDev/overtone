//! Where a deck reads its audio when a turntable or loop move pulls it off the timeline.
//!
//! Everything here is a pure function of the bar position, so seeking, pausing and drawing a
//! deck give the same result as playing into the same spot.

/// Fastest reverse speed a backspin reaches, as a multiple of normal speed.
pub const BACKSPIN_PEAK_SPEED: f64 = 4.0;
/// Fraction of a backspin window spent throwing the platter; friction slows it after that.
const BACKSPIN_THROW: f64 = 0.15;
/// Loop lengths of a loop roll in bars: 1 beat, 1/2, 1/4 and 1/8 of a beat.
const ROLL_LOOP_BARS: [f64; 4] = [0.25, 0.125, 0.0625, 0.031_25];
/// Fraction of a loop roll window at which each of [`ROLL_LOOP_BARS`] takes over.
const ROLL_LOOP_STARTS: [f64; 4] = [0.0, 0.5, 0.75, 0.875];
/// Crossfade over each jump back to the start of a loop.
const SPLICE_SEC: f64 = 0.005;

/// What a deck plays at one instant: its platter and loop, apart from its mixer channel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckSource {
    /// Bars between where the deck reads and where it would read playing normally
    /// (negative is earlier in the track).
    pub offset_bars: f64,
    /// Platter speed: `1.0` normal, `0.0` stopped, negative in reverse. A loop roll leaves it
    /// at `1.0`: it jumps back, the platter keeps turning.
    pub speed: f32,
    /// Length of the loop the deck is repeating, in bars; `0.0` when it isn't looping.
    pub loop_bars: f32,
    /// Offset of the audio that was playing before the latest loop jump.
    pub splice_offset_bars: f64,
    /// Weight of the [`Self::splice_offset_bars`] read while a jump crossfades.
    pub splice_gain: f32,
}

impl DeckSource {
    pub const NORMAL: Self = Self {
        offset_bars: 0.0,
        speed: 1.0,
        loop_bars: 0.0,
        splice_offset_bars: 0.0,
        splice_gain: 0.0,
    };
}

/// A platter thrown backwards, `elapsed` bars into a `span`-bar move.
///
/// The speed runs from `1` to [`BACKSPIN_PEAK_SPEED`] in reverse over the throw, then
/// constant friction brings it to a stop at the end of the move.
pub fn backspin(elapsed: f64, span: f64) -> DeckSource {
    let u = (elapsed / span).clamp(0.0, 1.0);
    let (peak, throw) = (BACKSPIN_PEAK_SPEED, BACKSPIN_THROW);
    // `travel` is the integral of `speed` over `u`, in spans.
    let (speed, travel) = if u < throw {
        (
            1.0 - (peak + 1.0) * u / throw,
            u - (peak + 1.0) * u * u / (2.0 * throw),
        )
    } else {
        let v = (u - throw) / (1.0 - throw);
        (
            -peak * (1.0 - v),
            0.5 * throw * (1.0 - peak) - peak * (1.0 - throw) * (v - 0.5 * v * v),
        )
    };
    platter(speed, span * travel - elapsed)
}

/// A platter braked to a stop with constant deceleration, `elapsed` bars into a `span`-bar move.
pub fn brake(elapsed: f64, span: f64) -> DeckSource {
    let u = (elapsed / span).clamp(0.0, 1.0);
    platter(1.0 - u, span * (u - 0.5 * u * u) - elapsed)
}

#[allow(clippy::cast_possible_truncation)]
fn platter(speed: f64, offset_bars: f64) -> DeckSource {
    DeckSource {
        offset_bars,
        speed: speed as f32,
        ..DeckSource::NORMAL
    }
}

/// A loop roll `elapsed` bars after it engaged on a beat: the deck repeats the beat that
/// starts there, halving the loop as the `span`-bar move goes on.
#[allow(clippy::cast_possible_truncation)]
pub fn loop_roll(elapsed: f64, span: f64, bar_sec: f64) -> DeckSource {
    let elapsed = elapsed.max(0.0);
    let stage = ROLL_LOOP_STARTS
        .iter()
        .rposition(|&start| elapsed >= start * span)
        .unwrap_or(0);
    let stage_start = ROLL_LOOP_STARTS[stage] * span;
    let length = ROLL_LOOP_BARS[stage];
    let pass = ((elapsed - stage_start) / length).floor();
    let pass_start = stage_start + pass * length;
    let previous_start = if pass >= 1.0 {
        Some(pass_start - length)
    } else if stage > 0 {
        let earlier = ROLL_LOOP_STARTS[stage - 1] * span;
        let earlier_length = ROLL_LOOP_BARS[stage - 1];
        let passes = ((stage_start - earlier) / earlier_length).ceil();
        Some(earlier + (passes - 1.0).max(0.0) * earlier_length)
    } else {
        None
    };
    let phase_sec = (elapsed - pass_start) * bar_sec;
    let (splice_offset_bars, splice_gain) = previous_start.map_or((0.0, 0.0), |previous| {
        (-previous, (1.0 - phase_sec / SPLICE_SEC).clamp(0.0, 1.0))
    });
    DeckSource {
        offset_bars: -pass_start,
        speed: 1.0,
        loop_bars: length as f32,
        splice_offset_bars,
        splice_gain: splice_gain as f32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The offset must be the integral of the speed, or the audio would skip.
    fn assert_offset_follows_speed(source: impl Fn(f64) -> DeckSource, span: f64) {
        let step = span / 2_000.0;
        let mut position = 0.0_f64;
        for i in 0..2_000 {
            let t = f64::from(i) * step;
            position += f64::from(source(t + 0.5 * step).speed) * step;
            let end = t + step;
            let expected = position - end;
            let actual = source(end).offset_bars;
            assert!(
                (actual - expected).abs() < 2e-3 * span,
                "at {end}: {actual} != {expected}"
            );
        }
    }

    #[test]
    fn brake_slows_to_a_stop_with_a_continuous_position() {
        assert_eq!(brake(0.0, 1.0).speed, 1.0);
        assert_eq!(brake(0.0, 1.0).offset_bars, 0.0);
        assert!((brake(0.5, 1.0).speed - 0.5).abs() < 1e-6);
        assert_eq!(brake(1.0, 1.0).speed, 0.0);
        // Half the window's audio was never played, and the platter then stays put.
        assert!((brake(1.0, 1.0).offset_bars + 0.5).abs() < 1e-6);
        assert!((brake(1.25, 1.0).offset_bars + 0.75).abs() < 1e-6);
        assert_offset_follows_speed(|t| brake(t, 2.0), 2.0);
    }

    #[test]
    fn backspin_throws_into_fast_reverse_then_friction_stops_it() {
        let span = 0.5;
        assert_eq!(backspin(0.0, span).speed, 1.0);
        let peak = backspin(BACKSPIN_THROW * span, span).speed;
        assert!(
            (f64::from(peak) + BACKSPIN_PEAK_SPEED).abs() < 1e-5,
            "{peak}"
        );
        let later = backspin(0.6 * span, span).speed;
        assert!(later < 0.0 && later > peak);
        assert!(backspin(span, span).speed.abs() < 1e-6);
        assert_offset_follows_speed(|t| backspin(t, span), span);
    }

    #[test]
    fn loop_roll_halves_on_the_grid() {
        for (elapsed, length, offset) in [
            (0.0, 0.25, 0.0),
            (0.26, 0.25, -0.25),
            (0.5, 0.125, -0.5),
            (0.63, 0.125, -0.625),
            (0.75, 0.0625, -0.75),
            (0.875, 0.031_25, -0.875),
            (0.99, 0.031_25, -0.968_75),
        ] {
            let source = loop_roll(elapsed, 1.0, 2.0);
            assert_eq!(
                (source.loop_bars, source.offset_bars, source.speed),
                (length, offset, 1.0),
                "at {elapsed}"
            );
        }
        // Each jump crossfades from where the previous pass would have carried on.
        assert_eq!(loop_roll(0.0, 1.0, 2.0).splice_gain, 0.0);
        let jump = loop_roll(0.5, 1.0, 2.0);
        assert_eq!((jump.splice_offset_bars, jump.splice_gain), (-0.25, 1.0));
        assert_eq!(loop_roll(0.51, 1.0, 2.0).splice_gain, 0.0);
    }
}
