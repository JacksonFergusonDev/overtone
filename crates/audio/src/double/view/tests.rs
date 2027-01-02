//! Bars are 2 s long and Drop 0 is at 32 s, so `bar(n)` is `n` bars from it.

use overtone_model::{
    DeckControl as C, DeckSide, DoubleLiveControls, DoubleTransitionConfig,
    DoubleTransitionPreset as P, SkippedMove,
};

use super::*;
use crate::double::mixer::{DoubleDeckAudio, DoubleMixer};
use crate::double::{deck_moves, evaluate_transition, transition_window_bars};

const OFF: f32 = -150.0;

fn session(vocal_a: Vec<f32>) -> DoubleSession {
    let deck = |vocal: Vec<f32>| DoubleDeckAudio {
        samples: Arc::new(Vec::new()),
        anchor_frame: 16 * 96_000,
        trim_gain: 1.0,
        vocal_curve: Arc::new(vocal),
    };
    DoubleSession {
        sample_rate: 48_000,
        timeline_frames: 48 * 96_000,
        drop_frame: 16 * 96_000,
        bar_frames: 96_000,
        curve_step_frames: 4_800,
        tempo_ratio_b: 1.04,
        deck_a: deck(vocal_a),
        deck_b: deck(Vec::new()),
        initial_controls: DoubleLiveControls::default(),
    }
}

fn controls(preset: P) -> DoubleLiveControls {
    DoubleLiveControls {
        transition: DoubleTransitionConfig::for_preset(preset),
        ..DoubleLiveControls::default()
    }
}

fn bar(bars: f64) -> f64 {
    32.0 + bars * 2.0
}

fn pose(controls: DoubleLiveControls, bars: f64) -> DeckPose {
    DeckTimeline::of(&session(Vec::new())).pose(&mix(controls), bar(bars), DeckMotion::Full)
}

fn mix(controls: DoubleLiveControls) -> LiveMix {
    LiveMix::resolve(controls, 16, 32)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.2
}

/// The angle turned from `from` to `to`, the short way round.
fn turned(from: f32, to: f32) -> f32 {
    (to - from + 540.0).rem_euclid(360.0) - 180.0
}

#[test]
fn every_preset_starts_on_deck_a_and_ends_on_deck_b() {
    for preset in P::ALL {
        let controls = controls(preset);
        let (start, end) = transition_window_bars(controls.transition);
        let before = pose(controls, f64::from(start) - 2.0);
        assert!(near(before.a.value(C::Fader), 1.0), "{preset:?}");
        assert!(near(before.b.value(C::Fader), 0.0), "{preset:?}");
        for control in [C::High, C::Mid, C::Low, C::Filter] {
            assert!(near(before.a.value(control), 0.0), "{preset:?} {control:?}");
        }
        for control in [C::Echo, C::Reverb] {
            assert!(near(before.a.value(control), OFF), "{preset:?} {control:?}");
        }
        let after = pose(controls, f64::from(end) + 4.0);
        assert!(near(after.b.value(C::Fader), 1.0), "{preset:?}");
        assert!(near(after.b.value(C::Filter), 0.0), "{preset:?}");
        if preset == P::DoubleDrop {
            // Both play on, and only the bass owner has bass.
            assert!(near(after.a.value(C::Fader), 1.0));
            assert!(near(after.b.value(C::Low), OFF));
        } else {
            assert!(near(after.a.value(C::Fader), 0.0), "{preset:?}");
        }
        for control in [C::Crossfader, C::Tempo] {
            let home = if control == C::Crossfader { 0.5 } else { 0.0 };
            assert!(near(after.a.value(control), home), "{preset:?} {control:?}");
        }
    }
}

#[test]
fn every_knob_and_fader_is_where_the_evaluator_says() {
    let session = session(Vec::new());
    let timeline = DeckTimeline::of(&session);
    for preset in P::ALL {
        let mut controls = controls(preset);
        controls.bass_owner = DeckSide::B;
        for step in -40..40 {
            let bars = f64::from(step) * 0.45;
            #[allow(clippy::cast_possible_truncation)]
            let want = evaluate_transition(
                controls.transition,
                bars as f32,
                2.0,
                DeckSide::B,
                None,
                0.0,
                0.0,
            );
            let got = timeline.pose(&mix(controls), bar(bars), DeckMotion::Full);
            for (deck, pose) in [(want.deck_a, got.a), (want.deck_b, got.b)] {
                assert!(near(pose.value(C::High), eq_angle_from_gain(deck.high)));
                assert!(near(pose.value(C::Mid), eq_angle_from_gain(deck.mid)));
                assert!(near(pose.value(C::Low), eq_angle_from_gain(deck.low)));
                assert!(near(pose.value(C::Filter), deck.filter * 150.0));
                assert!(near(pose.value(C::Echo), deck.echo_send * 300.0 - 150.0));
                assert!(near(
                    pose.value(C::Reverb),
                    deck.reverb_send * 300.0 - 150.0
                ));
                assert!(near(pose.value(C::Fader), deck.fader));
            }
        }
    }
}

#[test]
fn an_eq_blend_brings_b_in_without_bass_then_swaps() {
    let mid_fade = pose(controls(P::EqBlend), -4.0);
    assert!(near(mid_fade.b.value(C::Low), OFF));
    assert!(near(mid_fade.b.value(C::Mid), -30.0));
    assert!(near(mid_fade.b.value(C::High), -30.0));
    assert!((0.1..0.9).contains(&mid_fade.b.value(C::Fader)));
    assert!(mid_fade.b.lit(C::Fader) > 0.5);
    assert!(mid_fade.b.lit(C::Low) < 0.01, "the EQ is still");
    assert!(mid_fade.a.lit(C::Fader) < 0.01);

    // The default swaps at Drop 0 in 30 ms.
    let swapping = pose(controls(P::EqBlend), 0.0);
    assert!(swapping.a.lit(C::Low) > 0.9 && swapping.b.lit(C::Low) > 0.9);
    let swapped = pose(controls(P::EqBlend), 1.0);
    assert!(near(swapped.a.value(C::Low), OFF));
    assert!(near(swapped.a.value(C::Mid), -30.0));
    assert!(near(swapped.b.value(C::Low), 0.0));
    assert!(near(swapped.b.value(C::High), 0.0));
    assert!(swapped.a.lit(C::Fader) > 0.5, "A fades out next");
}

#[test]
fn a_filter_sweep_turns_the_filters_both_ways() {
    let midway = pose(controls(P::FilterSweep), -4.0);
    assert!(midway.a.value(C::Filter) > 30.0, "A goes high-pass");
    assert!(midway.b.value(C::Filter) < -30.0, "B comes out of low-pass");
    assert!(midway.a.lit(C::Filter) > 0.5 && midway.b.lit(C::Filter) > 0.5);
}

#[test]
fn sends_solo_and_bass_owner_reach_the_knobs() {
    let wash = pose(controls(P::EchoOutWash), -1.0);
    assert!(wash.a.value(C::Echo) > -20.0 && wash.a.value(C::Reverb) > -60.0);

    let mut solo = controls(P::FilterSweep);
    solo.solo = Some(DeckSide::B);
    let soloed = pose(solo, -4.0);
    assert!(near(soloed.a.value(C::Fader), 0.0));
    assert!(near(soloed.b.value(C::Fader), 1.0));
    assert!(near(soloed.b.value(C::Filter), 0.0));

    let mut swapped = controls(P::DoubleDrop);
    swapped.bass_owner = DeckSide::B;
    let after = pose(swapped, 2.0);
    assert!(near(after.a.value(C::Low), OFF));
    assert!(near(after.b.value(C::Low), 0.0));
}

#[test]
fn vocal_ducking_moves_the_other_decks_mid_knob() {
    let mut controls = controls(P::DoubleDrop);
    controls.transition.vocal_ducking = true;
    let vocals = session(vec![1.0; 2_000]);
    let ducked = DeckTimeline::of(&vocals).pose(&mix(controls), bar(-1.0), DeckMotion::Full);
    assert!(ducked.b.value(C::Mid) < -10.0, "{}", ducked.b.value(C::Mid));
    assert!(near(ducked.a.value(C::Mid), 0.0));
}

#[test]
fn ducking_follows_the_vocals_where_the_mixer_reads_them() {
    // Each deck sings in every other half second, on different beats, so a
    // read a few milliseconds or a bar off gives another answer.
    let steps = |every: usize, on: usize| {
        (0..2_000)
            .map(|i| f32::from(u8::from(i % every < on)))
            .collect::<Vec<_>>()
    };
    let mut session = session(steps(13, 5));
    session.deck_b.vocal_curve = Arc::new(steps(7, 3));
    // Samples for both, and anchors that aren't the drop.
    session.deck_a.anchor_frame = 20 * 96_000 + 1_234;
    session.deck_b.anchor_frame = 11 * 96_000 + 4_321;
    session.deck_a.samples = Arc::new(vec![0.0; 2 * 48 * 96_000]);
    session.deck_b.samples = Arc::clone(&session.deck_a.samples);
    let timeline = DeckTimeline::of(&session);

    let mut ducks = [0, 0];
    for preset in [P::DoubleDrop, P::LoopRoll, P::Backspin] {
        let mut controls = controls(preset);
        controls.transition.vocal_ducking = true;
        controls.bar_offset_b = -2;
        controls.nudge_ms = 37.0;
        let mut mixer = DoubleMixer::new(session.clone(), 48_000);
        mixer.set_controls(controls);
        for step in 0..400 {
            let seconds = bar(-4.0) + f64::from(step) * 0.0215;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let frame = (seconds * 48_000.0).round() as u64;
            mixer.seek_output_frame(frame);
            mixer.render_frames(1, &mut Vec::new());
            let mixed = mixer.last_target().expect("a frame was mixed");
            #[allow(clippy::cast_precision_loss)]
            let drawn = timeline.pose(&mix(controls), frame as f64 / 48_000.0, DeckMotion::Full);
            for (side, pose, gains) in [(0, drawn.a, mixed.deck_a), (1, drawn.b, mixed.deck_b)] {
                let mid = eq_angle_from_gain(gains.mid);
                assert!(
                    near(pose.value(C::Mid), mid),
                    "{preset:?} side {side} at {seconds}: {} != {mid}",
                    pose.value(C::Mid)
                );
                ducks[side] += u32::from(mid < -10.0 && mid > -100.0);
            }
        }
    }
    assert!(ducks[0] > 20 && ducks[1] > 20, "{ducks:?}");
}

/// With a move left out, the drawn knobs are still what you hear.
#[test]
fn the_picture_matches_the_mixer_with_any_move_left_out() {
    let mut session = session(Vec::new());
    session.deck_a.samples = Arc::new(vec![0.0; 2 * 48 * 96_000]);
    session.deck_b.samples = Arc::clone(&session.deck_a.samples);
    let timeline = DeckTimeline::of(&session);
    let mut left_out = 0;
    for preset in P::ALL {
        for m in deck_moves(controls(preset), 16, 32) {
            if m.held.is_empty() {
                continue;
            }
            left_out += 1;
            let controls = DoubleLiveControls {
                without: Some(SkippedMove::of(&m)),
                ..controls(preset)
            };
            let mut mixer = DoubleMixer::new(session.clone(), 48_000);
            mixer.set_controls(controls);
            assert_eq!(mixer.controls().without, controls.without, "{m:?}");
            for step in -2..=8 {
                let bars = f64::from(m.start_bar)
                    + f64::from(step) * f64::from(m.end_bar - m.start_bar).max(0.5) / 6.0;
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let frame = (bar(bars) * 48_000.0).round() as u64;
                mixer.seek_output_frame(frame);
                mixer.render_frames(1, &mut Vec::new());
                let mixed = mixer.last_target().expect("a frame was mixed");
                #[allow(clippy::cast_precision_loss)]
                let drawn =
                    timeline.pose(&mixer.live_mix(), frame as f64 / 48_000.0, DeckMotion::Full);
                for (pose, gains) in [(drawn.a, mixed.deck_a), (drawn.b, mixed.deck_b)] {
                    for (control, value) in readings(&gains) {
                        assert!(
                            near(pose.value(control), value),
                            "{preset:?} {control:?} at {bars}: {} != {value} {m:?}",
                            pose.value(control)
                        );
                    }
                }
            }
        }
    }
    assert!(left_out > 20, "{left_out}");
}

#[test]
fn a_platter_turns_at_33_rpm_and_b_at_its_tempo() {
    let controls = controls(P::FilterSweep);
    let (one, two) = (pose(controls, -10.0), pose(controls, -10.0 + 0.05));
    // A tenth of a second.
    assert!(near(
        turned(one.a.value(C::Platter), two.a.value(C::Platter)),
        20.0
    ));
    assert!(near(
        turned(one.b.value(C::Platter), two.b.value(C::Platter)),
        20.8
    ));
    assert!(near(one.b.value(C::Tempo), 0.25), "4% of 16%");
    assert!(
        near(pose(controls, 0.0).a.value(C::Platter), 0.0),
        "at 12 on the drop"
    );
}

#[test]
fn a_backspin_turns_the_platter_backwards_and_a_brake_slows_it() {
    // Half a bar before the drop; the platter is thrown for the first 15%.
    let backspin = controls(P::Backspin);
    let spin = |bars: f64| pose(backspin, bars);
    let (one, two) = (spin(-0.3), spin(-0.29));
    assert!(turned(one.a.value(C::Platter), two.a.value(C::Platter)) < -5.0);
    assert!(near(one.a.lit(C::Platter), 1.0));
    // B keeps turning forwards.
    assert!(turned(one.b.value(C::Platter), two.b.value(C::Platter)) > 2.0);

    let brake = controls(P::Brake);
    let step = |bars: f64| {
        turned(
            pose(brake, bars).a.value(C::Platter),
            pose(brake, bars + 0.01).a.value(C::Platter),
        )
    };
    assert!(step(-1.5) > step(-0.5) && step(-0.5) > step(-0.05));
    assert!(step(-0.05) > 0.0);
}

#[test]
fn a_loop_roll_jumps_back_each_repeat_and_shows_its_length() {
    let roll = controls(P::LoopRoll);
    // One bar of one-beat loops, then halves, quarters and eighths.
    for (bars, beats) in [(-0.9, 1.0), (-0.4, 0.5), (-0.2, 0.25), (-0.1, 0.125)] {
        let now = pose(roll, bars);
        assert!(near(now.a.value(C::Loop), beats), "at {bars}");
        assert!(near(now.a.lit(C::Loop), 1.0));
    }
    // A beat is a quarter of a bar: the mark is where it was one repeat ago.
    let first = pose(roll, -0.9).a.value(C::Platter);
    let again = pose(roll, -0.65).a.value(C::Platter);
    assert!(near(turned(first, again), 0.0), "{first} {again}");
    assert!(near(pose(roll, -1.5).a.value(C::Loop), 0.0));
}

#[test]
fn reduced_motion_holds_a_steady_platter_but_shows_the_moves() {
    let timeline = DeckTimeline::of(&session(Vec::new()));
    let still = |preset, bars| {
        timeline
            .pose(&mix(controls(preset)), bar(bars), DeckMotion::Reduced)
            .a
            .value(C::Platter)
    };
    assert!(near(
        still(P::FilterSweep, -10.0),
        still(P::FilterSweep, -9.0)
    ));
    assert!(!near(still(P::Backspin, -0.3), still(P::Backspin, -0.29)));
    let b = |bars| {
        timeline
            .pose(&mix(controls(P::Brake)), bar(bars), DeckMotion::Reduced)
            .b
            .value(C::Platter)
    };
    assert!(near(b(-3.0), b(5.0)));
}

#[test]
fn a_nudge_turns_deck_bs_record_only() {
    let plain = controls(P::FilterSweep);
    let mut nudged = plain;
    nudged.nudge_ms = 100.0;
    let (a, b) = (pose(plain, -10.0), pose(nudged, -10.0));
    assert!(near(a.a.value(C::Platter), b.a.value(C::Platter)));
    assert!(near(
        turned(a.b.value(C::Platter), b.b.value(C::Platter)),
        -20.8
    ));
}
