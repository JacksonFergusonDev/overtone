//! Pure timeline automation evaluator for Quick Double transitions.
//!
//! Maps a [`DoubleTransitionConfig`], bar position relative to Drop 0, bass owner,
//! solo state, and per-deck vocal activity into per-frame fader, 3-band EQ, filter,
//! and FX send targets for Deck A and Deck B.

use std::f32::consts::{FRAC_PI_2, PI};

use overtone_model::{
    DeckSide, DoubleTransitionConfig, DoubleTransitionPreset, TransitionAnchor, TransitionCurve,
    eq_gain_from_angle,
};

use super::dsp::db_to_linear;
use super::platter::{self, DeckSource};

/// Vocal activity threshold (`0.0..=1.0`) above which a deck counts as having active vocals.
pub const VOCAL_ACTIVE_THRESHOLD: f32 = 0.30;
/// Vocal activity threshold (`0.0..=1.0`) below which the opposing deck counts as instrumental.
pub const VOCAL_QUIET_THRESHOLD: f32 = 0.15;
/// Anti-click boundary ramp duration in seconds for `StepCut` and drop cuts.
const CUT_RAMP_SEC: f32 = 0.030;
/// How long after a closing cut the platter or loop goes back to normal: long enough that the
/// mixer's smoothed fader is fully shut.
const SOURCE_RELEASE_SEC: f32 = 0.150;

/// Bars before and after Drop 0 that every Quick Double timeline has.
const PRE_ROLL_BARS: f32 = 16.0;
const POST_DROP_BARS: f32 = 32.0;
/// Longest fader move in an EQ blend, so all three of its phases fit the timeline.
const EQ_BLEND_MAX_FADE_BARS: f32 = 16.0;
/// Knob angle of the Low band when off, and of Mid and High when turned down.
const EQ_LOW_OFF_DEG: f32 = -150.0;
const EQ_TURNED_DOWN_DEG: f32 = -30.0;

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
    /// Where the deck's platter or loop has it reading.
    pub source: DeckSource,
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
            source: DeckSource::NORMAL,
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
            source: DeckSource::NORMAL,
        }
    }
}

/// Combined Deck A + Deck B automation targets for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionFrameTarget {
    pub deck_a: DeckAutomation,
    pub deck_b: DeckAutomation,
}

/// Returns `(start_bar, end_bar)` of the whole transition relative to Drop 0.
///
/// For [`DoubleTransitionPreset::EqBlend`] that covers the fade-in, the EQ swap, and the
/// fade-out, so it is longer than `duration_bars`.
#[inline]
pub fn transition_window_bars(config: DoubleTransitionConfig) -> (f32, f32) {
    if config.preset == DoubleTransitionPreset::EqBlend {
        let phases = EqBlendPhases::new(config);
        return (
            phases.swap_start - phases.fade,
            phases.swap_start + phases.swap + phases.fade,
        );
    }
    let d = config.duration_bars.clamp(0.0, 32.0);
    match config.anchor {
        TransitionAnchor::PreDrop => (-d, 0.0),
        TransitionAnchor::StraddleDrop => (-0.5 * d, 0.5 * d),
        TransitionAnchor::PostDrop => (0.0, d),
    }
}

/// When the three moves of an EQ blend happen, in bars relative to Drop 0.
///
/// Deck B fades in over `fade` bars up to `swap_start`, the EQ swaps over `swap` bars, then
/// Deck A fades out over `fade` bars.
struct EqBlendPhases {
    swap_start: f32,
    fade: f32,
    swap: f32,
}

impl EqBlendPhases {
    /// The anchor places the swap: starting on Drop 0, centered on it, or after a fade-in
    /// that starts on it. Long settings pull it back inside the timeline.
    fn new(config: DoubleTransitionConfig) -> Self {
        let cfg = config.sanitized();
        let fade = cfg.duration_bars.min(EQ_BLEND_MAX_FADE_BARS);
        let swap = cfg.eq_swap_bars;
        let preferred = match cfg.anchor {
            TransitionAnchor::PreDrop => 0.0,
            TransitionAnchor::StraddleDrop => -0.5 * swap,
            TransitionAnchor::PostDrop => fade,
        };
        Self {
            swap_start: preferred.clamp(fade - PRE_ROLL_BARS, POST_DROP_BARS - swap - fade),
            fade,
            swap,
        }
    }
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
    let mut target = evaluate_moves(config, bar_rel, bar_sec, bass_owner, solo);
    let _ = duck_vocals(&mut target, config, vocal_a, vocal_b);
    target
}

/// Orthogonal vocal ducking: when both decks are audible and only one has active vocals,
/// ducks the opposing deck's Mid band by -3.5 dB (~0.668). The vocal levels are the ones at
/// the positions [`evaluate_moves`] says the decks read. Returns the deck it ducked.
pub fn duck_vocals(
    target: &mut TransitionFrameTarget,
    config: DoubleTransitionConfig,
    vocal_a: f32,
    vocal_b: f32,
) -> Option<DeckSide> {
    if config.vocal_ducking && target.deck_a.fader > 0.05 && target.deck_b.fader > 0.05 {
        let duck = db_to_linear(-3.5);
        if vocal_a > VOCAL_ACTIVE_THRESHOLD && vocal_b < VOCAL_QUIET_THRESHOLD {
            target.deck_b.mid *= duck;
            return Some(DeckSide::B);
        } else if vocal_b > VOCAL_ACTIVE_THRESHOLD && vocal_a < VOCAL_QUIET_THRESHOLD {
            target.deck_a.mid *= duck;
            return Some(DeckSide::A);
        }
    }
    None
}

/// Where Deck A's platter or loop has it reading `bar_rel` bars from Drop 0.
///
/// [`evaluate_moves`] reports the same; the mixer asks here because placing samples needs
/// the bar position in `f64`.
pub fn deck_a_source(
    config: DoubleTransitionConfig,
    bar_rel: f64,
    bar_sec: f32,
    solo: Option<DeckSide>,
) -> DeckSource {
    let cfg = config.sanitized();
    let (start_bar, end_bar) = transition_window_bars(cfg);
    let (start, end) = (f64::from(start_bar), f64::from(end_bar));
    let span = end - start;
    let released = bar_rel >= end + f64::from(SOURCE_RELEASE_SEC / bar_sec.max(0.1));
    if solo.is_some() || span <= 1e-4 || bar_rel <= start || released {
        return DeckSource::NORMAL;
    }
    match cfg.preset {
        DoubleTransitionPreset::Backspin => platter::backspin(bar_rel - start, span),
        DoubleTransitionPreset::Brake => platter::brake(bar_rel - start, span),
        DoubleTransitionPreset::LoopRoll => {
            // The roll engages on a beat, a quarter of a bar. Halves round up, as in the
            // TypeScript twin.
            let engaged = (start * 4.0 + 0.5).floor() / 4.0;
            platter::loop_roll(bar_rel - engaged, span, f64::from(bar_sec))
        }
        _ => DeckSource::NORMAL,
    }
}

/// [`evaluate_transition`] without vocal ducking: every move the preset makes.
pub fn evaluate_moves(
    config: DoubleTransitionConfig,
    bar_rel: f32,
    bar_sec: f32,
    bass_owner: DeckSide,
    solo: Option<DeckSide>,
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
    let (start_bar, end_bar) = transition_window_bars(cfg);
    let span = end_bar - start_bar;
    let res = cfg.filter_resonance;

    match cfg.preset {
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
        DoubleTransitionPreset::EqBlend => eval_eq_blend(cfg, bar_rel, bar_sec, res),
        DoubleTransitionPreset::Backspin
        | DoubleTransitionPreset::Brake
        | DoubleTransitionPreset::EchoOut
        | DoubleTransitionPreset::ReverbOut
        | DoubleTransitionPreset::LoopRoll => {
            eval_effect_out(cfg, bar_rel, start_bar, end_bar, span, bar_sec, res)
        }
    }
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
            source: DeckSource::NORMAL,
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
            source: DeckSource::NORMAL,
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
                source: DeckSource::NORMAL,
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
                source: DeckSource::NORMAL,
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
            source: DeckSource::NORMAL,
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
            source: DeckSource::NORMAL,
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
                source: DeckSource::NORMAL,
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
                source: DeckSource::NORMAL,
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
                source: DeckSource::NORMAL,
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
                source: DeckSource::NORMAL,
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
                source: DeckSource::NORMAL,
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
                source: DeckSource::NORMAL,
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
                source: DeckSource::NORMAL,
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
            source: DeckSource::NORMAL,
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
            source: DeckSource::NORMAL,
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
                source: DeckSource::NORMAL,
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
                source: DeckSource::NORMAL,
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
            source: DeckSource::NORMAL,
        },
        deck_b: DeckAutomation::muted(res),
    }
}

/// EQ-only blend. Faders follow the curve; the EQ knobs turn at a steady rate. A zero-length
/// move takes the 30 ms ramp instead.
fn eval_eq_blend(
    cfg: DoubleTransitionConfig,
    bar_rel: f32,
    bar_sec: f32,
    res: f32,
) -> TransitionFrameTarget {
    let EqBlendPhases {
        swap_start,
        fade,
        swap,
    } = EqBlendPhases::new(cfg);
    let cut_bars = (CUT_RAMP_SEC / bar_sec.max(0.1)).max(1e-4);
    let progress = |from: f32, bars: f32| ((bar_rel - from) / bars.max(cut_bars)).clamp(0.0, 1.0);
    let fader = |from: f32| {
        let u = progress(from, fade);
        let end = from + fade.max(cut_bars);
        crossfade_pair(cfg.curve, u, bar_rel, end, bar_sec)
    };

    let fade_in_start = if fade > 0.0 {
        swap_start - fade
    } else {
        swap_start
    };
    let (_, b_fader) = fader(fade_in_start);
    let (a_fader, _) = fader(swap_start + swap);

    let t = progress(swap_start, swap);
    let knob = |from: f32, to: f32| eq_gain_from_angle(from + (to - from) * t);
    let a_mid_high = knob(0.0, EQ_TURNED_DOWN_DEG);
    let b_mid_high = knob(EQ_TURNED_DOWN_DEG, 0.0);

    TransitionFrameTarget {
        deck_a: DeckAutomation {
            fader: a_fader,
            low: knob(0.0, EQ_LOW_OFF_DEG),
            mid: a_mid_high,
            high: a_mid_high,
            ..DeckAutomation::full(res)
        },
        deck_b: DeckAutomation {
            fader: b_fader,
            low: knob(EQ_LOW_OFF_DEG, 0.0),
            mid: b_mid_high,
            high: b_mid_high,
            ..DeckAutomation::full(res)
        },
    }
}

/// The effect transitions: Deck A leaves with a turntable, loop, echo or reverb move, and
/// Deck B comes in full-range where the window ends.
fn eval_effect_out(
    cfg: DoubleTransitionConfig,
    bar_rel: f32,
    start_bar: f32,
    end_bar: f32,
    span: f32,
    bar_sec: f32,
    res: f32,
) -> TransitionFrameTarget {
    let cut = cut_ramp(bar_rel, end_bar, bar_sec);
    let mut a = DeckAutomation {
        fader: 1.0 - cut,
        low: 1.0 - cut,
        ..DeckAutomation::full(res)
    };
    let b = DeckAutomation {
        fader: cut,
        low: cut,
        ..DeckAutomation::full(res)
    };
    a.source = deck_a_source(cfg, f64::from(bar_rel), bar_sec, None);
    let moving = span > 1e-4 && bar_rel > start_bar;
    if moving {
        let elapsed = bar_rel - start_bar;
        let u = (elapsed / span).clamp(0.0, 1.0);
        let sending = bar_rel < end_bar;
        match cfg.preset {
            DoubleTransitionPreset::EchoOut if sending => {
                a.echo_send = cfg.echo_wet * (u * FRAC_PI_2).sin();
            }
            DoubleTransitionPreset::ReverbOut => {
                // The lows go first so the tail stays clear, then the channel fades into it.
                let lows_out = (u / 0.25).min(1.0);
                a.low = eq_gain_from_angle(EQ_LOW_OFF_DEG * lows_out);
                a.fader = 1.0 - ((u - 0.5) / 0.5).clamp(0.0, 1.0);
                if sending {
                    a.reverb_send = cfg.reverb_wet * ((u / 0.5).min(1.0) * FRAC_PI_2).sin();
                }
            }
            _ => {}
        }
    }
    TransitionFrameTarget {
        deck_a: a,
        deck_b: b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(anchor: TransitionAnchor, duration_bars: f32) -> (f32, f32) {
        transition_window_bars(DoubleTransitionConfig {
            anchor,
            duration_bars,
            ..DoubleTransitionConfig::default()
        })
    }

    #[test]
    fn transition_windows_match_anchors() {
        assert_eq!(window(TransitionAnchor::PreDrop, 8.0), (-8.0, 0.0));
        assert_eq!(window(TransitionAnchor::StraddleDrop, 16.0), (-8.0, 8.0));
        assert_eq!(window(TransitionAnchor::PostDrop, 4.0), (0.0, 4.0));
    }

    fn eq_blend(duration_bars: f32, eq_swap_bars: f32) -> DoubleTransitionConfig {
        DoubleTransitionConfig {
            duration_bars,
            eq_swap_bars,
            ..DoubleTransitionConfig::for_preset(DoubleTransitionPreset::EqBlend)
        }
    }

    fn at(cfg: DoubleTransitionConfig, bar: f32) -> TransitionFrameTarget {
        evaluate_transition(cfg, bar, 2.0, DeckSide::A, None, 0.0, 0.0)
    }

    fn assert_deck(deck: DeckAutomation, fader: f32, low: f32, mid_high: f32, when: &str) {
        for (name, actual, expected) in [
            ("fader", deck.fader, fader),
            ("low", deck.low, low),
            ("mid", deck.mid, mid_high),
            ("high", deck.high, mid_high),
        ] {
            assert!(
                (actual - expected).abs() < 1e-5,
                "{when} {name}: {actual} != {expected}"
            );
        }
        assert_eq!(
            (deck.filter, deck.echo_send, deck.reverb_send),
            (0.0, 0.0, 0.0),
            "{when}"
        );
    }

    #[test]
    fn eq_blend_fades_b_in_swaps_the_eq_then_fades_a_out() {
        let cfg = eq_blend(8.0, 8.0);
        assert_eq!(transition_window_bars(cfg), (-8.0, 16.0));

        let before = at(cfg, -12.0);
        assert_deck(before.deck_a, 1.0, 1.0, 1.0, "before a");
        assert_deck(before.deck_b, 0.0, 0.0, 0.64, "before b");

        let fading_in = at(cfg, -4.0);
        assert_deck(fading_in.deck_a, 1.0, 1.0, 1.0, "fade in a");
        assert_deck(fading_in.deck_b, 0.5, 0.0, 0.64, "fade in b");

        // Halfway through the swap the knobs are at half their angle, not half their gain.
        let mid = at(cfg, 4.0);
        let (low, turned) = (eq_gain_from_angle(-75.0), eq_gain_from_angle(-15.0));
        assert_deck(mid.deck_a, 1.0, low, turned, "swap a");
        assert_deck(mid.deck_b, 1.0, low, turned, "swap b");

        let fading_out = at(cfg, 12.0);
        assert_deck(fading_out.deck_a, 0.5, 0.0, 0.64, "fade out a");
        assert_deck(fading_out.deck_b, 1.0, 1.0, 1.0, "fade out b");

        let after = at(cfg, 20.0);
        assert_deck(after.deck_a, 0.0, 0.0, 0.64, "after a");
        assert_deck(after.deck_b, 1.0, 1.0, 1.0, "after b");
    }

    #[test]
    fn eq_blend_instant_swap_lands_on_the_drop() {
        let cfg = eq_blend(8.0, 0.0);
        assert_eq!(transition_window_bars(cfg), (-8.0, 8.0));
        let drop = at(cfg, 0.0);
        assert_deck(drop.deck_a, 1.0, 1.0, 1.0, "drop a");
        assert_deck(drop.deck_b, 1.0, 0.0, 0.64, "drop b");
        // 30 ms is 0.015 bars at 2 s per bar.
        let swapped = at(cfg, 0.016);
        assert!(swapped.deck_a.low.abs() < 1e-5);
        assert!((swapped.deck_b.low - 1.0).abs() < 1e-5);
    }

    #[test]
    fn eq_blend_short_durations_cut_without_steps() {
        let cut = eq_blend(0.0, 0.0);
        assert_eq!(transition_window_bars(cut), (0.0, 0.0));
        assert_deck(at(cut, 0.0).deck_a, 1.0, 1.0, 1.0, "cut a");
        assert_deck(at(cut, 0.0).deck_b, 0.0, 0.0, 0.64, "cut b");
        assert_deck(at(cut, 0.02).deck_a, 0.0, 0.0, 0.64, "after cut a");
        assert_deck(at(cut, 0.02).deck_b, 1.0, 1.0, 1.0, "after cut b");

        let one_beat = eq_blend(0.25, 0.0);
        assert!((at(one_beat, -0.125).deck_b.fader - 0.5).abs() < 1e-5);
        assert!((at(one_beat, 0.125).deck_a.fader - 0.5).abs() < 1e-5);
    }

    #[test]
    fn eq_blend_stays_inside_the_timeline_at_every_setting() {
        for anchor in [
            TransitionAnchor::PreDrop,
            TransitionAnchor::StraddleDrop,
            TransitionAnchor::PostDrop,
        ] {
            for duration in [0.0, 0.25, 4.0, 8.0, 16.0, 32.0] {
                for swap in [0.0, 4.0, 8.0, 16.0] {
                    let cfg = DoubleTransitionConfig {
                        anchor,
                        ..eq_blend(duration, swap)
                    };
                    let (start, end) = transition_window_bars(cfg);
                    let what = format!("{anchor:?} {duration} {swap}: {start}..{end}");
                    assert!(start >= -PRE_ROLL_BARS && end <= POST_DROP_BARS, "{what}");
                }
            }
        }
        assert_eq!(transition_window_bars(eq_blend(16.0, 16.0)), (-16.0, 32.0));
        let anchored = |anchor| DoubleTransitionConfig {
            anchor,
            ..eq_blend(4.0, 8.0)
        };
        assert_eq!(
            transition_window_bars(anchored(TransitionAnchor::StraddleDrop)),
            (-8.0, 8.0)
        );
        assert_eq!(
            transition_window_bars(anchored(TransitionAnchor::PostDrop)),
            (0.0, 16.0)
        );
    }

    #[test]
    fn eq_blend_moves_one_way_and_never_jumps() {
        // 5 ms steps: the fastest move allowed is the 30 ms ramp.
        let step = 0.0025_f32;
        let max_jump = 0.005 / CUT_RAMP_SEC * 2.0 + 1e-3;
        for (duration, swap) in [(8.0, 0.0), (4.0, 4.0), (16.0, 16.0), (0.0, 0.0)] {
            let cfg = eq_blend(duration, swap);
            let mut prev = at(cfg, -16.0);
            let mut bar = -16.0_f32;
            while bar < 32.0 {
                bar += step;
                let now = at(cfg, bar);
                for (name, before, after, rising) in [
                    ("a fader", prev.deck_a.fader, now.deck_a.fader, false),
                    ("a low", prev.deck_a.low, now.deck_a.low, false),
                    ("a mid", prev.deck_a.mid, now.deck_a.mid, false),
                    ("b fader", prev.deck_b.fader, now.deck_b.fader, true),
                    ("b low", prev.deck_b.low, now.deck_b.low, true),
                    ("b mid", prev.deck_b.mid, now.deck_b.mid, true),
                ] {
                    let delta = if rising {
                        after - before
                    } else {
                        before - after
                    };
                    let what = format!("{name} at bar {bar} ({duration}, {swap}): {delta}");
                    assert!((-1e-6..=max_jump).contains(&delta), "{what}");
                }
                prev = now;
            }
        }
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
    fn effect_transitions_close_deck_a_and_land_deck_b_on_the_drop() {
        for preset in [
            DoubleTransitionPreset::Backspin,
            DoubleTransitionPreset::Brake,
            DoubleTransitionPreset::EchoOut,
            DoubleTransitionPreset::ReverbOut,
            DoubleTransitionPreset::LoopRoll,
        ] {
            let cfg = DoubleTransitionConfig::for_preset(preset);
            let (start, end) = transition_window_bars(cfg);
            assert_eq!(end, 0.0, "{preset:?}");

            let before = at(cfg, start - 0.5);
            assert_eq!(before.deck_a, DeckAutomation::full(0.0), "{preset:?}");
            assert_eq!(before.deck_b.fader, 0.0, "{preset:?}");

            let landed = at(cfg, 0.05);
            assert_eq!(
                (
                    landed.deck_a.fader,
                    landed.deck_a.echo_send,
                    landed.deck_a.reverb_send
                ),
                (0.0, 0.0, 0.0),
                "{preset:?}"
            );
            assert_eq!(
                (landed.deck_b.fader, landed.deck_b.low),
                (1.0, 1.0),
                "{preset:?}"
            );

            // The platter or loop stays where it is until the cut has fully shut the fader.
            let just_after = at(cfg, 0.02);
            let moved = matches!(
                preset,
                DoubleTransitionPreset::Backspin
                    | DoubleTransitionPreset::Brake
                    | DoubleTransitionPreset::LoopRoll
            );
            assert_eq!(
                just_after.deck_a.source != DeckSource::NORMAL,
                moved,
                "{preset:?}"
            );
            assert_eq!(at(cfg, 0.1).deck_a.source, DeckSource::NORMAL, "{preset:?}");

            let cut = DoubleTransitionConfig {
                duration_bars: 0.0,
                ..cfg
            };
            assert_eq!(at(cut, -0.5).deck_a.fader, 1.0, "{preset:?}");
            assert_eq!(at(cut, 0.05).deck_b.fader, 1.0, "{preset:?}");
        }
    }

    #[test]
    fn echo_out_uses_only_echo_and_reverb_out_only_reverb_with_the_lows_first() {
        let echo = DoubleTransitionConfig::for_preset(DoubleTransitionPreset::EchoOut);
        let reverb = DoubleTransitionConfig::for_preset(DoubleTransitionPreset::ReverbOut);
        for step in 0..100_u8 {
            let bar = -5.0 + f32::from(step) * 0.06;
            let a = at(echo, bar).deck_a;
            assert_eq!((a.reverb_send, a.filter), (0.0, 0.0), "echo out at {bar}");
            let a = at(reverb, bar).deck_a;
            assert_eq!((a.echo_send, a.filter), (0.0, 0.0), "reverb out at {bar}");
        }
        // Echo Out keeps Deck A at full level until the cut.
        assert_eq!(at(echo, -0.01).deck_a.fader, 1.0);
        assert!((at(echo, -0.01).deck_a.echo_send - echo.echo_wet).abs() < 1e-3);
        let lows_gone = at(reverb, -3.0).deck_a;
        assert_eq!((lows_gone.low, lows_gone.fader), (0.0, 1.0));
        let fading = at(reverb, -1.0).deck_a;
        assert!((fading.fader - 0.5).abs() < 1e-5);
        assert!((fading.reverb_send - reverb.reverb_wet).abs() < 1e-5);
    }
}
