use std::f64::consts::TAU;
use std::sync::Arc;

use overtone_model::{DoubleTransitionConfig, DoubleTransitionPreset as P, TransitionCurve};

use super::super::dsp::ThreeBandIsolator;
use super::super::mixer::{DoubleDeckAudio, DoubleMixer, DoubleSession};
use super::super::moves::deck_moves;
use super::super::skip;
use super::*;

const PRE: u32 = 16;
const POST: u32 = 32;
const SR: u32 = 48_000;
/// A second, so a render stays short. Also half of what [`BAR_SEC`] assumes,
/// which the verdicts must not depend on.
const BAR: usize = 48_000;
/// Half a beat, over which every tone below makes whole cycles.
const WINDOW: usize = BAR / 8;
const TONES: [f64; 5] = [56.0, 152.0, 1_000.0, 5_000.0, 9_000.0];
/// Quiet enough that the limiter stays out of it.
const LOUD: f64 = 0.04;
/// The least an offered send's tail comes out at, -30 dB.
const SEND_TAIL: f64 = 0.032;

fn preset(preset: P) -> DoubleLiveControls {
    DoubleLiveControls {
        transition: DoubleTransitionConfig::for_preset(preset),
        ..DoubleLiveControls::default()
    }
}

/// Every default, and settings where a move changes little or nothing.
fn settings() -> Vec<DoubleLiveControls> {
    let mut all: Vec<_> = P::ALL.into_iter().map(preset).collect();
    all.push(DoubleLiveControls {
        bass_owner: DeckSide::B,
        ..preset(P::DoubleDrop)
    });
    let mut cut = preset(P::FilterSweep);
    cut.transition.curve = TransitionCurve::StepCut;
    let mut slight = preset(P::FilterSweep);
    slight.transition.filter_sweep = 0.1;
    let mut half = preset(P::DropSwitchup);
    half.transition.filter_sweep = 0.5;
    all.extend([cut, slight, half]);
    all
}

/// One deck playing every tone and the other silent.
fn session(playing: DeckSide, controls: DoubleLiveControls) -> DoubleSession {
    let frames = (PRE + POST) as usize * BAR;
    #[allow(clippy::cast_possible_truncation)]
    let tones: Vec<f32> = (0..frames)
        .flat_map(|n| {
            let sec = n as f64 / f64::from(SR);
            let s = TONES
                .iter()
                .map(|hz| LOUD * (TAU * hz * sec).sin())
                .sum::<f64>() as f32;
            [s, s]
        })
        .collect();
    let (tones, silence) = (Arc::new(tones), Arc::new(vec![0.0; frames * 2]));
    let deck = |side| DoubleDeckAudio {
        samples: Arc::clone(if side == playing { &tones } else { &silence }),
        anchor_frame: PRE as usize * BAR,
        trim_gain: 1.0,
        vocal_curve: Arc::new(Vec::new()),
    };
    DoubleSession {
        sample_rate: SR,
        timeline_frames: frames,
        drop_frame: PRE as usize * BAR,
        bar_frames: BAR,
        curve_step_frames: 4_800,
        tempo_ratio_b: 1.0,
        deck_a: deck(DeckSide::A),
        deck_b: deck(DeckSide::B),
        initial_controls: controls,
    }
}

/// `from..to` bars of the mix, in mono, after a bar for the filters to settle.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn render(session: &DoubleSession, mix: LiveMix, from: f32, to: f32) -> Vec<f32> {
    let mut mixer = DoubleMixer::new(session.clone(), SR);
    mixer.set_mix(mix);
    let frame = |bar: f32| ((f64::from(bar) + f64::from(PRE)) * BAR as f64).round() as u64;
    let start = frame((from - 1.0).max(-16.0));
    mixer.seek_output_frame(start);
    let mut out = Vec::new();
    mixer.render_frames((frame(to) - start) as usize, &mut out);
    out.as_chunks::<2>()
        .0
        .iter()
        .skip((frame(from) - start) as usize)
        .map(|lr| f32::midpoint(lr[0], lr[1]))
        .collect()
}

/// The amplitude of `hz` in a window holding whole cycles of it.
fn amplitude(window: &[f32], hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (n, &s) in window.iter().enumerate() {
        let (sin, cos) = (TAU * hz * n as f64 / f64::from(SR)).sin_cos();
        re += f64::from(s) * cos;
        im += f64::from(s) * sin;
    }
    2.0 * re.hypot(im) / window.len() as f64
}

fn power(window: &[f32]) -> f64 {
    window.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / window.len() as f64
}

/// What [`compare`] estimates, measured: the largest difference from the mix
/// over any half beat. Band levels, except where the difference is other audio
/// (a send, a platter, a loop), which is measured as the signal it adds.
fn rendered(controls: DoubleLiveControls, m: &DeckMove) -> f64 {
    let from = (m.start_bar - 1.0).max(-16.0);
    let to = (m.end_bar + 1.0).min(32.0);
    let other_audio = matches!(
        m.kind,
        DeckMoveKind::EchoThrow
            | DeckMoveKind::ReverbWash
            | DeckMoveKind::Backspin
            | DeckMoveKind::Brake
            | DeckMoveKind::LoopRoll
    );
    let decks = [DeckSide::A, DeckSide::B].map(|side| {
        let session = session(side, controls);
        [&[][..], &m.held].map(|held| render(&session, LiveMix::holding(controls, held), from, to))
    });
    let windows = decks[0][0].len() / WINDOW;
    let mut loudest = 0.0_f64;
    for i in 0..windows {
        let at = i * WINDOW..(i + 1) * WINDOW;
        if other_audio {
            let (mut was, mut is, mut difference) = (0.0, 0.0, 0.0);
            for [played, left_out] in &decks {
                let (a, b) = (&played[at.clone()], &left_out[at.clone()]);
                was += power(a);
                is += power(b);
                let gap: Vec<f32> = a.iter().zip(b).map(|(a, b)| a - b).collect();
                difference += power(&gap);
            }
            let floor = QUIETEST_MIX * LOUD * LOUD / 2.0 * TONES.len() as f64;
            loudest = loudest.max(difference / was.max(is).max(floor));
        } else {
            for hz in TONES {
                let (mut was, mut is, mut difference) = (0.0, 0.0, 0.0);
                for [played, left_out] in &decks {
                    let a = amplitude(&played[at.clone()], hz);
                    let b = amplitude(&left_out[at.clone()], hz);
                    was += a * a;
                    is += b * b;
                    difference += (a - b).powi(2);
                }
                loudest = loudest.max(difference / was.max(is).max(QUIETEST_MIX * LOUD * LOUD));
            }
        }
    }
    loudest.sqrt()
}

/// Leaving an offered move out has to be heard in the audio itself, and a
/// withheld one must not be.
#[test]
fn the_verdicts_agree_with_rendered_levels() {
    let cases: Vec<_> = settings()
        .into_iter()
        .flat_map(|controls| {
            let moves = deck_moves(controls, PRE, POST);
            (0..moves.len()).filter_map(move |i| {
                let mut m = moves[i].clone();
                // Withheld ones too, to hear that they should be.
                m.held = skip::held(controls, &moves, i, 300.0);
                (!m.held.is_empty()).then_some((controls, m))
            })
        })
        .collect();
    let threads = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let cases = &cases;
        let workers: Vec<_> = (0..threads)
            .map(|first| {
                scope.spawn(move || {
                    let mut wrong = Vec::new();
                    for (controls, m) in cases.iter().skip(first).step_by(threads) {
                        let heard = rendered(*controls, m);
                        // 3.5 dB either side of a threshold, for what the
                        // estimate leaves out. A send is judged by what goes
                        // in: its tail comes out quieter, and is heard in the
                        // gaps, so less of it counts.
                        let send =
                            matches!(m.kind, DeckMoveKind::EchoThrow | DeckMoveKind::ReverbWash);
                        let (least, most) = match m.compare {
                            Comparison::Subtle if send => (SEND_TAIL, SUBTLE * 1.5),
                            Comparison::TooQuiet => (0.0, INAUDIBLE * 1.5),
                            Comparison::Subtle => (INAUDIBLE / 1.5, SUBTLE * 1.5),
                            Comparison::Clear => (SUBTLE / 1.5, f64::INFINITY),
                            Comparison::Needed => unreachable!("{m:?} holds controls"),
                        };
                        if heard < least || heard > most {
                            wrong.push(format!(
                                "{:?} {:?} {:?} {:?}: {:.1} dB",
                                controls.transition.preset,
                                m.kind,
                                m.deck,
                                m.compare,
                                20.0 * heard.log10()
                            ));
                        }
                    }
                    wrong
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("render"))
            .collect()
    });
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(cases.len() >= 35, "{}", cases.len());
}

#[test]
fn the_gains_match_a_tone_through_the_isolator_and_filter() {
    let open = DeckGains {
        low: 1.0,
        mid: 1.0,
        high: 1.0,
        fader: 1.0,
    };
    for (gains, knob, resonance) in [
        (open, 0.0, 0.0),
        (DeckGains { low: 0.0, ..open }, 0.0, 0.0),
        (
            DeckGains {
                mid: 0.64,
                high: 0.2,
                ..open
            },
            0.0,
            0.0,
        ),
        (open, 0.6, 0.42),
        (open, -0.35, 0.15),
        (open, 0.02, 0.3),
        (
            DeckGains {
                low: 0.3,
                fader: 0.5,
                ..open
            },
            -0.78,
            0.42,
        ),
    ] {
        for hz in TONES {
            let mut isolator = ThreeBandIsolator::new(SR);
            isolator.reset(gains);
            let mut filter = StereoTptSvf::new(SR);
            let out: Vec<f32> = (0..SR as usize)
                .map(|n| {
                    #[allow(clippy::cast_possible_truncation)]
                    let s = (0.5 * (TAU * hz * n as f64 / f64::from(SR)).sin()) as f32;
                    let (l, r) = isolator.process_frame(s, s, gains);
                    filter.process(l, r, knob, resonance).0
                })
                .collect();
            let got = amplitude(&out[out.len() - WINDOW..], hz) / 0.5;
            let expected = isolator_gain(hz, gains, f64::from(SR))
                * StereoTptSvf::gain(hz, knob, resonance, f64::from(SR));
            assert!(
                (got - expected).abs() < 0.01 * expected + 2e-3,
                "{gains:?} {knob} at {hz}: {got} not {expected}"
            );
        }
    }
}

/// The move of `kind` in `controls`' list.
fn the(controls: DoubleLiveControls, kind: DeckMoveKind) -> DeckMove {
    deck_moves(controls, PRE, POST)
        .into_iter()
        .find(|m| m.kind == kind)
        .unwrap_or_else(|| panic!("no {kind:?}"))
}

#[test]
fn moves_nothing_would_be_heard_of_are_withheld() {
    use DeckMoveKind as K;
    let mut cut = preset(P::FilterSweep);
    cut.transition.curve = TransitionCurve::StepCut;
    let mut slight = preset(P::FilterSweep);
    slight.transition.filter_sweep = 0.1;
    let mut faint = preset(P::BreakdownBlend);
    faint.transition.reverb_wet = 0.06;
    for (controls, kind) in [
        // The high-pass has already taken these out.
        (cut, K::LowOff),
        (preset(P::BreakdownBlend), K::HighPassRising),
        (slight, K::LowPassOpening),
        (faint, K::ReverbWash),
    ] {
        let m = the(controls, kind);
        assert_eq!(m.compare, Comparison::TooQuiet, "{m:?}");
        assert!(m.held.is_empty(), "{m:?}");
    }
    assert_eq!(
        the(preset(P::DoubleDrop), K::FaderUp).compare,
        Comparison::Needed
    );
    assert_eq!(
        the(preset(P::DoubleDrop), K::MidCut).compare,
        Comparison::Subtle
    );
    for (p, kind) in [
        (P::EchoOut, K::EchoThrow),
        (P::EchoOutWash, K::EchoThrow),
        (P::EchoOutWash, K::ReverbWash),
        (P::ReverbOut, K::ReverbWash),
        (P::BreakdownBlend, K::ReverbWash),
        (P::DropSwitchup, K::EchoThrow),
        (P::Backspin, K::Backspin),
        (P::Brake, K::Brake),
        (P::LoopRoll, K::LoopRoll),
    ] {
        let m = the(preset(p), kind);
        assert!(!m.held.is_empty(), "{p:?} {m:?}");
    }
}

#[test]
fn a_bass_swap_says_when_only_one_bassline_would_be_there() {
    let lone = |controls| the(controls, DeckMoveKind::BassSwap).lone_bass;
    // Deck A's high-pass has its bass out before Deck B's comes in.
    assert_eq!(lone(preset(P::FilterSweep)), Some(DeckSide::B));
    let mut half = preset(P::DropSwitchup);
    half.transition.filter_sweep = 0.5;
    assert_eq!(lone(half), Some(DeckSide::B));
    assert_eq!(lone(preset(P::EqBlend)), None);
    assert_eq!(lone(preset(P::BreakdownBlend)), None);
    assert_eq!(lone(preset(P::DropSwitchup)), None);
}
