use overtone_model::{AudioFormat, QualityVerdict};

use super::super::frame_grid::{FrameGrid, FrameGridCheck, LossyCodec};
use super::super::spectrum::Summary;
use super::grid::Grid;
use super::*;

/// A summary whose mean spectrum follows `level(hz)` and whose peak-hold
/// sits 10 dB over it.
fn summary(level: impl Fn(f32) -> f32) -> Summary {
    let sample_rate = 44_100;
    let bin_hz = 22_050.0 / 1024.0;
    let band_hz = 250.0;
    let mean_db = (0..=1024).map(|b| level(b as f32 * bin_hz)).collect();
    let hold_db = (0..(22_050.0 / band_hz) as usize)
        .map(|b| level((b as f32 + 0.5) * band_hz) + 10.0)
        .collect();
    Summary {
        sample_rate,
        bin_hz,
        mean_db,
        band_hz,
        hold_db,
        active_seconds: 60.0,
    }
}

fn wall_of(level: impl Fn(f32) -> f32) -> Wall {
    Grid::new(&summary(level))
        .find_wall(SCAN_MIN_HZ)
        .expect("a wall")
}

#[test]
fn single_step_wall_is_placed_halfway_down() {
    let wall = wall_of(|f| if f < 16_000.0 { 10.0 } else { -60.0 });
    assert!((wall.cutoff_hz - 16_000.0).abs() <= 100.0, "{wall:?}");
}

#[test]
fn two_step_edge_is_placed_at_the_sharp_step() {
    // Measured on a 128 kbps source re-encoded at 320 kbps: music to
    // 15.5 kHz, a faint sfb21 shelf to 16.6 kHz, then the floor.
    let wall = wall_of(|f| match f {
        f if f < 15_500.0 => 13.0,
        f if f < 16_600.0 => -18.0,
        _ => -65.0,
    });
    assert!((wall.cutoff_hz - 15_500.0).abs() <= 100.0, "{wall:?}");
    assert!(wall.shelf_end_hz >= 16_500.0, "{wall:?}");
    assert_eq!(wall.kind, WallKind::Hard);
}

#[test]
fn wide_two_step_shelf_is_placed_at_the_sharp_step() {
    // Music to 15.0 kHz, a 1.6 kHz faint shelf to 16.6 kHz (30 dB under
    // music), then a 36 dB drop to the floor. `find_wall` merges both
    // steps and lands at 16.6 kHz; `step_above_shelf` moves the cutoff
    // back to 15.0 kHz.
    let wall = wall_of(|f| match f {
        f if f < 15_000.0 => -55.0,
        f if f < 16_600.0 => -85.0,
        _ => -121.0,
    });
    assert!((wall.cutoff_hz - 15_000.0).abs() <= 100.0, "{wall:?}");
    assert!((wall.shelf_end_hz - 16_600.0).abs() <= 100.0, "{wall:?}");
    assert_eq!(wall.kind, WallKind::Hard);
}

#[test]
fn faint_shelf_with_ripple_is_still_placed_at_the_sharp_step() {
    // Shelf sits only 8 dB over the floor and has a small 3 dB bump in
    // the middle.
    let wall = wall_of(|f| match f {
        f if f < 15_000.0 => -55.0,
        f if (15_700.0..15_900.0).contains(&f) => -89.0,
        f if f < 16_600.0 => -92.0,
        _ => -100.0,
    });
    assert!((wall.cutoff_hz - 15_000.0).abs() <= 100.0, "{wall:?}");
    assert_eq!(wall.kind, WallKind::Hard);
}

#[test]
fn dip_that_returns_to_music_before_wall_keeps_the_wall() {
    // A notch around 15.0 kHz followed by real treble returning to music
    // level at 15.7-16.6 kHz is not a shelf.
    let wall = wall_of(|f| match f {
        f if f < 15_000.0 => 10.0,
        f if f < 15_600.0 => -10.0,
        f if f < 16_600.0 => 8.0,
        _ => -60.0,
    });
    assert!((wall.cutoff_hz - 16_600.0).abs() <= 100.0, "{wall:?}");
}

#[test]
fn shelf_near_20_khz_is_a_transition_band() {
    let wall = wall_of(|f| match f {
        f if f < 19_400.0 => 10.0,
        f if f < 20_400.0 => -15.0,
        _ => -70.0,
    });
    assert!(wall.cutoff_hz >= 20_200.0, "{wall:?}");
}

fn opus_edge_of(level: impl Fn(f32) -> f32) -> Option<OpusEdge> {
    Grid::new(&summary(level)).opus_edge()
}

#[test]
fn opus_step_at_20_khz_onto_a_flat_floor_is_found() {
    // Music sloping gently down to 20 kHz, then Opus leakage 20 dB under it.
    let edge = opus_edge_of(|f| {
        if f < 20_000.0 {
            10.0 - f / 4000.0
        } else {
            -15.0
        }
    })
    .expect("an Opus edge");
    assert!((edge.edge_hz - 20_000.0).abs() <= 100.0, "{edge:?}");
    assert!((15.0..25.0).contains(&edge.step_db), "{edge:?}");
}

#[test]
fn mastering_low_pass_near_20_khz_is_not_opus() {
    // A gentle low-pass keeps sloping down past the edge.
    assert!(
        opus_edge_of(|f| if f < 20_000.0 {
            5.0
        } else {
            -12.0 - (f - 20_000.0) / 400.0
        })
        .is_none()
    );
    // A steep one falls to the noise floor, far below Opus leakage.
    assert!(opus_edge_of(|f| if f < 20_000.0 { 5.0 } else { -60.0 }).is_none());
    // One at another frequency isn't Opus's fixed band edge.
    assert!(opus_edge_of(|f| if f < 20_600.0 { 5.0 } else { -15.0 }).is_none());
    // Full-band treble has no step at all.
    assert!(opus_edge_of(|f| 10.0 - f / 2000.0).is_none());
}

#[test]
fn gentle_fade_into_a_wall_keeps_the_wall() {
    // Treble rolling off 10 dB per kilohertz before a 17 kHz cut is not
    // a shelf: there is no step at its top.
    let wall = wall_of(|f| match f {
        f if f < 14_000.0 => 10.0,
        f if f < 17_000.0 => 10.0 - (f - 14_000.0) / 100.0,
        _ => -70.0,
    });
    assert!(wall.cutoff_hz >= 16_800.0, "{wall:?}");
}

#[test]
fn steep_fade_into_a_wall_keeps_the_wall() {
    // Steep, but no steeper at one point than the next: not a step.
    for slope_db_per_khz in [20.0, 24.0, 26.0, 28.0, 30.0, 35.0] {
        for wall_hz in [16_000.0, 17_000.0, 18_000.0, 19_000.0] {
            let fade_hz = wall_hz - 2500.0;
            let wall = wall_of(|f| match f {
                f if f < fade_hz => 10.0,
                f if f < wall_hz => 10.0 - (f - fade_hz) * slope_db_per_khz / 1000.0,
                _ => -110.0,
            });
            assert!(
                (wall.cutoff_hz - wall_hz).abs() <= 100.0,
                "{slope_db_per_khz} dB/kHz into {wall_hz} Hz: {wall:?}"
            );
        }
    }
}

#[test]
fn second_drop_inside_a_shelf_is_not_the_cutoff() {
    // The shelf falls again on its way up, by more than the first step.
    for (step, second, end) in [
        (15_500.0, 16_000.0, 16_700.0),
        (15_600.0, 16_100.0, 16_800.0),
    ] {
        let wall = wall_of(|f| match f {
            f if f < step => 10.0,
            f if f < second => -6.0,
            f if f < end => -27.0,
            _ => -75.0,
        });
        assert!((wall.cutoff_hz - step).abs() <= 100.0, "{wall:?}");
    }
}

fn judged_two_step(
    format: AudioFormat,
    bitrate_kbps: Option<u32>,
    [step_hz, end_hz]: [f32; 2],
    shelf_db: f32,
) -> Judgement {
    judge(
        &summary(|f| match f {
            f if f < step_hz => 0.0,
            f if f < end_hz => shelf_db,
            _ => -70.0,
        }),
        &Context {
            format,
            sample_rate: 44_100,
            bitrate_kbps,
            frame_grid: FrameGridCheck::NotRun,
            lame_lowpass_hz: None,
        },
    )
}

#[test]
fn mp3_whose_shelf_reaches_its_bitrates_low_pass_passes() {
    // LAME at 160 kbps and V4: a step at 16.0 kHz, then a shelf up to the
    // encoder's low-pass at 17.3 kHz.
    let genuine = judged_two_step(AudioFormat::Mp3, Some(160), [16_000.0, 17_300.0], -25.0);
    assert_eq!(genuine.verdict, QualityVerdict::Pass, "{genuine:?}");
    assert!(
        genuine
            .reason
            .contains("16.0 kHz with a faint shelf up to 17.3 kHz")
    );
    let cutoff = genuine.cutoff_hz.expect("a cutoff");
    assert!((cutoff - 16_000.0).abs() <= 100.0, "{genuine:?}");
    // A 128 kbps source's shelf ends too low for any of these bitrates.
    let from_128 = [15_000.0, 16_600.0];
    for kbps in [160, 192, 320] {
        let upscaled = judged_two_step(AudioFormat::Mp3, Some(kbps), from_128, -30.0);
        assert_eq!(upscaled.verdict, QualityVerdict::Suspect, "{upscaled:?}");
        assert!(upscaled.reason.contains("128 kbps"), "{upscaled:?}");
    }
}

#[test]
fn lossless_two_step_edge_is_judged_by_its_low_pass() {
    // A step just under 15 kHz is still a 128 kbps source's edge.
    for step in [14_900.0, 15_000.0, 15_500.0] {
        let judged = judged_two_step(AudioFormat::Flac, None, [step, 16_600.0], -30.0);
        assert_eq!(judged.verdict, QualityVerdict::Suspect, "{judged:?}");
        assert!(judged.reason.contains("128 kbps MP3"), "{judged:?}");
    }
    // A step at 16 kHz doesn't make a higher low-pass a 128 kbps one.
    for (end, origin) in [(17_400.0, "160 kbps"), (18_400.0, "192 kbps")] {
        let judged = judged_two_step(AudioFormat::Wav, None, [16_000.0, end], -16.0);
        assert!(judged.reason.contains("16.0 kHz"), "{judged:?}");
        assert!(judged.reason.contains(origin), "{judged:?}");
    }
    // Nor does it make a less steep wall there Suspect.
    let sloped = judge(
        &summary(|f| match f {
            f if f < 16_000.0 => 0.0,
            f if f < 17_650.0 => -15.0,
            f if f < 18_950.0 => -15.0 - (f - 17_650.0) * 40.0 / 1300.0,
            _ => -57.0,
        }),
        &Context {
            format: AudioFormat::Wav,
            sample_rate: 44_100,
            bitrate_kbps: None,
            frame_grid: FrameGridCheck::NotRun,
            lame_lowpass_hz: None,
        },
    );
    assert_eq!(sloped.verdict, QualityVerdict::Warning, "{sloped:?}");
}

#[test]
fn a_low_wall_in_a_high_bitrate_opus_or_vorbis_file_is_suspect() {
    let judged = |format, kbps, wall_hz: f32| {
        judge(
            &summary(|f| if f < wall_hz { 10.0 } else { -60.0 }),
            &Context {
                format,
                sample_rate: 44_100,
                bitrate_kbps: Some(kbps),
                frame_grid: FrameGridCheck::NotRun,
                lame_lowpass_hz: None,
            },
        )
        .verdict
    };
    for (format, kbps) in [(AudioFormat::Opus, 160), (AudioFormat::Vorbis, 192)] {
        assert_eq!(judged(format, kbps, 16_000.0), QualityVerdict::Suspect);
        assert_eq!(judged(format, kbps, 20_000.0), QualityVerdict::Pass);
    }
    // Where the encoder itself stops this low, it says nothing.
    assert_eq!(
        judged(AudioFormat::Vorbis, 112, 17_200.0),
        QualityVerdict::Pass
    );
    assert_eq!(
        judged(AudioFormat::Opus, 64, 16_000.0),
        QualityVerdict::Pass
    );
}

/// Builds a synthetic summary at an arbitrary sample rate with explicit
/// mean and peak-hold functions.
fn summary_at(sample_rate: u32, mean: impl Fn(f32) -> f32, hold: impl Fn(f32) -> f32) -> Summary {
    let nyquist = sample_rate as f32 / 2.0;
    let bins = if sample_rate > 48_000 { 2048 } else { 1024 };
    let bin_hz = nyquist / bins as f32;
    let band_hz = 250.0;
    let mean_db = (0..=bins).map(|b| mean(b as f32 * bin_hz)).collect();
    let hold_db = (0..(nyquist / band_hz) as usize)
        .map(|b| hold((b as f32 + 0.5) * band_hz))
        .collect();
    Summary {
        sample_rate,
        bin_hz,
        mean_db,
        band_hz,
        hold_db,
        active_seconds: 60.0,
    }
}

#[test]
fn hires_upsample_onto_empty_and_flat_splatter_floors_is_suspect() {
    let ctx = Context {
        format: AudioFormat::Flac,
        sample_rate: 96_000,
        bitrate_kbps: None,
        frame_grid: FrameGridCheck::NotRun,
        lame_lowpass_hz: None,
    };
    // CD audio upsampled to 96 kHz with an empty ultrasonic band.
    let empty = summary_at(
        96_000,
        |f| if f < 21_500.0 { -55.0 } else { -122.0 },
        |f| if f < 21_500.0 { -45.0 } else { -120.0 },
    );
    let res_empty = judge(&empty, &ctx);
    assert_eq!(res_empty.verdict, QualityVerdict::Suspect, "{res_empty:?}");
    assert!(res_empty.reason.contains("upsampled"), "{res_empty:?}");

    // Loud/clipped CD audio upsampled to 96 kHz leaving dead-flat white
    // clipping splatter (-88 dB mean, -78 dB peak-hold) across 22-48 kHz.
    let splatter = summary_at(
        96_000,
        |f| if f < 21_800.0 { -55.0 } else { -88.0 },
        |f| if f < 21_800.0 { -45.0 } else { -78.0 },
    );
    let res_splatter = judge(&splatter, &ctx);
    assert_eq!(
        res_splatter.verdict,
        QualityVerdict::Suspect,
        "{res_splatter:?}"
    );
    assert!(
        res_splatter.reason.contains("upsampled"),
        "{res_splatter:?}"
    );

    // 20 kHz MP3 upsampled to 96 kHz onto flat splatter with sporadic peaks.
    let mp3_up96 = summary_at(
        96_000,
        |f| if f < 19_900.0 { -55.0 } else { -90.0 },
        |f| if f < 19_900.0 { -45.0 } else { -76.0 },
    );
    let res_mp3 = judge(&mp3_up96, &ctx);
    assert_eq!(res_mp3.verdict, QualityVerdict::Suspect, "{res_mp3:?}");
}

#[test]
fn hires_downsampled_frame_grid_is_suspect() {
    let s = summary_at(
        96_000,
        |f| if f < 21_500.0 { -55.0 } else { -88.0 },
        |f| if f < 21_500.0 { -45.0 } else { -78.0 },
    );
    let res = judge(
        &s,
        &Context {
            format: AudioFormat::Flac,
            sample_rate: 96_000,
            bitrate_kbps: None,
            frame_grid: FrameGridCheck::Searched {
                segments: 12,
                strongest: Some(FrameGrid {
                    codec: LossyCodec::Mp3,
                    phase: 120,
                    hits: 9,
                    hit_times_sec: vec![5.0, 10.0, 15.0],
                    zero_share: 0.45,
                    control_share: 0.12,
                    resampled_to_hz: Some(44_100),
                }),
            },
            lame_lowpass_hz: None,
        },
    );
    assert_eq!(res.verdict, QualityVerdict::Suspect, "{res:?}");
    assert!(
        res.reason.contains("44.1 kHz") && res.reason.contains("resampled to 96 kHz"),
        "{res:?}"
    );
}

#[test]
fn genuine_hires_masters_pass() {
    type Curve = fn(f32) -> f32;
    let ctx = Context {
        format: AudioFormat::Flac,
        sample_rate: 96_000,
        bitrate_kbps: None,
        frame_grid: FrameGridCheck::NotRun,
        lame_lowpass_hz: None,
    };
    let cases: [(&str, Curve); 6] = [
        ("wideband pink", |f| {
            -45.0 - 3.0 * (f.max(1000.0) / 1000.0).log2()
        }),
        ("warm -12 dB/oct above 12 kHz", |f| {
            if f <= 12_000.0 {
                -50.0
            } else {
                -50.0 - 12.0 * (f / 12_000.0).log2()
            }
        }),
        ("steep -24 dB/oct analog above 15 kHz", |f| {
            if f <= 15_000.0 {
                -50.0
            } else {
                (-50.0 - 24.0 * (f / 15_000.0).log2()).max(-105.0)
            }
        }),
        ("vinyl rip with -90 dB hiss and 30 kHz resonance", |f| {
            let base = if f <= 10_000.0 {
                -50.0
            } else {
                (-50.0 - 18.0 * (f / 10_000.0).log2()).max(-90.0)
            };
            let bump = 10.0 * (-((f - 30_000.0) / 3500.0).powi(2)).exp();
            base + bump
        }),
        ("soft 24 kHz mastering filter", |f| {
            if f <= 24_000.0 {
                -55.0
            } else {
                -55.0 - 18.0 * (f / 24_000.0).log2()
            }
        }),
        ("30 kHz band-limited hi-res master", |f| {
            if f <= 30_000.0 {
                -55.0 - 4.0 * (f.max(1000.0) / 1000.0).log2()
            } else {
                -108.0
            }
        }),
    ];
    for (name, mean) in cases {
        let s = summary_at(96_000, mean, |f| mean(f) + 12.0);
        let res = judge(&s, &ctx);
        assert_eq!(res.verdict, QualityVerdict::Pass, "{name}: {res:?}");
    }
}

#[test]
fn lossy_cross_codec_and_dual_window_frame_grids_are_suspect() {
    let full = summary(|f| -50.0 - f / 4000.0);
    let grid = |codec| FrameGridCheck::Searched {
        segments: 12,
        strongest: Some(FrameGrid {
            codec,
            phase: 64,
            hits: 10,
            hit_times_sec: vec![5.0, 10.0, 15.0],
            zero_share: 0.42,
            control_share: 0.14,
            resampled_to_hz: None,
        }),
    };
    let aac_in_mp3 = judge(
        &full,
        &Context {
            format: AudioFormat::Mp3,
            sample_rate: 44_100,
            bitrate_kbps: Some(320),
            frame_grid: grid(LossyCodec::Aac),
            lame_lowpass_hz: Some(20_500),
        },
    );
    assert_eq!(aac_in_mp3.verdict, QualityVerdict::Suspect);
    assert!(
        aac_in_mp3.reason.contains("AAC frame grid")
            && aac_in_mp3.reason.contains("re-encoded from an AAC"),
        "{aac_in_mp3:?}"
    );

    let mp3_in_aac = judge(
        &full,
        &Context {
            format: AudioFormat::Aac,
            sample_rate: 44_100,
            bitrate_kbps: Some(256),
            frame_grid: grid(LossyCodec::Mp3),
            lame_lowpass_hz: None,
        },
    );
    assert_eq!(mp3_in_aac.verdict, QualityVerdict::Suspect);
    assert!(mp3_in_aac.reason.contains("MP3 frame grid"));

    let dual_aac = judge(
        &full,
        &Context {
            format: AudioFormat::Aac,
            sample_rate: 44_100,
            bitrate_kbps: Some(256),
            frame_grid: grid(LossyCodec::Aac),
            lame_lowpass_hz: None,
        },
    );
    assert_eq!(dual_aac.verdict, QualityVerdict::Suspect);
    assert!(dual_aac.reason.contains("Both sine and KBD AAC"));
}

#[test]
fn lossy_opus_edge_in_48khz_aac_and_mp3_is_flagged() {
    let opus_18db = summary_at(
        48_000,
        |f| if f < 20_000.0 { -50.0 } else { -68.0 },
        |f| if f < 20_000.0 { -40.0 } else { -62.0 },
    );
    for (format, kbps) in [(AudioFormat::Aac, 256), (AudioFormat::Mp3, 256)] {
        let res = judge(
            &opus_18db,
            &Context {
                format,
                sample_rate: 48_000,
                bitrate_kbps: Some(kbps),
                frame_grid: FrameGridCheck::NotRun,
                lame_lowpass_hz: None,
            },
        );
        assert_eq!(res.verdict, QualityVerdict::Suspect, "{format:?}: {res:?}");
        assert!(res.reason.contains("re-encoded from Opus"), "{res:?}");
    }
    // Moderate step (13.5 dB) stays Warning.
    let opus_13db = summary_at(
        48_000,
        |f| if f < 20_000.0 { -50.0 } else { -63.5 },
        |f| if f < 20_000.0 { -40.0 } else { -58.0 },
    );
    let warn = judge(
        &opus_13db,
        &Context {
            format: AudioFormat::Aac,
            sample_rate: 48_000,
            bitrate_kbps: Some(256),
            frame_grid: FrameGridCheck::NotRun,
            lame_lowpass_hz: None,
        },
    );
    assert_eq!(warn.verdict, QualityVerdict::Warning, "{warn:?}");

    // Honest 48 kHz 320 kbps MP3 drops > 40 dB at 20.5 kHz, so not Opus.
    let honest_320 = summary_at(
        48_000,
        |f| if f < 20_500.0 { -50.0 } else { -115.0 },
        |f| if f < 20_500.0 { -40.0 } else { -110.0 },
    );
    let pass = judge(
        &honest_320,
        &Context {
            format: AudioFormat::Mp3,
            sample_rate: 48_000,
            bitrate_kbps: Some(320),
            frame_grid: FrameGridCheck::NotRun,
            lame_lowpass_hz: Some(20_500),
        },
    );
    assert_eq!(pass.verdict, QualityVerdict::Pass, "{pass:?}");
}

#[test]
fn lossy_reencode_two_step_shelf_above_17khz_is_flagged() {
    // 192 kbps MP3 re-encoded at 320 kbps: 16 dB inner step at 18.4 kHz
    // onto a flat shelf (-68 dB) up to the 320 kbps outer wall at 20.4 kHz
    // (-115 dB). `find_wall` lands on 20.4 kHz and
    // `reencode_step_above_shelf` pulls the cutoff back to 18.4 kHz.
    let s = summary(|f| match f {
        f if f < 18_400.0 => -52.0,
        f if f < 20_400.0 => -68.0,
        _ => -115.0,
    });
    let res = judge(
        &s,
        &Context {
            format: AudioFormat::Mp3,
            sample_rate: 44_100,
            bitrate_kbps: Some(320),
            frame_grid: FrameGridCheck::NotRun,
            lame_lowpass_hz: Some(20_500),
        },
    );
    assert!(
        matches!(
            res.verdict,
            QualityVerdict::Warning | QualityVerdict::Suspect
        ),
        "{res:?}"
    );
    let cutoff = res.cutoff_hz.expect("cutoff");
    assert!((cutoff - 18_400.0).abs() <= 150.0, "{res:?}");
    let wall = res.features.wall.expect("wall");
    assert!(
        (wall.drop_db - 16.0).abs() <= 2.0,
        "inner step drop should be ~16 dB, not outer wall: {wall:?}"
    );
}

#[test]
fn lame_lowpass_raises_expected_cutoff_for_v0_and_never_lowers_it() {
    // 18.6 kHz wall inside a 256 kbps MP3: without a LAME header, expected
    // is 18.8 kHz (within warning margin -> Pass). With a V0 LAME header
    // declaring 22.1 kHz, expected rises to 19.6 kHz -> Warning.
    let s = summary(|f| if f < 18_600.0 { -50.0 } else { -115.0 });
    let without = judge(
        &s,
        &Context {
            format: AudioFormat::Mp3,
            sample_rate: 44_100,
            bitrate_kbps: Some(256),
            frame_grid: FrameGridCheck::NotRun,
            lame_lowpass_hz: None,
        },
    );
    assert_eq!(without.verdict, QualityVerdict::Pass, "{without:?}");
    let with_v0 = judge(
        &s,
        &Context {
            format: AudioFormat::Mp3,
            sample_rate: 44_100,
            bitrate_kbps: Some(256),
            frame_grid: FrameGridCheck::NotRun,
            lame_lowpass_hz: Some(22_100),
        },
    );
    assert_eq!(with_v0.verdict, QualityVerdict::Warning, "{with_v0:?}");

    // A 320 kbps MP3 declaring a 15.6 kHz LAME lowpass (such as a 32 kHz
    // re-encode of a 96 kbps MP3) must NOT lower expected below 19.5 kHz.
    let s_low = summary(|f| if f < 15_000.0 { -50.0 } else { -115.0 });
    let still_suspect = judge(
        &s_low,
        &Context {
            format: AudioFormat::Mp3,
            sample_rate: 44_100,
            bitrate_kbps: Some(320),
            frame_grid: FrameGridCheck::NotRun,
            lame_lowpass_hz: Some(15_600),
        },
    );
    assert_eq!(
        still_suspect.verdict,
        QualityVerdict::Suspect,
        "{still_suspect:?}"
    );
}

#[test]
fn lossy_flat_splatter_floor_does_not_suppress_wall() {
    // 17.8 kHz hard wall inside a V0 MP3 (expected 19.6 kHz) onto a
    // dead-flat -92 dB clipping-splatter floor whose peak-hold sits 16 dB
    // above it (-76 dB). The flat splatter must not downgrade Suspect.
    let s = summary_at(
        44_100,
        |f| if f < 17_800.0 { -50.0 } else { -92.0 },
        |f| if f < 17_800.0 { -40.0 } else { -76.0 },
    );
    let res = judge(
        &s,
        &Context {
            format: AudioFormat::Mp3,
            sample_rate: 44_100,
            bitrate_kbps: Some(256),
            frame_grid: FrameGridCheck::NotRun,
            lame_lowpass_hz: Some(22_100),
        },
    );
    assert_eq!(res.verdict, QualityVerdict::Suspect, "{res:?}");
}

#[test]
fn pre_rolled_off_dark_mp3_is_inconclusive_while_real_128k_upscale_stays_suspect() {
    // Honest 320 kbps MP3 of material low-passed at 12 kHz (rolls off at
    // ~60 dB/oct to -85 dB at 16 kHz before LAME's ATH cuts the tail).
    let dark = summary(|f| {
        if f <= 12_000.0 {
            -45.0
        } else if f < 16_500.0 {
            -45.0 - 85.0 * (f / 12_000.0).log2()
        } else {
            -120.0
        }
    });
    for kbps in [256, 320] {
        let res = judge(
            &dark,
            &Context {
                format: AudioFormat::Mp3,
                sample_rate: 44_100,
                bitrate_kbps: Some(kbps),
                frame_grid: FrameGridCheck::NotRun,
                lame_lowpass_hz: Some(20_500),
            },
        );
        assert_eq!(res.verdict, QualityVerdict::Inconclusive, "{kbps}: {res:?}");
    }

    // Real 128 -> 320 kbps MP3 stays bright up to 15.8 kHz and then drops.
    let fake = summary(|f| if f < 15_800.0 { -50.0 } else { -120.0 });
    let res = judge(
        &fake,
        &Context {
            format: AudioFormat::Mp3,
            sample_rate: 44_100,
            bitrate_kbps: Some(320),
            frame_grid: FrameGridCheck::NotRun,
            lame_lowpass_hz: Some(20_500),
        },
    );
    assert_eq!(res.verdict, QualityVerdict::Suspect, "{res:?}");
}

#[test]
fn hires_88_2_and_192_khz_upsamples_and_genuine_masters_are_judged_and_skip_opus_edge() {
    for rate in [88_200, 192_000] {
        let ctx = Context {
            format: AudioFormat::Flac,
            sample_rate: rate,
            bitrate_kbps: None,
            frame_grid: FrameGridCheck::NotRun,
            lame_lowpass_hz: None,
        };
        // CD-rate audio upsampled onto flat ultrasonic splatter with a
        // 20 kHz step: must be Suspect and must NOT expose opus_edge.
        let upsampled = summary_at(
            rate,
            |f| if f < 20_000.0 { -55.0 } else { -80.0 },
            |f| if f < 20_000.0 { -45.0 } else { -70.0 },
        );
        let res_up = judge(&upsampled, &ctx);
        assert_eq!(
            res_up.verdict,
            QualityVerdict::Suspect,
            "{rate}: {res_up:?}"
        );
        assert!(
            res_up.features.opus_edge.is_none(),
            "hi-res {rate} Hz must not populate opus_edge: {res_up:?}"
        );

        // Genuine hi-res master with real ultrasonic rolloff passes.
        let genuine = summary_at(
            rate,
            |f| -48.0 - 4.0 * (f.max(1000.0) / 1000.0).log2(),
            |f| -36.0 - 4.0 * (f.max(1000.0) / 1000.0).log2(),
        );
        let res_ok = judge(&genuine, &ctx);
        assert_eq!(res_ok.verdict, QualityVerdict::Pass, "{rate}: {res_ok:?}");
        assert!(res_ok.features.opus_edge.is_none());
    }
}
