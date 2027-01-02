//! Golden-image tests: every visualizer, and every transition, drawn from a
//! scripted piece of music and compared with a small stored picture.
//!
//! The pictures live in `crates/visualizer/golden/`, are recorded on Apple
//! Silicon Metal, and are small (160 x 96 cells) to keep the repository light.
//! A test skips itself where there is no GPU, no Metal, or only a software
//! renderer, since other GPUs round differently.
//!
//! Regenerate them after an intended change with
//! `OVERTONE_GOLDEN=update cargo test -p overtone-visualizer golden`, then
//! look at the pictures before you commit them. `OVERTONE_GOLDEN=skip` skips
//! the tests. A failing comparison writes what it drew to
//! `$TMPDIR/overtone-golden/<name>.png` next to a `<name>.diff.png`.
//!
//! The script is a made-up 128 BPM track: a groove, a four-second build that
//! goes quiet just before the drop, and the drop at 8 s. It has no audio in
//! it, only the numbers a frame carries, so it needs no decoder or models.

// Pixel and sample counts are small, so these casts cannot lose anything that
// matters.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    clippy::many_single_char_names,
    clippy::float_cmp
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use overtone_model::{BeatStructure, SectionKind, TrackId, TrackSection};

use super::{Sink, Stage, Switch, connect};
use crate::frame::{DECON_BANDS, Frame, PARTIALS, SPECTRUM_BINS, WAVEFORM_SAMPLES};
use crate::music::Conductor;
use crate::pace::Level;
use crate::{Visualizer, VisualizerKind};

const FPS: f64 = 60.0;
const STEP: f32 = 1.0 / 60.0;
/// One beat of the script at 128 BPM.
const BEAT: f64 = 60.0 / 128.0;
const LENGTH: f64 = 12.0;
/// Where the script's drop lands.
const DROP: f64 = 8.0;

/// Size of one cell of a visualizer's sheet.
const CELL: (u32, u32) = (160, 96);
/// Size of one cell of the transitions' sheet.
const SMALL: (u32, u32) = (80, 48);

/// What each visualizer is shown at: a steady groove, the top of the build,
/// the first moments of the drop, and the drop's tail.
const MOMENTS: [f64; 4] = [3.0, 7.4, 8.25, 11.5];

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("golden")
}

fn updating() -> bool {
    std::env::var("OVERTONE_GOLDEN").is_ok_and(|v| v == "update")
}

fn skipped() -> bool {
    std::env::var("OVERTONE_GOLDEN").is_ok_and(|v| v == "skip")
}

// ---------------------------------------------------------------------------
// The script

fn gauss(x: f64, centre: f64, width: f64) -> f32 {
    (-((x - centre) / width).powi(2)).exp() as f32
}

/// The audio frame at `step` (a 1/60 s step from time 0), and whether the step
/// starts a beat.
fn frame_at(step: u64) -> Frame {
    let t = step as f64 / FPS;
    let beat = (t / BEAT).floor();
    let onset = step == 0 || ((step - 1) as f64 / FPS / BEAT).floor() != beat;
    let since = t - beat * BEAT;
    let in_bar = (beat as u64) % 4;

    // How full the music is: low in the intro, climbing through the build, a
    // vacuum just before the drop, then full.
    let (fullness, kick_on, bass_on) = if t < 4.0 {
        (0.45, true, 0.25)
    } else if t < DROP - 0.5 {
        let rise = (t - 4.0) / 3.5;
        (0.55 + 0.35 * rise, true, 0.3 + 0.2 * rise)
    } else if t < DROP {
        (0.2, false, 0.0)
    } else {
        (1.0, true, 1.0)
    };
    let kick_env = if kick_on {
        (-since * 9.0).exp() as f32
    } else {
        0.0
    };
    let snare_env = if in_bar % 2 == 1 && t >= 4.0 {
        (-since * 12.0).exp() as f32
    } else {
        0.0
    };
    // Off-beat hats.
    let hat_phase = (since / (BEAT / 2.0)).fract();
    let hat_env = (-hat_phase * 20.0).exp() as f32 * (0.4 + 0.6 * fullness as f32);

    let sub_bass = (bass_on as f32 * 0.8 + kick_env * 0.2).min(1.0);
    let bass = (bass_on as f32 * 0.7 + kick_env * 0.3).min(1.0);
    let mids = (fullness as f32 * 0.5 + snare_env * 0.3).min(1.0);
    let highs = (fullness as f32 * 0.25 + hat_env * 0.35).min(1.0);

    let mut frame = Frame {
        playing: true,
        position: t as f32,
        duration: LENGTH as f32,
        sub_bass,
        bass,
        mids,
        highs,
        kick_hit: if onset && kick_on { 1.0 } else { 0.0 },
        snare_hit: if onset && snare_env > 0.5 { 0.9 } else { 0.0 },
        hat_hit: if hat_phase < 0.04 { 0.7 } else { 0.0 },
        momentary_lufs: -14.0 + 6.0 * fullness as f32,
        short_term_lufs: -14.0 + 6.0 * fullness as f32,
        rms: [0.25 + 0.4 * fullness as f32; 2],
        peak: [0.4 + 0.5 * fullness as f32; 2],
        correlation: 0.8,
        onset_flux: kick_env * 0.6 + snare_env * 0.3,
        centroid: 0.2 + 0.3 * highs,
        kick: kick_env,
        hi_hat: hat_env,
        ..Frame::default()
    };
    for (i, level) in frame.spectrum.iter_mut().enumerate() {
        let x = i as f64;
        *level = (bass * gauss(x, 6.0, 8.0)
            + mids * 0.8 * gauss(x, 48.0, 22.0)
            + highs * 0.6 * gauss(x, 100.0, 20.0))
        .min(1.0);
    }
    debug_assert_eq!(frame.spectrum.len(), SPECTRUM_BINS);
    // Five sines, one per zone.
    let freqs = [55.0_f64, 150.0, 400.0, 1000.0, 2500.0];
    let amps = [sub_bass, bass, mids, mids * 0.7, highs];
    for (p, (&hz, &amp)) in freqs.iter().zip(&amps).enumerate().take(PARTIALS) {
        let phase = (std::f64::consts::TAU * hz * t).rem_euclid(std::f64::consts::TAU);
        frame.partials[p] = [(hz * 1024.0 / 48_000.0) as f32, amp * 0.5, phase as f32];
    }
    frame.bass_partial = [frame.partials[0][0], frame.partials[0][1]];
    // The waveform is 128 samples a 1/6000 s apart, as a decimated window.
    let bands = [
        (55.0_f64, sub_bass),
        (150.0, bass),
        (700.0, mids),
        (3500.0, highs),
    ];
    for j in 0..WAVEFORM_SAMPLES {
        let tau = t + j as f64 / 6000.0;
        let mut total = 0.0;
        for (b, &(hz, amp)) in bands.iter().enumerate().take(DECON_BANDS) {
            let w = amp * 0.4 * (std::f64::consts::TAU * hz * tau).sin() as f32;
            frame.band_waves[b][j] = w;
            total += w;
        }
        frame.waveform[j] = total;
    }
    frame
}

fn structure() -> BeatStructure {
    let beats: Vec<f32> = (0..((LENGTH / BEAT) as usize + 4))
        .map(|i| (i as f64 * BEAT) as f32)
        .collect();
    let downbeats = beats.iter().copied().step_by(4).collect();
    let phrase_boundaries = vec![0.0, (8.0 * BEAT * 4.0) as f32];
    BeatStructure {
        bpm: 128.0,
        beats,
        downbeats,
        phrase_boundaries,
        sections: vec![
            TrackSection {
                start_sec: 0.0,
                end_sec: 4.0,
                kind: SectionKind::Intro,
                energy: 0.3,
            },
            TrackSection {
                start_sec: 4.0,
                end_sec: DROP as f32,
                kind: SectionKind::Buildup,
                energy: 0.6,
            },
            TrackSection {
                start_sec: DROP as f32,
                end_sec: LENGTH as f32,
                kind: SectionKind::Drop,
                energy: 1.0,
            },
        ],
        duration_sec: LENGTH as f32,
        model_used: "golden-script".to_owned(),
        grid_review: None,
    }
}

/// The scripted music, stepped as the app's conductor steps it.
struct Script {
    conductor: Conductor,
    step: u64,
}

impl Script {
    fn new() -> Self {
        let mut conductor = Conductor::default();
        conductor.set_track(Some(TrackId(0)));
        conductor.set_beats(Some(Box::new(structure())));
        Self { conductor, step: 0 }
    }

    /// Runs the next 1/60 s and hands the moment to `then`.
    fn next<R>(&mut self, then: impl FnOnce(&crate::music::Moment) -> R) -> R {
        let frame = frame_at(self.step);
        let beat = self.conductor.step(STEP, &frame);
        self.step += 1;
        then(&self.conductor.moment(&frame, &beat))
    }
}

// ---------------------------------------------------------------------------
// Pictures

/// An 8-bit RGB picture.
struct Picture {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

/// Cells side by side, left to right then top to bottom, `cols` to a row.
fn sheet(cells: &[Picture], cols: usize) -> Picture {
    let (cw, ch) = (cells[0].width as usize, cells[0].height as usize);
    let rows = cells.len().div_ceil(cols);
    let width = cols.min(cells.len()) * cw;
    let mut rgb = vec![0; width * rows * ch * 3];
    for (i, cell) in cells.iter().enumerate() {
        let (col, row) = (i % cols, i / cols);
        for y in 0..ch {
            let to = ((row * ch + y) * width + col * cw) * 3;
            rgb[to..to + cw * 3].copy_from_slice(&cell.rgb[y * cw * 3..(y + 1) * cw * 3]);
        }
    }
    Picture {
        width: width as u32,
        height: (rows * ch) as u32,
        rgb,
    }
}

fn write_png(path: &Path, picture: &Picture) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut encoder = png::Encoder::new(file, picture.width, picture.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&picture.rgb))
        .unwrap();
}

fn read_png(path: &Path) -> Option<Picture> {
    let file = std::fs::File::open(path).ok()?;
    let mut reader = png::Decoder::new(std::io::BufReader::new(file))
        .read_info()
        .ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    assert_eq!(info.color_type, png::ColorType::Rgb, "{}", path.display());
    buffer.truncate(info.buffer_size());
    Some(Picture {
        width: info.width,
        height: info.height,
        rgb: buffer,
    })
}

// ---------------------------------------------------------------------------
// Comparing

/// How far one picture is from another.
#[derive(Debug, Clone, Copy)]
struct Distance {
    /// Peak signal to noise ratio over all channels, in dB; infinite when the
    /// pictures are the same.
    psnr: f64,
    /// Mean structural similarity of the luma, 1 when the same.
    ssim: f64,
    /// The largest difference in any channel, of 255.
    max: u8,
    /// Share of channel values that differ at all.
    changed: f64,
}

fn luma(picture: &Picture) -> Vec<f64> {
    picture
        .rgb
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| 0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]))
        .collect()
}

/// Mean SSIM over 8 x 8 windows, 4 apart, on the luma (Wang et al., 2004,
/// with a flat window).
fn ssim(a: &Picture, b: &Picture) -> f64 {
    const C1: f64 = (0.01 * 255.0) * (0.01 * 255.0);
    const C2: f64 = (0.03 * 255.0) * (0.03 * 255.0);
    let (la, lb) = (luma(a), luma(b));
    let (w, h) = (a.width as usize, a.height as usize);
    let (mut total, mut windows) = (0.0, 0_u32);
    let mut y = 0;
    while y + 8 <= h {
        let mut x = 0;
        while x + 8 <= w {
            let (mut sa, mut sb, mut saa, mut sbb, mut sab) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for dy in 0..8 {
                for dx in 0..8 {
                    let i = (y + dy) * w + x + dx;
                    let (p, q) = (la[i], lb[i]);
                    sa += p;
                    sb += q;
                    saa += p * p;
                    sbb += q * q;
                    sab += p * q;
                }
            }
            let n = 64.0;
            let (ma, mb) = (sa / n, sb / n);
            let (va, vb, cov) = (saa / n - ma * ma, sbb / n - mb * mb, sab / n - ma * mb);
            total += ((2.0 * ma * mb + C1) * (2.0 * cov + C2))
                / ((ma * ma + mb * mb + C1) * (va + vb + C2));
            windows += 1;
            x += 4;
        }
        y += 4;
    }
    total / f64::from(windows)
}

fn distance(a: &Picture, b: &Picture) -> Distance {
    assert_eq!((a.width, a.height), (b.width, b.height), "sizes differ");
    let mut squares = 0.0;
    let (mut max, mut changed) = (0_u8, 0_usize);
    for (p, q) in a.rgb.iter().zip(&b.rgb) {
        let d = p.abs_diff(*q);
        squares += f64::from(d) * f64::from(d);
        max = max.max(d);
        changed += usize::from(d != 0);
    }
    let mse = squares / a.rgb.len() as f64;
    Distance {
        psnr: if mse == 0.0 {
            f64::INFINITY
        } else {
            10.0 * (255.0_f64 * 255.0 / mse).log10()
        },
        ssim: ssim(a, b),
        max,
        changed: changed as f64 / a.rgb.len() as f64,
    }
}

/// Least PSNR, in dB, and SSIM that still count as the same picture. Two runs
/// on one Mac are bit for bit the same, so these only have to absorb a GPU
/// driver or macOS update that rounds a little differently. Measured with
/// `sensitivity_report`: noise of 2 out of 255 on every value gives 42 dB and
/// SSIM 0.976 or better, which passes; one frame early or late gives 24 to 38
/// dB, and a 5% change in brightness gives 34 to 46 dB, which fail (see
/// engineering/decisions/golden-images.md).
const MIN_PSNR: f64 = 40.0;
const MIN_SSIM: f64 = 0.97;

/// Set on a virtual machine's GPU, such as a CI runner's, which rounds and
/// orders work differently from the Macs the goldens were recorded on: there
/// everything is still drawn, and the distances are printed, not judged.
static VIRTUAL: AtomicBool = AtomicBool::new(false);

/// Compares `picture` with the stored `name`, or stores it when updating.
fn check(name: &str, picture: &Picture) {
    let path = golden_dir().join(format!("{name}.png"));
    if updating() {
        write_png(&path, picture);
        eprintln!("golden: wrote {}", path.display());
        return;
    }
    let Some(stored) = read_png(&path) else {
        panic!(
            "no golden picture {}; record it with OVERTONE_GOLDEN=update",
            path.display()
        );
    };
    let d = distance(&stored, picture);
    eprintln!(
        "golden {name}: psnr {:.2} dB, ssim {:.5}, max {}, changed {:.4}",
        d.psnr, d.ssim, d.max, d.changed
    );
    if VIRTUAL.load(Ordering::Relaxed) {
        return;
    }
    if d.psnr < MIN_PSNR || d.ssim < MIN_SSIM {
        let out = std::env::temp_dir().join("overtone-golden");
        write_png(&out.join(format!("{name}.png")), picture);
        let diff = Picture {
            width: stored.width,
            height: stored.height,
            rgb: stored
                .rgb
                .iter()
                .zip(&picture.rgb)
                .map(|(a, b)| a.abs_diff(*b).saturating_mul(8))
                .collect(),
        };
        write_png(&out.join(format!("{name}.diff.png")), &diff);
        panic!(
            "{name} no longer matches its golden picture: {d:?}; what was drawn is in {}",
            out.display()
        );
    }
}

// ---------------------------------------------------------------------------
// Drawing

/// Whether this machine is one the goldens were recorded on.
fn recordable(adapter: &wgpu::Adapter) -> bool {
    let info = adapter.get_info();
    let ok = cfg!(target_os = "macos")
        && info.backend == wgpu::Backend::Metal
        && info.device_type != wgpu::DeviceType::Cpu;
    if !ok {
        eprintln!(
            "skipped: goldens are recorded on Metal hardware, this is {:?} {:?}",
            info.backend, info.device_type
        );
    }
    ok
}

const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    readback: wgpu::Buffer,
    row_bytes: u32,
    size: (u32, u32),
}

impl Target {
    fn new(device: &wgpu::Device, (width, height): (u32, u32)) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("golden target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TARGET_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let row_bytes = (width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        Self {
            view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            readback: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("golden readback"),
                size: u64::from(row_bytes) * u64::from(height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            texture,
            row_bytes,
            size: (width, height),
        }
    }

    fn copy(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.row_bytes),
                    rows_per_image: Some(self.size.1),
                },
            },
            wgpu::Extent3d {
                width: self.size.0,
                height: self.size.1,
                depth_or_array_layers: 1,
            },
        );
    }

    fn read(&self, device: &wgpu::Device) -> Picture {
        let (tx, rx) = std::sync::mpsc::channel();
        self.readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| {
                tx.send(r).ok();
            });
        device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .unwrap();
        rx.recv().unwrap().unwrap();
        let mapped = self.readback.slice(..).get_mapped_range().unwrap();
        let mut rgb = Vec::new();
        for row in mapped.chunks_exact(self.row_bytes as usize) {
            for pixel in row[..self.size.0 as usize * 4].as_chunks::<4>().0 {
                rgb.extend_from_slice(&pixel[..3]);
            }
        }
        drop(mapped);
        self.readback.unmap();
        Picture {
            width: self.size.0,
            height: self.size.1,
            rgb,
        }
    }
}

/// Every visualizer, built at the lighter golden-sheet quality.
fn build_golden(
    kind: VisualizerKind,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
) -> Box<dyn Visualizer> {
    use crate::{black_hole, fractal, ink, oscilloscope, particles, pulsar};
    match kind {
        VisualizerKind::Particles => Box::new(particles::Particles::new(
            device,
            queue,
            format,
            particles::Quality {
                particles: 150_000,
                grid: 40,
            },
        )),
        VisualizerKind::BlackHole => Box::new(black_hole::BlackHole::new(
            device,
            queue,
            format,
            black_hole::Quality {
                gas_side: 240,
                particles: 60_000,
            },
        )),
        VisualizerKind::Ink => Box::new(ink::Ink::new(
            device,
            queue,
            format,
            ink::Quality {
                grid: 96,
                detail: 2,
            },
        )),
        VisualizerKind::Oscilloscope => Box::new(oscilloscope::Oscilloscope::new(
            device,
            queue,
            format,
            oscilloscope::Quality { side: 480 },
        )),
        VisualizerKind::Fractal => Box::new(fractal::Fractal::new(device, queue, format)),
        VisualizerKind::Pulsar => Box::new(pulsar::Pulsar::new(
            device,
            queue,
            format,
            pulsar::Quality {
                particles: 60_000,
                fog_side: 160,
            },
        )),
    }
}

/// Draws `kind` through the script and returns the sheet of its moments.
fn draw_visualizer(
    kind: VisualizerKind,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: (u32, u32),
    late: u64,
) -> Picture {
    let target = Target::new(device, size);
    let mut visualizer = build_golden(kind, device, queue, TARGET_FORMAT);
    visualizer.resize(device, size.0, size.1);
    visualizer.set_look(0, true);
    visualizer.show();
    visualizer.set_level(device, Level::default(), FPS as f32);
    let mut script = Script::new();
    let mut cells = Vec::new();
    let mut pending = Vec::new();
    let last = (MOMENTS[MOMENTS.len() - 1] * FPS).round() as u64 + late;
    for step in 0..=last {
        let capture = MOMENTS
            .iter()
            .any(|m| (m * FPS).round() as u64 + late == step);
        script.next(|moment| visualizer.update(STEP, moment));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        visualizer.render(queue, &mut encoder, &target.view);
        if capture {
            target.copy(&mut encoder);
        }
        let index = queue.submit([encoder.finish()]);
        pending.extend(index);
        if pending.len() > 3 {
            let oldest = pending.remove(0);
            device
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(oldest),
                    timeout: None,
                })
                .unwrap();
        }
        if capture {
            cells.push(target.read(device));
        }
    }
    sheet(&cells, MOMENTS.len())
}

/// Takes the frames a stage shows, as BGRA.
#[derive(Default)]
struct Latest {
    frame: Mutex<Option<(Vec<u8>, u32, u32)>>,
}

struct Take(Arc<Latest>);

impl Sink for Take {
    fn ready(&self) -> bool {
        true
    }
    fn show(&self, pixels: Vec<u8>, width: u32, height: u32) {
        *self.0.frame.lock().unwrap() = Some((pixels, width, height));
    }
}

impl Latest {
    fn picture(&self) -> Picture {
        let (bgra, width, height) = self.frame.lock().unwrap().clone().expect("a frame");
        let rgb = bgra
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect();
        Picture { width, height, rgb }
    }
}

/// A clicked transition and one of Shuffle's, drawn at a quarter, half, and three quarters of its way
/// between two live visualizers.
fn draw_transitions(instance: &wgpu::Instance) -> Option<Picture> {
    let latest = Arc::new(Latest::default());
    let Ok(mut stage) = pollster::block_on(Stage::open_offscreen(
        instance,
        Box::new(Take(Arc::clone(&latest))),
    )) else {
        return None;
    };
    stage.resize(SMALL.0, SMALL.1);
    stage.transitions.build_now();
    stage.crowded = Some(false);
    let format = stage.format();
    let (device, queue) = (stage.device().clone(), stage.queue().clone());
    let mut visualizers = [
        build_golden(VisualizerKind::Pulsar, &device, &queue, format),
        build_golden(VisualizerKind::Oscilloscope, &device, &queue, format),
    ];
    for v in &mut visualizers {
        v.resize(&device, SMALL.0, SMALL.1);
        v.set_look(0, true);
        v.show();
    }
    let names = [
        VisualizerKind::Pulsar.snake_id(),
        VisualizerKind::Oscilloscope.snake_id(),
    ];
    let mut script = Script::new();
    // The music is well into the groove before anything switches.
    let mut now = Instant::now();
    let mut on = 0;
    stage.follow_at(names[on], now);
    for _ in 0..(3.0 * FPS) as usize {
        script.next(|moment| stage.draw_at(visualizers[on].as_mut(), STEP, moment, now));
        now += Duration::from_secs_f64(1.0 / FPS);
    }
    let mut cells = Vec::new();
    for shuffled in [false, true] {
        let (from, to) = (on, 1 - on);
        let beat = script.conductor.beat_at(script.step as f32 / FPS as f32);
        // A `leaving` visualizer and the arriving one are two entries of one
        // array, so split it.
        let (first, second) = visualizers.split_at_mut(1);
        let (old, new) = if from == 0 {
            (&mut first[0], &mut second[0])
        } else {
            (&mut second[0], &mut first[0])
        };
        stage.switch_at(
            old.as_mut(),
            names[to],
            Switch {
                shuffled,
                beat,
                live: true,
            },
            now,
        );
        let began = now;
        let duration = stage.transitions.duration().expect("a transition");
        let wanted = [1.0, 2.0, 3.0].map(|quarter| duration.mul_f64(quarter / 4.0));
        let mut next = 0;
        while now < began + duration + Duration::from_millis(80) {
            now += Duration::from_secs_f64(1.0 / FPS);
            script.next(|moment| {
                stage.draw_with_at(new.as_mut(), Some(old.as_mut()), STEP, moment, now);
            });
            if next < 3 && now - began >= wanted[next] {
                cells.push(latest.picture());
                next += 1;
            }
        }
        on = to;
        eprintln!("golden: a transition lasted {duration:?}");
    }
    Some(sheet(&cells, 3))
}

/// Opens the GPU for a test, or says why not.
fn gpu() -> Option<(wgpu::Instance, wgpu::Device, wgpu::Queue)> {
    if skipped() {
        eprintln!("skipped: OVERTONE_GOLDEN=skip");
        return None;
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok((adapter, device, queue)) = pollster::block_on(connect(&instance, None)) else {
        eprintln!("skipped: no GPU");
        return None;
    };
    let name = adapter.get_info().name;
    if name.contains("Paravirtual") {
        eprintln!("golden: {name} is a virtual GPU, so pictures are not judged");
        VIRTUAL.store(true, Ordering::Relaxed);
    }
    recordable(&adapter).then_some((instance, device, queue))
}

#[test]
fn every_visualizer_matches_its_golden_picture() {
    let _turn = super::tests::one_at_a_time();
    let Some((_instance, device, queue)) = gpu() else {
        return;
    };
    let mut failures = Vec::new();
    for kind in VisualizerKind::ALL {
        let name = kind.snake_id();
        let started = Instant::now();
        let picture = draw_visualizer(kind, &device, &queue, CELL, 0);
        eprintln!("golden: {name} drawn in {:.2?}", started.elapsed());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            check(&format!("visualizer-{name}"), &picture);
        }));
        if let Err(why) = result {
            failures.push(why.downcast_ref::<String>().cloned().unwrap_or_default());
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_transition_matches_its_golden_picture() {
    let _turn = super::tests::one_at_a_time();
    let Some((instance, device, _queue)) = gpu() else {
        return;
    };
    drop(device);
    let started = Instant::now();
    let Some(picture) = draw_transitions(&instance) else {
        eprintln!("skipped: no GPU");
        return;
    };
    eprintln!("golden: transitions drawn in {:.2?}", started.elapsed());
    check("transitions", &picture);
}

/// The deck view at rest, and with a loop rolling and controls mid-move.
#[test]
fn the_deck_view_matches_its_golden_picture() {
    use overtone_model::{DeckControl as C, DeckPose};

    use crate::deck::{DeckColors, DeckPainter};

    const SIZE: (u32, u32) = (500, 225);
    let _turn = super::tests::one_at_a_time();
    let Some((_instance, device, queue)) = gpu() else {
        return;
    };
    let mut rest = DeckPose::default();
    for channel in [&mut rest.a, &mut rest.b] {
        channel.value[C::Echo as usize] = -150.0;
        channel.value[C::Reverb as usize] = -150.0;
        channel.value[C::Crossfader as usize] = 0.5;
    }
    rest.a.value[C::Fader as usize] = 1.0;
    rest.b.value[C::Tempo as usize] = 0.3;
    let mut moving = rest;
    for (control, value) in [
        (C::Platter, 100.0),
        (C::Loop, 0.25),
        (C::Low, -150.0),
        (C::Filter, 90.0),
        (C::Echo, 20.0),
        (C::Fader, 0.4),
    ] {
        moving.a.value[control as usize] = value;
        moving.a.lit[control as usize] = 1.0;
    }
    moving.b.value[C::Mid as usize] = -30.0;
    moving.b.value[C::Fader as usize] = 0.7;
    moving.b.lit[C::Fader as usize] = 1.0;

    let painter = DeckPainter::new(&device, TARGET_FORMAT);
    let cells: Vec<_> = [rest, moving]
        .iter()
        .map(|pose| {
            let target = Target::new(&device, SIZE);
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            painter.draw(
                &queue,
                &mut encoder,
                &target.view,
                SIZE,
                pose,
                DeckColors::default(),
            );
            target.copy(&mut encoder);
            queue.submit([encoder.finish()]);
            target.read(&device)
        })
        .collect();
    check("deck", &sheet(&cells, 1));
}

/// Not a check: prints how far each kind of small change moves the metrics, to
/// choose `MIN_PSNR` and `MIN_SSIM` from. Run it with
/// `cargo test -p overtone-visualizer sensitivity -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn sensitivity_report() {
    let _turn = super::tests::one_at_a_time();
    let Some((_instance, device, queue)) = gpu() else {
        return;
    };
    let show = |what: &str, a: &Picture, b: &Picture| {
        let d = distance(a, b);
        eprintln!(
            "sense {what:<34} psnr {:>7.2} ssim {:.5} max {:>3} changed {:.4} ",
            d.psnr, d.ssim, d.max, d.changed
        );
    };
    for kind in VisualizerKind::ALL {
        let name = kind.snake_id();
        let golden = read_png(&golden_dir().join(format!("visualizer-{name}.png"))).unwrap();
        let again = draw_visualizer(kind, &device, &queue, CELL, 0);
        show(&format!("{name}: rerun"), &golden, &again);
        for late in [1, 3] {
            let moved = draw_visualizer(kind, &device, &queue, CELL, late);
            show(&format!("{name}: {late} frame(s) late"), &golden, &moved);
        }
        for (label, amount, every) in [
            ("+-1 on 10% of values", 1_u8, 10_usize),
            ("+-2 on every value", 2, 1),
        ] {
            let mut state = 12345_u32;
            let noisy = Picture {
                width: golden.width,
                height: golden.height,
                rgb: golden
                    .rgb
                    .iter()
                    .map(|v| {
                        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        if !((state >> 8) as usize).is_multiple_of(every) {
                            *v
                        } else if state & 1 == 0 {
                            v.saturating_add(amount)
                        } else {
                            v.saturating_sub(amount)
                        }
                    })
                    .collect(),
            };
            show(&format!("{name}: {label}"), &golden, &noisy);
        }
        let brighter = Picture {
            width: golden.width,
            height: golden.height,
            rgb: golden
                .rgb
                .iter()
                .map(|v| (f32::from(*v) * 1.05) as u8)
                .collect(),
        };
        show(&format!("{name}: 5% brighter"), &golden, &brighter);
    }
    // Different pictures altogether.
    let a = read_png(&golden_dir().join("visualizer-pulsar.png")).unwrap();
    let b = read_png(&golden_dir().join("visualizer-black_hole.png")).unwrap();
    show("pulsar against black_hole", &a, &b);
    let c = read_png(&golden_dir().join("visualizer-ink.png")).unwrap();
    show("pulsar against ink", &a, &c);
}

/// Not a check: writes every frame of switches between real visualizers, for a
/// person to look at. Each switch goes to `$TRANSITION_REEL/<n>-<from>-<to>/`
/// as raw RGB frames in one file, with its size in the name:
/// `TRANSITION_REEL=/tmp/reel cargo test --release -p overtone-visualizer reel -- --ignored`.
/// `TRANSITION_PAIRS=pulsar-ink,ink-fractal` picks the switches, and
/// `TRANSITION_SHUFFLE=1` makes them Shuffle's.
#[test]
#[ignore = "writes pictures for a person to look at"]
fn reel() {
    use std::io::Write;
    let Ok(folder) = std::env::var("TRANSITION_REEL") else {
        return;
    };
    let _turn = super::tests::one_at_a_time();
    // With this feature, shaders come from the files on disk, so a change to
    // one needs no build.
    #[cfg(feature = "hot-reload")]
    let _watcher = crate::reload::watch().unwrap();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let latest = Arc::new(Latest::default());
    let mut stage = pollster::block_on(Stage::open_offscreen(
        &instance,
        Box::new(Take(Arc::clone(&latest))),
    ))
    .unwrap();
    let size = (1280, 860);
    stage.resize(size.0, size.1);
    stage.transitions.build_now();
    stage.crowded = Some(false);
    let (device, queue, format) = (
        stage.device().clone(),
        stage.queue().clone(),
        stage.format(),
    );
    let shuffled = std::env::var("TRANSITION_SHUFFLE").is_ok();
    let pairs = std::env::var("TRANSITION_PAIRS").unwrap_or_else(|_| {
        "particles-black_hole,black_hole-pulsar,pulsar-ink,ink-fractal,fractal-oscilloscope,\
         oscilloscope-particles"
            .to_owned()
    });
    for (n, pair) in pairs.split(',').enumerate() {
        let (from, to) = pair.split_once('-').unwrap();
        let make = |name: &str| -> Box<dyn Visualizer> {
            let kind =
                VisualizerKind::from_id(name).unwrap_or_else(|| panic!("no visualizer {name}"));
            let mut made = kind.build(&device, &queue, format);
            made.resize(&device, size.0, size.1);
            made.set_look(n % made.looks(), true);
            made.show();
            made
        };
        let (mut old, mut new) = (make(from), make(to));
        let mut script = Script::new();
        let mut now = Instant::now();
        stage.follow_at(from, now);
        let mut out = std::io::BufWriter::new(
            std::fs::File::create(format!("{folder}/{n}-{from}-{to}.rgb")).unwrap(),
        );
        let mut keep = |latest: &Latest| out.write_all(&latest.picture().rgb).unwrap();
        // The new one has run before, as one you come back to has.
        for _ in 0..90 {
            stage.follow_at(to, now);
            script.next(|moment| stage.draw_at(new.as_mut(), STEP, moment, now));
        }
        stage.follow_at(from, now);
        for step in 0..150 {
            now += Duration::from_secs_f64(1.0 / FPS);
            script.next(|moment| stage.draw_at(old.as_mut(), STEP, moment, now));
            if step >= 120 {
                keep(&latest);
            }
        }
        let beat = script.conductor.beat_at(script.step as f32 / FPS as f32);
        let how = Switch {
            shuffled,
            beat,
            live: true,
        };
        stage.switch_at(old.as_mut(), to, how, now);
        new.show();
        let duration = stage.transitions.duration().unwrap();
        for _ in 0..(duration.as_secs_f64() * FPS) as usize + 40 {
            script.next(|moment| {
                stage.draw_with_at(new.as_mut(), Some(old.as_mut()), STEP, moment, now);
            });
            keep(&latest);
            now += Duration::from_secs_f64(1.0 / FPS);
        }
        eprintln!("reel: {pair} lasted {duration:?}");
    }
}
