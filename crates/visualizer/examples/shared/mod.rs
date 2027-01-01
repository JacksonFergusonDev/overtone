//! Setup the examples share: the GPU device and the beat grid.

// Each example uses a different part of this module.
#![allow(dead_code)]

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use overtone_model::BeatStructure;
use overtone_visualizer::black_hole::{self, BlackHole};
use overtone_visualizer::clock::GpuClock;
use overtone_visualizer::events::MusicEvents;
use overtone_visualizer::fractal::Fractal;
use overtone_visualizer::ink::{self, Ink};
use overtone_visualizer::kaleidoscope::Kaleidoscope;
use overtone_visualizer::music::Moment;
use overtone_visualizer::oscilloscope::{self, Oscilloscope};
use overtone_visualizer::pace::Level;
use overtone_visualizer::particles::{self, Particles};
use overtone_visualizer::pulsar::{self, Pulsar};
use overtone_visualizer::{Visualizer, VisualizerKind};

/// The files the beat model needs inside the model directory.
const MODEL_FILES: [&str; 2] = ["beat_this_small.onnx", "mel_spectrogram.onnx"];

/// Which visualizer to draw, and how much of the GPU it may use.
#[derive(Debug, Clone, Copy)]
pub enum Choice {
    Particles(particles::Quality),
    BlackHole(black_hole::Quality),
    Ink(ink::Quality),
    Oscilloscope(oscilloscope::Quality),
    Fractal,
    Pulsar(pulsar::Quality),
    Kaleidoscope,
}

/// Options that mean something to only some visualizers.
#[derive(Debug, Default)]
pub struct Options {
    pub scene: Option<String>,
    pub particles: Option<u32>,
    pub grid: Option<u32>,
    pub detail: Option<u32>,
}

impl Options {
    /// Takes `flag` with its value if it is one of these options.
    pub fn take(&mut self, flag: &str, value: &str) -> Result<bool, String> {
        let number = || {
            value
                .parse::<u32>()
                .ok()
                .filter(|n| *n > 0)
                .map(Some)
                .ok_or_else(|| format!("{flag} needs a whole number above zero"))
        };
        match flag {
            "--scene" => self.scene = Some(value.to_string()),
            "--particles" => self.particles = number()?,
            "--grid" => self.grid = number()?,
            "--detail" => self.detail = number()?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub fn choice(&self) -> Result<Choice, String> {
        let kind = match self.scene.as_deref() {
            None => VisualizerKind::Particles,
            Some(name) => VisualizerKind::from_id(name).ok_or_else(|| {
                format!(
                    "no scene {name:?}: use particles, blackHole, ink, oscilloscope, fractal, pulsar, or kaleidoscope"
                )
            })?,
        };
        match kind {
            VisualizerKind::Particles => {
                if self.detail.is_some() {
                    return Err("--detail goes with --scene ink".to_string());
                }
                let usual = particles::Quality::default();
                Ok(Choice::Particles(particles::Quality {
                    particles: self.particles.unwrap_or(usual.particles),
                    grid: self.grid.unwrap_or(usual.grid),
                }))
            }
            VisualizerKind::BlackHole => {
                if self.grid.is_some() || self.detail.is_some() {
                    return Err("--grid and --detail don't go with --scene blackHole".to_string());
                }
                let usual = black_hole::Quality::default();
                Ok(Choice::BlackHole(black_hole::Quality {
                    particles: self.particles.unwrap_or(usual.particles),
                    ..usual
                }))
            }
            VisualizerKind::Ink => {
                if self.particles.is_some() {
                    return Err("--particles goes with --scene particles".to_string());
                }
                let usual = ink::Quality::default();
                Ok(Choice::Ink(ink::Quality {
                    grid: self.grid.unwrap_or(usual.grid),
                    detail: self.detail.unwrap_or(usual.detail),
                }))
            }
            VisualizerKind::Oscilloscope => {
                if self.particles.is_some() || self.grid.is_some() || self.detail.is_some() {
                    return Err(
                        "--particles, --grid, and --detail don't go with --scene oscilloscope"
                            .to_string(),
                    );
                }
                Ok(Choice::Oscilloscope(oscilloscope::Quality::default()))
            }
            VisualizerKind::Fractal => {
                if self.particles.is_some() || self.grid.is_some() || self.detail.is_some() {
                    return Err(
                        "--particles, --grid, and --detail don't go with --scene fractal"
                            .to_string(),
                    );
                }
                Ok(Choice::Fractal)
            }
            VisualizerKind::Pulsar => {
                if self.grid.is_some() || self.detail.is_some() {
                    return Err("--grid and --detail don't go with --scene pulsar".to_string());
                }
                let usual = pulsar::Quality::default();
                Ok(Choice::Pulsar(pulsar::Quality {
                    particles: self.particles.unwrap_or(usual.particles),
                    ..usual
                }))
            }
            VisualizerKind::Kaleidoscope => {
                if self.particles.is_some() || self.grid.is_some() || self.detail.is_some() {
                    return Err(
                        "--particles, --grid, and --detail don't go with --scene kaleidoscope"
                            .to_string(),
                    );
                }
                Ok(Choice::Kaleidoscope)
            }
        }
    }
}

impl Choice {
    pub const fn kind(self) -> VisualizerKind {
        match self {
            Self::Particles(_) => VisualizerKind::Particles,
            Self::BlackHole(_) => VisualizerKind::BlackHole,
            Self::Ink(_) => VisualizerKind::Ink,
            Self::Oscilloscope(_) => VisualizerKind::Oscilloscope,
            Self::Fractal => VisualizerKind::Fractal,
            Self::Pulsar(_) => VisualizerKind::Pulsar,
            Self::Kaleidoscope => VisualizerKind::Kaleidoscope,
        }
    }

    pub const fn looks(self) -> &'static [&'static str] {
        self.kind().looks()
    }

    pub const fn title(self) -> &'static str {
        self.kind().title()
    }

    pub fn open(
        self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Scene {
        match self {
            Self::Particles(quality) => {
                Scene::Particles(Box::new(Particles::new(device, queue, format, quality)))
            }
            Self::BlackHole(quality) => {
                Scene::BlackHole(Box::new(BlackHole::new(device, queue, format, quality)))
            }
            Self::Ink(quality) => Scene::Ink(Box::new(Ink::new(device, queue, format, quality))),
            Self::Oscilloscope(quality) => {
                Scene::Oscilloscope(Box::new(Oscilloscope::new(device, queue, format, quality)))
            }
            Self::Fractal => Scene::Fractal(Box::new(Fractal::new(device, queue, format))),
            Self::Pulsar(quality) => {
                Scene::Pulsar(Box::new(Pulsar::new(device, queue, format, quality)))
            }
            Self::Kaleidoscope => {
                Scene::Kaleidoscope(Box::new(Kaleidoscope::new(device, queue, format)))
            }
        }
    }
}

impl Choice {
    /// Like `open`, but a shader that fails validation is an error to show
    /// rather than the end of the process (`gpu` exits on any GPU error that
    /// no scope caught), so a broken edit can wait for the next one.
    pub fn try_open(
        self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<Scene, String> {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let scene = self.open(device, queue, format);
        match pollster::block_on(scope.pop()) {
            Some(error) => Err(error.to_string()),
            None => Ok(scene),
        }
    }
}

/// A running visualizer. They all have the same methods.
pub enum Scene {
    Particles(Box<Particles>),
    BlackHole(Box<BlackHole>),
    Ink(Box<Ink>),
    Oscilloscope(Box<Oscilloscope>),
    Fractal(Box<Fractal>),
    Pulsar(Box<Pulsar>),
    Kaleidoscope(Box<Kaleidoscope>),
}

macro_rules! each {
    ($scene:expr, $inner:ident => $call:expr) => {
        match $scene {
            Scene::Particles($inner) => $call,
            Scene::BlackHole($inner) => $call,
            Scene::Ink($inner) => $call,
            Scene::Oscilloscope($inner) => $call,
            Scene::Fractal($inner) => $call,
            Scene::Pulsar($inner) => $call,
            Scene::Kaleidoscope($inner) => $call,
        }
    };
}

impl Scene {
    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        each!(self, scene => scene.resize(device, width, height));
    }

    pub fn rest(&mut self) {
        use overtone_visualizer::Visualizer as _;
        each!(self, scene => scene.rest());
    }

    pub fn set_look(&mut self, index: usize, jump: bool) {
        each!(self, scene => scene.set_look(index, jump));
    }

    pub fn update(&mut self, dt: f32, moment: &Moment) {
        each!(self, scene => scene.update(dt, moment));
    }

    pub fn set_level(&mut self, device: &wgpu::Device, level: Level, rate: f32) {
        each!(self, scene => scene.set_level(device, level, rate));
    }

    pub fn render(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
    ) {
        each!(self, scene => scene.render(queue, encoder, target));
    }

    pub fn status(&self, events: &MusicEvents) -> String {
        match self {
            Self::Particles(scene) => scene.status(events),
            Self::BlackHole(scene) => scene.status(events),
            Self::Ink(scene) => scene.status(events),
            Self::Oscilloscope(scene) => scene.status(),
            Self::Fractal(scene) => scene.status(events),
            Self::Pulsar(scene) => scene.status(events),
            Self::Kaleidoscope(scene) => scene.status(events),
        }
    }
}

/// Picks the fastest adapter and opens a device with exactly the limits the
/// visualizer asks for. Any GPU error ends the process, so a bad shader shows
/// up at once instead of as a black window.
pub fn gpu(
    compatible_surface: Option<&wgpu::Surface>,
    instance: &wgpu::Instance,
) -> (wgpu::Adapter, wgpu::Device, wgpu::Queue) {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface,
        ..Default::default()
    }))
    .unwrap_or_else(|err| fail(&format!("no usable GPU adapter: {err}")));
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("overtone-visualizer example"),
        required_features: GpuClock::features(&adapter),
        required_limits: overtone_visualizer::required_limits(&adapter),
        ..Default::default()
    }))
    .unwrap_or_else(|err| fail(&format!("could not open the GPU device: {err}")));
    device.on_uncaptured_error(Arc::new(|error: wgpu::Error| {
        eprintln!("GPU error: {error}");
        std::process::exit(1);
    }));
    (adapter, device, queue)
}

fn fail(message: &str) -> ! {
    eprintln!("error: {message}");
    std::process::exit(1);
}

/// Where the beat models live: `$OVERTONE_MODELS`, or the app's cache folder.
fn model_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("OVERTONE_MODELS") {
        return Some(PathBuf::from(dir));
    }
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Caches/com.jacksonferguson.overtone/models"))
}

fn cache_path(track: &Path) -> Option<PathBuf> {
    let len = std::fs::metadata(track).ok()?.len();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    track.to_string_lossy().hash(&mut hasher);
    len.hash(&mut hasher);
    Some(
        std::env::temp_dir()
            .join("overtone-visualizer")
            .join(format!("{:016x}.json", hasher.finish())),
    )
}

/// The beat grid and sections for `track`, from the cache when this track was
/// analyzed before. Problems go to stderr and the caller carries on without
/// a grid.
pub fn beats(track: &Path) -> Option<BeatStructure> {
    let cache = cache_path(track);
    if let Some(structure) = cache
        .as_deref()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<BeatStructure>(&bytes).ok())
    {
        return Some(structure);
    }
    let Some(models) = model_dir() else {
        eprintln!("beats: no model folder (set OVERTONE_MODELS)");
        return None;
    };
    if let Some(missing) = MODEL_FILES.iter().find(|name| !models.join(name).is_file()) {
        eprintln!(
            "beats: {} is missing from {} (set OVERTONE_MODELS)",
            missing,
            models.display()
        );
        return None;
    }
    let structure = match overtone_audio::analysis::beats::analyze_beat_structure(track, &models) {
        Ok(structure) => structure,
        Err(err) => {
            eprintln!("beats: analysis failed: {err}");
            return None;
        }
    };
    if let Some(path) = cache {
        let saved = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                serde_json::to_vec(&structure)
                    .map_err(std::io::Error::other)
                    .and_then(|json| std::fs::write(&path, json))
            });
        if let Err(err) = saved {
            eprintln!("beats: could not cache the result: {err}");
        }
    }
    Some(structure)
}
