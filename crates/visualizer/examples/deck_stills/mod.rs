//! `capture --deck PRESET`: stills and GPU time of the deck view, with the
//! controls the audio engine would set at each bar. Text labels are the
//! page's, so the stills have none.
//!
//! `capture --deck eq_blend --bar=-4,1 [--size 1252x560] [--captions] [--colors=BG,A,B] [--out FILE.png]`
//! `capture --deck loop_roll --bench [--size 2560x1440]`

use std::path::PathBuf;
use std::sync::Arc;

use overtone_audio::double::{DeckMotion, DeckTimeline, DoubleDeckAudio, DoubleSession, LiveMix};
use overtone_model::{DoubleLiveControls, DoubleTransitionConfig, DoubleTransitionPreset};
use overtone_visualizer::clock::GpuClock;
use overtone_visualizer::deck::{DeckColors, DeckPainter};

use super::{FORMAT, Target, shared, wait, write_sheet};

/// A bar at 128 BPM, and the bar Drop 0 is on.
const BAR_FRAMES: usize = 90_000;
const DROP_BAR: usize = 16;
const FRAMES: usize = 240;

struct Args {
    preset: DoubleTransitionPreset,
    bars: Vec<f64>,
    size: (u32, u32),
    out: PathBuf,
    bench: bool,
    /// Keeps room for captions, as the page asks.
    captions: bool,
    /// The theme's background and deck colors, as `rrggbb`.
    colors: DeckColors,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut parsed = Args {
        preset: DoubleTransitionPreset::EqBlend,
        bars: vec![0.0],
        size: (1252, 560),
        out: std::env::temp_dir().join("overtone-visualizer/deck.png"),
        bench: false,
        captions: false,
        colors: DeckColors::default(),
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (flag, mut inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(flag, value)| (flag, Some(value)));
        if flag == "--bench" {
            parsed.bench = true;
            continue;
        }
        if flag == "--captions" {
            parsed.captions = true;
            continue;
        }
        let value = inline
            .take()
            .or_else(|| args.next().map(String::as_str))
            .ok_or_else(|| format!("{flag} needs a value"))?;
        let bad = || format!("{flag}: cannot read {value:?}");
        match flag {
            "--deck" => {
                parsed.preset =
                    serde_json::from_value(serde_json::Value::from(value)).map_err(|_| bad())?;
            }
            "--bar" => {
                parsed.bars = value
                    .split(',')
                    .map(|bar| bar.trim().parse().ok())
                    .collect::<Option<_>>()
                    .ok_or_else(bad)?;
            }
            "--size" => {
                let (w, h) = value.split_once('x').ok_or_else(bad)?;
                parsed.size = (w.parse().map_err(|_| bad())?, h.parse().map_err(|_| bad())?);
            }
            "--colors" => {
                let colors: Vec<[u8; 3]> = value
                    .split(',')
                    .map(|hex| {
                        let n = u32::from_str_radix(hex, 16).ok()?;
                        let [_, r, g, b] = n.to_be_bytes();
                        Some([r, g, b])
                    })
                    .collect::<Option<_>>()
                    .ok_or_else(bad)?;
                let [background, deck_a, deck_b] = colors[..] else {
                    return Err(bad());
                };
                parsed.colors = DeckColors {
                    background,
                    deck_a,
                    deck_b,
                };
            }
            "--out" => parsed.out = PathBuf::from(value),
            _ => return Err(format!("unknown option {flag}")),
        }
    }
    Ok(parsed)
}

pub fn run(args: &[String]) -> Result<(), String> {
    let args = parse(args)?;
    let deck = || DoubleDeckAudio {
        samples: Arc::new(Vec::new()),
        anchor_frame: DROP_BAR * BAR_FRAMES,
        trim_gain: 1.0,
        vocal_curve: Arc::new(Vec::new()),
    };
    let timeline = DeckTimeline::of(&DoubleSession {
        sample_rate: 48_000,
        timeline_frames: 48 * BAR_FRAMES,
        drop_frame: DROP_BAR * BAR_FRAMES,
        bar_frames: BAR_FRAMES,
        curve_step_frames: 4_800,
        tempo_ratio_b: 1.024,
        deck_a: deck(),
        deck_b: deck(),
        initial_controls: DoubleLiveControls::default(),
    });
    let controls = DoubleLiveControls {
        transition: DoubleTransitionConfig::for_preset(args.preset),
        ..DoubleLiveControls::default()
    };
    let pose = |bar: f64| {
        let seconds = (DROP_BAR as f64 + bar) * BAR_FRAMES as f64 / 48_000.0;
        timeline.pose(
            &LiveMix::resolve(controls, 16, 32),
            seconds,
            DeckMotion::Full,
        )
    };

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let (_adapter, device, queue) = shared::gpu(None, &instance);
    let target = Target::new(&device, args.size.0, args.size.1);
    let mut painter = DeckPainter::new(&device, FORMAT);
    painter.set_captions(args.captions);
    let draw = |encoder: &mut wgpu::CommandEncoder, bar: f64| {
        painter.draw(
            &queue,
            encoder,
            &target.view,
            args.size,
            &pose(bar),
            args.colors,
        );
    };
    let encoder = || device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());

    if args.bench {
        let mut clock = GpuClock::new(&device, &queue).ok_or("this GPU cannot time frames")?;
        let mut work = Vec::new();
        // One at a time, as the app draws: a frame a sixtieth of a second on.
        for frame in 0..FRAMES {
            let mut encoder = encoder();
            work.extend(clock.read(&device));
            clock.start(&mut encoder);
            draw(&mut encoder, args.bars[0] + frame as f64 / 60.0 / 1.875);
            clock.stop(&mut encoder, &target.view);
            queue.submit([encoder.finish()]);
            clock.submitted(&queue);
            wait(&device, None);
        }
        work.sort_by(f32::total_cmp);
        let at = |i: usize| work.get(i).copied().unwrap_or(f32::NAN) * 1000.0;
        println!(
            "GPU time at {}x{}: {:.2} ms in the fastest tenth of {} frames, {:.2} ms in the middle, {:.2} ms in the slowest",
            args.size.0,
            args.size.1,
            at(work.len() / 10),
            work.len(),
            at(work.len() / 2),
            at(work.len().saturating_sub(1)),
        );
        return Ok(());
    }

    let mut cells = Vec::new();
    for &bar in &args.bars {
        let mut encoder = encoder();
        draw(&mut encoder, bar);
        target.copy_to_buffer(&mut encoder);
        queue.submit([encoder.finish()]);
        cells.push(target.read_rgb(&device));
    }
    write_sheet(&args.out, &cells, 1, args.size)?;
    println!("wrote {}", args.out.display());
    Ok(())
}
