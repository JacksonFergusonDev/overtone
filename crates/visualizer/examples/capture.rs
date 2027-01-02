//! Renders a visualizer offline, one fixed 1/60 s step at a time,
//! so a look can be reviewed and compared without playing anything.
//!
//! `capture <track> --at 41.3,41.8,42.4 [--scene particles|blackHole|ink|oscilloscope|fractal|pulsar] [--look 0] [--then LOOK@SECONDS,...] [--size 1500x1000] [--out sheet.png] [--cols 3] [--lead 8] [--particles N] [--grid N] [--detail N] [--steps STEP,STEP@SECONDS,...] [--music FILE.json] [--bench | --passes | --govern HZ]`
//!
//! `capture --deck PRESET` draws the deck view instead (`deck_stills`).
//!
//! `--watch` (needs `--features hot-reload`) draws again, and rewrites the
//! sheet, each time a `.wgsl` file changes. A shader that doesn't compile is
//! reported and the last sheet stays.
//!
//! `--steps 0,3@57.5` starts at quality step 0 and heads for step 3 at 57.5 s,
//! the way the app does when frames run late. `--govern HZ` draws as if for a
//! display with that refresh rate for a while and prints what the governor
//! decides; run `--bench` at the same time to give the GPU something else to do.
//!
//! `--frames FILE.bin --beats FILE.json` stands in for `<track>`: the bin
//! file is packed frames recorded at 60 fps from time 0, the json a
//! serialized beat structure. `--music FILE.json` gives the visualizer the
//! track's music map (a serialized `MusicMap`), as the app does, so the
//! instrument levels, sections, and palette work.

// Times and sample counts are small, non-negative numbers, so these casts
// cannot lose anything that matters.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

mod deck_stills;
mod shared;

use std::collections::VecDeque;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use overtone_audio::analysis::decode::Decoder;
use overtone_audio::visualizer::VisualizerDsp;
use overtone_model::{BeatStructure, MusicMap, TrackId};
use overtone_visualizer::clock::GpuClock;
use overtone_visualizer::frame::{DECON_BANDS, Frame, PARTIALS, SPECTRUM_BINS, WAVEFORM_SAMPLES};
use overtone_visualizer::music::Conductor;
use overtone_visualizer::pace::{Display, Level, NATIVE, Pace};
use shared::{Choice, Options, Scene};

const USAGE: &str = "usage: capture <track> --at T1,T2,... [--scene particles|blackHole|ink|oscilloscope|fractal|pulsar] [--look N] [--then LOOK@SECONDS,...] [--size WxH] [--out FILE.png] [--cols N] [--lead SECONDS] [--particles N] [--grid N] [--detail N] [--steps STEP,STEP@SECONDS,...] [--music FILE.json] [--bench | --passes | --govern HZ]
       capture --frames FILE.bin [--beats FILE.json] --at T1,T2,... (same options)";
const FPS: f64 = 60.0;
const STEP: f32 = 1.0 / 60.0;
/// Seconds of history the event detectors get before the first frame drawn.
const WARMUP: f64 = 20.0;
const BENCH_FRAMES: usize = 240;
/// How long `--govern` runs, in seconds.
const GOVERN: f64 = 60.0;
/// How many submissions may be queued on the GPU at once.
const IN_FLIGHT: usize = 3;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

enum Source {
    Track(PathBuf),
    Recorded {
        frames: PathBuf,
        beats: Option<PathBuf>,
    },
}

struct Args {
    source: Source,
    at: Vec<f64>,
    look: usize,
    /// Looks to change to, and when.
    then: Vec<(usize, f64)>,
    size: (u32, u32),
    out: PathBuf,
    cols: usize,
    lead: f64,
    scene: Choice,
    /// Quality steps to head for, and when.
    steps: Vec<(usize, f64)>,
    bench: bool,
    /// Time each pass of each frame (implies `--bench`).
    passes: bool,
    govern: Option<f32>,
    /// A serialized `MusicMap` for the track.
    music: Option<PathBuf>,
    /// Draw again whenever a shader file changes.
    watch: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut track = None;
    let (mut frames, mut beats) = (None, None);
    let mut at = Vec::new();
    let mut look = 0;
    let mut then = Vec::new();
    let mut size = (1500, 1000);
    let mut out = std::env::temp_dir().join("overtone-visualizer/sheet.png");
    let mut cols = 3;
    let mut lead = 8.0;
    let mut options = Options::default();
    let mut bench = false;
    let mut passes = false;
    let mut steps = Vec::new();
    let mut govern = None;
    let mut music = None;
    let mut watch = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--bench" {
            bench = true;
            continue;
        }
        if arg == "--watch" {
            watch = true;
            continue;
        }
        if arg == "--passes" {
            bench = true;
            passes = true;
            continue;
        }
        if arg == "-h" || arg == "--help" {
            return Err(String::new());
        }
        if !arg.starts_with("--") {
            if track.replace(PathBuf::from(arg)).is_some() {
                return Err("only one track is allowed".to_string());
            }
            continue;
        }
        let value = args.next().ok_or_else(|| format!("{arg} needs a value"))?;
        let bad = || format!("{arg}: cannot read {value:?}");
        match arg.as_str() {
            "--at" => {
                at = value
                    .split(',')
                    .map(|t| {
                        t.trim()
                            .parse::<f64>()
                            .ok()
                            .filter(|t| t.is_finite() && *t >= 0.0)
                    })
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(bad)?;
            }
            "--then" => {
                for change in value.split(',') {
                    let (look, time) = change.split_once('@').ok_or_else(bad)?;
                    then.push((
                        look.parse().map_err(|_| bad())?,
                        time.parse().map_err(|_| bad())?,
                    ));
                }
            }
            "--steps" => {
                steps = value
                    .split(',')
                    .map(|part| {
                        let (step, time) = part.split_once('@').unwrap_or((part, "0"));
                        let step = step.parse().ok().filter(|&step| step < NATIVE.len())?;
                        Some((step, time.parse().ok()?))
                    })
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(bad)?;
            }
            "--govern" => {
                govern = Some(
                    value
                        .parse()
                        .ok()
                        .filter(|&hz: &f32| hz >= 24.0)
                        .ok_or_else(bad)?,
                );
            }
            "--look" => look = value.parse().map_err(|_| bad())?,
            "--size" => {
                let (w, h) = value.split_once(['x', 'X']).ok_or_else(bad)?;
                size = (w.parse().map_err(|_| bad())?, h.parse().map_err(|_| bad())?);
            }
            "--out" => out = PathBuf::from(&value),
            "--cols" => cols = value.parse().map_err(|_| bad())?,
            "--lead" => {
                lead = value
                    .parse::<f64>()
                    .ok()
                    .filter(|l| l.is_finite() && *l >= 0.0)
                    .ok_or_else(bad)?;
            }
            "--frames" => frames = Some(PathBuf::from(&value)),
            "--beats" => beats = Some(PathBuf::from(&value)),
            "--music" => music = Some(PathBuf::from(&value)),
            _ if options.take(&arg, &value)? => {}
            _ => return Err(format!("unknown option {arg}")),
        }
    }
    let source = match (track, frames) {
        (Some(_), Some(_)) => return Err("give a track or --frames, not both".to_string()),
        (Some(track), None) => {
            if beats.is_some() {
                return Err("--beats goes with --frames".to_string());
            }
            if !track.is_file() {
                return Err(format!("{} is not a file", track.display()));
            }
            Source::Track(track)
        }
        (None, Some(frames)) => Source::Recorded { frames, beats },
        (None, None) => return Err("no track or --frames given".to_string()),
    };
    if at.is_empty() {
        return Err("--at is required, for example --at 41.3,41.8".to_string());
    }
    at.sort_by(f64::total_cmp);
    let scene = options.choice()?;
    let looks = scene.looks().len();
    if look >= looks {
        return Err(format!("--look must be below {looks}"));
    }
    if size.0 == 0 || size.1 == 0 || size.0 > 8192 || size.1 > 8192 {
        return Err("--size must be between 1x1 and 8192x8192".to_string());
    }
    if cols == 0 {
        return Err("--cols must be above zero".to_string());
    }
    Ok(Args {
        source,
        at,
        look,
        then,
        size,
        out,
        cols,
        lead,
        scene,
        steps,
        bench,
        passes,
        govern,
        music,
        watch,
    })
}

fn fail(message: &str) -> ! {
    eprintln!("error: {message}");
    std::process::exit(1);
}

/// Legacy binary frame layout used by recorded `.frames` files.
const RECORDED_VERSION: f32 = 5.0;
const RECORDED_HEADER_FLOATS: usize = 23;
const RECORDED_PARTIALS_START: usize =
    RECORDED_HEADER_FLOATS + SPECTRUM_BINS + WAVEFORM_SAMPLES + DECON_BANDS * WAVEFORM_SAMPLES;
const RECORDED_FRAME_BYTES: usize = (RECORDED_PARTIALS_START + PARTIALS * 3) * 4;

fn parse_recorded_frame(bytes: &[u8]) -> Option<Frame> {
    if bytes.len() != RECORDED_FRAME_BYTES {
        return None;
    }
    let at = |i: usize| {
        let value = f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap_or_default());
        if value.is_finite() { value } else { 0.0 }
    };
    if (at(0) - RECORDED_VERSION).abs() > f32::EPSILON {
        return None;
    }
    Some(Frame {
        playing: at(1) > 0.5,
        position: at(2),
        duration: at(3),
        sub_bass: at(9),
        bass: at(10),
        mids: at(11),
        highs: at(12),
        momentary_lufs: at(16),
        short_term_lufs: at(17),
        rms: [at(4), at(5)],
        peak: [at(6), at(7)],
        correlation: at(8),
        onset_flux: at(13),
        centroid: at(14),
        ended: at(15) > 0.5,
        kick: at(18),
        hi_hat: at(19),
        kick_hit: at(20),
        snare_hit: at(21),
        hat_hit: at(22),
        bass_partial: [at(RECORDED_PARTIALS_START), at(RECORDED_PARTIALS_START + 1)],
        partials: std::array::from_fn(|p| {
            std::array::from_fn(|k| at(RECORDED_PARTIALS_START + p * 3 + k))
        }),
        spectrum: std::array::from_fn(|i| at(RECORDED_HEADER_FLOATS + i)),
        waveform: std::array::from_fn(|i| at(RECORDED_HEADER_FLOATS + SPECTRUM_BINS + i)),
        band_waves: std::array::from_fn(|band| {
            let start = RECORDED_HEADER_FLOATS + SPECTRUM_BINS + WAVEFORM_SAMPLES * (band + 1);
            std::array::from_fn(|i| at(start + i))
        }),
    })
}

/// Produces one audio frame per 1/60 s step, in order.
trait FrameSource {
    fn next_frame(&mut self, step: u64) -> Result<Frame, String>;
}

struct Recorded {
    bytes: Vec<u8>,
    warned: bool,
}

impl FrameSource for Recorded {
    fn next_frame(&mut self, step: u64) -> Result<Frame, String> {
        let at = usize::try_from(step)
            .ok()
            .and_then(|step| step.checked_mul(RECORDED_FRAME_BYTES))
            .ok_or("frame index too large")?;
        let slice = self
            .bytes
            .get(at..at + RECORDED_FRAME_BYTES)
            .ok_or_else(|| {
                format!(
                    "the recording ends at {:.2} s",
                    self.bytes.len() as f64 / RECORDED_FRAME_BYTES as f64 / FPS
                )
            })?;
        Ok(parse_recorded_frame(slice).unwrap_or_else(|| {
            if !self.warned {
                eprintln!("warning: a frame has an unknown layout");
                self.warned = true;
            }
            Frame::default()
        }))
    }
}

/// Decodes only the audio each step needs and runs it through the same DSP
/// the player uses.
struct Decoded {
    decoder: Decoder,
    dsp: VisualizerDsp,
    rate: f64,
    duration: f64,
    /// Stereo samples decoded but not yet fed to the DSP.
    pending: VecDeque<f32>,
    /// Stereo frames fed to the DSP so far.
    fed: u64,
    finished: bool,
}

impl Decoded {
    fn open(path: &Path, from_sec: f64, fallback_duration: f64) -> Result<Self, String> {
        let mut decoder =
            Decoder::open(path).map_err(|err| format!("{}: {err}", path.display()))?;
        let info = decoder.info().clone();
        let rate = f64::from(info.sample_rate_hz);
        // Whole steps keep the DSP clock on the 1/60 s grid.
        let start_frame = (from_sec * FPS).round() / FPS * rate;
        if start_frame >= 1.0 {
            decoder
                .seek_to_frame(start_frame.round() as u64)
                .map_err(|err| format!("could not seek: {err}"))?;
        }
        Ok(Self {
            duration: info
                .frames_hint
                .map_or(fallback_duration, |frames| frames as f64 / rate),
            decoder,
            dsp: VisualizerDsp::new(info.sample_rate_hz),
            rate,
            pending: VecDeque::new(),
            fed: (start_frame.round() as u64),
            finished: false,
        })
    }

    fn refill(&mut self, want: usize) -> Result<(), String> {
        while self.pending.len() < want * 2 && !self.finished {
            let Some(block) = self
                .decoder
                .next_block()
                .map_err(|err| format!("decoding failed: {err}"))?
            else {
                self.finished = true;
                break;
            };
            let channels = block.channels.max(1);
            for frame in block.samples.chunks_exact(channels) {
                let left = frame[0];
                let right = if channels > 1 { frame[1] } else { left };
                self.pending.extend([left, right]);
            }
        }
        Ok(())
    }
}

impl FrameSource for Decoded {
    fn next_frame(&mut self, step: u64) -> Result<Frame, String> {
        // Round the running total so rates that don't divide by 60 stay in step.
        let target = ((step + 1) as f64 * self.rate / FPS).round() as u64;
        let want = target.saturating_sub(self.fed) as usize;
        self.refill(want)?;
        let mut samples = Vec::with_capacity(want * 2);
        for _ in 0..want * 2 {
            // Past the end of the file the music is silence.
            samples.push(self.pending.pop_front().unwrap_or(0.0));
        }
        self.fed = target;
        self.dsp.push_interleaved_stereo(&samples);
        Ok(self
            .dsp
            .compute_frame(true, step as f64 / FPS, self.duration, false))
    }
}

/// Keeps the GPU a few submissions ahead of the CPU, no more.
struct Pacer {
    pending: VecDeque<wgpu::SubmissionIndex>,
}

impl Pacer {
    fn submit(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: wgpu::CommandEncoder,
    ) {
        let index = queue.submit([encoder.finish()]);
        self.pending.extend(index);
        while self.pending.len() > IN_FLIGHT {
            if let Some(oldest) = self.pending.pop_front() {
                wait(device, Some(oldest));
            }
        }
    }
}

fn wait(device: &wgpu::Device, submission_index: Option<wgpu::SubmissionIndex>) {
    if let Err(err) = device.poll(wgpu::PollType::Wait {
        submission_index,
        timeout: None,
    }) {
        fail(&format!("waiting for the GPU failed: {err}"));
    }
}

struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    readback: wgpu::Buffer,
    width: u32,
    height: u32,
    row_bytes: u32,
}

impl Target {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("capture target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let row_bytes = (width * 4).div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("capture readback"),
            size: u64::from(row_bytes) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self {
            view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            texture,
            readback,
            width,
            height,
            row_bytes,
        }
    }

    fn copy_to_buffer(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.row_bytes),
                    rows_per_image: Some(self.height),
                },
            },
            wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
        );
    }

    /// The copied image as tightly packed 8-bit RGB.
    fn read_rgb(&self, device: &wgpu::Device) -> Vec<u8> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                tx.send(result).ok();
            });
        wait(device, None);
        match rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(err)) => fail(&format!("could not read the image back: {err}")),
            Err(_) => fail("the GPU never finished the image"),
        }
        let mapped = self
            .readback
            .slice(..)
            .get_mapped_range()
            .unwrap_or_else(|err| {
                fail(&format!("could not read the image back: {err}"));
            });
        let mut rgb = Vec::with_capacity(self.width as usize * self.height as usize * 3);
        for row in mapped.chunks_exact(self.row_bytes as usize) {
            for pixel in row[..self.width as usize * 4].as_chunks::<4>().0 {
                rgb.extend_from_slice(&pixel[..3]);
            }
        }
        drop(mapped);
        self.readback.unmap();
        rgb
    }
}

fn load_beats(args: &Args) -> Result<Option<BeatStructure>, String> {
    match &args.source {
        Source::Track(track) => {
            eprintln!("finding the beats (cached after the first run)...");
            Ok(shared::beats(track))
        }
        Source::Recorded { beats: None, .. } => Ok(None),
        Source::Recorded {
            beats: Some(path), ..
        } => {
            let json = std::fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
            serde_json::from_slice(&json)
                .map(Some)
                .map_err(|err| format!("{}: not a beat structure: {err}", path.display()))
        }
    }
}

fn load_music(args: &Args) -> Result<Option<MusicMap>, String> {
    let Some(path) = &args.music else {
        return Ok(None);
    };
    let json = std::fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
    serde_json::from_slice(&json)
        .map(Some)
        .map_err(|err| format!("{}: not a music map: {err}", path.display()))
}

fn write_sheet(
    path: &Path,
    cells: &[Vec<u8>],
    cols: usize,
    cell: (u32, u32),
) -> Result<(), String> {
    let (cw, ch) = (cell.0 as usize, cell.1 as usize);
    let rows = cells.len().div_ceil(cols);
    let columns = cols.min(cells.len());
    let sheet_width = columns * cw;
    let mut sheet = vec![0u8; sheet_width * rows * ch * 3];
    for (i, cell_rgb) in cells.iter().enumerate() {
        let (col, row) = (i % cols, i / cols);
        for y in 0..ch {
            let to = ((row * ch + y) * sheet_width + col * cw) * 3;
            sheet[to..to + cw * 3].copy_from_slice(&cell_rgb[y * cw * 3..(y + 1) * cw * 3]);
        }
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    }
    let file = File::create(path).map_err(|err| format!("{}: {err}", path.display()))?;
    let width = u32::try_from(sheet_width).map_err(|_| "the sheet is too wide")?;
    let height = u32::try_from(rows * ch).map_err(|_| "the sheet is too tall")?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&sheet))
        .map_err(|err| format!("{}: {err}", path.display()))
}

fn run(args: &Args) -> Result<(), String> {
    let first = args.at[0];
    let render_from = (first - args.lead).max(0.0);
    let warm_from = (render_from - WARMUP).max(0.0);
    // Steps are counted from time 0 so the clock matches the recording's.
    let step_of = |seconds: f64| (seconds * FPS).round() as u64;
    let (warm_step, render_step) = (step_of(warm_from), step_of(render_from));

    let beats = load_beats(args)?;
    // The app's conductor, stepped once per frame drawn, so the visualizer
    // gets its hits, levels, music state, and palette here too.
    let mut conductor = Conductor::default();
    conductor.set_track(Some(TrackId(0)));
    conductor.set_track_data(
        Some(TrackId(0)),
        load_music(args)?.map(std::sync::Arc::new),
        None,
    );
    conductor.set_beats(beats.clone().map(Box::new));
    let mut source: Box<dyn FrameSource> = match &args.source {
        Source::Track(track) => Box::new(Decoded::open(
            track,
            warm_step as f64 / FPS,
            beats.as_ref().map_or(0.0, |b| f64::from(b.duration_sec)),
        )?),
        Source::Recorded { frames, .. } => Box::new(Recorded {
            bytes: std::fs::read(frames).map_err(|err| format!("{}: {err}", frames.display()))?,
            warned: false,
        }),
    };

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let (_adapter, device, queue) = shared::gpu(None, &instance);
    let target = Target::new(&device, args.size.0, args.size.1);
    let started = Instant::now();
    let mut scene = args.scene.try_open(&device, &queue, FORMAT)?;
    eprintln!("built the shaders in {:.0?}", started.elapsed());
    scene.resize(&device, args.size.0, args.size.1);
    scene.set_look(args.look, true);

    let mut pacer = Pacer {
        pending: VecDeque::new(),
    };
    let mut cells = Vec::new();
    let mut next_capture = 0;
    let mut step = warm_step;

    let goal_at = |step: u64| {
        let reached = args.steps.iter().rfind(|(_, time)| step_of(*time) <= step);
        Level::at(
            NATIVE[reached.map_or(0, |(step, _)| *step)],
            Display::default(),
        )
    };
    let mut level = goal_at(0);

    while next_capture < args.at.len() {
        let frame = source.next_frame(step)?;
        level.glide(goal_at(step), STEP);
        scene.set_level(&device, level, FPS as f32);
        for &(look, time) in &args.then {
            if step_of(time) == step {
                scene.set_look(look, false);
            }
        }
        let beat = conductor.step(STEP, &frame);
        scene.update(STEP, &conductor.moment(&frame, &beat));
        if step >= render_step {
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            scene.render(&queue, &mut encoder, &target.view);
            let capturing = step_of(args.at[next_capture]) == step;
            if capturing {
                target.copy_to_buffer(&mut encoder);
            }
            pacer.submit(&device, &queue, encoder);
            if capturing {
                if args.bench || args.govern.is_some() {
                    step += 1;
                    break;
                }
                // Several requested times can fall on one step.
                while next_capture < args.at.len() && step_of(args.at[next_capture]) == step {
                    println!(
                        "{:.2} s: {}",
                        args.at[next_capture],
                        scene.status(conductor.events())
                    );
                    cells.push(target.read_rgb(&device));
                    next_capture += 1;
                }
            }
        }
        step += 1;
    }

    if let Some(hz) = args.govern {
        let mut next = |step| source.next_frame(step);
        return govern(
            hz,
            (&device, &queue),
            &target,
            &mut scene,
            &mut conductor,
            step,
            &mut next,
        );
    }
    if args.bench {
        // The audio analysis stays out of the timing.
        let mut inputs = Vec::new();
        for ahead in 0..BENCH_FRAMES as u64 {
            match source.next_frame(step + ahead) {
                Ok(input) => inputs.push(input),
                Err(err) if inputs.is_empty() => return Err(err),
                Err(err) => {
                    eprintln!("note: {err}, so the benchmark has {} frames", inputs.len());
                    break;
                }
            }
        }
        wait(&device, None);
        if args.passes {
            return passes(
                args,
                (&device, &queue),
                &target,
                &mut scene,
                &mut conductor,
                &inputs,
            );
        }
        let mut clock = GpuClock::new(&device, &queue);
        let mut work = Vec::new();
        let started = Instant::now();
        for frame in &inputs {
            let beat = conductor.step(STEP, frame);
            scene.update(STEP, &conductor.moment(frame, &beat));
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            if let Some(clock) = &mut clock {
                work.extend(clock.read(&device));
                clock.start(&mut encoder);
            }
            scene.render(&queue, &mut encoder, &target.view);
            if let Some(clock) = &mut clock {
                clock.stop(&mut encoder, &target.view);
            }
            pacer.submit(&device, &queue, encoder);
            if let Some(clock) = &mut clock {
                clock.submitted(&queue);
            }
        }
        wait(&device, None);
        let ms = started.elapsed().as_secs_f64() * 1000.0 / inputs.len() as f64;
        if !work.is_empty() {
            work.sort_by(f32::total_cmp);
            println!(
                "GPU time: {:.2} ms in the fastest tenth of {} frames, {:.2} ms in the middle",
                work[work.len() / 10] * 1000.0,
                work.len(),
                work[work.len() / 2] * 1000.0
            );
        }
        println!(
            "{ms:.3} ms per frame over {} frames at {}x{} ({:.1} fps)",
            inputs.len(),
            args.size.0,
            args.size.1,
            1000.0 / ms
        );
        return Ok(());
    }

    write_sheet(&args.out, &cells, args.cols, args.size)?;
    println!("wrote {}", args.out.display());
    Ok(())
}

/// Draws each frame alone, waits for it, and prints how long each pass took.
///
/// `chain` is the time a pass adds to the frame: from the later of its own
/// start and the end of the pass before, to its end. `alone` is its own
/// start to its own end. Passes with nothing to wait for (such as the haze,
/// which only needs the light the splat is also reading) start together, and
/// then `alone` counts the time twice.
fn passes(
    args: &Args,
    (device, queue): (&wgpu::Device, &wgpu::Queue),
    target: &Target,
    scene: &mut Scene,
    conductor: &mut Conductor,
    inputs: &[Frame],
) -> Result<(), String> {
    use overtone_visualizer::probe::{self, Kind};
    if !probe::enable(device, queue) {
        return Err("this GPU cannot time passes".to_string());
    }
    let mut order: Vec<String> = Vec::new();
    let mut chain: std::collections::HashMap<String, Vec<f64>> = std::collections::HashMap::new();
    let mut alone: std::collections::HashMap<String, Vec<f64>> = std::collections::HashMap::new();
    let mut spans = Vec::new();
    let mut walls = Vec::new();
    let mut clock = GpuClock::new(device, queue);
    let mut clocked = Vec::new();
    for frame in inputs {
        let beat = conductor.step(STEP, frame);
        scene.update(STEP, &conductor.moment(frame, &beat));
        probe::start();
        let started = Instant::now();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        if let Some(clock) = &mut clock {
            clocked.extend(clock.read(device));
            clock.start(&mut encoder);
        }
        scene.render(queue, &mut encoder, &target.view);
        if let Some(clock) = &mut clock {
            clock.stop(&mut encoder, &target.view);
        }
        probe::resolve(&mut encoder);
        queue.submit([encoder.finish()]);
        if let Some(clock) = &mut clock {
            clock.submitted(queue);
        }
        wait(device, None);
        walls.push(started.elapsed().as_secs_f64() * 1e3);
        let timed = probe::read(device);
        let Some(first) = timed.iter().find(|t| t.kind == Kind::Compute) else {
            continue;
        };
        if std::env::var_os("PROBE_RAW").is_some() {
            for pass in &timed {
                eprintln!(
                    "{:>22} {:?} begin {:8.3} end {:8.3} ms",
                    pass.label,
                    pass.kind,
                    (pass.begin - first.begin) * 1e3,
                    (pass.end - first.begin) * 1e3
                );
            }
            eprintln!();
        }
        let mut previous = first.begin;
        let mut this_chain = std::collections::HashMap::<String, f64>::new();
        let mut this_alone = std::collections::HashMap::<String, f64>::new();
        for pass in &timed {
            if !order.contains(&pass.label) {
                order.push(pass.label.clone());
            }
            let from = match pass.kind {
                Kind::Compute => previous.max(pass.begin),
                Kind::After => previous,
            };
            *this_chain.entry(pass.label.clone()).or_default() += (pass.end - from).max(0.0) * 1e3;
            if pass.kind == Kind::Compute {
                *this_alone.entry(pass.label.clone()).or_default() +=
                    (pass.end - pass.begin).max(0.0) * 1e3;
            }
            previous = previous.max(pass.end);
        }
        spans.push((previous - first.begin) * 1e3);
        for (label, ms) in this_chain {
            chain.entry(label).or_default().push(ms);
        }
        for (label, ms) in this_alone {
            alone.entry(label).or_default().push(ms);
        }
    }
    let median = |v: &[f64]| {
        let mut v = v.to_vec();
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
    };
    let skip = 20.min(inputs.len() / 2);
    println!(
        "per pass at {}x{}, median of {} frames, each run alone on the GPU",
        args.size.0,
        args.size.1,
        inputs.len() - skip
    );
    println!("   chain      alone  pass");
    for label in &order {
        let c = &chain[label];
        let c = &c[skip.min(c.len())..];
        let alone_ms = alone.get(label).map_or(String::from("      -"), |a| {
            format!("{:7.3}", median(&a[skip.min(a.len())..]))
        });
        println!("{:8.3} ms {alone_ms} ms  {label}", median(c));
    }
    if let Some(clock) = &mut clock {
        wait(device, None);
        clocked.extend(clock.read(device));
    }
    println!(
        "{:8.3} ms  frame time by clock.rs (median of {}): first compute pass to the end of the last render pass",
        median(
            &clocked
                .iter()
                .map(|&c| f64::from(c) * 1e3)
                .collect::<Vec<_>>()
        ),
        clocked.len()
    );
    println!(
        "{:8.3} ms  GPU span of a frame (median)\n{:8.3} ms  wall time of a frame run alone, with encoding and waiting",
        median(&spans[skip.min(spans.len())..]),
        median(&walls[skip..])
    );
    Ok(())
}

/// Draws at the pace of a made-up display and prints what the governor does.
fn govern(
    hz: f32,
    (device, queue): (&wgpu::Device, &wgpu::Queue),
    target: &Target,
    scene: &mut Scene,
    conductor: &mut Conductor,
    first: u64,
    upcoming: &mut dyn FnMut(u64) -> Result<Frame, String>,
) -> Result<(), String> {
    let display = Display { hz, sharpness: 1.0 };
    let mut pace = Pace::new(NATIVE, display);
    let mut clock = GpuClock::new(device, queue);
    let start = Instant::now();
    let seconds = |pictures: f64| Duration::from_secs_f64(pictures / f64::from(hz));
    // Times are counted in pictures the display has shown.
    let mut last = 0.0;
    let mut now = 0.0;
    let (mut frames, mut intervals, mut works) = (0, 0.0, Vec::new());
    let mut printed = 0.0;
    let mut fed = first;
    let mut ahead = None;
    while now < GOVERN * f64::from(hz) {
        let dt = ((now - last) as f32 / hz).min(1.0 / 20.0);
        let music = first + (now / f64::from(hz) * FPS) as u64;
        let mut input = None;
        while fed <= music {
            input = Some(upcoming(fed)?);
            fed += 1;
        }
        let work = clock.as_mut().and_then(|clock| clock.read(device));
        let interval = (now - last) as f32 / hz;
        last = now;
        frames += 1;
        intervals += interval;
        works.extend(work);
        if pace.frame(interval, work) {
            let goal = pace.goal();
            println!(
                "{:5.1} s: now {:.0}% size, {:.0}% detail, {:.0} frames a second",
                now / f64::from(hz),
                goal.pixels * 100.0,
                goal.detail * 100.0,
                pace.rate()
            );
        }
        let frame = input.unwrap_or_default();
        scene.set_level(device, pace.level(dt), pace.rate());
        let beat = conductor.step(dt, &frame);
        scene.update(dt, &conductor.moment(&frame, &beat));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        if let Some(clock) = &mut clock {
            clock.start(&mut encoder);
        }
        scene.render(queue, &mut encoder, &target.view);
        if let Some(clock) = &mut clock {
            clock.stop(&mut encoder, &target.view);
        }
        let submission = queue.submit([encoder.finish()]);
        if let Some(clock) = &mut clock {
            clock.submitted(queue);
        }
        // Like a window's surface, let the GPU run one frame behind.
        if let Some(before) = ahead.replace(submission) {
            wait(device, before);
        }
        // The next frame starts with the first picture after that one is done
        // and this one is due.
        let done = start.elapsed().as_secs_f64() * f64::from(hz);
        now = done.ceil().max(last + f64::from(pace.every()));
        std::thread::sleep((start + seconds(now)).saturating_duration_since(Instant::now()));
        if now - printed >= f64::from(hz) * 2.0 {
            let mean = works.iter().sum::<f32>() / works.len().max(1) as f32;
            println!(
                "{:5.1} s: {:.1} frames a second, {:.1} ms of GPU time",
                now / f64::from(hz),
                f64::from(frames) / f64::from(intervals),
                mean * 1000.0
            );
            (frames, intervals, printed) = (0, 0.0, now);
            works.clear();
        }
    }
    Ok(())
}

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    if words
        .iter()
        .any(|word| word == "--deck" || word.starts_with("--deck="))
    {
        if let Err(message) = deck_stills::run(&words) {
            fail(&message);
        }
        return;
    }
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            if !message.is_empty() {
                eprintln!("error: {message}");
            }
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    let first = run(&args);
    if args.watch {
        watch(&args, first);
    }
    if let Err(message) = first {
        fail(&message);
    }
}

#[cfg(feature = "hot-reload")]
fn watch(args: &Args, first: Result<(), String>) -> ! {
    let watcher = overtone_visualizer::reload::watch()
        .unwrap_or_else(|err| fail(&format!("cannot watch the shaders: {err}")));
    if let Err(message) = first {
        eprintln!("error: {message}");
    }
    eprintln!("watching the shaders; edit a .wgsl file (Ctrl-C to stop)");
    loop {
        let changed = watcher.wait(Duration::from_secs(3600));
        if changed.is_empty() {
            continue;
        }
        let started = Instant::now();
        let names: Vec<_> = changed
            .iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        eprintln!("changed: {}", names.join(", "));
        match run(args) {
            Ok(()) => eprintln!("reloaded in {:.0?}", started.elapsed()),
            Err(message) => eprintln!(
                "error after {:.0?}, keeping the last sheet: {message}",
                started.elapsed()
            ),
        }
    }
}

#[cfg(not(feature = "hot-reload"))]
fn watch(_: &Args, _: Result<(), String>) -> ! {
    fail("--watch needs --features hot-reload");
}
