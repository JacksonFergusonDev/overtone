//! The thread that draws native visualizers, and the messages that steer it.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use overtone_audio::PlaybackEngine;
use overtone_core::model::{BeatStructure, MusicMap, TrackId};
use overtone_underlay::{Area, Underlay};
use overtone_visualizer::deck::DeckColors;
use overtone_visualizer::levels::LoudnessReference;
use overtone_visualizer::music::Conductor;
use overtone_visualizer::pace::Display;
#[cfg(target_os = "linux")]
use overtone_visualizer::stage::Sink;
use overtone_visualizer::stage::{Drawn, Stage, Switch};
use overtone_visualizer::transition::Wait;
use overtone_visualizer::{Visualizer, VisualizerKind};
use tauri::{Runtime, Webview};

use crate::error::CommandError;
use crate::stage::deck::{self, Deck};
use crate::stage::owner::{Owner, Places};
use crate::stage::shelf::Shelf;
use crate::stage::{Headroom, look_up_display};

/// The visualizers drawn here, by their names in the page.
pub const VISUALIZERS: &[&str] = &[
    VisualizerKind::Particles.id(),
    VisualizerKind::BlackHole.id(),
    VisualizerKind::Ink.id(),
    VisualizerKind::Oscilloscope.id(),
    VisualizerKind::Fractal.id(),
    VisualizerKind::Pulsar.id(),
];

/// Longest the simulation steps at once, so a stall doesn't launch it.
const LONGEST_STEP: f32 = 1.0 / 20.0;
/// How often to check which display the window is on and what it can do.
/// Asking takes a fifth of a millisecond, and covers every way that can change:
/// moving the window, a new display mode, or Low Power Mode.
const DISPLAY_CHECK: Duration = Duration::from_secs(1);
/// How long to wait before drawing again while the window is covered.
const COVERED_WAIT: Duration = Duration::from_millis(100);
/// Longest to wait for the GPU to finish with memory that was let go of.
const RELEASE_WAIT: Duration = Duration::from_secs(1);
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
        /// What it was built to draw in.
        format: wgpu::TextureFormat,
    },
    /// Android reports sizes with its surface events instead.
    #[cfg(not(target_os = "android"))]
    Resize(u32, u32),
    ShowDeck {
        colors: DeckColors,
        reduced_motion: bool,
        /// Whether the layout keeps room for captions.
        captions: bool,
        shown: Sender<Result<(), String>>,
    },
    Hide(Owner),
    /// Something the deck view shows may have changed.
    Changed,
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
    /// The display's limits, and how far past white it can go.
    Display(Display, Headroom),
    /// Whether the person asked for HDR highlights.
    Hdr(bool),
    /// The hue to pull the picture's colors toward, in radians.
    Hue(Option<f32>),
    #[cfg(target_os = "android")]
    Surface(overtone_underlay::SurfaceEvent),
    /// Asks which visualizers are built and whether each holds pictures.
    #[cfg(test)]
    Inspect(Sender<Vec<(String, bool)>>),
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
            look_up_display(&page, move |display, headroom| {
                let _ = found.send(Message::Display(display, headroom));
            });
        });
        look_up();
        let changed = messages.clone();
        player.on_deck_change(move || {
            let _ = changed.send(Message::Changed);
        });
        let stopped = Arc::new(AtomicBool::new(false));
        let thread = Thread {
            inbox,
            messages: messages.clone(),
            look_up,
            player: Arc::clone(player),
            others: VISUALIZERS,
            conductor: Conductor::default(),
            size: (1, 1),
            tenant: Tenant::Nobody,
            wanted: None,
            display: None,
            hdr: false,
            headroom: Headroom::default(),
            hue: None,
            building: HashSet::new(),
            prepare: VecDeque::new(),
            shelf: Shelf::default(),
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

    /// Asks for `visualizer`. Returns where the answer comes once a frame of
    /// it is on screen, for [`Self::first_frame`].
    pub fn show(
        &self,
        visualizer: &str,
        shuffled: bool,
        reduced_motion: bool,
    ) -> Result<Receiver<Result<(), String>>, CommandError> {
        let (shown, answer) = mpsc::channel();
        self.send(Message::Show {
            visualizer: visualizer.to_owned(),
            shuffled,
            reduced_motion,
            shown,
        })?;
        Ok(answer)
    }

    /// Asks for the deck view, answering like [`Self::show`].
    pub fn show_deck(
        &self,
        colors: DeckColors,
        reduced_motion: bool,
        captions: bool,
    ) -> Result<Receiver<Result<(), String>>, CommandError> {
        let (shown, answer) = mpsc::channel();
        self.send(Message::ShowDeck {
            colors,
            reduced_motion,
            captions,
            shown,
        })?;
        Ok(answer)
    }

    pub fn first_frame(answer: &Receiver<Result<(), String>>) -> Result<(), CommandError> {
        match answer.recv_timeout(FIRST_FRAME) {
            Ok(result) => result.map_err(CommandError::internal),
            Err(RecvTimeoutError::Timeout) => Err(CommandError::internal(
                "the visualizer took too long to start",
            )),
            Err(RecvTimeoutError::Disconnected) => Err(gone()),
        }
    }

    fn send(&self, message: Message) -> Result<(), CommandError> {
        self.messages.send(message).map_err(|_| gone())
    }

    pub fn prepare(&self, visualizer: &str) {
        let _ = self.messages.send(Message::Prepare(visualizer.to_owned()));
    }

    /// Pixels per unit of the page. Off the main thread this waits for it.
    /// On Android the window always claims a scale of 1, and the surface
    /// events carry the real size, so there is none.
    #[cfg_attr(not(target_os = "android"), allow(clippy::unnecessary_wraps))]
    #[cfg_attr(target_os = "android", allow(clippy::unused_self))]
    pub fn scale(&self) -> Option<f64> {
        #[cfg(target_os = "android")]
        {
            None
        }
        #[cfg(not(target_os = "android"))]
        {
            Some((self.scale)())
        }
    }

    /// Puts the native view at `owner`'s newest place. Never waits.
    pub fn place(&self, places: &Arc<Mutex<Places>>, owner: Owner, scale: Option<f64>) {
        let Some(area) = newest(places, owner) else {
            return;
        };
        #[cfg(not(target_os = "android"))]
        if let Some(scale) = scale {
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
        #[cfg(target_os = "android")]
        let _ = (scale, area);
        let underlay = Arc::clone(&self.underlay);
        let places = Arc::clone(places);
        // The main thread runs its own requests at once and the others' in
        // turn, so it reads the place when it gets there, not before.
        (self.on_main)(Box::new(move || {
            let Some(area) = newest(&places, owner) else {
                return;
            };
            underlay.set_area(Area {
                x: area.x,
                y: area.y,
                width: area.width,
                height: area.height,
                page_height: area.page_height,
            });
        }));
    }

    pub fn hide(&self, owner: Owner) {
        let _ = self.messages.send(Message::Hide(owner));
        self.set_visible(false);
    }

    pub fn next_look(&self) {
        let _ = self.messages.send(Message::NextLook);
    }

    pub fn set_hdr(&self, hdr: bool) {
        let _ = self.messages.send(Message::Hdr(hdr));
    }

    pub fn set_hue(&self, hue: Option<f32>) {
        let _ = self.messages.send(Message::Hue(hue));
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

    pub fn set_visible(&self, visible: bool) {
        let underlay = Arc::clone(&self.underlay);
        (self.on_main)(Box::new(move || underlay.set_visible(visible)));
    }
}

fn newest(places: &Mutex<Places>, owner: Owner) -> Option<crate::ipc::StageArea> {
    places.lock().ok()?.newest(owner)
}

fn gone() -> CommandError {
    CommandError::internal("the visualizer stopped")
}

/// Which view the thread is drawing for.
enum Tenant {
    Nobody,
    /// The visualizers, whose state the thread keeps either way.
    Visualizer,
    Deck(Box<Deck>),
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
    /// What to get ready once the Visualizer has drawn.
    others: &'static [&'static str],
    /// The beats and music map of the playing track, and the music events
    /// that every visualizer shares.
    conductor: Conductor,
    size: (u32, u32),
    tenant: Tenant,
    /// Visualizer requested by the most recent `Show`.
    wanted: Option<String>,
    /// Most recent display info, re-applied if `Stage` opens lazily on Android.
    display: Option<Display>,
    /// Whether the person asked for HDR highlights.
    hdr: bool,
    /// How far past white the display can go.
    headroom: Headroom,
    /// The hue to pull the picture's colors toward.
    hue: Option<f32>,
    /// Visualizers being built.
    building: HashSet<String>,
    /// Visualizers to build before anyone asks for them.
    prepare: VecDeque<String>,
    /// Built visualizers.
    shelf: Shelf,
    /// Whether the last of `shelf` is on screen.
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

impl Thread {
    /// Tells every page that asks why there is no picture.
    fn refuse(self, reason: &str) {
        log::error!("visualizer: {reason}");
        while let Ok(message) = self.inbox.recv_timeout(FIRST_FRAME) {
            if let Message::Show { shown, .. } | Message::ShowDeck { shown, .. } = message {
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

    /// Draws in HDR if it was asked for and the display can show it. A change
    /// drops every visualizer built for the old format. The one on screen is
    /// asked for again, and while the Visualizer is closed so is the one kept
    /// ready. Each comes back with the look it had.
    fn apply_hdr(&mut self, stage: &mut Stage) {
        if !stage.set_hdr(self.hdr && self.headroom.potential > 1.0) {
            return;
        }
        if self.on && self.wanted.is_none() {
            self.wanted = self.shelf.ready.last().map(|ready| ready.name.clone());
        }
        self.on = false;
        self.wait = None;
        let dropped = self.shelf.take_down();
        if self.visualizing() {
            // Once the one on screen has drawn, it asks for the rest.
            self.prepare.clear();
        } else {
            self.prepare.extend(dropped);
        }
        release(stage);
    }

    fn visualizing(&self) -> bool {
        matches!(self.tenant, Tenant::Visualizer)
    }

    /// Waits for the next message, or until the shelf is due to close.
    fn receive(&self) -> Result<Message, RecvTimeoutError> {
        match self.shelf.closes_at() {
            Some(at) => self
                .inbox
                .recv_timeout(at.saturating_duration_since(Instant::now())),
            None => self
                .inbox
                .recv()
                .map_err(|_| RecvTimeoutError::Disconnected),
        }
    }

    /// Has the deck view draw again, which it wouldn't on its own while paused.
    fn disturb_deck(&mut self) {
        if let Tenant::Deck(deck) = &mut self.tenant {
            deck.disturb();
        }
    }

    /// Stops drawing, and frees the memory that only drawing needs.
    fn leave(&mut self, stage: Option<&mut Stage>) {
        self.tenant = Tenant::Nobody;
        self.on = false;
        self.wanted = None;
        // Opening the Visualizer again asks for the rest again.
        self.prepare.clear();
        self.shelf.close(Instant::now());
        if let Some(stage) = stage {
            stage.rest();
            release(stage);
        }
    }

    /// Starts building the visualizer asked for, and those to prepare, that
    /// aren't built or being built. Building takes up to a second or two each
    /// on a cold start, so each has a thread of its own, and the one asked for
    /// never waits behind the others. Android stops the app's main thread
    /// until the drawing thread has let go of a surface that is going away, so
    /// the drawing thread must not build either.
    fn build_next(&mut self, stage: &Stage) {
        let wanted = self.wanted.clone().filter(|_| self.visualizing());
        if wanted.is_none() && self.hdr && self.display.is_none() {
            // Whether to build for HDR depends on the display, which is about
            // to answer.
            return;
        }
        let mut later = VecDeque::new();
        let prepare = std::mem::take(&mut self.prepare);
        for name in wanted.iter().cloned().chain(prepare) {
            if self.shelf.holds(&name) || self.building.contains(&name) {
                continue;
            }
            // Building more than can be kept would only throw them away.
            if wanted.as_ref() != Some(&name) && !self.shelf.has_room(&name) {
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
                format: stage.format(),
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
        let mut shown_at = Instant::now();
        let mut frames = 0_u32;
        let mut checked = Instant::now();
        loop {
            if self.shelf.tidy(Instant::now())
                && let Some(stage) = &stage
            {
                release(stage);
            }
            let has_surface = stage.as_ref().is_some_and(Stage::has_surface);
            if let Some(stage) = &stage {
                self.build_next(stage);
            }
            let switch = self
                .wanted
                .as_deref()
                .is_some_and(|name| self.shelf.holds(name));
            // Waits for work while hidden, while Android has no surface, and
            // while nothing is built to show, so it costs nothing then. While
            // another is being built, the one on screen goes on moving.
            let deck_wait = match &self.tenant {
                Tenant::Deck(deck) if has_surface => Some(deck.wait()),
                _ => None,
            };
            let message = if let Some(wait) = deck_wait {
                match wait {
                    deck::Wait::Display => self.inbox.try_recv().map_err(|err| match err {
                        TryRecvError::Empty => RecvTimeoutError::Timeout,
                        TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
                    }),
                    deck::Wait::For(wait) => self.inbox.recv_timeout(wait),
                    // Nothing moves until a message, but the shelf still
                    // closes in its time.
                    deck::Wait::Message => self.receive(),
                }
            } else if !self.visualizing() || !has_surface || !(self.on || switch) {
                self.receive()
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
                    self.shelf.open();
                    self.shelf.favor(&name);
                    self.shuffled = shuffled;
                    self.reduced_motion = reduced_motion;
                    self.wait = None;
                    (self.look_up)();
                    if let Tenant::Deck(deck) = &mut self.tenant {
                        deck.answer(&Ok(()));
                    }
                    self.tenant = Tenant::Visualizer;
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
                        if !self.visualizing() {
                            self.shelf.favor(&name);
                        }
                        self.prepare.push_back(name);
                    }
                    continue;
                }
                Ok(Message::Built { name, made, format }) => {
                    self.building.remove(&name);
                    if stage.as_ref().is_some_and(|stage| stage.format() != format) {
                        // HDR was switched while it was being built.
                        self.prepare.push_back(name);
                    } else if let Some(made) = made {
                        // It gets its pictures when it is first drawn.
                        self.shelf.add(name, made);
                    } else if self.wanted.as_deref() == Some(name.as_str()) {
                        self.fail_waiting(&format!("could not build {name}"));
                        self.leave(stage.as_mut());
                    }
                    continue;
                }
                #[cfg(not(target_os = "android"))]
                Ok(Message::Resize(width, height)) => {
                    self.size = (width, height);
                    self.disturb_deck();
                    continue;
                }
                Ok(Message::ShowDeck {
                    colors,
                    reduced_motion,
                    captions,
                    shown,
                }) => {
                    (self.look_up)();
                    if let Tenant::Deck(deck) = &mut self.tenant {
                        deck.ask(colors, reduced_motion, captions, shown);
                    } else {
                        // The visualizer keeps its state for next time.
                        self.leave(stage.as_mut());
                        for (_, page) in self.waiting.drain(..) {
                            let _ = page.send(Ok(()));
                        }
                        let mut deck = Box::new(Deck::new(colors, reduced_motion));
                        deck.ask(colors, reduced_motion, captions, shown);
                        self.tenant = Tenant::Deck(deck);
                    }
                    continue;
                }
                Ok(Message::Hide(Owner::Deck)) => {
                    if let Tenant::Deck(deck) = &mut self.tenant {
                        deck.answer(&Ok(()));
                        self.tenant = Tenant::Nobody;
                    }
                    continue;
                }
                Ok(Message::Hide(Owner::Visualizer)) => {
                    if matches!(self.tenant, Tenant::Deck(_)) {
                        continue;
                    }
                    if self.visualizing() {
                        let seconds = shown_at.elapsed().as_secs_f64();
                        log::info!(
                            "visualizer: drew {frames} frames of {}x{} in {seconds:.1} s, {:.0} a second",
                            self.size.0,
                            self.size.1,
                            f64::from(frames) / seconds.max(0.001),
                        );
                    }
                    self.leave(stage.as_mut());
                    // Nothing will be drawn for the pages still waiting. The
                    // page ignores answers to requests it has since replaced.
                    for (_, page) in self.waiting.drain(..) {
                        let _ = page.send(Ok(()));
                    }
                    continue;
                }
                // Draw below, as when the time is up.
                Ok(Message::Changed) => {}
                Ok(Message::NextLook) => {
                    if let Some(ready) = self.shelf.ready.last_mut().filter(|_| self.on) {
                        ready.look = (ready.look + 1) % ready.visualizer.looks();
                        ready.visualizer.set_look(ready.look, false);
                    }
                    continue;
                }
                Ok(Message::Hdr(hdr)) => {
                    self.hdr = hdr;
                    if let Some(stage) = &mut stage {
                        self.apply_hdr(stage);
                    }
                    self.disturb_deck();
                    continue;
                }
                Ok(Message::Hue(hue)) => {
                    self.hue = hue;
                    if let Some(stage) = &mut stage {
                        stage.set_hue(hue);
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
                Ok(Message::Display(display, headroom)) => {
                    self.display = Some(display);
                    self.headroom = headroom;
                    if let Some(stage) = &mut stage {
                        stage.set_display(display);
                        self.apply_hdr(stage);
                        stage.set_headroom(headroom.current);
                    }
                    self.disturb_deck();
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
                                        opened.set_hue(self.hue);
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
                            self.disturb_deck();
                            self.size = size;
                            covered = false;
                            last = Instant::now();
                        }
                        overtone_underlay::SurfaceEvent::Changed(width, height) => {
                            self.size = (width, height);
                            self.disturb_deck();
                        }
                        overtone_underlay::SurfaceEvent::Destroyed(ack) => {
                            if let Some(stage) = &mut stage {
                                stage.detach_surface();
                            }
                            if let Tenant::Deck(deck) = &mut self.tenant {
                                deck.answer(&Ok(()));
                            }
                            let _ = ack.send(());
                            // The app may be in the background for long.
                            self.shelf.rest_except(&[]);
                            if let Some(stage) = &stage {
                                release(stage);
                            }
                            // Nobody can see it until there is a surface again,
                            // which may take longer than the page waits.
                            for (_, page) in self.waiting.drain(..) {
                                let _ = page.send(Ok(()));
                            }
                        }
                    }
                    continue;
                }
                #[cfg(test)]
                Ok(Message::Inspect(answer)) => {
                    let built = self.shelf.ready.iter();
                    let built = built.map(|r| (r.name.clone(), r.size.is_some()));
                    let _ = answer.send(built.collect());
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if matches!(self.tenant, Tenant::Nobody) {
                continue;
            }
            let Some(stage) = &mut stage else {
                continue;
            };
            if !stage.has_surface() {
                continue;
            }
            if let Tenant::Deck(deck) = &mut self.tenant {
                if stage.size() != self.size {
                    stage.resize(self.size.0, self.size.1);
                    self.size = stage.size();
                }
                let now = Instant::now();
                if now.duration_since(checked) >= DISPLAY_CHECK {
                    checked = now;
                    (self.look_up)();
                }
                if deck.draw(stage, &self.player) == Some(Drawn::Lost) {
                    deck.answer(&Err("lost the GPU".to_owned()));
                    return;
                }
                continue;
            }
            if let Some(index) = self
                .wanted
                .as_deref()
                .and_then(|wanted| self.shelf.position(wanted))
            {
                // Asked again for the one already on screen.
                let already = self.on && index + 1 == self.shelf.ready.len();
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
                    let mut ready = self.shelf.ready.remove(index);
                    match self.shelf.ready.last_mut().filter(|_| switching) {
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
                    self.shelf.ready.push(ready);
                    self.wanted = None;
                    self.shuffled = false;
                    self.wait = None;
                    // Phones have less memory and slower compilers, so there
                    // each is built when it is first asked for.
                    if !self.on && !cfg!(target_os = "android") {
                        // The Visualizer opened: get the others ready to
                        // switch to, once this one has drawn.
                        self.prepare
                            .extend(self.others.iter().map(ToString::to_string));
                    }
                    self.on = true;
                    last = Instant::now();
                }
            }
            let Some(last_index) = self.shelf.ready.len().checked_sub(1).filter(|_| self.on) else {
                continue;
            };
            // Only the last of a run of sizes is worth allocating for.
            if stage.size() != self.size {
                stage.resize(self.size.0, self.size.1);
                self.size = stage.size();
            }
            // The visualizer being left keeps moving while a transition lasts.
            let leaving_at = stage.leaving().and_then(|name| {
                self.shelf.ready[..last_index]
                    .iter()
                    .position(|ready| ready.name == name)
            });
            let (before, last_ready) = self.shelf.ready.split_at_mut(last_index);
            let ready = &mut last_ready[0];
            for (index, idle) in before.iter_mut().enumerate() {
                // Off screen, or gone from it now the transition is over.
                if leaving_at != Some(index) {
                    idle.rest();
                }
            }
            let mut leaving = leaving_at.map(|at| &mut before[at]);
            for visualizer in leaving
                .iter_mut()
                .map(|leaving| &mut **leaving)
                .chain([&mut *ready])
            {
                visualizer.fit(stage.device(), stage.size());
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
                let frame = self.player.visualizer_frame();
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

/// Waits for the GPU to finish the last frame, so that memory let go of since
/// is freed now. Otherwise it waits for the next frame, and none is coming.
fn release(stage: &Stage) {
    let done = stage.device().poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: Some(RELEASE_WAIT),
    });
    if let Err(err) = done {
        log::warn!("visualizer: the GPU is slow to free memory: {err}");
    }
}

/// Reports a build when dropped, so that a panic in it counts as a failure
/// instead of leaving the page waiting.
struct Build {
    name: String,
    format: wgpu::TextureFormat,
    made: Option<Box<dyn Visualizer>>,
    messages: Sender<Message>,
}

impl Drop for Build {
    fn drop(&mut self) {
        let _ = self.messages.send(Message::Built {
            name: std::mem::take(&mut self.name),
            made: self.made.take(),
            format: self.format,
        });
    }
}

fn make(
    name: &str,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
) -> Option<Box<dyn Visualizer>> {
    let kind = VisualizerKind::from_id(name)?;
    let started = Instant::now();
    let made = kind.build(device, queue, format);
    log::info!("visualizer: built {name} in {:.0?}", started.elapsed());
    Some(made)
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use overtone_visualizer::stage::Sink;

    use super::*;

    struct Nowhere;

    impl Sink for Nowhere {
        fn ready(&self) -> bool {
            true
        }
        fn show(&self, _pixels: Vec<u8>, _width: u32, _height: u32) {}
    }

    const PATIENCE: Duration = Duration::from_secs(120);

    fn built(messages: &Sender<Message>) -> Vec<(String, bool)> {
        let (answer, built) = mpsc::channel();
        messages.send(Message::Inspect(answer)).unwrap();
        built.recv_timeout(PATIENCE).expect("the thread runs")
    }

    /// Asks what is built until `done` is happy with it.
    fn wait_for(messages: &Sender<Message>, what: &str, done: impl Fn(&[(String, bool)]) -> bool) {
        let until = Instant::now() + PATIENCE;
        loop {
            let built = built(messages);
            if done(&built) {
                return;
            }
            assert!(Instant::now() < until, "{what}: {built:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn show(messages: &Sender<Message>, name: &str) {
        let (shown, answer) = mpsc::channel();
        messages
            .send(Message::Show {
                visualizer: name.to_owned(),
                shuffled: false,
                reduced_motion: false,
                shown,
            })
            .unwrap();
        assert_eq!(answer.recv_timeout(PATIENCE), Ok(Ok(())), "{name}");
    }

    /// The names that hold pictures.
    fn drawn(built: &[(String, bool)]) -> Vec<&str> {
        let held = built.iter().filter(|(_, pictures)| *pictures);
        held.map(|(name, _)| name.as_str()).collect()
    }

    /// `cargo test -p overtone-app --lib builds_the_others -- --ignored`
    #[test]
    #[ignore = "builds every visualizer, which is slow without a real GPU"]
    fn opening_builds_the_others_and_closing_keeps_one() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(stage) = pollster::block_on(Stage::open_offscreen(&instance, Box::new(Nowhere)))
        else {
            eprintln!("skipped: no GPU");
            return;
        };
        stage.warm();
        let (messages, inbox) = mpsc::channel();
        let thread = Thread {
            inbox,
            messages: messages.clone(),
            look_up: Box::new(|| {}),
            player: Arc::new(PlaybackEngine::new()),
            others: VISUALIZERS,
            conductor: Conductor::default(),
            size: (320, 200),
            tenant: Tenant::Nobody,
            wanted: None,
            display: None,
            hdr: false,
            headroom: Headroom::default(),
            hue: None,
            building: HashSet::new(),
            prepare: VecDeque::new(),
            shelf: Shelf::lingering(Duration::from_secs(2)),
            on: false,
            shuffled: false,
            reduced_motion: false,
            wait: None,
            waiting: Vec::new(),
        };
        std::thread::spawn(move || thread.run(&instance, Some(stage)));

        // At launch, one is built and holds no pictures.
        messages.send(Message::Prepare("ink".into())).unwrap();
        wait_for(&messages, "prepared", |built| built.len() == 1);
        assert_eq!(drawn(&built(&messages)), [""; 0]);

        // Opening it builds the rest, without pictures.
        show(&messages, "ink");
        wait_for(&messages, "all built", |built| {
            built.len() == VISUALIZERS.len()
        });
        assert_eq!(drawn(&built(&messages)), ["ink"]);

        // Each switch ends with only the new one holding pictures.
        for name in VISUALIZERS.iter().chain(["ink", "fractal"].iter()) {
            show(&messages, name);
            wait_for(&messages, name, |built| drawn(built) == [*name]);
        }

        // Coming back soon finds them all, and staying away leaves one.
        messages.send(Message::Hide(Owner::Visualizer)).unwrap();
        let closed = built(&messages);
        assert_eq!(closed.len(), VISUALIZERS.len());
        assert_eq!(drawn(&closed), [""; 0]);
        show(&messages, "fractal");
        messages.send(Message::Hide(Owner::Visualizer)).unwrap();
        wait_for(&messages, "tidied up", |built| {
            built == [("fractal".to_owned(), false)]
        });
        show(&messages, "pulsar");
        wait_for(&messages, "built again", |built| {
            built.len() == VISUALIZERS.len()
        });
    }

    /// A frame's width, height, and top left pixel.
    type Frame = (u32, u32, [u8; 4]);

    /// The last frame shown.
    #[derive(Clone, Default)]
    struct Seen(Arc<Mutex<Option<Frame>>>);

    impl Sink for Seen {
        fn ready(&self) -> bool {
            true
        }
        fn show(&self, pixels: Vec<u8>, width: u32, height: u32) {
            let corner = [pixels[0], pixels[1], pixels[2], pixels[3]];
            *self.0.lock().unwrap() = Some((width, height, corner));
        }
    }

    #[test]
    fn the_deck_takes_the_stage_and_gives_it_back() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let seen = Seen::default();
        let Ok(stage) =
            pollster::block_on(Stage::open_offscreen(&instance, Box::new(seen.clone())))
        else {
            eprintln!("skipped: no GPU");
            return;
        };
        stage.warm();
        let (messages, inbox) = mpsc::channel();
        let thread = Thread {
            inbox,
            messages: messages.clone(),
            look_up: Box::new(|| {}),
            player: Arc::new(PlaybackEngine::new()),
            others: &["fractal"],
            conductor: Conductor::default(),
            size: (320, 200),
            tenant: Tenant::Nobody,
            wanted: None,
            display: None,
            hdr: false,
            headroom: Headroom::default(),
            hue: None,
            building: HashSet::new(),
            prepare: VecDeque::new(),
            shelf: Shelf::default(),
            on: false,
            shuffled: false,
            reduced_motion: false,
            wait: None,
            waiting: Vec::new(),
        };
        std::thread::spawn(move || thread.run(&instance, Some(stage)));
        // A pure green, which reads the same in RGBA and BGRA and which no
        // visualizer clears to.
        let colors = DeckColors {
            background: [0, 255, 0],
            ..DeckColors::default()
        };
        let deck = |size: (u32, u32)| {
            messages.send(Message::Resize(size.0, size.1)).unwrap();
            let (shown, answer) = mpsc::channel();
            messages
                .send(Message::ShowDeck {
                    colors,
                    reduced_motion: false,
                    captions: false,
                    shown,
                })
                .unwrap();
            assert_eq!(answer.recv_timeout(PATIENCE), Ok(Ok(())));
        };
        let wait_for_frame = |what: &str, done: &dyn Fn(Frame) -> bool| {
            let until = Instant::now() + PATIENCE;
            loop {
                let last = *seen.0.lock().unwrap();
                if last.is_some_and(done) {
                    return;
                }
                assert!(Instant::now() < until, "{what}: {last:?}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let green =
            |(w, h, corner): (u32, u32, [u8; 4])| (w, h, corner) == (640, 280, [0, 255, 0, 255]);

        // Paused, so the thread sleeps until a message: a new size alone
        // must wake it and be drawn.
        deck((640, 280));
        wait_for_frame("the deck at first", &green);
        messages.send(Message::Resize(600, 260)).unwrap();
        wait_for_frame("the paused deck at a new size", &|(w, h, _)| {
            (w, h) == (600, 260)
        });
        messages.send(Message::Hide(Owner::Deck)).unwrap();

        show(&messages, "fractal");
        deck((640, 280));
        wait_for_frame("the deck", &green);
        // The visualizers hold no pictures under it, and a late hide of
        // theirs leaves it alone.
        assert_eq!(drawn(&built(&messages)), [""; 0]);
        messages.send(Message::Hide(Owner::Visualizer)).unwrap();
        deck((600, 260));
        wait_for_frame("the deck at a new size", &|(w, h, _)| (w, h) == (600, 260));

        messages.send(Message::Resize(320, 200)).unwrap();
        show(&messages, "fractal");
        wait_for_frame("the visualizer", &|(w, h, corner)| {
            (w, h) == (320, 200) && corner != [0, 255, 0, 255]
        });
        messages.send(Message::Hide(Owner::Deck)).unwrap();
        wait_for(&messages, "the visualizer stays", |built| {
            drawn(built) == ["fractal"]
        });

        deck((640, 280));
        wait_for_frame("the deck again", &green);
        messages.send(Message::Hide(Owner::Deck)).unwrap();
        show(&messages, "fractal");
    }
}
