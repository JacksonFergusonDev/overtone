//! The thread that draws native visualizers, and the messages that steer it.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use overtone_audio::PlaybackEngine;
use overtone_core::model::{BeatStructure, MusicMap, TrackId};
use overtone_underlay::{Area, Underlay};
use overtone_visualizer::Visualizer;
use overtone_visualizer::black_hole::{self, BlackHole};
use overtone_visualizer::fractal::Fractal;
use overtone_visualizer::frame::Frame;
use overtone_visualizer::ink::{self, Ink};
use overtone_visualizer::levels::LoudnessReference;
use overtone_visualizer::music::Conductor;
use overtone_visualizer::oscilloscope::{self, Oscilloscope};
use overtone_visualizer::pace::Display;
use overtone_visualizer::particles::{Particles, Quality};
use overtone_visualizer::pulsar::{self, Pulsar};
#[cfg(target_os = "linux")]
use overtone_visualizer::stage::Sink;
use overtone_visualizer::stage::{Drawn, Stage, Switch};
use overtone_visualizer::transition::Wait;
use tauri::{Runtime, Webview};

use crate::error::CommandError;
use crate::ipc::StageArea;
use crate::stage::look_up_display;

/// The visualizers drawn here, by their names in the page.
pub const VISUALIZERS: &[&str] = &[
    "particles",
    "blackHole",
    "ink",
    "oscilloscope",
    "fractal",
    "pulsar",
];

/// Longest the simulation steps at once, so a stall doesn't launch it.
const LONGEST_STEP: f32 = 1.0 / 20.0;
/// How often to check which display the window is on and what it can do.
/// Asking takes a fifth of a millisecond, and covers every way that can change:
/// moving the window, a new display mode, or Low Power Mode.
const DISPLAY_CHECK: Duration = Duration::from_secs(1);
/// How long to wait before drawing again while the window is covered.
const COVERED_WAIT: Duration = Duration::from_millis(100);
/// How many built visualizers to keep, the one on screen included. Every one,
/// for now, so that switching back to one is instant; measuring their memory
/// will settle this.
const KEEP: usize = VISUALIZERS.len();
/// Most visualizers built at once while preparing. The one asked for starts
/// at once regardless.
const BUILDS_AT_ONCE: usize = 3;
/// How long the page waits for a first frame. Building the shaders takes a
/// second or two on a cold start, and much longer on a busy computer.
const FIRST_FRAME: Duration = Duration::from_secs(60);

enum Message {
    /// Builds a visualizer before anyone asks to see it.
    Prepare(String),
    Show {
        visualizer: String,
        /// Whether Shuffle picked it, so the switch waits for a downbeat.
        shuffled: bool,
        /// Whether the person asked for less motion.
        reduced_motion: bool,
        /// Answered once a frame is on screen, or with why there is none.
        shown: Sender<Result<(), String>>,
    },
    /// A visualizer finished building, or failed to.
    Built {
        name: String,
        made: Option<Box<dyn Visualizer>>,
    },
    /// Android reports sizes with its surface events instead.
    #[cfg(not(target_os = "android"))]
    Resize(u32, u32),
    Hide,
    NextLook,
    Beats(Option<Box<BeatStructure>>),
    /// The playing track changed, or is being loaded again.
    Track(Option<TrackId>),
    /// What was loaded for a track. Dropped if the track has moved on.
    TrackData {
        track: Option<TrackId>,
        map: Option<Arc<MusicMap>>,
        reference: Option<LoudnessReference>,
    },
    Display(Display),
    #[cfg(target_os = "android")]
    Surface(overtone_underlay::SurfaceEvent),
}

/// Asks for a `Message::Display`.
type LookUp = Box<dyn Fn() + Send>;
type OnMain = Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

/// How the drawing thread gets somewhere to draw.
enum Opening {
    /// Into a native view, from the start.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    Surface(wgpu::Surface<'static>),
    /// Into memory, for the page's drawing area to paint.
    #[cfg(target_os = "linux")]
    Sink(Box<dyn Sink>),
    /// Once the system hands over a surface (Android).
    #[cfg(target_os = "android")]
    Later,
}

/// Hands frames drawn into memory to the drawing area behind the page.
#[cfg(target_os = "linux")]
struct Painter(Arc<Underlay>);

#[cfg(target_os = "linux")]
impl Sink for Painter {
    fn ready(&self) -> bool {
        self.0.ready()
    }

    fn show(&self, pixels: Vec<u8>, width: u32, height: u32) {
        self.0.show(pixels, width, height);
    }
}

/// A handle to the drawing thread.
#[derive(Clone)]
pub struct Renderer {
    messages: Sender<Message>,
    underlay: Arc<Underlay>,
    on_main: OnMain,
    #[cfg(not(target_os = "android"))]
    scale: Arc<dyn Fn() -> f64 + Send + Sync>,
    stopped: Arc<AtomicBool>,
    /// The track whose map and loudness the thread has been sent, if any.
    loaded: Arc<Mutex<Option<TrackId>>>,
}

impl Renderer {
    /// Puts the native view behind the page and starts the thread.
    pub fn start<R: Runtime>(
        webview: &Webview<R>,
        player: &Arc<PlaybackEngine>,
    ) -> Result<Self, CommandError> {
        let failed = |what: &str| CommandError::internal(format!("visualizer: {what}"));
        let (messages, inbox) = mpsc::channel();

        #[cfg(target_os = "macos")]
        let (underlay, instance, opening) = {
            let (made, rx) = mpsc::channel();
            webview
                .with_webview(move |page| {
                    // AppKit and the surface both need the main thread.
                    let made_one = Underlay::behind(&page).map(|underlay| {
                        let instance = wgpu::Instance::new(
                            wgpu::InstanceDescriptor::new_without_display_handle(),
                        );
                        let surface = instance.create_surface(underlay);
                        (underlay, instance, surface)
                    });
                    let _ = made.send(made_one);
                })
                .map_err(|err| failed(&err.to_string()))?;
            let (underlay, instance, surface) = rx
                .recv()
                .ok()
                .flatten()
                .ok_or_else(|| failed("no window to draw in"))?;
            let surface = surface.map_err(|err| failed(&err.to_string()))?;
            (underlay, instance, Opening::Surface(surface))
        };

        #[cfg(target_os = "windows")]
        let (underlay, instance, opening) = {
            let parent = overtone_underlay::window_of(&webview.window())
                .ok_or_else(|| failed("no window to draw in"))?;
            let (made, rx) = mpsc::channel();
            webview
                .with_webview(move |_page| {
                    // The child window belongs to the thread that makes it,
                    // which has to be the one that runs the window.
                    let _ = made.send(Underlay::behind(parent));
                })
                .map_err(|err| failed(&err.to_string()))?;
            let underlay = rx
                .recv()
                .ok()
                .flatten()
                .ok_or_else(|| failed("could not add a window behind the page"))?;
            // DirectComposition stacks the picture with the child windows, so
            // the web view's window stays on top. A plain swapchain would
            // cover the page.
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::DX12,
                backend_options: wgpu::BackendOptions {
                    dx12: wgpu::Dx12BackendOptions {
                        presentation_system: wgpu::Dx12SwapchainKind::DxgiFromVisual,
                        ..wgpu::Dx12BackendOptions::from_env_or_default()
                    },
                    ..wgpu::BackendOptions::from_env_or_default()
                },
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            });
            let surface = instance
                .create_surface(underlay)
                .map_err(|err| failed(&err.to_string()))?;
            (underlay, instance, Opening::Surface(surface))
        };

        #[cfg(target_os = "linux")]
        let (underlay, instance, opening) = {
            let (made, rx) = mpsc::channel();
            webview
                .with_webview(move |page| {
                    // GTK needs its own thread.
                    let _ = made.send(Underlay::behind(&page));
                })
                .map_err(|err| failed(&err.to_string()))?;
            let underlay = Arc::new(
                rx.recv()
                    .ok()
                    .flatten()
                    .ok_or_else(|| failed("could not put a drawing area behind the page"))?,
            );
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::VULKAN,
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            });
            let sink: Box<dyn Sink> = Box::new(Painter(Arc::clone(&underlay)));
            (underlay, instance, Opening::Sink(sink))
        };

        #[cfg(target_os = "android")]
        let (underlay, instance, opening) = {
            let (made, rx) = mpsc::channel();
            let surface_tx = messages.clone();
            webview
                .with_webview(move |page| {
                    let underlay = Underlay::behind(&page, move |event| {
                        let _ = surface_tx.send(Message::Surface(event));
                    });
                    let _ = made.send(underlay);
                })
                .map_err(|err| failed(&err.to_string()))?;
            let underlay = rx
                .recv()
                .map_err(|_| failed("no Android WebView to draw behind"))?;
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::VULKAN,
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            });
            (underlay, instance, Opening::Later)
        };
        #[cfg(not(target_os = "linux"))]
        let underlay = Arc::new(underlay);

        // Where the page is transparent, what is behind the web view shows.
        // macOS needs nothing here, and Android's web view is see-through
        // already (`MainActivity`).
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        webview
            .set_background_color(Some(tauri::window::Color(0, 0, 0, 0)))
            .map_err(|err| failed(&err.to_string()))?;

        let window = webview.window();
        let on_main: OnMain = Arc::new(move |f| {
            // Fails only while the app is shutting down.
            let _ = window.run_on_main_thread(f);
        });
        #[cfg(not(target_os = "android"))]
        let window = webview.window();
        #[cfg(not(target_os = "android"))]
        let scale = Arc::new(move || window.scale_factor().unwrap_or(1.0));
        let page = webview.clone();
        let found = messages.clone();
        let look_up: LookUp = Box::new(move || {
            let found = found.clone();
            look_up_display(&page, move |display| {
                let _ = found.send(Message::Display(display));
            });
        });
        look_up();
        let stopped = Arc::new(AtomicBool::new(false));
        let thread = Thread {
            inbox,
            messages: messages.clone(),
            look_up,
            player: Arc::clone(player),
            conductor: Conductor::default(),
            size: (1, 1),
            visible: false,
            wanted: None,
            display: None,
            building: HashSet::new(),
            prepare: VecDeque::new(),
            ready: Vec::new(),
            on: false,
            shuffled: false,
            reduced_motion: false,
            wait: None,
            waiting: Vec::new(),
        };
        let done = Arc::clone(&stopped);
        std::thread::Builder::new()
            .name("visualizer".into())
            .spawn(move || {
                let _done = SetOnDrop(done);
                let opened: Option<Result<Stage, String>> = match opening {
                    #[cfg(any(target_os = "macos", target_os = "windows"))]
                    Opening::Surface(surface) => {
                        Some(pollster::block_on(Stage::open(&instance, surface)))
                    }
                    #[cfg(target_os = "linux")]
                    Opening::Sink(sink) => {
                        Some(pollster::block_on(Stage::open_offscreen(&instance, sink)))
                    }
                    #[cfg(target_os = "android")]
                    Opening::Later => None,
                };
                let stage = match opened {
                    Some(Ok(stage)) => Some(stage),
                    Some(Err(reason)) => {
                        thread.refuse(&reason);
                        return;
                    }
                    None => None,
                };
                if let Some(stage) = &stage {
                    // Compile the transitions now, so no switch waits for them.
                    stage.warm();
                }
                thread.run(&instance, stage);
            })
            .map_err(|err| failed(&err.to_string()))?;
        Ok(Self {
            messages,
            underlay,
            on_main,
            #[cfg(not(target_os = "android"))]
            scale,
            stopped,
            loaded: Arc::new(Mutex::new(None)),
        })
    }

    /// Whether the thread ended, after losing the GPU or failing to start.
    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    pub fn show(
        &self,
        visualizer: &str,
        area: StageArea,
        shuffled: bool,
        reduced_motion: bool,
    ) -> Result<(), CommandError> {
        let gone = || CommandError::internal("the visualizer stopped");
        self.set_area(area);
        // Visible first, so that Linux's drawing area takes the first frames.
        self.set_visible(true);
        let (shown, answer) = mpsc::channel();
        self.messages
            .send(Message::Show {
                visualizer: visualizer.to_owned(),
                shuffled,
                reduced_motion,
                shown,
            })
            .map_err(|_| gone())?;
        let result = match answer.recv_timeout(FIRST_FRAME) {
            Ok(result) => result.map_err(CommandError::internal),
            Err(RecvTimeoutError::Timeout) => Err(CommandError::internal(
                "the visualizer took too long to start",
            )),
            Err(RecvTimeoutError::Disconnected) => Err(gone()),
        };
        if result.is_err() {
            self.set_visible(false);
        }
        result
    }

    pub fn prepare(&self, visualizer: &str) {
        let _ = self.messages.send(Message::Prepare(visualizer.to_owned()));
    }

    pub fn set_area(&self, area: StageArea) {
        // On Android the window always claims a scale of 1, and the surface
        // events carry the real size.
        #[cfg(not(target_os = "android"))]
        {
            let scale = (self.scale)();
            let pixels = |length: f64| {
                // A display side is far below 2^32 pixels, and `max` rules out
                // negative and missing sizes.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let pixels = (length * scale).round().max(1.0) as u32;
                pixels
            };
            let _ = self
                .messages
                .send(Message::Resize(pixels(area.width), pixels(area.height)));
        }
        let underlay = Arc::clone(&self.underlay);
        (self.on_main)(Box::new(move || {
            underlay.set_area(Area {
                x: area.x,
                y: area.y,
                width: area.width,
                height: area.height,
                page_height: area.page_height,
            });
        }));
    }

    pub fn hide(&self) {
        let _ = self.messages.send(Message::Hide);
        self.set_visible(false);
    }

    pub fn next_look(&self) {
        let _ = self.messages.send(Message::NextLook);
    }

    pub fn set_beats(&self, beats: Option<BeatStructure>) {
        let _ = self.messages.send(Message::Beats(beats.map(Box::new)));
    }

    /// Whether the thread already has `track`'s map and loudness.
    pub fn holds_track(&self, track: TrackId) -> bool {
        self.loaded
            .lock()
            .is_ok_and(|loaded| *loaded == Some(track))
    }

    /// Names the playing track. The thread forgets another track's map and
    /// loudness at once, before the new ones load.
    pub fn begin_track(&self, track: Option<TrackId>) {
        if let Ok(mut loaded) = self.loaded.lock()
            && *loaded != track
        {
            *loaded = None;
        }
        let _ = self.messages.send(Message::Track(track));
    }

    /// Sends what was loaded for `track`.
    pub fn finish_track(
        &self,
        track: Option<TrackId>,
        map: Option<MusicMap>,
        reference: Option<LoudnessReference>,
    ) {
        if let Ok(mut loaded) = self.loaded.lock() {
            *loaded = track;
        }
        let _ = self.messages.send(Message::TrackData {
            track,
            map: map.map(Arc::new),
            reference,
        });
    }

    fn set_visible(&self, visible: bool) {
        let underlay = Arc::clone(&self.underlay);
        (self.on_main)(Box::new(move || underlay.set_visible(visible)));
    }
}

struct SetOnDrop(Arc<AtomicBool>);

impl Drop for SetOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct Thread {
    inbox: Receiver<Message>,
    /// For the threads that build visualizers to answer with.
    messages: Sender<Message>,
    look_up: LookUp,
    player: Arc<PlaybackEngine>,
    /// The beats and music map of the playing track, and the music events
    /// that every visualizer shares.
    conductor: Conductor,
    size: (u32, u32),
    visible: bool,
    /// Visualizer requested by the most recent `Show`.
    wanted: Option<String>,
    /// Most recent display info, re-applied if `Stage` opens lazily on Android.
    display: Option<Display>,
    /// Visualizers being built.
    building: HashSet<String>,
    /// Visualizers to build before anyone asks for them.
    prepare: VecDeque<String>,
    /// Built visualizers, least recently shown first.
    ready: Vec<Ready>,
    /// Whether the last of `ready` is on screen.
    on: bool,
    /// Whether the visualizer wanted was picked by Shuffle, which waits for a
    /// downbeat before the switch.
    shuffled: bool,
    /// Whether the person asked for less motion.
    reduced_motion: bool,
    /// The wait for that downbeat, once it has begun.
    wait: Option<Wait>,
    /// Pages waiting for a frame of the visualizer they asked for.
    waiting: Vec<(String, Sender<Result<(), String>>)>,
}

/// A built visualizer, kept to show again at once.
struct Ready {
    name: String,
    visualizer: Box<dyn Visualizer>,
    look: usize,
    /// The size it last drew at.
    size: (u32, u32),
}

impl Thread {
    /// Tells every page that asks why there is no picture.
    fn refuse(self, reason: &str) {
        log::error!("visualizer: {reason}");
        while let Ok(message) = self.inbox.recv_timeout(FIRST_FRAME) {
            if let Message::Show { shown, .. } = message {
                let _ = shown.send(Err(reason.to_owned()));
                return;
            }
        }
    }

    fn fail_waiting(&mut self, reason: &str) {
        log::error!("visualizer: {reason}");
        for (_, page) in self.waiting.drain(..) {
            let _ = page.send(Err(reason.to_owned()));
        }
    }

    fn is_ready(&self, name: &str) -> bool {
        self.ready.iter().any(|ready| ready.name == name)
    }

    /// Drops the least recently shown visualizers beyond `KEEP`, but never
    /// the one on screen, the one asked for, or the one a transition is
    /// leaving, which is still drawn.
    fn trim(&mut self, leaving: Option<&str>) {
        while self.ready.len() > KEEP {
            let last = self.ready.len() - 1;
            let Some(index) = self.ready.iter().enumerate().position(|(index, ready)| {
                !(self.on && index == last)
                    && self.wanted.as_deref() != Some(ready.name.as_str())
                    && leaving != Some(ready.name.as_str())
            }) else {
                return;
            };
            let dropped = self.ready.remove(index);
            log::info!("visualizer: let go of {}", dropped.name);
        }
    }

    /// Starts building the visualizer asked for, and those to prepare, that
    /// aren't built or being built. Building takes up to a second or two each
    /// on a cold start, so each has a thread of its own, and the one asked for
    /// never waits behind the others. Android stops the app's main thread
    /// until the drawing thread has let go of a surface that is going away, so
    /// the drawing thread must not build either.
    fn build_next(&mut self, stage: &Stage) {
        let wanted = self.wanted.clone().filter(|_| self.visible);
        let mut later = VecDeque::new();
        let prepare = std::mem::take(&mut self.prepare);
        for name in wanted.iter().cloned().chain(prepare) {
            if self.is_ready(&name) || self.building.contains(&name) {
                continue;
            }
            // Building more than can be kept would only throw them away.
            if wanted.as_ref() != Some(&name) && self.ready.len() + self.building.len() >= KEEP {
                continue;
            }
            if self.building.len() >= BUILDS_AT_ONCE && wanted.as_ref() != Some(&name) {
                if !later.contains(&name) {
                    later.push_back(name);
                }
                continue;
            }
            let build = Build {
                name: name.clone(),
                made: None,
                messages: self.messages.clone(),
            };
            let (device, queue) = (stage.device().clone(), stage.queue().clone());
            let format = stage.format();
            let started = std::thread::Builder::new()
                .name("visualizer build".into())
                .spawn(move || {
                    let mut build = build;
                    build.made = make(&build.name, &device, &queue, format);
                    drop(build); // Sends the answer.
                })
                .inspect_err(|err| log::error!("visualizer: {err}"))
                .is_ok();
            if started {
                self.building.insert(name);
            }
        }
        self.prepare = later;
    }

    #[allow(unused_variables)]
    fn run(mut self, instance: &wgpu::Instance, mut stage: Option<Stage>) {
        let mut last = Instant::now();
        let mut covered = false;
        let mut warned = false;
        let mut shown_at = Instant::now();
        let mut frames = 0_u32;
        let mut checked = Instant::now();
        loop {
            let has_surface = stage.as_ref().is_some_and(Stage::has_surface);
            if let Some(stage) = &stage {
                self.build_next(stage);
            }
            let switch = self
                .wanted
                .as_deref()
                .is_some_and(|name| self.is_ready(name));
            // Waits for work while hidden, while Android has no surface, and
            // while nothing is built to show, so it costs nothing then. While
            // another is being built, the one on screen goes on moving.
            let message = if !self.visible || !has_surface || !(self.on || switch) {
                self.inbox
                    .recv()
                    .map_err(|_| RecvTimeoutError::Disconnected)
            } else if covered {
                self.inbox.recv_timeout(COVERED_WAIT)
            } else {
                self.inbox.try_recv().map_err(|err| match err {
                    TryRecvError::Empty => RecvTimeoutError::Timeout,
                    TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
                })
            };
            match message {
                Ok(Message::Show {
                    visualizer: name,
                    shuffled,
                    reduced_motion,
                    shown,
                }) => {
                    // An older request is over, though it never drew. The page
                    // ignores answers to requests it has since replaced.
                    for (_, page) in self.waiting.drain(..) {
                        let _ = page.send(Ok(()));
                    }
                    self.wanted = Some(name.clone());
                    self.shuffled = shuffled;
                    self.reduced_motion = reduced_motion;
                    self.wait = None;
                    (self.look_up)();
                    self.visible = true;
                    covered = false;
                    last = Instant::now();
                    shown_at = last;
                    frames = 0;
                    self.waiting.push((name, shown));
                    continue;
                }
                Ok(Message::Prepare(name)) => {
                    // Android has no GPU open until it first shows a surface.
                    if stage.is_some() && !self.prepare.contains(&name) {
                        self.prepare.push_back(name);
                    }
                    continue;
                }
                Ok(Message::Built { name, made }) => {
                    self.building.remove(&name);
                    match (made, &stage) {
                        (Some(mut made), Some(stage)) => {
                            let size = stage.size();
                            made.resize(stage.device(), size.0, size.1);
                            // Built but not yet shown, so the first to go.
                            self.ready.insert(
                                0,
                                Ready {
                                    name,
                                    visualizer: made,
                                    look: 0,
                                    size,
                                },
                            );
                            let leaving = stage.leaving().map(str::to_owned);
                            self.trim(leaving.as_deref());
                        }
                        (None, _) if self.wanted.as_deref() == Some(name.as_str()) => {
                            self.fail_waiting(&format!("could not build {name}"));
                            self.wanted = None;
                            self.visible = false;
                            self.on = false;
                        }
                        _ => {}
                    }
                    continue;
                }
                #[cfg(not(target_os = "android"))]
                Ok(Message::Resize(width, height)) => {
                    self.size = (width, height);
                    continue;
                }
                Ok(Message::Hide) => {
                    if self.visible {
                        let seconds = shown_at.elapsed().as_secs_f64();
                        log::info!(
                            "visualizer: drew {frames} frames of {}x{} in {seconds:.1} s, {:.0} a second",
                            self.size.0,
                            self.size.1,
                            f64::from(frames) / seconds.max(0.001),
                        );
                    }
                    self.visible = false;
                    self.on = false;
                    self.wanted = None;
                    if let Some(stage) = &mut stage {
                        stage.rest();
                    }
                    // Nothing will be drawn for the pages still waiting. The
                    // page ignores answers to requests it has since replaced.
                    for (_, page) in self.waiting.drain(..) {
                        let _ = page.send(Ok(()));
                    }
                    continue;
                }
                Ok(Message::NextLook) => {
                    if let Some(ready) = self.ready.last_mut().filter(|_| self.on) {
                        ready.look = (ready.look + 1) % ready.visualizer.looks();
                        ready.visualizer.set_look(ready.look, false);
                    }
                    continue;
                }
                Ok(Message::Beats(beats)) => {
                    self.conductor.set_beats(beats);
                    continue;
                }
                Ok(Message::Track(track)) => {
                    self.conductor.set_track(track);
                    continue;
                }
                Ok(Message::TrackData {
                    track,
                    map,
                    reference,
                }) => {
                    self.conductor.set_track_data(track, map, reference);
                    continue;
                }
                Ok(Message::Display(display)) => {
                    self.display = Some(display);
                    if let Some(stage) = &mut stage {
                        stage.set_display(display);
                    }
                    continue;
                }
                #[cfg(target_os = "android")]
                Ok(Message::Surface(event)) => {
                    match event {
                        overtone_underlay::SurfaceEvent::Created(native) => {
                            let size = native.size();
                            let surface = match instance.create_surface(native) {
                                Ok(surface) => surface,
                                Err(err) => {
                                    self.fail_waiting(&format!(
                                        "could not create Vulkan surface: {err}"
                                    ));
                                    return;
                                }
                            };
                            if let Some(stage) = &mut stage {
                                stage.attach_surface(surface);
                            } else {
                                match pollster::block_on(Stage::open(instance, surface)) {
                                    Ok(mut opened) => {
                                        opened.warm();
                                        if let Some(display) = self.display {
                                            opened.set_display(display);
                                        }
                                        stage = Some(opened);
                                    }
                                    Err(reason) => {
                                        self.fail_waiting(&reason);
                                        return;
                                    }
                                }
                            }
                            self.size = size;
                            covered = false;
                            last = Instant::now();
                        }
                        overtone_underlay::SurfaceEvent::Changed(width, height) => {
                            self.size = (width, height);
                        }
                        overtone_underlay::SurfaceEvent::Destroyed(ack) => {
                            if let Some(stage) = &mut stage {
                                stage.detach_surface();
                            }
                            let _ = ack.send(());
                            // Nobody can see it until there is a surface again,
                            // which may take longer than the page waits.
                            for (_, page) in self.waiting.drain(..) {
                                let _ = page.send(Ok(()));
                            }
                        }
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if !self.visible {
                continue;
            }
            let Some(stage) = &mut stage else {
                continue;
            };
            if !stage.has_surface() {
                continue;
            }
            if let Some(index) = self
                .wanted
                .as_deref()
                .and_then(|wanted| self.ready.iter().position(|ready| ready.name == wanted))
            {
                // Asked again for the one already on screen.
                let already = self.on && index + 1 == self.ready.len();
                let switching = self.on && !already;
                // A switch made by Shuffle waits for the next downbeat, so the
                // change lands with the music. The one on screen goes on.
                let state = self.player.state();
                #[allow(clippy::cast_possible_truncation)]
                let in_music = self.conductor.beat_at(state.position_sec as f32);
                let ready_to_go = !(switching && self.shuffled) || {
                    let now = Instant::now();
                    let wait = *self
                        .wait
                        .get_or_insert_with(|| Wait::new(now, &in_music, state.playing));
                    wait.over(now, &in_music, state.playing)
                };
                if ready_to_go {
                    stage.set_reduced_motion(self.reduced_motion);
                    let how = Switch {
                        shuffled: self.shuffled,
                        beat: in_music,
                        // The visualizer being left goes on being drawn.
                        live: true,
                    };
                    // The most recently shown goes last.
                    let mut ready = self.ready.remove(index);
                    match self.ready.last_mut().filter(|_| switching) {
                        // A transition from the one on screen.
                        Some(leaving) => {
                            stage.switch(leaving.visualizer.as_mut(), &ready.name, how);
                        }
                        None => stage.follow(&ready.name),
                    }
                    if !already {
                        // It takes the stage, from another or from hiding.
                        ready.visualizer.show();
                    }
                    self.ready.push(ready);
                    self.wanted = None;
                    self.shuffled = false;
                    self.wait = None;
                    self.on = true;
                    last = Instant::now();
                    let leaving = stage.leaving().map(str::to_owned);
                    self.trim(leaving.as_deref());
                }
            }
            let Some(last_index) = self.ready.len().checked_sub(1).filter(|_| self.on) else {
                continue;
            };
            // Only the last of a run of sizes is worth allocating for.
            if stage.size() != self.size {
                stage.resize(self.size.0, self.size.1);
                self.size = stage.size();
            }
            // The visualizer being left keeps moving while a transition lasts.
            let leaving_at = stage.leaving().and_then(|name| {
                self.ready[..last_index]
                    .iter()
                    .position(|ready| ready.name == name)
            });
            let (before, last_ready) = self.ready.split_at_mut(last_index);
            let ready = &mut last_ready[0];
            let mut leaving = leaving_at.map(|at| &mut before[at]);
            for visualizer in leaving
                .iter_mut()
                .map(|leaving| &mut **leaving)
                .chain([&mut *ready])
            {
                if visualizer.size != stage.size() {
                    visualizer.size = stage.size();
                    visualizer.visualizer.resize(
                        stage.device(),
                        visualizer.size.0,
                        visualizer.size.1,
                    );
                }
            }
            let now = Instant::now();
            if now.duration_since(checked) >= DISPLAY_CHECK {
                checked = now;
                (self.look_up)();
            }
            let repeated = stage.repeat();
            let drawn = repeated.unwrap_or_else(|| {
                let dt = now.duration_since(last).as_secs_f32().min(LONGEST_STEP);
                last = now;
                let frame = Frame::parse(&self.player.visualizer_frame()).unwrap_or_else(|| {
                    if !warned {
                        log::error!(
                            "visualizer: the audio engine sent a frame in an unknown layout"
                        );
                        warned = true;
                    }
                    Frame::default()
                });
                // One conductor serves every visualizer, so the events stay
                // warm when another one takes over, and the one being left
                // gets the same moment as the one arriving.
                let beat = self.conductor.step(dt, &frame);
                let moment = self.conductor.moment(&frame, &beat);
                stage.draw_with(
                    ready.visualizer.as_mut(),
                    leaving
                        .as_mut()
                        .map(|leaving| -> &mut dyn Visualizer { leaving.visualizer.as_mut() }),
                    dt,
                    &moment,
                )
            });
            covered = drawn == Drawn::Occluded;
            frames += u32::from(repeated.is_none() && drawn == Drawn::Presented);
            match drawn {
                // Covered by another window, it draws once someone can see it.
                Drawn::Presented | Drawn::Occluded => {
                    let name = ready.name.as_str();
                    self.waiting.retain(|(wanted, page)| {
                        if wanted != name {
                            return true;
                        }
                        let _ = page.send(Ok(()));
                        false
                    });
                }
                Drawn::Lost => {
                    self.fail_waiting("lost the GPU");
                    return;
                }
                Drawn::Retry => {}
            }
        }
    }
}

/// Reports a build when dropped, so that a panic in it counts as a failure
/// instead of leaving the page waiting.
struct Build {
    name: String,
    made: Option<Box<dyn Visualizer>>,
    messages: Sender<Message>,
}

impl Drop for Build {
    fn drop(&mut self) {
        let _ = self.messages.send(Message::Built {
            name: std::mem::take(&mut self.name),
            made: self.made.take(),
        });
    }
}

fn make(
    name: &str,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
) -> Option<Box<dyn Visualizer>> {
    let started = Instant::now();
    let made: Box<dyn Visualizer> = match name {
        "particles" => Box::new(Particles::new(device, queue, format, Quality::default())),
        "blackHole" => Box::new(BlackHole::new(
            device,
            queue,
            format,
            black_hole::Quality::default(),
        )),
        "ink" => Box::new(Ink::new(device, queue, format, ink::Quality::default())),
        "oscilloscope" => Box::new(Oscilloscope::new(
            device,
            queue,
            format,
            oscilloscope::Quality::default(),
        )),
        "fractal" => Box::new(Fractal::new(device, queue, format)),
        "pulsar" => Box::new(Pulsar::new(
            device,
            queue,
            format,
            pulsar::Quality::default(),
        )),
        _ => return None,
    };
    log::info!("visualizer: built {name} in {:.0?}", started.elapsed());
    Some(made)
}
