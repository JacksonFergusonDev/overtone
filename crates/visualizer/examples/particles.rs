//! A live window for the particle visualizer, driven by a playing track.
//!
//! `cargo run --release -p overtone-visualizer --example particles -- <track> [--particles N] [--grid N] [--start SECONDS] [--volume PERCENT]`

mod shared;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use overtone_audio::playback::PlaybackEngine;
use overtone_model::BeatStructure;
use overtone_visualizer::frame::{BeatState, Frame};
use overtone_visualizer::particles::{LOOKS, Particles, Quality};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

const TITLE: &str = "Overtone Particles";
const USAGE: &str =
    "usage: particles <track> [--particles N] [--grid N] [--start SECONDS] [--volume PERCENT]";
const KEYS: &str = "\
keys:
  Space        play or pause
  Left/Right   seek 10 s (Shift: 60 s)
  1 to 5       cloud, knot, galaxy, sphere, hypercube
  N            next look
  F            borderless fullscreen
  Up/Down      volume
  D            show status and fps in the title
  Escape       leave fullscreen, or quit";
/// Looks change by themselves this often, in bars, until one is chosen.
const BARS_PER_LOOK: usize = 32;
/// Longest step the simulation takes, so a stall doesn't launch the particles.
const MAX_DT: f32 = 1.0 / 20.0;
/// How often a window the system calls occluded is asked for a frame again.
const OCCLUDED_RETRY: Duration = Duration::from_millis(100);

struct Args {
    track: PathBuf,
    quality: Quality,
    start: f64,
    volume: Option<f32>,
}

fn parse_args() -> Result<Args, String> {
    let mut track = None;
    let mut quality = Quality::default();
    let mut start = 0.0;
    let mut volume = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut number = |name: &str| -> Result<String, String> {
            args.next().ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--particles" => {
                quality.particles = number("--particles")?
                    .parse()
                    .map_err(|_| "--particles needs a whole number".to_string())?;
            }
            "--grid" => {
                quality.grid = number("--grid")?
                    .parse()
                    .map_err(|_| "--grid needs a whole number".to_string())?;
            }
            "--start" => {
                start = number("--start")?
                    .parse::<f64>()
                    .ok()
                    .filter(|s| s.is_finite() && *s >= 0.0)
                    .ok_or("--start needs a number of seconds")?;
            }
            "--volume" => {
                let percent = number("--volume")?
                    .parse::<f32>()
                    .ok()
                    .filter(|v| (0.0..=100.0).contains(v))
                    .ok_or("--volume needs a number from 0 to 100")?;
                volume = Some(percent / 100.0);
            }
            "-h" | "--help" => return Err(String::new()),
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            path if track.is_none() => track = Some(PathBuf::from(path)),
            _ => return Err("only one track is allowed".to_string()),
        }
    }
    let track = track.ok_or("no track given")?;
    if !track.is_file() {
        return Err(format!("{} is not a file", track.display()));
    }
    if quality.particles == 0 || quality.grid == 0 {
        return Err("--particles and --grid must be above zero".to_string());
    }
    Ok(Args {
        track,
        quality,
        start,
        volume,
    })
}

struct Gfx {
    window: Arc<Window>,
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    particles: Particles,
    /// False while the window has no pixels to draw into.
    sized: bool,
}

struct App {
    args: Args,
    engine: PlaybackEngine,
    beats_rx: Receiver<Option<BeatStructure>>,
    beats: Option<BeatStructure>,
    gfx: Option<Gfx>,
    shift: bool,
    occluded: bool,
    /// When to ask for a frame again after the surface reported occlusion.
    retry_at: Option<Instant>,
    look: usize,
    auto_look: bool,
    last_bucket: Option<usize>,
    show_debug: bool,
    last_frame: Instant,
    fps: f32,
    last_title: Instant,
    parse_warned: bool,
}

impl App {
    fn new(args: Args) -> Self {
        let engine = PlaybackEngine::new();
        if let Some(volume) = args.volume {
            engine.set_volume(volume);
        }
        let state = engine.load(args.track.clone(), true, 0.0);
        if let Some(error) = &state.error {
            eprintln!("playback: {error}");
        }
        if args.start > 0.0 {
            engine.seek(args.start);
        }
        let (tx, beats_rx) = mpsc::channel();
        let track = args.track.clone();
        std::thread::spawn(move || {
            // The window may be gone by the time the analysis finishes.
            tx.send(shared::beats(&track)).ok();
        });
        let now = Instant::now();
        Self {
            args,
            engine,
            beats_rx,
            beats: None,
            gfx: None,
            shift: false,
            occluded: false,
            retry_at: None,
            look: 0,
            auto_look: true,
            last_bucket: None,
            show_debug: false,
            last_frame: now,
            fps: 0.0,
            last_title: now,
            parse_warned: false,
        }
    }

    fn create_gfx(&self, event_loop: &ActiveEventLoop) -> Option<Gfx> {
        let attributes = Window::default_attributes()
            .with_title(TITLE)
            .with_inner_size(LogicalSize::new(1280.0, 860.0));
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(err) => {
                eprintln!("error: could not open a window: {err}");
                return None;
            }
        };
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = match instance.create_surface(window.clone()) {
            Ok(surface) => surface,
            Err(err) => {
                eprintln!("error: could not create a surface: {err}");
                return None;
            }
        };
        let (adapter, device, queue) = shared::gpu(Some(&surface), &instance);
        let caps = surface.get_capabilities(&adapter);
        let size = window.inner_size();
        let Some(mut config) = surface.get_default_config(&adapter, size.width, size.height) else {
            eprintln!("error: this GPU cannot draw to the window");
            return None;
        };
        // Prefer an 8-bit sRGB format so blending happens in linear light.
        if let Some(format) = caps.formats.iter().copied().find(|format| {
            matches!(
                format,
                wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb
            )
        }) {
            config.format = format;
        }
        config.present_mode = wgpu::PresentMode::Fifo;
        let particles = Particles::new(&device, &queue, config.format, self.args.quality);
        let mut gfx = Gfx {
            window,
            instance,
            surface,
            config,
            device,
            queue,
            particles,
            sized: false,
        };
        gfx.particles.set_look(self.look, true);
        gfx.reconfigure();
        Some(gfx)
    }

    fn set_look(&mut self, index: usize, manual: bool) {
        self.look = index % LOOKS;
        if manual {
            self.auto_look = false;
        }
        if let Some(gfx) = &mut self.gfx {
            gfx.particles.set_look(self.look, false);
        }
    }

    fn seek_by(&self, seconds: f64) {
        let state = self.engine.state();
        let mut to = (state.position_sec + seconds).max(0.0);
        if state.duration_sec > 0.0 {
            to = to.min((state.duration_sec - 0.5).max(0.0));
        }
        self.engine.seek(to);
    }

    fn change_volume(&self, step: f32) {
        let volume = (self.engine.state().volume + step).clamp(0.0, 1.0);
        self.engine.set_volume(volume);
        println!("volume {:.0}%", volume * 100.0);
    }

    fn key(&mut self, event_loop: &ActiveEventLoop, key: &Key, repeat: bool) {
        let seek = if self.shift { 60.0 } else { 10.0 };
        match key {
            Key::Named(NamedKey::ArrowLeft) => self.seek_by(-seek),
            Key::Named(NamedKey::ArrowRight) => self.seek_by(seek),
            Key::Named(NamedKey::ArrowUp) => self.change_volume(0.05),
            Key::Named(NamedKey::ArrowDown) => self.change_volume(-0.05),
            _ if repeat => {}
            Key::Named(NamedKey::Space) => {
                if self.engine.state().playing {
                    self.engine.pause();
                } else {
                    self.engine.play();
                }
            }
            Key::Named(NamedKey::Escape) => {
                if let Some(gfx) = &self.gfx
                    && gfx.window.fullscreen().is_some()
                {
                    gfx.window.set_fullscreen(None);
                } else {
                    event_loop.exit();
                }
            }
            Key::Character(text) => match text.to_lowercase().as_str() {
                "1" => self.set_look(0, true),
                "2" => self.set_look(1, true),
                "3" => self.set_look(2, true),
                "4" => self.set_look(3, true),
                "5" => self.set_look(4, true),
                "n" => self.set_look(self.look + 1, true),
                "d" => {
                    self.show_debug = !self.show_debug;
                    if !self.show_debug
                        && let Some(gfx) = &self.gfx
                    {
                        gfx.window.set_title(TITLE);
                    }
                }
                "f" => {
                    if let Some(gfx) = &self.gfx {
                        let next = if gfx.window.fullscreen().is_some() {
                            None
                        } else {
                            Some(Fullscreen::Borderless(None))
                        };
                        gfx.window.set_fullscreen(next);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// Switches look every `BARS_PER_LOOK` bars while no look was chosen.
    fn follow_bars(&mut self, beat: &BeatState) {
        let Some(bar) = beat.bar else { return };
        let bucket = (bar - 1) / BARS_PER_LOOK;
        let previous = self.last_bucket.replace(bucket);
        if self.auto_look && previous.is_some_and(|previous| previous != bucket) {
            self.set_look(self.look + 1, false);
        }
    }

    fn redraw(&mut self) {
        if self.occluded || self.gfx.as_ref().is_none_or(|gfx| !gfx.sized) {
            return;
        }
        if let Ok(beats) = self.beats_rx.try_recv() {
            self.beats = beats;
        }
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        let dt = elapsed.clamp(0.0, MAX_DT);
        if elapsed > 0.0 {
            self.fps += (1.0 / elapsed - self.fps) * 0.1;
        }

        let bytes = self.engine.visualizer_frame();
        let frame = Frame::parse(&bytes).unwrap_or_else(|| {
            if !self.parse_warned {
                eprintln!("warning: the audio engine sent a frame in an unknown layout");
                self.parse_warned = true;
            }
            Frame::default()
        });
        let beat = BeatState::at(self.beats.as_ref(), frame.position);
        self.follow_bars(&beat);

        let Some(gfx) = &mut self.gfx else { return };
        gfx.particles.update(dt, &frame, &beat);
        match gfx.draw() {
            Drawn::Presented | Drawn::Retry => {}
            Drawn::Occluded => self.retry_at = Some(now + OCCLUDED_RETRY),
        }

        if self.show_debug && now.duration_since(self.last_title) > Duration::from_millis(250) {
            self.last_title = now;
            gfx.window.set_title(&format!(
                "{TITLE} | {:.0} fps | look {} | {}",
                self.fps,
                self.look + 1,
                gfx.particles.status()
            ));
        }
    }
}

enum Drawn {
    Presented,
    Occluded,
    Retry,
}

impl Gfx {
    /// Matches the surface and the visualizer to the window's current size.
    fn reconfigure(&mut self) {
        let size = self.window.inner_size();
        self.sized = size.width > 0 && size.height > 0;
        if !self.sized {
            return;
        }
        self.config.width = size.width;
        self.config.height = size.height;
        self.surface.configure(&self.device, &self.config);
        self.particles.resize(&self.device, size.width, size.height);
    }

    fn draw(&mut self) -> Drawn {
        use wgpu::CurrentSurfaceTexture as Texture;
        let mut stale = false;
        let texture = match self.surface.get_current_texture() {
            Texture::Success(texture) => texture,
            Texture::Suboptimal(texture) => {
                stale = true;
                texture
            }
            Texture::Timeout => return Drawn::Retry,
            Texture::Occluded => return Drawn::Occluded,
            Texture::Outdated => {
                self.reconfigure();
                return Drawn::Retry;
            }
            Texture::Lost => {
                match self.instance.create_surface(self.window.clone()) {
                    Ok(surface) => self.surface = surface,
                    Err(err) => {
                        eprintln!("error: could not recreate the surface: {err}");
                        std::process::exit(1);
                    }
                }
                self.reconfigure();
                return Drawn::Retry;
            }
            Texture::Validation => {
                eprintln!("error: the surface failed validation");
                std::process::exit(1);
            }
        };
        let view = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.particles.render(&self.queue, &mut encoder, &view);
        self.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        self.queue.present(texture);
        if stale {
            self.reconfigure();
        }
        Drawn::Presented
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let Some(gfx) = self.create_gfx(event_loop) else {
            event_loop.exit();
            return;
        };
        gfx.window.request_redraw();
        self.gfx = Some(gfx);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(gfx) = &mut self.gfx {
                    gfx.reconfigure();
                    gfx.window.request_redraw();
                }
            }
            WindowEvent::Occluded(occluded) => {
                self.occluded = occluded;
                if occluded {
                    return;
                }
                self.retry_at = None;
                // The first step after a pause would be a huge one.
                self.last_frame = Instant::now();
                if let Some(gfx) = &self.gfx {
                    gfx.window.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => self.shift = modifiers.state().shift_key(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.key(event_loop, &event.logical_key, event.repeat);
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
                if !self.occluded
                    && self.retry_at.is_none()
                    && let Some(gfx) = &self.gfx
                {
                    gfx.window.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        match self.retry_at {
            Some(at) if Instant::now() >= at => {
                self.retry_at = None;
                if let Some(gfx) = &self.gfx {
                    gfx.window.request_redraw();
                }
                event_loop.set_control_flow(ControlFlow::Wait);
            }
            Some(at) => event_loop.set_control_flow(ControlFlow::WaitUntil(at)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

fn main() {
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
    println!("{KEYS}");
    let event_loop = match EventLoop::new() {
        Ok(event_loop) => event_loop,
        Err(err) => {
            eprintln!("error: could not start the event loop: {err}");
            std::process::exit(1);
        }
    };
    let mut app = App::new(args);
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}
