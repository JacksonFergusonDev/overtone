//! Pure timeline automation evaluator for Quick Double transitions.
//!
//! Maps a [`DoubleTransitionConfig`], bar position relative to Drop 0, bass owner,
//! solo state, and per-deck vocal activity into per-frame fader, 3-band EQ, filter,
//! and FX send targets for Deck A and Deck B.

use std::f32::consts::{FRAC_PI_2, PI};

use overtone_model::{
    DeckSide, DoubleTransitionConfig, DoubleTransitionPreset, MAX_TRANSITION_BARS,
    TransitionAnchor, TransitionCurve,
};

use super::dsp::db_to_linear;

/// Vocal activity threshold (`0.0..=1.0`) above which a deck counts as having active vocals.
pub const VOCAL_ACTIVE_THRESHOLD: f32 = 0.30;
/// Vocal activity threshold (`0.0..=1.0`) below which the opposing deck counts as instrumental.
pub const VOCAL_QUIET_THRESHOLD: f32 = 0.15;
/// Anti-click boundary ramp duration in seconds for `StepCut` and drop cuts.
const CUT_RAMP_SEC: f32 = 0.030;

/// Per-deck real-time automation targets for one audio frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckAutomation {
    pub fader: f32,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
    /// Bipolar SVF knob in `[-1.0, 1.0]` (`< 0` LPF, `0` bypass, `> 0` HPF).
    pub filter: f32,
    /// SVF resonance in `[0.0, 1.0]`.
    pub filter_res: f32,
    /// Pre-fader send into the shared beat-synced stereo echo (`0.0..=1.0`).
    pub echo_send: f32,
    /// Pre-fader send into the shared Dattorro plate reverb (`0.0..=1.0`).
    pub reverb_send: f32,
}

impl DeckAutomation {
    pub const fn full(filter_res: f32) -> Self {
        Self {
            fader: 1.0,
            low: 1.0,
            mid: 1.0,
            high: 1.0,
            filter: 0.0,
            filter_res,
            echo_send: 0.0,
            reverb_send: 0.0,
        }
    }

    pub const fn muted(filter_res: f32) -> Self {
        Self {
            fader: 0.0,
            low: 0.0,
            mid: 1.0,
            high: 1.0,
            filter: 0.0,
            filter_res,
            echo_send: 0.0,
            reverb_send: 0.0,
        }
    }
}

/// Combined Deck A + Deck B automation targets for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionFrameTarget {
    pub deck_a: DeckAutomation,
    pub deck_b: DeckAutomation,
}

/// How long a transition can play, and how far from the point. A phone has the
/// memory to decode half as far as a desktop. The saved length and offset are
/// never changed by this; only what plays is. `app/src/lib/quickDouble.ts` has
/// the same limit.
const REACH_BARS: f32 = if cfg!(target_os = "android") {
    32.0
} else {
    MAX_TRANSITION_BARS
};

/// Returns `(start_bar, end_bar)` relative to the lined-up point: where
/// `anchor` puts a window of `duration_bars`, moved by `offset_bars` and kept
/// within [`REACH_BARS`] of the point.
#[inline]
pub fn transition_window_bars(
    anchor: TransitionAnchor,
    duration_bars: f32,
    offset_bars: f32,
) -> (f32, f32) {
    window_within(REACH_BARS, anchor, duration_bars, offset_bars)
}

#[inline]
fn window_within(
    reach: f32,
    anchor: TransitionAnchor,
    duration_bars: f32,
    offset_bars: f32,
) -> (f32, f32) {
    let d = duration_bars.clamp(0.0, reach);
    let placed = match anchor {
        TransitionAnchor::PreDrop => -d,
        TransitionAnchor::StraddleDrop => -0.5 * d,
        TransitionAnchor::PostDrop => 0.0,
    };
    let start = (placed + offset_bars).clamp(-reach, reach - d);
    (start, start + d)
}

#[inline]
fn cut_ramp(bar_rel: f32, boundary_bar: f32, bar_sec: f32) -> f32 {
    let cut_bars = (CUT_RAMP_SEC / bar_sec.max(0.1)).max(1e-4);
    ((bar_rel - boundary_bar) / cut_bars).clamp(0.0, 1.0)
}

#[inline]
fn curve_value(curve: TransitionCurve, u: f32, bar_rel: f32, end_bar: f32, bar_sec: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    match curve {
        TransitionCurve::Linear => u,
        TransitionCurve::EqualPower => (u * FRAC_PI_2).sin(),
        TransitionCurve::SCurve => u * u * (3.0 - 2.0 * u),
        TransitionCurve::Exponential => u * u,
        TransitionCurve::StepCut => cut_ramp(bar_rel, end_bar, bar_sec),
    }
}

#[inline]
fn crossfade_pair(
    curve: TransitionCurve,
    u: f32,
    bar_rel: f32,
    end_bar: f32,
    bar_sec: f32,
) -> (f32, f32) {
    let u = u.clamp(0.0, 1.0);
    match curve {
        TransitionCurve::Linear => (1.0 - u, u),
        TransitionCurve::EqualPower => ((u * FRAC_PI_2).cos(), (u * FRAC_PI_2).sin()),
        TransitionCurve::SCurve => {
            let s = u * u * (3.0 - 2.0 * u);
            (1.0 - s, s)
        }
        TransitionCurve::Exponential => {
            let s = u * u;
            (1.0 - s, s)
        }
        TransitionCurve::StepCut => {
            let s = cut_ramp(bar_rel, end_bar, bar_sec);
            (1.0 - s, s)
        }
    }
}

/// Evaluates Deck A and Deck B automation targets at `bar_rel` bars from Drop 0.
pub fn evaluate_transition(
    config: DoubleTransitionConfig,
    bar_rel: f32,
    bar_sec: f32,
    bass_owner: DeckSide,
    solo: Option<DeckSide>,
    vocal_a: f32,
    vocal_b: f32,
) -> TransitionFrameTarget {
    if let Some(side) = solo {
        let clean = DeckAutomation::full(0.0);
        let mute = DeckAutomation::muted(0.0);
        return match side {
            DeckSide::A => TransitionFrameTarget {
                deck_a: clean,
                deck_b: mute,
            },
            DeckSide::B => TransitionFrameTarget {
                deck_a: mute,
                deck_b: clean,
            },
        };
    }

    let cfg = config.sanitized();
    let (start_bar, end_bar) =
        transition_window_bars(cfg.anchor, cfg.duration_bars, cfg.offset_bars);
    let span = end_bar - start_bar;
    let res = cfg.filter_resonance;

    let mut target = match cfg.preset {
        DoubleTransitionPreset::BreakdownBlend => {
            eval_breakdown_blend(cfg, bar_rel, start_bar, end_bar, span, bar_sec, res)
        }
        DoubleTransitionPreset::DropSwitchup => {
            eval_drop_switchup(cfg, bar_rel, start_bar, end_bar, span, bar_sec, res)
        }
        DoubleTransitionPreset::DoubleDrop => eval_double_drop(
            cfg, bar_rel, start_bar, end_bar, span, bar_sec, bass_owner, res,
        ),
        DoubleTransitionPreset::ExtendedPhrase => {
            eval_extended_phrase(cfg, bar_rel, start_bar, end_bar, span, bar_sec, res)
        }
        DoubleTransitionPreset::FilterSweep => {
            eval_filter_sweep(cfg, bar_rel, start_bar, end_bar, span, bar_sec, res)
        }
        DoubleTransitionPreset::EchoOutWash => {
            eval_echo_out_wash(cfg, bar_rel, start_bar, end_bar, span, bar_sec, res)
        }
    };

    // A bass swap set by hand replaces the preset's low band on both decks.
    if let Some(swap_bar) = cfg.bass_swap_bar {
        let cut = cut_ramp(bar_rel, swap_bar, bar_sec);
        // Double Drop dips the mids of the deck without the bass, so the dip
        // moves with the swap.
        if cfg.preset == DoubleTransitionPreset::DoubleDrop {
            let dip = target.deck_a.mid.min(target.deck_b.mid) - 1.0;
            target.deck_a.mid = 1.0 + dip * cut;
            target.deck_b.mid = 1.0 + dip * (1.0 - cut);
        }
        target.deck_a.low = 1.0 - cut;
        target.deck_b.low = cut;
    }

    // Orthogonal vocal ducking: when both decks are audible and only one has active vocals,
    // duck the opposing deck's Mid band by -3.5 dB (~0.668).
    if cfg.vocal_ducking && target.deck_a.fader > 0.05 && target.deck_b.fader > 0.05 {
        let duck = db_to_linear(-3.5);
        if vocal_a > VOCAL_ACTIVE_THRESHOLD && vocal_b < VOCAL_QUIET_THRESHOLD {
            target.deck_b.mid *= duck;
        } else if vocal_b > VOCAL_ACTIVE_THRESHOLD && vocal_a < VOCAL_QUIET_THRESHOLD {
            target.deck_a.mid *= duck;
        }
    }

    target
}

fn eval_breakdown_blend(
    cfg: DoubleTransitionConfig,
    bar_rel: f32,
    start_bar: f32,
    end_bar: f32,
    span: f32,
    bar_sec: f32,
    res: f32,
) -> TransitionFrameTarget {
    if span <= 1e-4 {
        let cut = cut_ramp(bar_rel, end_bar, bar_sec);
        return TransitionFrameTarget {
            deck_a: DeckAutomation {
                fader: 1.0 - cut,
                low: 1.0 - cut,
                ..DeckAutomation::full(res)
            },
            deck_b: DeckAutomation {
                fader: cut,
                low: cut,
                ..DeckAutomation::full(res)
            },
        };
    }

    if bar_rel <= start_bar {
        return TransitionFrameTarget {
            deck_a: DeckAutomation::full(res),
            deck_b: DeckAutomation::muted(res),
        };
    }

    let cut_bars = (CUT_RAMP_SEC / bar_sec.max(0.1)).max(1e-4);
    if bar_rel >= end_bar
        && (cfg.curve != TransitionCurve::StepCut || bar_rel >= end_bar + cut_bars)
    {
        return TransitionFrameTarget {
            deck_a: DeckAutomation::muted(res),
            deck_b: DeckAutomation::full(res),
        };
    }

    let u = ((bar_rel - start_bar) / span).clamp(0.0, 1.0);
    let (a_fader, b_fader) = crossfade_pair(cfg.curve, u, bar_rel, end_bar, bar_sec);
    let low_t = ((u - 0.25) / 0.5).clamp(0.0, 1.0);
    let hpf_t = ((u - 0.75) / 0.25).clamp(0.0, 1.0);
    let rev_env = if bar_rel < end_bar {
        (u * PI).sin()
    } else {
        0.0
    };

    TransitionFrameTarget {
        deck_a: DeckAutomation {
            fader: a_fader,
            low: 1.0 - low_t,
            mid: 1.0,
            high: 1.0,
            filter: cfg.filter_sweep * hpf_t,
            filter_res: res,
            echo_send: if bar_rel < end_bar {
                cfg.echo_wet * hpf_t
            } else {
                0.0
            },
            reverb_send: cfg.reverb_wet * rev_env,
        },
        deck_b: DeckAutomation {
            fader: b_fader,
            low: low_t,
            mid: 1.0,
            high: 1.0,
            filter: 0.0,
            filter_res: res,
            echo_send: 0.0,
            reverb_send: 0.5 * cfg.reverb_wet * rev_env,
        },
    }
}

fn eval_drop_switchup(
    cfg: DoubleTransitionConfig,
    bar_rel: f32,
    start_bar: f32,
    end_bar: f32,
    span: f32,
    bar_sec: f32,
    res: f32,
) -> TransitionFrameTarget {
    if bar_rel < end_bar {
        if span <= 1e-4 || bar_rel <= start_bar {
            return TransitionFrameTarget {
                deck_a: DeckAutomation::full(res),
                deck_b: DeckAutomation::muted(res),
            };
        }
        let u = ((bar_rel - start_bar) / span).clamp(0.0, 1.0);
        let kiss = ((u - 0.75) / 0.25).clamp(0.0, 1.0);
        return TransitionFrameTarget {
            deck_a: DeckAutomation {
                fader: 1.0,
                low: 1.0,
                mid: 1.0,
                high: 1.0,
                filter: cfg.filter_sweep * u,
                filter_res: res,
                echo_send: cfg.echo_wet * kiss,
                reverb_send: cfg.reverb_wet * kiss,
            },
            deck_b: DeckAutomation {
                fader: 0.55 * u,
                low: 0.0,
                mid: 1.0,
                high: 1.0,
                filter: 0.0,
                filter_res: res,
                echo_send: 0.0,
                reverb_send: 0.0,
            },
        };
    }

    let cut = cut_ramp(bar_rel, end_bar, bar_sec);
    let b_pre = if span <= 1e-4 { 0.0 } else { 0.55 };
    TransitionFrameTarget {
        deck_a: DeckAutomation {
            fader: 1.0 - cut,
            low: 1.0 - cut,
            mid: 1.0,
            high: 1.0,
            filter: if span <= 1e-4 {
                0.0
            } else {
                cfg.filter_sweep * (1.0 - cut)
            },
            filter_res: res,
            echo_send: 0.0,
            reverb_send: 0.0,
        },
        deck_b: DeckAutomation {
            fader: b_pre + (1.0 - b_pre) * cut,
            low: cut,
            mid: 1.0,
            high: 1.0,
            filter: 0.0,
            filter_res: res,
            echo_send: 0.0,
            reverb_send: 0.0,
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_double_drop(
    cfg: DoubleTransitionConfig,
    bar_rel: f32,
    start_bar: f32,
    end_bar: f32,
    span: f32,
    bar_sec: f32,
    bass_owner: DeckSide,
    res: f32,
) -> TransitionFrameTarget {
    if bar_rel < end_bar {
        if span <= 1e-4 || bar_rel <= start_bar {
            return TransitionFrameTarget {
                deck_a: DeckAutomation::full(res),
                deck_b: DeckAutomation::muted(res),
            };
        }
        let u = ((bar_rel - start_bar) / span).clamp(0.0, 1.0);
        let b_fader = curve_value(cfg.curve, u, bar_rel, end_bar, bar_sec);
        return TransitionFrameTarget {
            deck_a: DeckAutomation::full(res),
            deck_b: DeckAutomation {
                fader: b_fader,
                low: 0.0,
                mid: 1.0,
                high: 1.0,
                filter: -cfg.filter_sweep * (1.0 - u),
                filter_res: res,
                echo_send: 0.0,
                reverb_send: 0.0,
            },
        };
    }

    let sec_mid = db_to_linear(-2.5);
    let cut = if span <= 1e-4 || cfg.curve == TransitionCurve::StepCut {
        cut_ramp(bar_rel, end_bar, bar_sec)
    } else {
        1.0
    };
    match bass_owner {
        DeckSide::A => TransitionFrameTarget {
            deck_a: DeckAutomation::full(res),
            deck_b: DeckAutomation {
                fader: cut,
                low: 0.0,
                mid: 1.0 + (sec_mid - 1.0) * cut,
                high: 1.0,
                filter: 0.0,
                filter_res: res,
                echo_send: 0.0,
                reverb_send: 0.0,
            },
        },
        DeckSide::B => TransitionFrameTarget {
            deck_a: DeckAutomation {
                fader: 1.0,
                low: 1.0 - cut,
                mid: 1.0 + (sec_mid - 1.0) * cut,
                high: 1.0,
                filter: 0.0,
                filter_res: res,
                echo_send: 0.0,
                reverb_send: 0.0,
            },
            deck_b: DeckAutomation {
                fader: cut,
                low: cut,
                mid: 1.0,
                high: 1.0,
                filter: 0.0,
                filter_res: res,
                echo_send: 0.0,
                reverb_send: 0.0,
            },
        },
    }
}

fn eval_extended_phrase(
    cfg: DoubleTransitionConfig,
    bar_rel: f32,
    start_bar: f32,
    end_bar: f32,
    span: f32,
    bar_sec: f32,
    res: f32,
) -> TransitionFrameTarget {
    if span <= 1e-4 {
        let cut = cut_ramp(bar_rel, end_bar, bar_sec);
        return TransitionFrameTarget {
            deck_a: DeckAutomation {
                fader: 1.0 - cut,
                low: 1.0 - cut,
                ..DeckAutomation::full(res)
            },
            deck_b: DeckAutomation {
                fader: cut,
                low: cut,
                ..DeckAutomation::full(res)
            },
        };
    }

    if bar_rel <= start_bar {
        return TransitionFrameTarget {
            deck_a: DeckAutomation::full(res),
            deck_b: DeckAutomation::muted(res),
        };
    }

    let cut_bars = (CUT_RAMP_SEC / bar_sec.max(0.1)).max(1e-4);
    if bar_rel >= end_bar
        && (cfg.curve != TransitionCurve::StepCut || bar_rel >= end_bar + cut_bars)
    {
        return TransitionFrameTarget {
            deck_a: DeckAutomation::muted(res),
            deck_b: DeckAutomation::full(res),
        };
    }

    let mid_bar = f32::midpoint(start_bar, end_bar);
    let half_span = (0.5 * span).max(1e-4);

    if bar_rel < mid_bar {
        // First half (leading up to Drop 0 for StraddleDrop): B enters with Low killed + LPF opening.
        let u1 = ((bar_rel - start_bar) / half_span).clamp(0.0, 1.0);
        let b_fader = curve_value(cfg.curve, u1, bar_rel, mid_bar, bar_sec);
        TransitionFrameTarget {
            deck_a: DeckAutomation::full(res),
            deck_b: DeckAutomation {
                fader: b_fader,
                low: 0.0,
                mid: 1.0,
                high: 1.0,
                filter: -cfg.filter_sweep * (1.0 - u1),
                filter_res: res,
                echo_send: 0.0,
                reverb_send: 0.0,
            },
        }
    } else {
        // Second half (from Drop 0 onward for StraddleDrop): Low swaps to B; A eases out.
        let u2 = ((bar_rel - mid_bar) / half_span).clamp(0.0, 1.0);
        let a_out = curve_value(cfg.curve, u2, bar_rel, end_bar, bar_sec);
        let mid_cut = if cfg.curve == TransitionCurve::StepCut {
            cut_ramp(bar_rel, mid_bar, bar_sec)
        } else {
            1.0
        };
        TransitionFrameTarget {
            deck_a: DeckAutomation {
                fader: 1.0 - a_out,
                low: 1.0 - mid_cut,
                mid: 1.0,
                high: 1.0,
                filter: 0.0,
                filter_res: res,
                echo_send: 0.0,
                reverb_send: 0.0,
            },
            deck_b: DeckAutomation {
                fader: mid_cut,
                low: mid_cut,
                mid: 1.0,
                high: 1.0,
                filter: 0.0,
                filter_res: res,
                echo_send: 0.0,
                reverb_send: 0.0,
            },
        }
    }
}

fn eval_filter_sweep(
    cfg: DoubleTransitionConfig,
    bar_rel: f32,
    start_bar: f32,
    end_bar: f32,
    span: f32,
    bar_sec: f32,
    res: f32,
) -> TransitionFrameTarget {
    if span <= 1e-4 {
        let cut = cut_ramp(bar_rel, end_bar, bar_sec);
        return TransitionFrameTarget {
            deck_a: DeckAutomation {
                fader: 1.0 - cut,
                low: 1.0 - cut,
                ..DeckAutomation::full(res)
            },
            deck_b: DeckAutomation {
                fader: cut,
                low: cut,
                ..DeckAutomation::full(res)
            },
        };
    }

    if bar_rel <= start_bar {
        return TransitionFrameTarget {
            deck_a: DeckAutomation::full(res),
            deck_b: DeckAutomation::muted(res),
        };
    }

    let cut_bars = (CUT_RAMP_SEC / bar_sec.max(0.1)).max(1e-4);
    if bar_rel >= end_bar
        && (cfg.curve != TransitionCurve::StepCut || bar_rel >= end_bar + cut_bars)
    {
        return TransitionFrameTarget {
            deck_a: DeckAutomation::muted(res),
            deck_b: DeckAutomation::full(res),
        };
    }

    let u = ((bar_rel - start_bar) / span).clamp(0.0, 1.0);
    let (a_fader, b_fader) = crossfade_pair(cfg.curve, u, bar_rel, end_bar, bar_sec);
    let b_low = ((u - 0.75) / 0.25).clamp(0.0, 1.0);

    TransitionFrameTarget {
        deck_a: DeckAutomation {
            fader: a_fader,
            low: 1.0 - b_low,
            mid: 1.0,
            high: 1.0,
            filter: cfg.filter_sweep * u,
            filter_res: res,
            echo_send: 0.0,
            reverb_send: 0.0,
        },
        deck_b: DeckAutomation {
            fader: b_fader,
            low: b_low,
            mid: 1.0,
            high: 1.0,
            filter: -cfg.filter_sweep * (1.0 - u),
            filter_res: res,
            echo_send: 0.0,
            reverb_send: 0.0,
        },
    }
}

fn eval_echo_out_wash(
    cfg: DoubleTransitionConfig,
    bar_rel: f32,
    start_bar: f32,
    end_bar: f32,
    span: f32,
    bar_sec: f32,
    res: f32,
) -> TransitionFrameTarget {
    if bar_rel >= end_bar {
        // At end_bar, Deck A's dry fader and FX sends drop to 0.0 over a 30 ms click-free
        // cut ramp while holding the HPF so no unfiltered sub-bass pops back in, letting the
        // wet echo/reverb tail ring out cleanly over Deck B's full-range entry.
        let cut = cut_ramp(bar_rel, end_bar, bar_sec);
        if cut >= 1.0 {
            return TransitionFrameTarget {
                deck_a: DeckAutomation::muted(res),
                deck_b: DeckAutomation::full(res),
            };
        }
        let a_pre = if span <= 1e-4 { 1.0 } else { 0.45 };
        return TransitionFrameTarget {
            deck_a: DeckAutomation {
                fader: a_pre * (1.0 - cut),
                low: 1.0 - cut,
                mid: 1.0,
                high: 1.0,
                filter: if span <= 1e-4 { 0.0 } else { cfg.filter_sweep },
                filter_res: res,
                echo_send: 0.0,
                reverb_send: 0.0,
            },
            deck_b: DeckAutomation {
                fader: cut,
                low: cut,
                mid: 1.0,
                high: 1.0,
                filter: 0.0,
                filter_res: res,
                echo_send: 0.0,
                reverb_send: 0.0,
            },
        };
    }

    if span <= 1e-4 || bar_rel <= start_bar {
        return TransitionFrameTarget {
            deck_a: DeckAutomation::full(res),
            deck_b: DeckAutomation::muted(res),
        };
    }

    let u = ((bar_rel - start_bar) / span).clamp(0.0, 1.0);
    let s = curve_value(cfg.curve, u, bar_rel, end_bar, bar_sec);

    TransitionFrameTarget {
        deck_a: DeckAutomation {
            fader: (1.0 - 0.55 * s).clamp(0.0, 1.0),
            low: 1.0,
            mid: 1.0,
            high: 1.0,
            filter: cfg.filter_sweep * u,
            filter_res: res,
            echo_send: cfg.echo_wet * u,
            reverb_send: cfg.reverb_wet * u,
        },
        deck_b: DeckAutomation::muted(res),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_windows_match_anchors() {
        assert_eq!(
            transition_window_bars(TransitionAnchor::PreDrop, 8.0, 0.0),
            (-8.0, 0.0)
        );
        assert_eq!(
            transition_window_bars(TransitionAnchor::StraddleDrop, 16.0, 0.0),
            (-8.0, 8.0)
        );
        assert_eq!(
            transition_window_bars(TransitionAnchor::PostDrop, 4.0, 0.0),
            (0.0, 4.0)
        );
    }

    #[test]
    fn breakdown_blend_fades_hands_off_low_and_peaks_reverb() {
        let cfg = DoubleTransitionConfig::for_preset(DoubleTransitionPreset::BreakdownBlend);
        let pre = evaluate_transition(cfg, -20.0, 2.0, DeckSide::A, None, 0.0, 0.0);
        assert!((pre.deck_a.fader - 1.0).abs() < 1e-5);
        assert!(pre.deck_b.fader.abs() < 1e-5);

        let mid = evaluate_transition(cfg, -8.0, 2.0, DeckSide::A, None, 0.0, 0.0);
        // EqualPower at u = 0.5 -> both ~0.707, low = 0.5, reverb at peak.
        assert!((mid.deck_a.fader - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3);
        assert!((mid.deck_b.fader - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3);
        assert!((mid.deck_a.low - 0.5).abs() < 1e-4);
        assert!((mid.deck_b.low - 0.5).abs() < 1e-4);
        assert!((mid.deck_a.reverb_send - cfg.reverb_wet).abs() < 1e-4);

        let late = evaluate_transition(cfg, -2.0, 2.0, DeckSide::A, None, 0.0, 0.0);
        assert!(
            late.deck_a.filter > 0.1,
            "expected HPF sweep on A in final 25%"
        );

        let post = evaluate_transition(cfg, 0.5, 2.0, DeckSide::A, None, 0.0, 0.0);
        assert!(post.deck_a.fader.abs() < 1e-5);
        assert!((post.deck_b.fader - 1.0).abs() < 1e-5);
    }

    #[test]
    fn drop_switchup_teases_b_and_cuts_at_drop() {
        let cfg = DoubleTransitionConfig::for_preset(DoubleTransitionPreset::DropSwitchup);
        let tease = evaluate_transition(cfg, -0.5, 2.0, DeckSide::A, None, 0.0, 0.0);
        assert!((tease.deck_a.fader - 1.0).abs() < 1e-5);
        assert!(tease.deck_a.filter > 0.15);
        assert!(tease.deck_a.echo_send > 0.05);
        assert!(tease.deck_b.fader > 0.4 && tease.deck_b.fader <= 0.55);
        assert!(tease.deck_b.low.abs() < 1e-5);

        let after = evaluate_transition(cfg, 0.1, 2.0, DeckSide::A, None, 0.0, 0.0);
        assert!(after.deck_a.fader.abs() < 1e-5);
        assert!(after.deck_a.echo_send.abs() < 1e-5);
        assert!((after.deck_b.fader - 1.0).abs() < 1e-5);
        assert!((after.deck_b.low - 1.0).abs() < 1e-5);
    }

    #[test]
    fn the_mid_dip_follows_who_has_the_bass_when_the_swap_is_set_by_hand() {
        let cfg = DoubleTransitionConfig {
            bass_swap_bar: Some(4.0),
            ..DoubleTransitionConfig::for_preset(DoubleTransitionPreset::DoubleDrop)
        };
        let dip = db_to_linear(-2.5);
        for owner in [DeckSide::A, DeckSide::B] {
            // Deck A keeps the bass until the swap, so Deck B is the one dipped.
            let before = evaluate_transition(cfg, 2.0, 2.0, owner, None, 0.0, 0.0);
            assert!((before.deck_a.mid - 1.0).abs() < 1e-5, "{owner:?}");
            assert!((before.deck_b.mid - dip).abs() < 1e-4, "{owner:?}");
            let after = evaluate_transition(cfg, 8.0, 2.0, owner, None, 0.0, 0.0);
            assert!((after.deck_a.mid - dip).abs() < 1e-4, "{owner:?}");
            assert!((after.deck_b.mid - 1.0).abs() < 1e-5, "{owner:?}");
        }
    }

    #[test]
    fn a_shorter_reach_caps_the_length_and_keeps_the_window_near_the_point() {
        use TransitionAnchor::{PostDrop, PreDrop};
        assert_eq!(window_within(32.0, PreDrop, 64.0, 0.0), (-32.0, 0.0));
        assert_eq!(window_within(32.0, PostDrop, 8.0, 40.0), (24.0, 32.0));
        assert_eq!(window_within(32.0, PreDrop, 8.0, -60.0), (-32.0, -24.0));
        assert_eq!(window_within(64.0, PreDrop, 64.0, 0.0), (-64.0, 0.0));
    }

    #[test]
    fn double_drop_respects_bass_owner_and_ducks_secondary_mid() {
        let cfg = DoubleTransitionConfig::for_preset(DoubleTransitionPreset::DoubleDrop);
        let pre = evaluate_transition(cfg, -4.0, 2.0, DeckSide::A, None, 0.0, 0.0);
        assert!((pre.deck_b.fader - 0.5).abs() < 1e-4);
        assert!(pre.deck_b.low.abs() < 1e-5);

        let drop_a = evaluate_transition(cfg, 2.0, 2.0, DeckSide::A, None, 0.0, 0.0);
        assert!((drop_a.deck_a.low - 1.0).abs() < 1e-5);
        assert!((drop_a.deck_a.mid - 1.0).abs() < 1e-5);
        assert!(drop_a.deck_b.low.abs() < 1e-5);
        assert!((drop_a.deck_b.mid - db_to_linear(-2.5)).abs() < 1e-4);

        let drop_b = evaluate_transition(cfg, 2.0, 2.0, DeckSide::B, None, 0.0, 0.0);
        assert!(drop_b.deck_a.low.abs() < 1e-5);
        assert!((drop_b.deck_a.mid - db_to_linear(-2.5)).abs() < 1e-4);
        assert!((drop_b.deck_b.low - 1.0).abs() < 1e-5);
    }

    #[test]
    fn extended_phrase_straddles_drop_with_lpf_entry_and_bass_swap() {
        let cfg = DoubleTransitionConfig::for_preset(DoubleTransitionPreset::ExtendedPhrase);
        let pre = evaluate_transition(cfg, -4.0, 2.0, DeckSide::A, None, 0.0, 0.0);
        assert!((pre.deck_a.fader - 1.0).abs() < 1e-5);
        assert!(pre.deck_b.fader > 0.4);
        assert!(pre.deck_b.low.abs() < 1e-5);
        assert!(pre.deck_b.filter < -0.1, "expected LPF on B before Drop 0");

        let post = evaluate_transition(cfg, 4.0, 2.0, DeckSide::A, None, 0.0, 0.0);
        assert!(post.deck_a.low.abs() < 1e-5);
        assert!(post.deck_a.fader > 0.3 && post.deck_a.fader < 0.7);
        assert!((post.deck_b.low - 1.0).abs() < 1e-5);
        assert!((post.deck_b.fader - 1.0).abs() < 1e-5);
        assert!(post.deck_b.filter.abs() < 1e-5);
    }

    #[test]
    fn filter_sweep_drives_opposite_filters_and_brings_b_low_in_late() {
        let cfg = DoubleTransitionConfig::for_preset(DoubleTransitionPreset::FilterSweep);
        let early = evaluate_transition(cfg, -6.0, 2.0, DeckSide::A, None, 0.0, 0.0);
        assert!(early.deck_a.filter > 0.0);
        assert!(early.deck_b.filter < 0.0);
        assert!(early.deck_b.low.abs() < 1e-5);

        let late = evaluate_transition(cfg, -1.0, 2.0, DeckSide::A, None, 0.0, 0.0);
        assert!(late.deck_a.filter > early.deck_a.filter);
        assert!(late.deck_b.filter > early.deck_b.filter);
        assert!(late.deck_b.low > 0.4);
    }

    #[test]
    fn echo_out_wash_ramps_sends_then_cuts_both_fader_and_sends_at_drop() {
        let cfg = DoubleTransitionConfig::for_preset(DoubleTransitionPreset::EchoOutWash);
        let build = evaluate_transition(cfg, -1.0, 2.0, DeckSide::A, None, 0.0, 0.0);
        assert!(build.deck_a.echo_send > 0.4);
        assert!(build.deck_a.reverb_send > 0.3);
        assert!(build.deck_a.filter > 0.15);
        assert!(build.deck_b.fader.abs() < 1e-5);

        let at_drop = evaluate_transition(cfg, 0.0, 2.0, DeckSide::A, None, 0.0, 0.0);
        assert!(at_drop.deck_a.echo_send.abs() < 1e-5);
        assert!(at_drop.deck_a.reverb_send.abs() < 1e-5);
        assert!((at_drop.deck_a.filter - cfg.filter_sweep).abs() < 1e-5);

        let after_cut = evaluate_transition(cfg, 0.05, 2.0, DeckSide::A, None, 0.0, 0.0);
        assert!(after_cut.deck_a.fader.abs() < 1e-5);
        assert!(after_cut.deck_a.echo_send.abs() < 1e-5);
        assert!(after_cut.deck_a.reverb_send.abs() < 1e-5);
        assert!((after_cut.deck_b.fader - 1.0).abs() < 1e-5);
        assert!((after_cut.deck_b.low - 1.0).abs() < 1e-5);
    }

    #[test]
    fn vocal_ducking_and_solo_override_behave_orthogonally() {
        let mut cfg = DoubleTransitionConfig::for_preset(DoubleTransitionPreset::DoubleDrop);
        cfg.vocal_ducking = true;

        // Deck A has vocal (>0.30), Deck B is instrumental (<0.15) -> duck B's Mid.
        let ducked = evaluate_transition(cfg, 2.0, 2.0, DeckSide::B, None, 0.65, 0.05);
        assert!((ducked.deck_b.mid - db_to_linear(-3.5)).abs() < 1e-4);

        // Solo A forces A full clean and mutes B regardless of transition or vocals.
        let solo_a = evaluate_transition(cfg, 2.0, 2.0, DeckSide::B, Some(DeckSide::A), 0.0, 0.9);
        assert_eq!(solo_a.deck_a, DeckAutomation::full(0.0));
        assert_eq!(solo_a.deck_b, DeckAutomation::muted(0.0));
    }

    #[test]
    fn all_curves_produce_finite_monotonic_fades() {
        for curve in [
            TransitionCurve::Linear,
            TransitionCurve::EqualPower,
            TransitionCurve::SCurve,
            TransitionCurve::Exponential,
            TransitionCurve::StepCut,
        ] {
            let mut cfg =
                DoubleTransitionConfig::for_preset(DoubleTransitionPreset::BreakdownBlend);
            cfg.curve = curve;
            let mut prev_b = -0.01_f32;
            for step in 0..=40 {
                let bar = -16.0 + step as f32 * 0.42;
                let t = evaluate_transition(cfg, bar, 2.0, DeckSide::A, None, 0.0, 0.0);
                assert!(t.deck_a.fader.is_finite() && t.deck_b.fader.is_finite());
                assert!(
                    t.deck_b.fader + 1e-5 >= prev_b,
                    "curve {curve:?} went backwards at bar {bar}: {} < {prev_b}",
                    t.deck_b.fader
                );
                prev_b = t.deck_b.fader;
            }
        }
    }

    #[test]
    fn a_window_moves_by_its_offset_and_stays_in_reach() {
        use TransitionAnchor::{PostDrop, PreDrop, StraddleDrop};
        assert_eq!(transition_window_bars(PreDrop, 8.0, -4.0), (-12.0, -4.0));
        assert_eq!(
            transition_window_bars(StraddleDrop, 16.0, 2.5),
            (-5.5, 10.5)
        );
        assert_eq!(transition_window_bars(PreDrop, 64.0, -8.0), (-64.0, 0.0));
        assert_eq!(transition_window_bars(PostDrop, 16.0, 90.0), (48.0, 64.0));
    }

    /// Settings saved before offsets and bass swaps must sound as they did.
    #[test]
    fn a_config_saved_before_offsets_plays_the_same() {
        for preset in PRESETS {
            let config = DoubleTransitionConfig::for_preset(preset);
            let mut json = serde_json::to_value(config).expect("json");
            let map = json.as_object_mut().expect("object");
            map.remove("offset_bars");
            map.remove("bass_swap_bar");
            let old: DoubleTransitionConfig = serde_json::from_value(json).expect("old json");
            assert_eq!(old, config);
        }
    }

    #[test]
    fn moved_windows_and_bass_swaps_stay_finite_and_bounded() {
        for preset in PRESETS {
            for curve in CURVES {
                for (duration, offset, swap) in [
                    (0.0, 12.0, Some(-3.0)),
                    (0.25, -40.0, Some(0.0)),
                    (64.0, 0.0, None),
                    (64.0, 64.0, Some(64.0)),
                    (7.25, -2.75, Some(f32::NAN)),
                    (f32::NAN, f32::INFINITY, Some(f32::INFINITY)),
                ] {
                    let cfg = DoubleTransitionConfig {
                        curve,
                        duration_bars: duration,
                        offset_bars: offset,
                        bass_swap_bar: swap,
                        ..DoubleTransitionConfig::for_preset(preset)
                    };
                    for step in -140..=140 {
                        let bar = step as f32 * 0.5;
                        let t = evaluate_transition(cfg, bar, 2.0, DeckSide::B, None, 0.0, 0.0);
                        for deck in [t.deck_a, t.deck_b] {
                            for value in [
                                deck.fader,
                                deck.low,
                                deck.mid,
                                deck.high,
                                deck.echo_send,
                                deck.reverb_send,
                            ] {
                                assert!((0.0..=1.0).contains(&value), "{preset:?} {cfg:?} {bar}");
                            }
                            assert!((-1.0..=1.0).contains(&deck.filter));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_bass_swap_hands_the_low_band_over_in_every_preset() {
        for preset in PRESETS {
            for curve in CURVES {
                for owner in [DeckSide::A, DeckSide::B] {
                    let cfg = DoubleTransitionConfig {
                        curve,
                        bass_swap_bar: Some(-3.0),
                        ..DoubleTransitionConfig::for_preset(preset)
                    };
                    let low = |bar| {
                        let t = evaluate_transition(cfg, bar, 2.0, owner, None, 0.0, 0.0);
                        (t.deck_a.low, t.deck_b.low)
                    };
                    assert_eq!(low(-3.1), (1.0, 0.0), "{preset:?}");
                    assert_eq!(low(-2.9), (0.0, 1.0), "{preset:?}");
                    // Halfway through the 30 ms ramp.
                    let (a, b) = low(-3.0 + 0.5 * CUT_RAMP_SEC / 2.0);
                    assert!((a - 0.5).abs() < 0.01 && (b - 0.5).abs() < 0.01);
                }
            }
        }
    }

    const PRESETS: [DoubleTransitionPreset; 6] = [
        DoubleTransitionPreset::BreakdownBlend,
        DoubleTransitionPreset::DropSwitchup,
        DoubleTransitionPreset::DoubleDrop,
        DoubleTransitionPreset::ExtendedPhrase,
        DoubleTransitionPreset::FilterSweep,
        DoubleTransitionPreset::EchoOutWash,
    ];
    const CURVES: [TransitionCurve; 5] = [
        TransitionCurve::Linear,
        TransitionCurve::EqualPower,
        TransitionCurve::SCurve,
        TransitionCurve::Exponential,
        TransitionCurve::StepCut,
    ];
}
