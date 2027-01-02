use overtone_model::{
    DeckControl as C, DeckMoveKind as K, DeckSide::A, DeckSide::B, DoubleTransitionConfig,
    DoubleTransitionPreset as P, TransitionAnchor, TransitionCurve,
};

use super::*;

const BAR: f32 = 2.0;

/// `(kind, deck, start, end)` of a move.
type Brief = (K, DeckSide, f32, f32);

fn controls(transition: DoubleTransitionConfig) -> DoubleLiveControls {
    DoubleLiveControls {
        transition,
        ..DoubleLiveControls::default()
    }
}

fn preset(preset: P) -> DoubleTransitionConfig {
    DoubleTransitionConfig::for_preset(preset)
}

fn of(controls: DoubleLiveControls) -> Vec<DeckMove> {
    deck_moves(controls, BAR, 16, 32)
}

/// Each move in brief.
fn brief(transition: DoubleTransitionConfig) -> Vec<Brief> {
    of(controls(transition))
        .into_iter()
        .map(|m| (m.kind, m.deck, m.start_bar, m.end_bar))
        .collect()
}

fn has(moves: &[Brief], kind: K, deck: DeckSide, start: f32, end: f32) {
    assert!(
        moves.iter().any(|&(k, d, s, e)| {
            k == kind && d == deck && (s - start).abs() <= 0.07 && (e - end).abs() <= 0.07
        }),
        "no {kind:?} on {deck:?} from {start} to {end} in {moves:#?}"
    );
}

#[test]
fn each_preset_has_the_moves_it_is_named_for() {
    let cases: [(P, &[Brief]); 12] = [
        (
            P::BreakdownBlend,
            &[
                (K::Crossfade, B, -16.0, 0.0),
                (K::ReverbWash, A, -16.0, 0.0),
                (K::ReverbWash, B, -16.0, 0.0),
                (K::BassSwap, B, -12.0, -4.0),
                (K::HighPassRising, A, -4.0, 0.0),
            ],
        ),
        (
            P::DropSwitchup,
            &[
                (K::FaderUp, B, -4.0, 0.0),
                (K::HighPassRising, A, -4.0, 0.0),
                (K::EchoThrow, A, -1.0, 0.0),
                (K::Cut, B, 0.0, 0.0),
                (K::BassSwap, B, 0.0, 0.0),
            ],
        ),
        (
            P::DoubleDrop,
            &[(K::FaderUp, B, -8.0, 0.0), (K::MidCut, B, 0.0, 0.0)],
        ),
        (
            P::ExtendedPhrase,
            &[
                (K::FaderUp, B, -8.0, 0.0),
                (K::LowPassOpening, B, -8.0, 0.0),
                (K::BassSwap, B, 0.0, 0.0),
                (K::FaderDown, A, 0.0, 8.0),
            ],
        ),
        (
            P::FilterSweep,
            &[
                (K::Crossfade, B, -8.0, 0.0),
                (K::HighPassRising, A, -8.0, 0.0),
                (K::LowPassOpening, B, -8.0, 0.0),
                (K::BassSwap, B, -2.0, 0.0),
            ],
        ),
        (
            P::EchoOutWash,
            &[
                (K::FaderDown, A, -4.0, 0.0),
                (K::HighPassRising, A, -4.0, 0.0),
                (K::EchoThrow, A, -4.0, 0.0),
                (K::ReverbWash, A, -4.0, 0.0),
                (K::Cut, B, 0.0, 0.0),
            ],
        ),
        (
            P::EqBlend,
            &[
                (K::FaderUp, B, -8.0, 0.0),
                (K::BassSwap, B, 0.0, 0.0),
                (K::MidHighCut, A, 0.0, 0.0),
                (K::MidHighRestore, B, 0.0, 0.0),
                (K::FaderDown, A, 0.0, 8.0),
            ],
        ),
        (
            P::Backspin,
            &[(K::Backspin, A, -0.5, 0.0), (K::Cut, B, 0.0, 0.0)],
        ),
        (P::Brake, &[(K::Brake, A, -1.0, 0.0), (K::Cut, B, 0.0, 0.0)]),
        (
            P::EchoOut,
            &[(K::EchoThrow, A, -1.0, 0.0), (K::Cut, B, 0.0, 0.0)],
        ),
        (
            P::ReverbOut,
            &[
                (K::LowOff, A, -4.0, -3.0),
                (K::ReverbWash, A, -4.0, 0.0),
                (K::FaderDown, A, -2.0, 0.0),
                (K::FaderUp, B, 0.0, 0.0),
            ],
        ),
        (
            P::LoopRoll,
            &[(K::LoopRoll, A, -1.0, 0.0), (K::Cut, B, 0.0, 0.0)],
        ),
    ];
    for (which, expected) in cases {
        let moves = brief(preset(which));
        assert_eq!(moves.len(), expected.len(), "{which:?}: {moves:#?}");
        for &(kind, deck, start, end) in expected {
            has(&moves, kind, deck, start, end);
        }
    }
}

#[test]
fn a_move_carries_its_values_and_controls() {
    let moves = of(controls(preset(P::LoopRoll)));
    let roll = &moves[0];
    assert_eq!((roll.kind, roll.from, roll.to), (K::LoopRoll, 1.0, 0.125));
    assert!(!roll.instant);
    let cut = &moves[1];
    assert!(cut.instant);
    assert_eq!((cut.from, cut.to), (0.0, 1.0));
    let targets: Vec<_> = cut.targets.iter().map(|t| (t.deck, t.control)).collect();
    assert_eq!(targets, [(Some(B), C::Fader), (Some(A), C::Fader)]);

    let spin = of(controls(preset(P::Backspin)));
    assert!((spin[0].to + 4.0).abs() < 0.05, "{}", spin[0].to);
}

#[test]
fn a_filter_turned_to_zero_makes_no_filter_moves() {
    for which in P::ALL {
        let moves = brief(DoubleTransitionConfig {
            filter_sweep: 0.0,
            ..preset(which)
        });
        assert!(
            !moves.iter().any(|m| matches!(
                m.0,
                K::LowPassOpening | K::LowPassClosing | K::HighPassRising | K::HighPassReleasing
            )),
            "{which:?}: {moves:#?}"
        );
    }
}

#[test]
fn the_bass_owner_decides_whether_the_bass_swaps_on_a_double_drop() {
    let moves = of(DoubleLiveControls {
        bass_owner: B,
        ..controls(preset(P::DoubleDrop))
    });
    let swap = moves
        .iter()
        .find(|m| m.kind == K::BassSwap)
        .expect("a swap");
    assert_eq!((swap.deck, swap.start_bar, swap.instant), (B, 0.0, true));
    assert!(moves.iter().any(|m| m.kind == K::MidCut && m.deck == A));
}

#[test]
fn the_anchor_moves_the_moves() {
    for (anchor, start) in [
        (TransitionAnchor::StraddleDrop, -4.0),
        (TransitionAnchor::PostDrop, 0.0),
    ] {
        let moves = brief(DoubleTransitionConfig {
            anchor,
            ..preset(P::Brake)
        });
        // A bar long, so straddling starts half a bar before the drop.
        let start = if start < 0.0 { -0.5 } else { start };
        has(&moves, K::Brake, A, start, start + 1.0);
        has(&moves, K::Cut, B, start + 1.0, start + 1.0);
    }
}

#[test]
fn no_length_leaves_only_what_happens_on_the_drop() {
    for which in P::ALL {
        let moves = of(controls(DoubleTransitionConfig {
            duration_bars: 0.0,
            ..preset(which)
        }));
        assert!(!moves.is_empty(), "{which:?}");
        for m in &moves {
            // An EQ blend still has its swap, and no fades.
            assert!(m.instant && m.start_bar.abs() < 0.05, "{which:?}: {m:?}");
        }
    }
}

#[test]
fn a_slow_eq_swap_is_a_slow_bass_swap() {
    let moves = brief(DoubleTransitionConfig {
        eq_swap_bars: 8.0,
        ..preset(P::EqBlend)
    });
    has(&moves, K::FaderUp, B, -8.0, 0.0);
    has(&moves, K::BassSwap, B, 0.0, 8.0);
    has(&moves, K::MidHighCut, A, 0.0, 8.0);
    has(&moves, K::MidHighRestore, B, 0.0, 8.0);
    has(&moves, K::FaderDown, A, 8.0, 16.0);
}

#[test]
fn a_step_cut_fade_is_a_cut() {
    let moves = brief(DoubleTransitionConfig {
        curve: TransitionCurve::StepCut,
        ..preset(P::FilterSweep)
    });
    has(&moves, K::Cut, B, 0.0, 0.0);
    assert!(!moves.iter().any(|m| m.0 == K::Crossfade), "{moves:#?}");
}

#[test]
fn solo_makes_no_moves_and_ducking_adds_none() {
    for which in P::ALL {
        let solo = of(DoubleLiveControls {
            solo: Some(A),
            ..controls(preset(which))
        });
        assert!(solo.is_empty(), "{which:?}: {solo:?}");
        let ducked = DoubleTransitionConfig {
            vocal_ducking: true,
            ..preset(which)
        };
        assert_eq!(brief(ducked), brief(preset(which)), "{which:?}");
    }
}

#[test]
fn moves_of_one_kind_on_a_deck_are_numbered_and_ordered() {
    for which in P::ALL {
        let moves = of(controls(preset(which)));
        for (i, m) in moves.iter().enumerate() {
            assert!(i == 0 || moves[i - 1].start_bar <= m.start_bar);
            let same = moves[..i]
                .iter()
                .filter(|o| (o.kind, o.deck) == (m.kind, m.deck))
                .count();
            assert_eq!(usize::from(m.nth), same);
        }
    }
}

/// Every preset, over the settings that change what moves.
fn variations() -> impl Iterator<Item = DoubleLiveControls> {
    use TransitionAnchor::{PostDrop, PreDrop, StraddleDrop};
    use TransitionCurve::{EqualPower, Exponential, Linear, SCurve, StepCut};
    // A small generator, so the spread is the same on every run.
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut pick = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % n as u64).expect("small")
    };
    (0..600).map(move |i| {
        let which = P::ALL[i % P::ALL.len()];
        let mut config = preset(which);
        // The first round is the defaults.
        if i >= P::ALL.len() {
            config.anchor = [PreDrop, StraddleDrop, PostDrop][pick(3)];
            config.curve = [Linear, EqualPower, SCurve, Exponential, StepCut][pick(5)];
            config.duration_bars = [0.0, 0.25, 0.5, 1.0, 4.0, 8.0, 16.0, 32.0][pick(8)];
            config.eq_swap_bars = [0.0, 4.0, 8.0, 16.0][pick(4)];
            config.filter_sweep = [0.0, 0.3, 1.0][pick(3)];
            config.echo_wet = [0.0, 0.2, 0.9][pick(3)];
            config.reverb_wet = [0.0, 0.2, 0.9][pick(3)];
        }
        DoubleLiveControls {
            bass_owner: [A, B][pick(2)],
            ..controls(config)
        }
    })
}

/// How far a control must go within half a bar to need a move, and how far a
/// move must take each of its controls.
fn least(control: C) -> f32 {
    match control {
        C::Fader => 0.05,
        C::Echo | C::Reverb => 12.0,
        _ => 10.0,
    }
}

#[test]
fn every_change_you_could_hear_is_in_a_move_and_no_move_is_still() {
    for controls in variations() {
        let config = controls.transition;
        let moves = of(controls);
        let samples = Samples::take(controls, BAR, 16, 32);
        let covered = |side: DeckSide, control: C, first: usize, last: usize| {
            let (from, to) = (samples.bar(first) - 0.07, samples.bar(last) + 0.07);
            moves.iter().any(|m| {
                let overlaps = m.start_bar <= to && m.end_bar >= from;
                let named = m.targets.iter().any(|t| {
                    t.deck == Some(side)
                        && (t.control == control
                            // A knob that snaps as its fader cuts or opens.
                            || (t.control == C::Fader && m.instant))
                });
                overlaps && named
            })
        };
        // Half-bar windows, and single steps to catch snaps.
        for side in DECKS {
            let deck = &samples.decks[side as usize];
            for control in CHANNEL {
                for width in [1, STEPS_PER_BAR / 2] {
                    for first in (0..=samples.last() - width).step_by(width) {
                        let last = first + width;
                        let (from, to) = (deck[first], deck[last]);
                        let send = matches!(control, C::Echo | C::Reverb);
                        let heard = send || (from.audible() && to.audible()) || control == C::Fader;
                        if heard && (to.get(control) - from.get(control)).abs() >= least(control) {
                            assert!(
                                covered(side, control, first, last),
                                "{side:?} {control:?} {} to {} at bar {} is in no move\n{config:?}\n{moves:#?}",
                                from.get(control),
                                to.get(control),
                                samples.bar(first),
                            );
                        }
                    }
                }
            }
        }
        for m in &moves {
            for target in &m.targets {
                let side = target.deck.expect("a deck");
                let values: Vec<f32> = (0..=samples.last())
                    .filter(|&i| {
                        let bar = samples.bar(i);
                        bar >= m.start_bar - 0.07 && bar <= m.end_bar + 0.07
                    })
                    .map(|i| {
                        let at = samples.decks[side as usize][i];
                        match target.control {
                            C::Platter => at.speed,
                            C::Loop => at.loop_beats,
                            control => at.get(control),
                        }
                    })
                    .collect();
                let low = values.iter().copied().fold(f32::MAX, f32::min);
                let high = values.iter().copied().fold(f32::MIN, f32::max);
                let least = match target.control {
                    C::Platter => 0.5,
                    C::Loop => 0.1,
                    C::Fader => 0.035,
                    _ => 6.0,
                };
                assert!(
                    high - low >= least,
                    "{m:?} names {side:?} {:?}, which stays at {low}\n{config:?}",
                    target.control
                );
            }
        }
    }
}

/// The development mock serves these, so it shows what Rust would say.
#[test]
fn the_mock_backends_moves_are_current() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../app/src/dev/deckMoves.json"
    );
    let made: std::collections::BTreeMap<String, Vec<DeckMove>> = P::ALL
        .into_iter()
        .map(|which| {
            let name = serde_json::to_value(which).expect("a name");
            let moves = deck_moves(controls(preset(which)), 240.0 / 174.0, 16, 32);
            (name.as_str().expect("a string").to_owned(), moves)
        })
        .collect();
    // Compared as text reads back, which is what the mock sees.
    let text = serde_json::to_string_pretty(&made).expect("JSON") + "\n";
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(path, &text).expect("written");
    }
    let made: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let stored: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).expect("the fixture")).expect("JSON");
    assert_eq!(stored, made, "run again with UPDATE_FIXTURES=1");
}
