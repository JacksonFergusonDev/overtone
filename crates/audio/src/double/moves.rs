//! The moves a transition makes, as a DJ would name them: "the bass swaps",
//! "the high-pass filter rises". They are read off the same evaluator the
//! mixer runs, sampled over the whole timeline, so a changed setting changes
//! the list without anything here knowing about presets.
//!
//! Vocal ducking depends on the tracks' audio, so its Mid dips are not moves.
//!
//! A move is in bars, so the list takes no tempo. The only things the
//! evaluator times in seconds are the ramps that keep a cut from clicking, and
//! those are not moves.

use overtone_model::{
    Comparison, DeckControl, DeckControlId, DeckMove, DeckMoveKind, DeckSide, DoubleLiveControls,
};

use super::audible;
use super::skip;
use super::transition::evaluate_moves;
use super::view::readings;

/// Fine enough for the shortest window offered, a beat.
const STEPS_PER_BAR: usize = 128;
/// The longest timeline either side of Drop 0.
const MOST_BARS: u32 = 64;
/// A channel fader this far down can't be heard, so its deck's knobs don't
/// count while it stays there.
const SILENT: f32 = 0.02;
/// The bar the evaluator is asked about, so long that a 30 ms ramp falls
/// between two samples: a cut is one step, whatever the tempo.
const SAMPLE_BAR_SEC: f32 = 300.0;
/// A fader going further than this in one step is cutting, not fading. The
/// steepest fade, over half a beat, moves an eighth in a step.
const CUT_PER_STEP: f32 = 0.2;
/// The most steps a move done at once takes.
const INSTANT_STEPS: usize = 2;
/// The smallest change worth naming, as a share of a control's travel.
const LEAST_FADER: f32 = 0.04;
const LEAST_KNOB: f32 = 0.05;
/// A send that never opens further than this (degrees above fully left) is
/// left out.
const LEAST_SEND_DEG: f32 = 9.0;
const SEND_REST_DEG: f32 = -150.0;

/// The controls a deck's moves can be on, as [`readings`] orders them.
const CHANNEL: [DeckControl; 7] = [
    DeckControl::High,
    DeckControl::Mid,
    DeckControl::Low,
    DeckControl::Filter,
    DeckControl::Echo,
    DeckControl::Reverb,
    DeckControl::Fader,
];
const DECKS: [DeckSide; 2] = [DeckSide::A, DeckSide::B];

fn index(control: DeckControl) -> usize {
    CHANNEL
        .iter()
        .position(|&c| c == control)
        .expect("a channel control")
}

/// One deck at one instant.
#[derive(Clone, Copy)]
struct Deck {
    values: [f32; 7],
    speed: f32,
    loop_beats: f32,
}

impl Deck {
    fn get(&self, control: DeckControl) -> f32 {
        self.values[index(control)]
    }

    /// Whether anything at all gets through the fader.
    fn open(&self) -> bool {
        self.get(DeckControl::Fader) > 1e-4
    }

    fn audible(&self) -> bool {
        self.get(DeckControl::Fader) > SILENT
    }
}

/// The evaluator sampled over the timeline.
struct Samples {
    decks: [Vec<Deck>; 2],
    first_bar: f32,
}

impl Samples {
    #[allow(clippy::cast_precision_loss)]
    fn take(controls: DoubleLiveControls, bar_sec: f32, pre: u32, post: u32) -> Self {
        let count = (pre + post) as usize * STEPS_PER_BAR;
        let first_bar = -(pre as f32);
        let mut decks = [Vec::with_capacity(count + 1), Vec::with_capacity(count + 1)];
        for i in 0..=count {
            let bar = first_bar + i as f32 / STEPS_PER_BAR as f32;
            let target = evaluate_moves(
                controls.transition,
                bar,
                bar_sec,
                controls.bass_owner,
                controls.solo,
            );
            for (side, deck) in [target.deck_a, target.deck_b].into_iter().enumerate() {
                decks[side].push(Deck {
                    values: readings(&deck).map(|(_, value)| value),
                    speed: deck.source.speed,
                    loop_beats: deck.source.loop_bars * 4.0,
                });
            }
        }
        Self { decks, first_bar }
    }

    fn last(&self) -> usize {
        self.decks[0].len() - 1
    }

    /// The bar of sample `i`, to the nearest 1/32, which is where the window
    /// edges are.
    #[allow(clippy::cast_precision_loss)]
    fn bar(&self, i: usize) -> f32 {
        let bar = self.first_bar + i as f32 / STEPS_PER_BAR as f32;
        (bar * 32.0).round() / 32.0
    }

    fn instant(first: usize, last: usize) -> bool {
        last - first <= INSTANT_STEPS
    }

    fn audible(&self, side: DeckSide, i: usize) -> bool {
        self.decks[side as usize][i.min(self.last())].audible()
    }
}

/// A control going one way, from sample `first` to sample `last`.
#[derive(Clone, Copy)]
struct Run {
    deck: DeckSide,
    control: DeckControl,
    first: usize,
    last: usize,
    from: f32,
    to: f32,
    fast: bool,
}

impl Run {
    fn up(&self) -> bool {
        self.to > self.from
    }

    fn travel(&self) -> f32 {
        let full = if self.control == DeckControl::Fader {
            1.0
        } else {
            150.0
        };
        (self.to - self.from).abs() / full
    }

    fn matters(&self) -> bool {
        let least = if self.control == DeckControl::Fader {
            LEAST_FADER
        } else {
            LEAST_KNOB
        };
        self.travel() >= least
    }

    /// Whether at least half of the shorter of the two is within the other.
    fn overlaps(&self, other: &Self) -> bool {
        let shared = self
            .last
            .min(other.last)
            .saturating_sub(self.first.max(other.first));
        let shorter = (self.last - self.first).min(other.last - other.first);
        shared > 0 && shared * 2 >= shorter
    }
}

/// Where a fader or a knob other than a send goes, as runs in one direction.
/// A fader's cut is a run of its own, apart from a fade before it. A knob's is
/// not split by speed: how fast its angle turns says more about the curve from
/// gain to angle than about the hand.
#[allow(clippy::float_cmp)]
fn runs(samples: &Samples, side: DeckSide, control: DeckControl) -> Vec<Run> {
    let deck = &samples.decks[side as usize];
    let full = if control == DeckControl::Fader {
        1.0
    } else {
        150.0
    };
    let mut runs: Vec<Run> = Vec::new();
    for i in 0..samples.last() {
        let (from, to) = (deck[i].get(control), deck[i + 1].get(control));
        let change = (to - from) / full;
        if change.abs() <= 1e-6 {
            continue;
        }
        // A knob on a muted deck isn't a move.
        if control != DeckControl::Fader && !deck[i].open() && !deck[i + 1].open() {
            continue;
        }
        let fast = control == DeckControl::Fader && change.abs() > CUT_PER_STEP;
        match runs.last_mut() {
            Some(run) if run.fast == fast && run.up() == (change > 0.0) && i <= run.last + 2 => {
                run.last = i + 1;
                run.to = to;
            }
            _ => runs.push(Run {
                deck: side,
                control,
                first: i,
                last: i + 1,
                from,
                to,
                fast,
            }),
        }
    }
    // A change over in an instant is a snap however small it is.
    for run in &mut runs {
        run.fast |= Samples::instant(run.first, run.last);
    }
    // A window not on the sampling grid can leave a sliver of a cut beside it.
    let mut joined: Vec<Run> = Vec::new();
    for run in runs {
        match joined.last_mut() {
            Some(before)
                if before.up() == run.up()
                    && run.first <= before.last + 2
                    && ((before.fast && !run.fast && !run.matters())
                        || (!before.fast && run.fast && !before.matters())) =>
            {
                before.last = run.last;
                before.to = run.to;
                before.fast = true;
            }
            _ => joined.push(run),
        }
    }
    joined.retain(Run::matters);
    joined
}

/// To a thousandth, which drops the evaluator's rounding noise.
fn tidy(value: f32) -> f32 {
    (value * 1000.0).round() / 1000.0 + 0.0
}

/// A move before it is numbered.
fn named(
    samples: &Samples,
    kind: DeckMoveKind,
    run: &Run,
    first: usize,
    last: usize,
    targets: &[(DeckSide, DeckControl)],
) -> DeckMove {
    DeckMove {
        kind,
        deck: run.deck,
        nth: 0,
        targets: targets
            .iter()
            .map(|&(deck, control)| DeckControlId {
                deck: Some(deck),
                control,
            })
            .collect(),
        // Adding zero turns -0.0 into 0.0.
        start_bar: samples.bar(first) + 0.0,
        end_bar: samples.bar(last) + 0.0,
        from: tidy(run.from),
        to: tidy(run.to),
        instant: Samples::instant(first, last),
        held: Vec::new(),
        compare: Comparison::Needed,
        lone_bass: None,
    }
}

/// Takes pairs of runs that a DJ would call one action out of `ups` and
/// `downs`: one deck's control rising as the other's falls.
fn swaps(ups: &mut Vec<Run>, downs: &mut Vec<Run>) -> Vec<(Run, Run)> {
    let mut pairs = Vec::new();
    ups.retain(|up| {
        let other = downs
            .iter()
            .position(|down| down.deck != up.deck && down.fast == up.fast && up.overlaps(down));
        match other {
            Some(at) => {
                pairs.push((*up, downs.remove(at)));
                false
            }
            None => true,
        }
    });
    pairs
}

/// A knob that snaps on a deck that is silent just before or after belongs to
/// the fader move that silences or opens it.
fn goes_with_the_fader(samples: &Samples, run: &Run) -> bool {
    run.fast && (!samples.audible(run.deck, run.first) || !samples.audible(run.deck, run.last + 4))
}

fn split_by_direction(samples: &Samples, control: DeckControl) -> (Vec<Run>, Vec<Run>) {
    DECKS
        .into_iter()
        .flat_map(|side| runs(samples, side, control))
        .partition(Run::up)
}

fn fader_moves(samples: &Samples, moves: &mut Vec<DeckMove>) {
    use DeckControl::Fader;
    let (mut ups, mut downs) = split_by_direction(samples, Fader);
    for (up, down) in swaps(&mut ups, &mut downs) {
        let kind = if up.fast {
            DeckMoveKind::Cut
        } else {
            DeckMoveKind::Crossfade
        };
        moves.push(named(
            samples,
            kind,
            &up,
            up.first.min(down.first),
            up.last.max(down.last),
            &[(up.deck, Fader), (down.deck, Fader)],
        ));
    }
    for run in ups.into_iter().chain(downs) {
        let kind = if run.up() {
            DeckMoveKind::FaderUp
        } else if run.fast && run.to <= SILENT {
            DeckMoveKind::FaderCut
        } else {
            DeckMoveKind::FaderDown
        };
        moves.push(named(
            samples,
            kind,
            &run,
            run.first,
            run.last,
            &[(run.deck, Fader)],
        ));
    }
}

fn low_moves(samples: &Samples, moves: &mut Vec<DeckMove>) {
    use DeckControl::Low;
    let (mut ups, mut downs) = split_by_direction(samples, Low);
    for (up, down) in swaps(&mut ups, &mut downs) {
        // Between a deck not yet heard and one no longer heard, the swap is
        // only the cut itself.
        if up.fast
            && !samples.audible(up.deck, up.first)
            && !samples.audible(down.deck, down.last + 4)
        {
            continue;
        }
        moves.push(named(
            samples,
            DeckMoveKind::BassSwap,
            &up,
            up.first.min(down.first),
            up.last.max(down.last),
            &[(up.deck, Low), (down.deck, Low)],
        ));
    }
    for run in ups.into_iter().chain(downs) {
        if goes_with_the_fader(samples, &run) {
            continue;
        }
        let kind = if run.up() {
            DeckMoveKind::LowOn
        } else {
            DeckMoveKind::LowOff
        };
        moves.push(named(
            samples,
            kind,
            &run,
            run.first,
            run.last,
            &[(run.deck, Low)],
        ));
    }
}

fn mid_high_moves(samples: &Samples, side: DeckSide, moves: &mut Vec<DeckMove>) {
    use DeckControl::{High, Mid};
    let mut highs = runs(samples, side, High);
    let mut push = |kind, run: &Run, first, last, controls: &[DeckControl]| {
        let targets: Vec<_> = controls.iter().map(|&control| (side, control)).collect();
        moves.push(named(samples, kind, run, first, last, &targets));
    };
    for mid in runs(samples, side, Mid) {
        let pair = highs
            .iter()
            .position(|high| high.up() == mid.up() && high.fast == mid.fast && mid.overlaps(high));
        let high = pair.map(|at| highs.remove(at));
        if goes_with_the_fader(samples, &mid) {
            continue;
        }
        let up = mid.up();
        match high {
            Some(high) => push(
                if up {
                    DeckMoveKind::MidHighRestore
                } else {
                    DeckMoveKind::MidHighCut
                },
                &mid,
                mid.first.min(high.first),
                mid.last.max(high.last),
                &[Mid, High],
            ),
            None => push(
                if up {
                    DeckMoveKind::MidRestore
                } else {
                    DeckMoveKind::MidCut
                },
                &mid,
                mid.first,
                mid.last,
                &[Mid],
            ),
        }
    }
    for high in highs {
        if goes_with_the_fader(samples, &high) {
            continue;
        }
        let kind = if high.up() {
            DeckMoveKind::HighRestore
        } else {
            DeckMoveKind::HighCut
        };
        push(kind, &high, high.first, high.last, &[High]);
    }
}

fn filter_moves(samples: &Samples, side: DeckSide, moves: &mut Vec<DeckMove>) {
    use DeckControl::Filter;
    for run in runs(samples, side, Filter) {
        if goes_with_the_fader(samples, &run) {
            continue;
        }
        let toward_noon = run.to.abs() < run.from.abs();
        let low_pass = if toward_noon { run.from } else { run.to } < 0.0;
        let kind = match (low_pass, toward_noon) {
            (true, true) => DeckMoveKind::LowPassOpening,
            (true, false) => DeckMoveKind::LowPassClosing,
            (false, false) => DeckMoveKind::HighPassRising,
            (false, true) => DeckMoveKind::HighPassReleasing,
        };
        moves.push(named(
            samples,
            kind,
            &run,
            run.first,
            run.last,
            &[(side, Filter)],
        ));
    }
}

/// The stretches of samples `on` holds for, as first and last.
fn spans(samples: &Samples, on: impl Fn(usize) -> bool) -> Vec<(usize, usize)> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for i in (0..=samples.last()).filter(|&i| on(i)) {
        match spans.last_mut() {
            Some((_, last)) if *last + 1 == i => *last = i,
            _ => spans.push((i, i)),
        }
    }
    spans
}

/// A send from when it opens to when it shuts: one throw, not a rise and a
/// fall.
fn send_moves(samples: &Samples, side: DeckSide, moves: &mut Vec<DeckMove>) {
    let deck = &samples.decks[side as usize];
    for (control, kind) in [
        (DeckControl::Echo, DeckMoveKind::EchoThrow),
        (DeckControl::Reverb, DeckMoveKind::ReverbWash),
    ] {
        let open = |i: usize| deck[i].get(control) > SEND_REST_DEG + 0.01;
        for (first, last) in spans(samples, open) {
            let peak = deck[first..=last]
                .iter()
                .map(|at| at.get(control))
                .fold(SEND_REST_DEG, f32::max);
            if peak - SEND_REST_DEG < LEAST_SEND_DEG {
                continue;
            }
            let run = Run {
                deck: side,
                control,
                first: first.saturating_sub(1),
                last,
                from: SEND_REST_DEG,
                to: peak,
                fast: false,
            };
            moves.push(named(
                samples,
                kind,
                &run,
                run.first,
                run.last,
                &[(side, control)],
            ));
        }
    }
}

/// A platter pulled off its normal speed, or a loop, while its deck can be
/// heard.
fn turntable_moves(samples: &Samples, side: DeckSide, moves: &mut Vec<DeckMove>) {
    let deck = &samples.decks[side as usize];
    let off = |i: usize| {
        deck[i].audible() && ((deck[i].speed - 1.0).abs() > 1e-3 || deck[i].loop_beats > 0.0)
    };
    for (first, last) in spans(samples, off) {
        if last < first + 4 {
            continue;
        }
        let span = &deck[first..=last];
        let slowest = span.iter().map(|at| at.speed).fold(1.0, f32::min);
        let (kind, control, from, to) = if span[0].loop_beats > 0.0 {
            let shortest = span
                .iter()
                .map(|at| at.loop_beats)
                .fold(span[0].loop_beats, f32::min);
            (
                DeckMoveKind::LoopRoll,
                DeckControl::Loop,
                span[0].loop_beats,
                shortest,
            )
        } else if slowest < 0.0 {
            (DeckMoveKind::Backspin, DeckControl::Platter, 1.0, slowest)
        } else {
            (DeckMoveKind::Brake, DeckControl::Platter, 1.0, slowest)
        };
        let run = Run {
            deck: side,
            control,
            first: first.saturating_sub(1),
            last,
            from,
            to,
            fast: false,
        };
        moves.push(named(
            samples,
            kind,
            &run,
            run.first,
            run.last,
            &[(side, control)],
        ));
    }
}

/// Both decks' sends opening and shutting together are one move, on both.
fn join_sends(moves: &mut Vec<DeckMove>) {
    for kind in [DeckMoveKind::EchoThrow, DeckMoveKind::ReverbWash] {
        let mut at = 0;
        while at < moves.len() {
            let found = (moves[at].kind == kind && moves[at].deck == DeckSide::A)
                .then(|| {
                    moves.iter().position(|b| {
                        b.kind == kind
                            && b.deck == DeckSide::B
                            && (b.start_bar - moves[at].start_bar).abs() < 0.04
                            && (b.end_bar - moves[at].end_bar).abs() < 0.04
                    })
                })
                .flatten();
            if let Some(b) = found {
                let joined = moves.remove(b);
                at -= usize::from(b < at);
                moves[at].targets.extend(joined.targets);
            }
            at += 1;
        }
    }
}

/// Every move `controls` make on a timeline with `pre_roll_bars` before Drop 0
/// and `post_drop_bars` after it, in the order they start. A solo makes none.
/// [`DoubleLiveControls::without`] changes nothing here.
pub fn deck_moves(
    controls: DoubleLiveControls,
    pre_roll_bars: u32,
    post_drop_bars: u32,
) -> Vec<DeckMove> {
    let samples = Samples::take(
        controls.sanitized(),
        SAMPLE_BAR_SEC,
        pre_roll_bars.min(MOST_BARS),
        post_drop_bars.min(MOST_BARS),
    );
    let mut moves = Vec::new();
    if samples.last() == 0 {
        return moves;
    }
    fader_moves(&samples, &mut moves);
    low_moves(&samples, &mut moves);
    for side in DECKS {
        mid_high_moves(&samples, side, &mut moves);
        filter_moves(&samples, side, &mut moves);
        send_moves(&samples, side, &mut moves);
        turntable_moves(&samples, side, &mut moves);
    }
    join_sends(&mut moves);
    moves.sort_by(|a, b| {
        a.start_bar
            .total_cmp(&b.start_bar)
            .then(a.end_bar.total_cmp(&b.end_bar))
            .then((a.deck as u8).cmp(&(b.deck as u8)))
            .then((a.kind as u8).cmp(&(b.kind as u8)))
    });
    for i in 0..moves.len() {
        let (before, rest) = moves.split_at_mut(i);
        let this = &mut rest[0];
        let earlier = before
            .iter()
            .filter(|m| m.kind == this.kind && m.deck == this.deck)
            .count();
        this.nth = u8::try_from(earlier).unwrap_or(u8::MAX);
    }
    let sane = controls.sanitized();
    for i in 0..moves.len() {
        moves[i].held = skip::held(sane, &moves, i, SAMPLE_BAR_SEC);
        if moves[i].held.is_empty() {
            continue;
        }
        let (compare, lone_bass) = audible::compare(sane, &moves[i], pre_roll_bars, post_drop_bars);
        if compare == Comparison::TooQuiet {
            moves[i].held.clear();
        }
        moves[i].compare = compare;
        moves[i].lone_bass = lone_bass;
    }
    moves
}

#[cfg(test)]
mod tests;
