use overtone_model::{
    DeckControl as C, DeckMove, DeckMoveKind as K, DeckSide, DeckSide::A, DeckSide::B,
    DoubleLiveControls, DoubleTransitionConfig, DoubleTransitionPreset as P, TransitionAnchor,
    TransitionCurve,
};

use super::*;

const PRE: u32 = 16;
const POST: u32 = 32;
const TEMPOS: [f32; 6] = [60.0, 88.0, 128.0, 140.0, 174.0, 200.0];
const EVERY_CONTROL: [C; 8] = [
    C::High,
    C::Mid,
    C::Low,
    C::Filter,
    C::Echo,
    C::Reverb,
    C::Fader,
    C::Platter,
];

/// Every preset, anchor, curve, length the app offers, and bass owner.
fn every_setting() -> impl Iterator<Item = DoubleLiveControls> {
    use TransitionAnchor::{PostDrop, PreDrop, StraddleDrop};
    use TransitionCurve::{EqualPower, Exponential, Linear, SCurve, StepCut};
    P::ALL.into_iter().flat_map(|preset| {
        [PreDrop, StraddleDrop, PostDrop]
            .into_iter()
            .flat_map(move |anchor| {
                [Linear, EqualPower, SCurve, Exponential, StepCut]
                    .into_iter()
                    .flat_map(move |curve| {
                        [0.0, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0]
                            .into_iter()
                            .enumerate()
                            .flat_map(move |(n, duration_bars)| {
                                [A, B].into_iter().map(move |bass_owner| {
                                    let mut transition = DoubleTransitionConfig::for_preset(preset);
                                    transition.anchor = anchor;
                                    transition.curve = curve;
                                    transition.duration_bars = duration_bars;
                                    if preset == P::EqBlend {
                                        transition.eq_swap_bars = [0.0, 4.0, 8.0, 16.0][n % 4];
                                    }
                                    DoubleLiveControls {
                                        transition,
                                        bass_owner,
                                        ..DoubleLiveControls::default()
                                    }
                                })
                            })
                    })
            })
    })
}

fn without(controls: DoubleLiveControls, m: &DeckMove) -> DoubleLiveControls {
    DoubleLiveControls {
        without: Some(SkippedMove::of(m)),
        ..controls
    }
}

#[derive(Clone, Copy)]
enum Value {
    Gain(f32),
    Source(DeckSource),
}

fn read(channel: &DeckAutomation, control: C) -> Value {
    match control {
        C::Platter => Value::Source(channel.source),
        control => Value::Gain(value_of(channel, control)),
    }
}

fn same(a: Value, b: Value) -> bool {
    match (a, b) {
        (Value::Gain(a), Value::Gain(b)) => a.to_bits() == b.to_bits(),
        (Value::Source(a), Value::Source(b)) => a == b,
        _ => false,
    }
}

fn side(target: &TransitionFrameTarget, deck: DeckSide) -> &DeckAutomation {
    match deck {
        A => &target.deck_a,
        B => &target.deck_b,
    }
}

#[test]
fn only_the_held_controls_change_and_only_in_their_range() {
    let mut offered = std::collections::HashSet::new();
    for (n, controls) in every_setting().enumerate() {
        let bar_sec = 240.0 / TEMPOS[n % TEMPOS.len()];
        let plain = LiveMix::resolve(controls, PRE, POST);
        let moves = deck_moves(controls, PRE, POST);
        for (index, m) in moves.iter().enumerate() {
            if m.held.is_empty() {
                continue;
            }
            offered.insert(m.kind);
            assert!(m.held.len() <= MOST_HELD, "{m:?}");
            let mix = LiveMix::resolve(without(controls, m), PRE, POST);
            assert_eq!(mix.controls().without, Some(SkippedMove::of(m)), "{m:?}");
            for hold in &m.held {
                assert!(hold.from_bar <= m.start_bar, "{m:?}");
                // Until the next move on the control, and no further.
                let next = moves[index + 1..]
                    .iter()
                    .find(|later| {
                        later
                            .targets
                            .iter()
                            .any(|t| t.deck == Some(hold.deck) && t.control == hold.control)
                    })
                    .map_or(TO_THE_END, |later| later.start_bar);
                assert!((hold.to_bar - next).abs() < 1e-6, "{m:?} {next}");
            }
            let mut heard = false;
            // A sixteenth of a bar catches every move; the edges are added.
            let grid = (0..=48 * 16).map(|i| -16.0 + i as f32 / 16.0);
            let edges = m.held.iter().flat_map(|h| {
                [h.from_bar, h.to_bar]
                    .into_iter()
                    .flat_map(|bar| [bar - 0.001, bar, bar + 0.001])
            });
            for bar in grid.chain(edges) {
                let was = plain.evaluate(bar, bar_sec, 0.0, 0.0);
                let is = mix.evaluate(bar, bar_sec, 0.0, 0.0);
                for deck in [A, B] {
                    for control in EVERY_CONTROL {
                        let (was, is) = (
                            read(side(&was, deck), control),
                            read(side(&is, deck), control),
                        );
                        let hold = m.held.iter().find(|h| {
                            h.deck == deck
                                && (h.control == control
                                    || (h.control == C::Loop && control == C::Platter))
                                && bar >= h.from_bar
                                && bar < h.to_bar
                        });
                        match hold {
                            None => assert!(
                                same(was, is),
                                "{deck:?} {control:?} changed at {bar} without {m:?}\n{controls:?}"
                            ),
                            Some(hold) => {
                                let expected = match control {
                                    C::Platter => Value::Source(DeckSource::NORMAL),
                                    _ => Value::Gain(hold.value),
                                };
                                assert!(same(is, expected), "{deck:?} {control:?} at {bar} {m:?}");
                                // Near the move, where you would listen.
                                heard |= (bar - m.start_bar).abs() <= 1.0
                                    || (bar >= m.start_bar && bar <= m.end_bar + 1.0);
                                let _ = was;
                            }
                        }
                    }
                }
                assert_eq!(
                    is.deck_a.source,
                    mix.deck_a_source(f64::from(bar), bar_sec),
                    "{bar} {m:?}"
                );
            }
            assert!(heard, "{m:?} holds nothing near itself\n{controls:?}");
        }
    }
    assert!(offered.len() >= 14, "{offered:?}");
}

#[test]
fn each_kind_holds_what_it_should() {
    let held_of = |preset: P, kind: K| {
        let controls = DoubleLiveControls {
            transition: DoubleTransitionConfig::for_preset(preset),
            ..DoubleLiveControls::default()
        };
        let moves = deck_moves(controls, PRE, POST);
        let m = moves
            .iter()
            .find(|m| m.kind == kind)
            .unwrap_or_else(|| panic!("no {kind:?} in {preset:?}"));
        m.held
            .iter()
            .map(|h| (h.deck, h.control, h.value))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        held_of(P::EqBlend, K::BassSwap),
        [(B, C::Low, 1.0), (A, C::Low, 1.0)]
    );
    // Mid and High stay where they were: A's up, B's turned down.
    assert_eq!(
        held_of(P::EqBlend, K::MidHighCut),
        [(A, C::Mid, 1.0), (A, C::High, 1.0)]
    );
    let down = overtone_model::eq_gain_from_angle(-30.0);
    assert_eq!(
        held_of(P::EqBlend, K::MidHighRestore),
        [(B, C::Mid, down), (B, C::High, down)]
    );
    assert_eq!(held_of(P::EqBlend, K::FaderDown), [(A, C::Fader, 1.0)]);
    assert_eq!(
        held_of(P::FilterSweep, K::LowPassOpening),
        [(B, C::Filter, 0.0)]
    );
    assert_eq!(
        held_of(P::FilterSweep, K::HighPassRising),
        [(A, C::Filter, 0.0)]
    );
    assert_eq!(held_of(P::EchoOut, K::EchoThrow), [(A, C::Echo, 0.0)]);
    assert_eq!(
        held_of(P::BreakdownBlend, K::ReverbWash),
        [(A, C::Reverb, 0.0), (B, C::Reverb, 0.0)]
    );
    assert_eq!(held_of(P::Backspin, K::Backspin), [(A, C::Platter, 1.0)]);
    assert_eq!(held_of(P::Brake, K::Brake), [(A, C::Platter, 1.0)]);
    assert_eq!(held_of(P::LoopRoll, K::LoopRoll), [(A, C::Loop, 1.0)]);
    assert_eq!(held_of(P::ReverbOut, K::LowOff), [(A, C::Low, 1.0)]);
    assert_eq!(held_of(P::EchoOut, K::Cut), []);
    // B's Mid is turned down after the drop, from noon.
    assert_eq!(held_of(P::DoubleDrop, K::MidCut), [(B, C::Mid, 1.0)]);
    // Without these the new track never arrives.
    assert!(held_of(P::DoubleDrop, K::FaderUp).is_empty());
    assert!(held_of(P::FilterSweep, K::Crossfade).is_empty());
    assert!(held_of(P::Backspin, K::Cut).is_empty());
}

/// A hold ends where the next move on the control begins: Echo Wash lowers
/// Deck A's fader and then cuts it.
#[test]
fn a_hold_hands_over_to_the_next_move_on_its_control() {
    let controls = DoubleLiveControls {
        transition: DoubleTransitionConfig::for_preset(P::EchoOutWash),
        ..DoubleLiveControls::default()
    };
    let moves = deck_moves(controls, PRE, POST);
    let down = moves.iter().find(|m| m.kind == K::FaderDown).expect("fade");
    let [hold] = down.held[..] else {
        panic!("{down:?}")
    };
    assert!((hold.to_bar).abs() < 1e-6 && (hold.value - 1.0).abs() < 1e-6);
    let mix = LiveMix::resolve(without(controls, down), PRE, POST);
    assert!((mix.evaluate(-0.1, 2.0, 0.0, 0.0).deck_a.fader - 1.0).abs() < 1e-6);
    assert!(mix.evaluate(0.5, 2.0, 0.0, 0.0).deck_a.fader < 1e-6);
}

#[test]
fn a_move_the_controls_do_not_make_is_cleared_rather_than_guessed() {
    let eq = DoubleLiveControls {
        transition: DoubleTransitionConfig::for_preset(P::EqBlend),
        ..DoubleLiveControls::default()
    };
    let moves = deck_moves(eq, PRE, POST);
    let swap = moves.iter().find(|m| m.kind == K::BassSwap).expect("swap");
    let fade = moves.iter().find(|m| m.kind == K::FaderUp).expect("fade");
    for controls in [
        DoubleLiveControls {
            transition: DoubleTransitionConfig::for_preset(P::Brake),
            ..without(eq, swap)
        },
        DoubleLiveControls {
            solo: Some(A),
            ..without(eq, swap)
        },
        // Not one that can be left out.
        without(eq, fade),
    ] {
        let mix = LiveMix::resolve(controls, PRE, POST);
        assert_eq!(mix.controls().without, None, "{controls:?}");
        let plain = LiveMix::resolve(
            DoubleLiveControls {
                without: None,
                ..controls
            },
            PRE,
            POST,
        );
        assert_eq!(mix, plain);
    }
}

#[test]
fn leaving_a_move_out_never_starts_or_stops_a_duck() {
    let controls = {
        let mut transition = DoubleTransitionConfig::for_preset(P::EqBlend);
        transition.vocal_ducking = true;
        DoubleLiveControls {
            transition,
            ..DoubleLiveControls::default()
        }
    };
    let plain = LiveMix::resolve(controls, PRE, POST);
    let mut ducked = 0;
    for m in deck_moves(controls, PRE, POST) {
        if m.held.is_empty() {
            continue;
        }
        let mix = LiveMix::resolve(without(controls, &m), PRE, POST);
        for i in 0..=400 {
            let bar = -10.0 + i as f32 / 20.0;
            for vocals in [(1.0, 0.0), (0.0, 1.0)] {
                let loud = plain.evaluate(bar, 2.0, 0.0, 0.0);
                let quiet = plain.evaluate(bar, 2.0, vocals.0, vocals.1);
                let open = mix.evaluate(bar, 2.0, 0.0, 0.0);
                let shut = mix.evaluate(bar, 2.0, vocals.0, vocals.1);
                for deck in [A, B] {
                    let factor = |t: &TransitionFrameTarget, u: &TransitionFrameTarget| {
                        (side(t, deck).mid, side(u, deck).mid)
                    };
                    let (was, by) = factor(&loud, &quiet);
                    let (is, now) = factor(&open, &shut);
                    assert!((was * now - is * by).abs() < 1e-5, "{bar} {deck:?} {m:?}");
                    ducked += u32::from(now < is);
                }
            }
        }
    }
    assert!(ducked > 0);
}

/// With the Cut curve the faders jump, and a hold still gives the setting from
/// before the move rather than what the jump leaves.
#[test]
fn holds_under_the_cut_curve() {
    let step = |preset: P| {
        let mut transition = DoubleTransitionConfig::for_preset(preset);
        transition.curve = TransitionCurve::StepCut;
        DoubleLiveControls {
            transition,
            ..DoubleLiveControls::default()
        }
    };
    // Reverb Out turns Deck A's Low off whatever the curve.
    let controls = step(P::ReverbOut);
    let low_off = deck_moves(controls, PRE, POST)
        .into_iter()
        .find(|m| m.kind == K::LowOff && m.deck == A)
        .expect("low off");
    let mix = LiveMix::resolve(without(controls, &low_off), PRE, POST);
    let after = low_off.end_bar + 0.25;
    let played = LiveMix::resolve(controls, PRE, POST).evaluate(after, 2.0, 0.0, 0.0);
    assert!(played.deck_a.low < 1e-6);
    assert!((mix.evaluate(after, 2.0, 0.0, 0.0).deck_a.low - 1.0).abs() < 1e-6);

    // Echo Out cuts Deck A's fader on the drop.
    let controls = step(P::EchoOut);
    let cut = deck_moves(controls, PRE, POST)
        .into_iter()
        .find(|m| m.kind == K::Cut)
        .expect("cut");
    assert!(cut.held.is_empty());
}
