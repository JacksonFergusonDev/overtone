//! The thread that draws native visualizers, and the messages that steer it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

use overtone_audio::PlaybackEngine;
use overtone_core::model::BeatStructure;
use overtone_underlay::{Area, Underlay};
use overtone_visualizer::Visualizer;
use overtone_visualizer::flame::{self, Flame};
use overtone_visualizer::frame::{BeatState, Frame};
use overtone_visualizer::ink::{self, Ink};
use overtone_visualizer::pace::Display;
use overtone_visualizer::particles::{Particles, Quality};
use overtone_visualizer::stage::{Drawn, Stage};
use tauri::{Runtime, Webview};

use crate::error::CommandError;
use crate::ipc::StageArea;
use crate::stage::look_up_display;

/// The visualizers drawn here, by their names in the page.
pub const VISUALIZERS: &[&str] = &["particles", "ink", "flame"];

/// Longest the simulation steps at once, so a stall doesn't launch it.
const LONGEST_STEP: f32 = 1.0 / 20.0;
/// How often to check which display the window is on and what it can do.
/// Asking takes a fifth of a millisecond, and covers every way that can change:
/// moving the window, a new display mode, or Low Power Mode.
const DISPLAY_CHECK: Duration = Duration::from_secs(1);
/// How long to wait before drawing again while the window is covered.
const COVERED_WAIT: Duration = Duration::from_millis(100);
/// How long the page waits for a first frame. Building the shaders takes a
/// second or two on a cold start, and much longer on a busy computer.
const FIRST_FRAME: Duration = Duration::from_secs(60);

enum Message {
    /// Builds a visualizer before anyone asks to see it.
    Prepare(String),
    Show {
        visualizer: String,
        /// Answered once a frame is on screen, or with why there is none.
        shown: Sender<Result<(), String>>,
    },
    Resize(u32, u32),
    Hide,
    NextLook,
    Beats(Option<Box<BeatStructure>>),
    Display(Display),
    #[cfg(target_os = "android")]
    Surface(overtone_underlay::SurfaceEvent),
}

/// Asks for a `Message::Display`.
type LookUp = Box<dyn Fn() + Send>;
type OnMain = Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

/// A handle to the drawing thread.
#[derive(Clone)]
pub struct Renderer {
    messages: Sender<Message>,
    underlay: Underlay,
    on_main: OnMain,
    scale: Arc<dyn Fn() -> f64 + Send + Sync>,
    stopped: Arc<AtomicBool>,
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
        let (underlay, instance, initial_surface) = {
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
            (underlay, instance, Some(surface))
        };

        #[cfg(target_os = "android")]
        let (underlay, instance, initial_surface) = {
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
            (underlay, instance, None::<wgpu::Surface<'static>>)
        };

        let window = webview.window();
        let on_main: OnMain = Arc::new(move |f| {
            // Fails only while the app is shutting down.
            let _ = window.run_on_main_thread(f);
        });
        let window = webview.window();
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
            look_up,
            player: Arc::clone(player),
            beats: None,
            size: (1, 1),
            visible: false,
            wanted: None,
            display: None,
            waiting: Vec::new(),
        };
        let done = Arc::clone(&stopped);
        std::thread::Builder::new()
            .name("visualizer".into())
            .spawn(move || {
                let _done = SetOnDrop(done);
                let stage = match initial_surface {
                    Some(surface) => match pollster::block_on(Stage::open(&instance, surface)) {
                        Ok(stage) => Some(stage),
                        Err(reason) => {
                            thread.refuse(&reason);
                            return;
                        }
                    },
                    None => None,
                };
                thread.run(&instance, stage);
            })
            .map_err(|err| failed(&err.to_string()))?;
        Ok(Self {
            messages,
            underlay,
            on_main,
            scale,
            stopped,
        })
    }

    /// Whether the thread ended, after losing the GPU or failing to start.
    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    pub fn show(&self, visualizer: &str, area: StageArea) -> Result<(), CommandError> {
        let gone = || CommandError::internal("the visualizer stopped");
        self.set_area(area);
        let (shown, answer) = mpsc::channel();
        self.messages
            .send(Message::Show {
                visualizer: visualizer.to_owned(),
                shown,
            })
            .map_err(|_| gone())?;
        self.set_visible(true);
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
        let underlay = self.underlay;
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

    fn set_visible(&self, visible: bool) {
        let underlay = self.underlay;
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
    look_up: LookUp,
    player: Arc<PlaybackEngine>,
    beats: Option<Box<BeatStructure>>,
    size: (u32, u32),
    visible: bool,
    /// Visualizer requested by the most recent `Show`.
    wanted: Option<String>,
    /// Most recent display info, re-applied if `Stage` opens lazily on Android.
    display: Option<Display>,
    /// Pages waiting for a frame to be on screen.
    waiting: Vec<Sender<Result<(), String>>>,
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
        for page in self.waiting.drain(..) {
            let _ = page.send(Err(reason.to_owned()));
        }
    }

    #[allow(unused_variables)]
    fn run(mut self, instance: &wgpu::Instance, mut stage: Option<Stage>) {
        let mut visualizer: Option<(String, Box<dyn Visualizer>)> = None;
        let mut look = 0;
        let mut last = Instant::now();
        let mut covered = false;
        let mut warned = false;
        let mut shown_at = Instant::now();
        let mut frames = 0_u32;
        let mut checked = Instant::now();
        loop {
            let has_surface = stage.as_ref().is_some_and(Stage::has_surface);
            // Waits for work while hidden or while Android has no Surface, so it
            // costs nothing then.
            let message = if !self.visible || !has_surface {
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
                    shown,
                }) => {
                    self.wanted = Some(name);
                    (self.look_up)();
                    self.visible = true;
                    covered = false;
                    last = Instant::now();
                    shown_at = last;
                    frames = 0;
                    self.waiting.push(shown);
                    continue;
                }
                Ok(Message::Prepare(name)) => {
                    if let Some(stage) = &stage {
                        if visualizer.as_ref().is_some_and(|(now, _)| *now == name) {
                            continue;
                        }
                        // Only one is kept, to save memory. Building another still
                        // gets its shaders into the system's cache, after which
                        // building it again is quick.
                        if let Some(mut made) = make(&name, stage)
                            && visualizer.is_none()
                        {
                            let (width, height) = stage.size();
                            made.resize(stage.device(), width, height);
                            visualizer = Some((name, made));
                        }
                    }
                    continue;
                }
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
                    continue;
                }
                Ok(Message::NextLook) => {
                    if let Some((_, visualizer)) = &mut visualizer {
                        look = (look + 1) % visualizer.looks();
                        visualizer.set_look(look, false);
                    }
                    continue;
                }
                Ok(Message::Beats(beats)) => {
                    self.beats = beats;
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
            if let Some(name) = self.wanted.clone() {
                if visualizer.as_ref().is_none_or(|(now, _)| *now != name) {
                    let Some(mut made) = make(&name, stage) else {
                        self.fail_waiting(&format!("no native visualizer named {name}"));
                        self.wanted = None;
                        self.visible = false;
                        continue;
                    };
                    look = 0;
                    let (width, height) = stage.size();
                    made.resize(stage.device(), width, height);
                    visualizer = Some((name.clone(), made));
                    stage.follow(&name);
                } else {
                    stage.follow(&name);
                }
                self.wanted = None;
            }
            let Some((_, visualizer)) = &mut visualizer else {
                self.visible = false;
                continue;
            };
            // Only the last of a run of sizes is worth allocating for.
            if stage.size() != self.size {
                stage.resize(self.size.0, self.size.1);
                self.size = stage.size();
                visualizer.resize(stage.device(), self.size.0, self.size.1);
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
                let beat = BeatState::at(self.beats.as_deref(), frame.position);
                stage.draw(visualizer.as_mut(), dt, &frame, &beat)
            });
            covered = drawn == Drawn::Occluded;
            frames += u32::from(repeated.is_none() && drawn == Drawn::Presented);
            match drawn {
                // Covered by another window, it draws once someone can see it.
                Drawn::Presented | Drawn::Occluded => {
                    for page in self.waiting.drain(..) {
                        let _ = page.send(Ok(()));
                    }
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

fn make(name: &str, stage: &Stage) -> Option<Box<dyn Visualizer>> {
    let started = Instant::now();
    let made: Box<dyn Visualizer> = match name {
        "particles" => Box::new(Particles::new(
            stage.device(),
            stage.queue(),
            stage.format(),
            Quality::default(),
        )),
        "ink" => Box::new(Ink::new(
            stage.device(),
            stage.queue(),
            stage.format(),
            ink::Quality::default(),
        )),
        "flame" => Box::new(Flame::new(
            stage.device(),
            stage.queue(),
            stage.format(),
            flame::Quality::default(),
        )),
        _ => return None,
    };
    log::info!("visualizer: built {name} in {:.0?}", started.elapsed());
    Some(made)
}
