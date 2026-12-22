//! Draws a visualizer onto a surface the caller owns, such as a window or a
//! native view behind the app's web page, or into memory for the caller to
//! show itself.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::Visualizer;
use crate::clock::GpuClock;
use crate::frame::BeatState;
use crate::gpu;
use crate::music::Moment;
use crate::pace::{self, Display, Level, Pace};
use crate::tint::Tinter;
use crate::transition::{Allow, Plan, Transitions};

/// What became of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawn {
    Presented,
    /// Nobody can see the surface. Wait a little before trying again.
    Occluded,
    /// The surface changed under us; the next try should work.
    Retry,
    /// The surface or the GPU is gone, so make a new stage.
    Lost,
}

/// The last frame, kept to show again when the display wants pictures faster
/// than the GPU can draw them. Showing every frame for the same number of the
/// display's pictures keeps the motion even.
#[derive(Debug)]
struct Held {
    texture: wgpu::Texture,
    /// How many more times to show it.
    repeats: u32,
}

/// How a switch came about, which decides how its transition goes.
#[derive(Debug, Clone, Copy, Default)]
pub struct Switch {
    /// Made by Shuffle rather than by a click. A transition then takes a bar
    /// where one fits instead of a beat.
    pub shuffled: bool,
    /// Shuffle reached a downbeat while playing.
    pub downbeat: bool,
    /// Where the music is. Without a beat grid, transitions have a fixed length.
    pub beat: BeatState,
    /// The caller passes the visualizer being left to `draw_with` every frame
    /// from now, so it keeps moving. Without it, the switch draws that
    /// visualizer once, and the transition runs from that picture.
    pub live: bool,
}

/// Takes the frames of a stage that draws into memory, for systems where no
/// native view can sit behind the page and show through it.
pub trait Sink: Send {
    /// Waits a little for the last frame to be on screen. `false` means it
    /// still isn't, so nobody can see the window right now.
    fn ready(&self) -> bool;
    /// Takes a frame of `width` × `height` pixels, 4 bytes each: blue, green,
    /// red, and alpha, sRGB encoded, top row first, with no gaps between rows.
    fn show(&self, pixels: Vec<u8>, width: u32, height: u32);
}

/// The format of the frames a [`Sink`] gets.
pub const SINK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;

/// Frames drawn into a texture and copied back to memory for a [`Sink`].
struct Readback {
    sink: Box<dyn Sink>,
    texture: wgpu::Texture,
    buffer: wgpu::Buffer,
    /// Bytes from one row to the next in `buffer`, which the GPU pads.
    row_bytes: u32,
}

impl std::fmt::Debug for Readback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Readback")
            .field("size", &self.texture.size())
            .finish_non_exhaustive()
    }
}

impl Readback {
    fn new(device: &wgpu::Device, sink: Box<dyn Sink>, width: u32, height: u32) -> Self {
        let (texture, buffer, row_bytes) = Self::allocate(device, width, height);
        Self {
            sink,
            texture,
            buffer,
            row_bytes,
        }
    }

    fn allocate(
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> (wgpu::Texture, wgpu::Buffer, u32) {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("stage frame"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SINK_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let row_bytes = (width * 4).div_ceil(align) * align;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("stage frame readback"),
            size: u64::from(row_bytes) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        (texture, buffer, row_bytes)
    }

    fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        (self.texture, self.buffer, self.row_bytes) = Self::allocate(device, width, height);
    }

    fn copy(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.row_bytes),
                    rows_per_image: Some(self.texture.height()),
                },
            },
            self.texture.size(),
        );
    }

    /// Waits for the copy and hands the frame to the sink. Returns false if
    /// the GPU couldn't finish it.
    fn send(&self, device: &wgpu::Device) -> bool {
        let (done, finished) = std::sync::mpsc::channel();
        self.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = done.send(result);
            });
        if let Err(err) = device.poll(wgpu::PollType::wait_indefinitely()) {
            log::error!("visualizer: waiting for a frame failed: {err}");
            return false;
        }
        match finished.recv() {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                log::error!("visualizer: could not read a frame back: {err}");
                return false;
            }
            Err(_) => return false,
        }
        let (width, height) = (self.texture.width(), self.texture.height());
        let tight = width as usize * 4;
        let pixels = match self.buffer.slice(..).get_mapped_range() {
            Ok(mapped) => {
                let mut pixels = Vec::with_capacity(tight * height as usize);
                for row in mapped.chunks_exact(self.row_bytes as usize) {
                    pixels.extend_from_slice(&row[..tight]);
                }
                pixels
            }
            Err(err) => {
                log::error!("visualizer: could not read a frame back: {err}");
                return false;
            }
        };
        self.buffer.unmap();
        self.sink.show(pixels, width, height);
        true
    }
}

/// Where the frame being drawn goes when it is done.
enum Shown {
    /// To the window, with whether the surface needs configuring again after.
    Surface(wgpu::SurfaceTexture, bool),
    /// Back to memory, for the sink.
    Readback,
}

/// A surface, or a sink, and the GPU that draws to it.
#[derive(Debug)]
pub struct Stage {
    surface: Option<wgpu::Surface<'static>>,
    readback: Option<Readback>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    failed: Arc<AtomicBool>,
    display: Display,
    /// The 8-bit format the window is drawn in unless HDR is on.
    standard: wgpu::TextureFormat,
    /// Whether the window can show extended range.
    extended: bool,
    /// How far past SDR white the display can go right now, and how far the
    /// picture does, which follows it.
    available: f32,
    headroom: f32,
    /// The pace of each visualizer seen so far. They find their own, since
    /// some cost far more than others.
    paces: HashMap<String, Pace>,
    current: String,
    clock: Option<GpuClock>,
    drawn_at: Instant,
    blitter: wgpu::util::TextureBlitter,
    held: Option<Held>,
    /// Built the first time there is a tint.
    tinter: Option<Tinter>,
    /// The direction in `OKLab` that hues are pulled in and, as its length, how
    /// much; and where that is heading.
    lean: glam::Vec2,
    wanted_lean: glam::Vec2,
    transitions: Transitions,
    /// The time tests see, so a transition's progress is never left to chance.
    #[cfg(test)]
    frozen: Option<Instant>,
    /// What tests say about the room on the GPU.
    #[cfg(test)]
    crowded: Option<bool>,
}

impl Stage {
    /// Opens the best GPU that can draw to `surface`.
    pub async fn open(
        instance: &wgpu::Instance,
        surface: wgpu::Surface<'static>,
    ) -> Result<Self, String> {
        let (adapter, device, queue) = connect(instance, Some(&surface)).await?;
        let mut config = surface
            .get_default_config(&adapter, 1, 1)
            .ok_or("this GPU cannot draw to the window")?;
        let capabilities = surface.get_capabilities(&adapter);
        // Only macOS has been looked at; the others stay as they are.
        let extended = cfg!(target_os = "macos")
            && capabilities
                .color_spaces(gpu::HDR_OUTPUT)
                .contains(wgpu::SurfaceColorSpaces::EXTENDED_SRGB_LINEAR);
        // An 8-bit sRGB format, so blending happens in linear light.
        if let Some(format) = capabilities.formats.iter().copied().find(|format| {
            matches!(
                format,
                wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb
            )
        }) {
            config.format = format;
        }
        config.present_mode = wgpu::PresentMode::Fifo;
        let mut stage = Self::new(device, queue, config, Some(surface), None);
        stage.extended = extended;
        Ok(stage)
    }

    /// Opens the best GPU there is, to draw frames into memory and hand them
    /// to `sink` instead of a window.
    pub async fn open_offscreen(
        instance: &wgpu::Instance,
        sink: Box<dyn Sink>,
    ) -> Result<Self, String> {
        let (_, device, queue) = connect(instance, None).await?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: SINK_FORMAT,
            width: 1,
            height: 1,
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::Opaque,
            view_formats: Vec::new(),
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        let readback = Readback::new(&device, sink, 1, 1);
        Ok(Self::new(device, queue, config, None, Some(readback)))
    }

    fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        config: wgpu::SurfaceConfiguration,
        surface: Option<wgpu::Surface<'static>>,
        readback: Option<Readback>,
    ) -> Self {
        let failed = Arc::new(AtomicBool::new(false));
        let on_error = Arc::clone(&failed);
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            // One failed frame tends to repeat, so log only the first.
            if !on_error.swap(true, Ordering::AcqRel) {
                log::error!("visualizer GPU error: {error}");
            }
        }));
        Self {
            surface,
            readback,
            clock: GpuClock::new(&device, &queue),
            standard: config.format,
            extended: false,
            available: 1.0,
            headroom: 1.0,
            blitter: wgpu::util::TextureBlitter::new(&device, config.format),
            transitions: Transitions::new(&device, config.format),
            config,
            device,
            queue,
            failed,
            display: Display::default(),
            paces: HashMap::new(),
            current: String::new(),
            drawn_at: Instant::now(),
            held: None,
            tinter: None,
            lean: glam::Vec2::ZERO,
            wanted_lean: glam::Vec2::ZERO,
            #[cfg(test)]
            frozen: None,
            #[cfg(test)]
            crowded: None,
        }
    }

    /// Starts compiling the transitions' shaders on another thread, so that
    /// the first switch has none to compile. A switch before they are done
    /// is a plain cut.
    pub fn warm(&self) {
        self.transitions.warm();
    }

    /// Whether to leave out the transitions that flash, as the person asked
    /// for less motion.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.transitions.set_reduced_motion(reduced);
    }

    /// Hands the stage from `from`, the visualizer on it, to the one called
    /// `name`, with a transition chosen at random. Pass `from` to `draw_with`
    /// too, with `how.live`, so that it keeps moving while the transition
    /// lasts.
    pub fn switch(&mut self, from: &mut dyn Visualizer, name: &str, how: Switch) {
        if self.has_surface() && self.transitions.ready() {
            let now = self.now();
            let size = (self.config.width, self.config.height);
            let (choice, soft) = self.choose(name, size, now, how.shuffled, how.downbeat);
            let plan = Plan::new(choice, how.shuffled, &how.beat, soft);
            log::info!(
                "visualizer: {} to {name} by {:?} for {:.2} s{}",
                self.current,
                plan.kind(),
                plan.duration().as_secs_f32(),
                if soft {
                    ", the old one drawn small"
                } else {
                    ""
                },
            );
            let mut encoder = self.encoder();
            let queue = &self.queue;
            self.transitions.start(
                queue,
                &mut encoder,
                size,
                now,
                plan,
                &self.current,
                how.live,
                |encoder, view| {
                    from.render(queue, encoder, view);
                },
            );
            self.queue.submit([encoder.finish()]);
        }
        self.take(name);
    }

    /// Picks a transition that the GPU has room for, and whether the old
    /// visualizer has to be drawn small to make room. Compares the time of
    /// the visualizer being left, the one arriving, and the transition with
    /// the time the governor aims for, and prefers a cheaper transition to a
    /// blurrier old picture.
    fn choose(
        &mut self,
        arriving: &str,
        size: (u32, u32),
        now: Instant,
        shuffled: bool,
        downbeat: bool,
    ) -> (crate::transition::Choice, bool) {
        let allow = Allow {
            manual: !shuffled,
            downbeat: shuffled && downbeat,
            ..self.transitions.allowed(now)
        };
        let choice = self.transitions.pick(allow);
        #[cfg(test)]
        if let Some(crowded) = self.crowded {
            return (choice, crowded);
        }
        let Some(leaving) = self.paces.get(&self.current) else {
            return (choice, false);
        };
        let Some(old) = leaving.work() else {
            return (choice, false);
        };
        // A visualizer not seen yet is guessed to take as long as this one.
        let new = self.paces.get(arriving).and_then(Pace::work).unwrap_or(old);
        let extra = |choice: &crate::transition::Choice| Transitions::cost(choice, size) / 1000.0;
        let soft_share = {
            let low = leaving.lowest();
            low.cost
        };
        if leaving.fits(old + new + extra(&choice)) {
            return (choice, false);
        }
        // Drawing the old one small saves most of its time; the arriving
        // visualizer and the transition still have to fit.
        if leaving.fits(old * soft_share + new + extra(&choice)) {
            return (choice, true);
        }
        let cheap = self.transitions.pick(Allow {
            cheap: true,
            ..allow
        });
        (cheap, true)
    }

    /// The visualizer a transition is leaving, while one runs and is drawn
    /// live. Pass it to `draw_with`.
    pub fn leaving(&self) -> Option<&str> {
        self.transitions.leaving(self.now()).map(|(name, _)| name)
    }

    /// Whether a transition is running.
    pub fn switching(&self) -> bool {
        self.transitions.active(self.now())
    }

    /// Goes on with the pace that suits the visualizer `name`, with no
    /// transition. Call this when another one takes the stage.
    pub fn follow(&mut self, name: &str) {
        if self.current == name && self.switching() {
            // The visualizer is already arriving.
            return;
        }
        self.transitions.stop();
        self.take(name);
    }

    fn take(&mut self, name: &str) {
        name.clone_into(&mut self.current);
        self.held = None;
        self.disturb();
    }

    /// Lets go of the pictures kept between frames, when nothing will be
    /// drawn for a while.
    pub fn rest(&mut self) {
        self.held = None;
        self.transitions.stop();
        if let Some(tinter) = &mut self.tinter {
            tinter.rest();
        }
    }

    #[cfg_attr(not(test), allow(clippy::unused_self))]
    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(frozen) = self.frozen {
            return frozen;
        }
        Instant::now()
    }

    /// The most the display can show. Call this whenever that may have
    /// changed; it costs nothing if it hasn't.
    pub fn set_display(&mut self, display: Display) {
        if display == self.display {
            return;
        }
        log::info!(
            "visualizer: the display shows {:.0} pictures a second, at {:.0}% of the window's pixels",
            display.hz,
            display.sharpness * 100.0
        );
        self.display = display;
        for pace in self.paces.values_mut() {
            pace.set_display(display);
        }
    }

    /// Draws in extended range, so the brightest light can go past white, or
    /// goes back to 8 bits. Returns whether [`Self::format`] changed: then
    /// every visualizer built for the old one has to be built again. Does
    /// nothing where the window can't show extended range.
    pub fn set_hdr(&mut self, hdr: bool) -> bool {
        let (format, color_space) = if hdr && self.extended {
            (gpu::HDR_OUTPUT, wgpu::SurfaceColorSpace::ExtendedSrgbLinear)
        } else {
            (self.standard, wgpu::SurfaceColorSpace::Auto)
        };
        let Some(surface) = &self.surface else {
            return false;
        };
        if format == self.config.format {
            return false;
        }
        self.config.format = format;
        self.config.color_space = color_space;
        self.headroom = 1.0;
        surface.configure(&self.device, &self.config);
        self.blitter = wgpu::util::TextureBlitter::new(&self.device, format);
        self.transitions = self.transitions.rebuilt(format);
        self.tinter = None;
        self.rest();
        self.disturb();
        true
    }

    /// Pulls the hues of everything shown toward `hue` in radians, or lets go of
    /// them, over about a second. See [`crate::tint`].
    pub fn set_hue(&mut self, hue: Option<f32>) {
        self.wanted_lean = hue.map_or(glam::Vec2::ZERO, glam::Vec2::from_angle);
    }

    /// How many times brighter than SDR white the display can go right now. It
    /// moves with the display's brightness, and macOS only raises it once a
    /// window draws in extended range.
    pub fn set_headroom(&mut self, available: f32) {
        self.available = available;
    }

    /// Follows the display's headroom: up over about a second, so highlights
    /// swell, and down at once, since the display would clip them.
    fn follow_headroom(&mut self, dt: f32) {
        let most = if self.config.format == gpu::HDR_OUTPUT {
            self.available.clamp(1.0, gpu::MOST_HEADROOM)
        } else {
            1.0
        };
        self.headroom = (self.headroom + (most - self.headroom) * (dt * 3.0).min(1.0)).min(most);
    }

    /// Restarts the measuring of the current visualizer's pace, if it has one.
    fn disturb(&mut self) {
        if let Some(pace) = self.paces.get_mut(&self.current) {
            pace.disturb();
        }
    }

    fn pace(&mut self) -> &mut Pace {
        self.paces
            .entry(self.current.clone())
            .or_insert_with(|| Pace::new(pace::NATIVE, self.display))
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// The format to build visualizers for.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    /// Releases the swapchain surface (for example when an Android
    /// `SurfaceView` is hidden or backgrounded) while keeping the GPU device
    /// and compiled visualizer pipelines alive.
    pub fn detach_surface(&mut self) {
        self.surface = None;
        self.rest();
    }

    /// Attaches a fresh swapchain surface and configures it at the current size.
    pub fn attach_surface(&mut self, surface: wgpu::Surface<'static>) {
        surface.configure(&self.device, &self.config);
        self.surface = Some(surface);
        self.held = None;
        self.disturb();
    }

    /// Whether there is somewhere to draw: a live surface, or a sink.
    pub fn has_surface(&self) -> bool {
        self.surface.is_some() || self.readback.is_some()
    }

    /// Matches the surface to its size in pixels. Resize the visualizers too.
    pub fn resize(&mut self, width: u32, height: u32) {
        let largest = self.device.limits().max_texture_dimension_2d;
        self.config.width = width.clamp(1, largest);
        self.config.height = height.clamp(1, largest);
        if let Some(surface) = &self.surface {
            surface.configure(&self.device, &self.config);
        }
        if let Some(readback) = &mut self.readback {
            readback.resize(&self.device, self.config.width, self.config.height);
        }
        self.rest();
        self.disturb();
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// Shows the last frame once more if it isn't time for a new one yet. Call
    /// this before `draw`, and only draw if there is no answer. Blocks like
    /// `draw` does.
    pub fn repeat(&mut self) -> Option<Drawn> {
        if self.failed.load(Ordering::Acquire) {
            return Some(Drawn::Lost);
        }
        if self.held.as_ref()?.repeats == 0 {
            return None;
        }
        let (shown, view) = match self.acquire() {
            Ok(acquired) => acquired,
            Err(why) => return Some(why),
        };
        let mut encoder = self.encoder();
        if let Some(held) = &mut self.held {
            held.repeats -= 1;
            self.blitter
                .copy(&self.device, &mut encoder, &view_of(&held.texture), &view);
        }
        Some(self.present(encoder, shown))
    }

    /// Advances `visualizer` by `dt` seconds and shows it. Blocks until the
    /// display is ready for another frame.
    pub fn draw(&mut self, visualizer: &mut dyn Visualizer, dt: f32, moment: &Moment) -> Drawn {
        self.draw_with(visualizer, None, dt, moment)
    }

    /// Like `draw`, while `leaving`, the visualizer that `switch` left, keeps
    /// moving through the transition. Without it, the transition runs from
    /// the last picture it drew at the switch.
    pub fn draw_with(
        &mut self,
        visualizer: &mut dyn Visualizer,
        leaving: Option<&mut dyn Visualizer>,
        dt: f32,
        moment: &Moment,
    ) -> Drawn {
        if self.failed.load(Ordering::Acquire) {
            return Drawn::Lost;
        }
        // A visualizer's pace is made from the steps it asks for.
        if !self.paces.contains_key(&self.current) {
            let pace = Pace::new(visualizer.steps(), self.display);
            self.paces.insert(self.current.clone(), pace);
        }
        visualizer.update(dt, moment);
        self.keep_pace();
        let (shown, view) = match self.acquire() {
            Ok(acquired) => acquired,
            Err(why) => return why,
        };
        self.follow_headroom(dt);
        let (mut level, rate, every) = {
            let pace = self.pace();
            (pace.level(dt), pace.rate(), pace.every())
        };
        level.headroom = self.headroom;
        visualizer.set_level(&self.device, level, rate);
        self.hold(every - 1);

        let mut encoder = self.encoder();
        if let Some(clock) = &mut self.clock {
            clock.start(&mut encoder);
        }
        let held = self.held.as_ref().map(|held| view_of(&held.texture));
        let shown_in = held.as_ref().unwrap_or(&view);
        // With a tint, everything is drawn aside first and tinted into place.
        // Easing the direction itself fades between hues without a spin.
        self.lean += (self.wanted_lean - self.lean) * (dt * 3.0).min(1.0);
        let tinted = self.lean.length() > 0.01;
        let aside = tinted.then(|| {
            let (device, format) = (&self.device, self.config.format);
            self.tinter
                .get_or_insert_with(|| Tinter::new(device, format))
                .target(device, (self.config.width, self.config.height), format)
        });
        if !tinted && let Some(tinter) = &mut self.tinter {
            tinter.rest();
        }
        let target = aside.as_ref().unwrap_or(shown_in);
        // While a switch lasts, the new picture goes to the transition first.
        let now = self.now();
        let arriving = self.transitions.target(now);
        if let (Some(leaving), Some((name, picture))) = (leaving, self.transitions.leaving(now)) {
            leaving.update(dt, moment);
            let hz = self.display.hz;
            let (mut level, rate, lowest) = self.paces.get_mut(name).map_or(
                (Level::default(), hz, pace::NATIVE[pace::NATIVE.len() - 1]),
                |pace| (pace.level(dt), pace.rate(), pace.lowest()),
            );
            if self.transitions.soft() {
                // Only the picture shrinks, to where the visualizer would go
                // by itself if it had to. Its detail stays, so nothing in it
                // pops, and the upscaling blurs it.
                level.pixels = level.pixels.min(lowest.pixels);
            }
            level.headroom = self.headroom;
            leaving.set_level(&self.device, level, rate);
            leaving.render(&self.queue, &mut encoder, picture);
        }
        visualizer.render(
            &self.queue,
            &mut encoder,
            arriving.as_ref().unwrap_or(target),
        );
        if arriving.is_some() {
            self.transitions
                .draw(&self.queue, &mut encoder, target, now);
        }
        if let (Some(aside), Some(tinter)) = (&aside, &self.tinter) {
            tinter.draw(
                &self.device,
                &self.queue,
                &mut encoder,
                aside,
                shown_in,
                self.lean,
            );
        }
        if let Some(clock) = &mut self.clock {
            clock.stop(&mut encoder, shown_in);
        }
        if let Some(held) = &held {
            self.blitter.copy(&self.device, &mut encoder, held, &view);
        }
        let drawn = self.present(encoder, shown);
        if let Some(clock) = &mut self.clock {
            clock.submitted(&self.queue);
        }
        drawn
    }

    /// Tells the governor about the last frame.
    fn keep_pace(&mut self) {
        let now = Instant::now();
        let interval = now.duration_since(self.drawn_at).as_secs_f32();
        self.drawn_at = now;
        let work = self
            .clock
            .as_mut()
            .and_then(|clock| clock.read(&self.device));
        self.pace().note(work);
        if self.transitions.active(self.now()) {
            // Two visualizers take longer than one, which says nothing about
            // whether either is too slow.
            self.pace().disturb();
        }
        if self.pace().frame(interval, work) {
            let (goal, rate) = (self.pace().goal(), self.pace().rate());
            log::info!(
                "visualizer: {} goes to {:.0}% size and {:.0}% detail at {rate:.0} frames a second",
                self.current,
                goal.pixels * 100.0,
                goal.detail * 100.0,
            );
        }
    }

    /// Gets ready to show the next frame `repeats` more times.
    fn hold(&mut self, repeats: u32) {
        if repeats == 0 {
            self.held = None;
        } else if let Some(held) = &mut self.held {
            held.repeats = repeats;
        } else {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("held frame"),
                size: wgpu::Extent3d {
                    width: self.config.width,
                    height: self.config.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.config.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            self.held = Some(Held { texture, repeats });
        }
    }

    /// Where the next frame goes, and a view of the texture to draw it in.
    fn acquire(&mut self) -> Result<(Shown, wgpu::TextureView), Drawn> {
        use wgpu::CurrentSurfaceTexture as Texture;
        if let Some(readback) = &self.readback {
            if readback.sink.ready() {
                return Ok((Shown::Readback, view_of(&readback.texture)));
            }
            // Not the GPU running late either.
            self.disturb();
            return Err(Drawn::Occluded);
        }
        let Some(surface) = &self.surface else {
            return Err(Drawn::Occluded);
        };
        let (texture, stale) = match surface.get_current_texture() {
            Texture::Success(texture) => (texture, false),
            Texture::Suboptimal(texture) => (texture, true),
            other => {
                let outcome = match other {
                    Texture::Occluded => Drawn::Occluded,
                    Texture::Outdated => {
                        surface.configure(&self.device, &self.config);
                        Drawn::Retry
                    }
                    Texture::Lost | Texture::Validation => Drawn::Lost,
                    _ => Drawn::Retry,
                };
                // Whatever this was, it wasn't the GPU running late.
                self.disturb();
                return Err(outcome);
            }
        };
        let view = view_of(&texture.texture);
        Ok((Shown::Surface(texture, stale), view))
    }

    fn encoder(&self) -> wgpu::CommandEncoder {
        self.device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default())
    }

    fn present(&self, mut encoder: wgpu::CommandEncoder, shown: Shown) -> Drawn {
        match shown {
            Shown::Surface(texture, stale) => {
                self.queue.submit([encoder.finish()]);
                self.queue.present(texture);
                if stale && let Some(surface) = &self.surface {
                    surface.configure(&self.device, &self.config);
                }
                Drawn::Presented
            }
            Shown::Readback => {
                let Some(readback) = &self.readback else {
                    return Drawn::Lost;
                };
                readback.copy(&mut encoder);
                self.queue.submit([encoder.finish()]);
                if readback.send(&self.device) {
                    Drawn::Presented
                } else {
                    Drawn::Lost
                }
            }
        }
    }
}

/// Opens the best GPU that can draw to `surface`, if there is one. Without a
/// GPU that can run the visualizers, it settles for the system's software
/// renderer (WARP on Windows, llvmpipe or lavapipe on Linux), which draws
/// fewer and smaller frames but draws them.
async fn connect(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'static>>,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
    let hardware = open_adapter(instance, surface, false).await;
    match hardware {
        Ok(opened) => Ok(opened),
        Err(why) => {
            log::warn!("visualizer: {why}; trying the software renderer");
            open_adapter(instance, surface, true)
                .await
                .map_err(|software| {
                    format!("{why}, and the software renderer failed too: {software}")
                })
        }
    }
}

async fn open_adapter(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'static>>,
    software: bool,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            force_fallback_adapter: software,
            ..Default::default()
        })
        .await
        .map_err(|err| format!("no usable GPU: {err}"))?;
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("overtone visualizer"),
            required_features: GpuClock::features(&adapter),
            required_limits: crate::required_limits(&adapter),
            ..Default::default()
        })
        .await
        .map_err(|err| format!("could not open the GPU: {err}"))?;
    let info = adapter.get_info();
    log::info!(
        "visualizer: drawing with {} ({:?}, {:?})",
        info.name,
        info.backend,
        info.device_type
    );
    Ok((adapter, device, queue))
}

fn view_of(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

#[cfg(test)]
mod golden;

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::events::MusicEvents;
    use crate::frame::{BeatState, Countdown, Frame};
    use crate::levels::Levels;
    use crate::transition::Kind;

    /// Fills the frame with one color.
    struct Fill(wgpu::Color);

    impl Visualizer for Fill {
        fn looks(&self) -> usize {
            1
        }
        fn set_look(&mut self, _index: usize, _jump: bool) {}
        fn resize(&mut self, _device: &wgpu::Device, _width: u32, _height: u32) {}
        fn update(&mut self, _dt: f32, _moment: &Moment) {}
        fn render(
            &mut self,
            _queue: &wgpu::Queue,
            encoder: &mut wgpu::CommandEncoder,
            target: &wgpu::TextureView,
        ) {
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(self.0),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
    }

    #[derive(Default)]
    struct Shared {
        ready: AtomicBool,
        frames: Mutex<Vec<(Vec<u8>, u32, u32)>>,
    }

    struct TestSink(Arc<Shared>);

    impl Sink for TestSink {
        fn ready(&self) -> bool {
            self.0.ready.load(Ordering::Acquire)
        }
        fn show(&self, pixels: Vec<u8>, width: u32, height: u32) {
            self.0.frames.lock().unwrap().push((pixels, width, height));
        }
    }

    #[test]
    fn offscreen_stage_hands_tightly_packed_frames_to_its_sink() {
        let _turn = one_at_a_time();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let shared = Arc::new(Shared::default());
        let Ok(mut stage) = pollster::block_on(Stage::open_offscreen(
            &instance,
            Box::new(TestSink(Arc::clone(&shared))),
        )) else {
            eprintln!("skipped: no GPU");
            return;
        };
        assert_eq!(stage.format(), SINK_FORMAT);
        assert!(stage.has_surface());
        // A width whose rows the GPU pads, to check that the padding is gone.
        stage.resize(70, 9);
        stage.follow("fill");

        // A sink that hasn't shown the last frame yet gets no new one.
        let drawn = stage.draw(
            &mut Fill(wgpu::Color::RED),
            0.016,
            &Moment {
                frame: &Frame::default(),
                beat: &BeatState::default(),
                events: &MusicEvents::default(),
                levels: &Levels::default(),
            },
        );
        assert_eq!(drawn, Drawn::Occluded);
        assert!(shared.frames.lock().unwrap().is_empty());

        shared.ready.store(true, Ordering::Release);
        let drawn = stage.draw(
            &mut Fill(wgpu::Color::RED),
            0.016,
            &Moment {
                frame: &Frame::default(),
                beat: &BeatState::default(),
                events: &MusicEvents::default(),
                levels: &Levels::default(),
            },
        );
        assert_eq!(drawn, Drawn::Presented);
        let frames = shared.frames.lock().unwrap();
        let (pixels, width, height) = frames.last().expect("a frame");
        assert_eq!((*width, *height), (70, 9));
        assert_eq!(pixels.len(), 70 * 9 * 4);
        // Red, in blue-green-red-alpha order.
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| *pixel == [0, 0, 255, 255])
        );
    }

    /// The color of a frame's first pixel, in blue-green-red-alpha order.
    fn first_pixel(shared: &Shared) -> [u8; 4] {
        let frames = shared.frames.lock().unwrap();
        let (pixels, ..) = frames.last().expect("a frame");
        pixels[..4].try_into().unwrap()
    }

    /// The last frame's pixels.
    fn last_frame(shared: &Shared) -> Vec<u8> {
        shared
            .frames
            .lock()
            .unwrap()
            .last()
            .expect("a frame")
            .0
            .clone()
    }

    /// What a frame of silence is made of.
    #[derive(Default)]
    struct Quiet {
        frame: Frame,
        beat: BeatState,
        events: MusicEvents,
        levels: Levels,
    }

    impl Quiet {
        fn moment(&self) -> Moment<'_> {
            Moment {
                frame: &self.frame,
                beat: &self.beat,
                events: &self.events,
                levels: &self.levels,
            }
        }
    }

    /// What keeps a test's GPU alive until it ends.
    type Keep = (wgpu::Instance, std::sync::MutexGuard<'static, ()>);

    /// Metal loses every device in the process when a handful of stages, each
    /// with its own GPU timestamps, run at once, so stage tests take turns. A
    /// probe of 120 switches in one stage found no leak (the hal counters were
    /// unchanged); the losses come from many concurrent Metal devices in one
    /// test process, and a process of its own is fine.
    pub(super) fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
        static TURN: Mutex<()> = Mutex::new(());
        TURN.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// An offscreen stage showing a picture of `size` × `size` pixels, or
    /// `None` where there is no GPU.
    fn stage_of(size: u32) -> Option<(Stage, Arc<Shared>, Keep)> {
        let guard = one_at_a_time();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let shared = Arc::new(Shared::default());
        let Ok(mut stage) = pollster::block_on(Stage::open_offscreen(
            &instance,
            Box::new(TestSink(Arc::clone(&shared))),
        )) else {
            eprintln!("skipped: no GPU");
            return None;
        };
        shared.ready.store(true, Ordering::Release);
        stage.resize(size, size);
        stage.transitions.build_now();
        stage.transitions.reseed(1);
        stage.follow("red");
        Some((stage, shared, (instance, guard)))
    }

    /// 120 BPM, a quarter of a second after a beat and half a second before
    /// the next downbeat, which is where a clicked beat cut cuts.
    fn music() -> BeatState {
        BeatState {
            bar: Some(1),
            bar_seconds: Some(2.0),
            clock: Some(Countdown {
                beat: 0.5,
                to_beat: 0.25,
                to_downbeat: 0.5,
            }),
            ..BeatState::default()
        }
    }

    fn click() -> Switch {
        Switch {
            shuffled: false,
            downbeat: false,
            beat: music(),
            live: false,
        }
    }

    /// A click where the old visualizer goes on being drawn.
    fn live() -> Switch {
        Switch {
            live: true,
            ..click()
        }
    }

    /// Every way a transition can go, as the kind and its variant.
    const WAYS: [(Kind, u32); 9] = [
        (Kind::Wipe, 0),
        (Kind::Wipe, 1),
        (Kind::Wipe, 2),
        (Kind::Match, 0),
        (Kind::Match, 1),
        (Kind::Dust, 0),
        (Kind::Burn, 0),
        (Kind::Cut, 0),
        (Kind::Mosh, 0),
    ];

    fn close(a: &[u8], b: &[u8], by: u8) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= by)
    }

    #[test]
    fn every_transition_goes_from_the_old_picture_to_the_new() {
        let Some((mut stage, shared, _instance)) = stage_of(48) else {
            return;
        };
        let mut red = Fill(wgpu::Color::RED);
        let mut blue = Fill(wgpu::Color::BLUE);
        let quiet = Quiet::default();
        let moment = quiet.moment();
        stage.crowded = Some(false);
        for (kind, variant) in WAYS {
            let start = Instant::now();
            stage.frozen = Some(start);
            stage.draw(&mut red, 0.016, &moment);
            let red_frame = last_frame(&shared);
            stage.transitions.force(kind, variant);
            stage.switch(&mut red, "blue", click());
            let duration = stage.transitions.duration().expect("a transition");
            assert_eq!(stage.transitions.kind(), Some(kind));

            stage.draw(&mut blue, 0.016, &moment);
            let first = last_frame(&shared);
            assert!(
                close(&first, &red_frame, 2),
                "{kind:?} {variant} starts from the old picture: {:?} against {:?}",
                &first[..4],
                &red_frame[..4]
            );

            // Somewhere between, with nothing left to chance.
            stage.frozen = Some(start + duration / 2);
            let drawn = stage.draw(&mut blue, 0.016, &moment);
            assert_eq!(drawn, Drawn::Presented, "{kind:?} {variant}");
            let middle = last_frame(&shared);
            if kind == Kind::Wipe && variant == 0 {
                let red_pixels = middle.chunks(4).filter(|p| p[2] > 200 && p[0] < 50).count();
                let blue_pixels = middle.chunks(4).filter(|p| p[0] > 200 && p[2] < 50).count();
                assert!(
                    red_pixels > 100 && blue_pixels > 100,
                    "a straight wipe shows both halfway: {red_pixels} red and {blue_pixels} blue"
                );
            }

            // Just before the end it is the new picture, or nearly.
            stage.frozen =
                Some(start + duration.saturating_sub(std::time::Duration::from_millis(1)));
            stage.draw(&mut blue, 0.016, &moment);
            let last = last_frame(&shared);
            let blue_frame: Vec<u8> = [255, 0, 0, 255].repeat(48 * 48);
            assert!(
                close(&last, &blue_frame, 8),
                "{kind:?} {variant} ends on the new picture: {:?}",
                last.chunks(4)
                    .find(|p| p[0].abs_diff(255) > 8 || p[1] > 8 || p[2] > 8)
                    .map(<[u8]>::to_vec)
            );

            // Then it is gone, and the new picture is the whole of it.
            stage.frozen = Some(start + duration);
            stage.draw(&mut blue, 0.016, &moment);
            assert!(
                !stage.transitions.running(),
                "{kind:?} lets go of its pictures"
            );
            assert_eq!(first_pixel(&shared), [255, 0, 0, 255]);
            stage.follow("red");
        }
    }

    #[test]
    fn no_transition_is_brighter_than_its_pictures() {
        let Some((mut stage, shared, _instance)) = stage_of(64) else {
            return;
        };
        let dim = wgpu::Color {
            r: 0.05,
            g: 0.05,
            b: 0.05,
            a: 1.0,
        };
        let (mut old, mut new) = (Fill(dim), Fill(dim));
        let quiet = Quiet::default();
        let moment = quiet.moment();
        stage.crowded = Some(false);
        // The sum of the colours, so a few embers along an edge are fine.
        let light = |frame: &[u8]| -> u64 {
            frame
                .chunks(4)
                .flat_map(|p| &p[..3])
                .map(|c| u64::from(*c))
                .sum()
        };
        for (kind, variant) in WAYS {
            let start = Instant::now();
            stage.frozen = Some(start);
            stage.follow("old");
            stage.draw(&mut old, 0.016, &moment);
            let most = light(&last_frame(&shared));
            stage.transitions.force(kind, variant);
            stage.switch(&mut old, "new", click());
            let duration = stage.transitions.duration().unwrap();
            for step in 0..40_u32 {
                stage.frozen = Some(start + duration * step / 40);
                stage.draw(&mut new, 0.016, &moment);
                let now = light(&last_frame(&shared));
                assert!(
                    now * 100 <= most * 108,
                    "{kind:?} {variant} flashes at {step} of 40: {now} against {most}"
                );
            }
        }
    }

    #[test]
    fn switching_again_starts_from_the_picture_on_screen() {
        let Some((mut stage, shared, _instance)) = stage_of(48) else {
            return;
        };
        let mut red = Fill(wgpu::Color::RED);
        let mut blue = Fill(wgpu::Color::BLUE);
        let mut green = Fill(wgpu::Color::GREEN);
        let quiet = Quiet::default();
        let moment = quiet.moment();
        stage.crowded = Some(false);
        for (kind, variant) in WAYS {
            let start = Instant::now();
            stage.frozen = Some(start);
            stage.draw(&mut red, 0.016, &moment);
            stage.transitions.force(kind, variant);
            stage.switch(&mut red, "blue", click());
            let duration = stage.transitions.duration().unwrap();
            stage.draw(&mut blue, 0.016, &moment);
            stage.frozen = Some(start + duration * 2 / 5);
            stage.draw(&mut blue, 0.016, &moment);
            let halfway = last_frame(&shared);

            // Part red and part blue is on screen, so the next one starts there.
            stage.transitions.force(Kind::Wipe, 0);
            stage.switch(&mut blue, "green", click());
            stage.draw_with(&mut green, None, 0.016, &moment);
            assert!(
                close(&last_frame(&shared), &halfway, 2),
                "{kind:?} {variant}: no jump at the second switch"
            );
            stage.follow("red");
        }

        // Following, resting, and resizing drop the transition and its pictures.
        stage.frozen = Some(Instant::now());
        stage.switch(&mut green, "red", click());
        assert!(stage.transitions.running());
        stage.follow("green");
        assert!(!stage.transitions.running());
        stage.switch(&mut green, "red", click());
        stage.rest();
        assert!(!stage.transitions.running());
        stage.switch(&mut red, "blue", click());
        stage.resize(6, 6);
        assert!(!stage.transitions.running(), "a resize ends a transition");
    }

    #[test]
    fn a_switch_never_uses_the_same_transition_twice_in_a_row() {
        let Some((mut stage, _shared, _instance)) = stage_of(8) else {
            return;
        };
        let mut red = Fill(wgpu::Color::RED);
        let mut blue = Fill(wgpu::Color::BLUE);
        let start = Instant::now();
        stage.crowded = Some(false);
        stage.transitions.reseed(7);
        let mut last = None;
        let mut seen = std::collections::HashSet::new();
        for i in 0..24 {
            // Far enough apart that flashing ones are allowed.
            stage.frozen = Some(start + std::time::Duration::from_secs(10) * i);
            let (from, to) = if i % 2 == 0 {
                (&mut red, "blue")
            } else {
                (&mut blue, "red")
            };
            stage.switch(
                from,
                to,
                Switch {
                    shuffled: true,
                    downbeat: true,
                    ..Switch::default()
                },
            );
            let kind = stage.transitions.kind().expect("a transition");
            assert_ne!(Some(kind), last, "switch {i}");
            last = Some(kind);
            seen.insert(format!("{kind:?}"));
        }
        assert_eq!(seen.len(), Kind::ALL.len(), "every kind comes up: {seen:?}");
    }

    /// Records what the stage asks of it.
    #[derive(Default)]
    struct Probe {
        updates: u32,
        renders: u32,
        levels: Vec<Level>,
    }

    impl Visualizer for Probe {
        fn looks(&self) -> usize {
            1
        }
        fn set_look(&mut self, _index: usize, _jump: bool) {}
        fn resize(&mut self, _device: &wgpu::Device, _width: u32, _height: u32) {}
        fn update(&mut self, _dt: f32, _moment: &Moment) {
            self.updates += 1;
        }
        fn set_level(&mut self, _device: &wgpu::Device, level: Level, _rate: f32) {
            self.levels.push(level);
        }
        fn render(
            &mut self,
            queue: &wgpu::Queue,
            encoder: &mut wgpu::CommandEncoder,
            target: &wgpu::TextureView,
        ) {
            self.renders += 1;
            Fill(wgpu::Color::RED).render(queue, encoder, target);
        }
    }

    #[test]
    fn the_old_visualizer_keeps_moving_through_the_transition() {
        let Some((mut stage, _shared, _instance)) = stage_of(16) else {
            return;
        };
        let mut old = Probe::default();
        let mut new = Fill(wgpu::Color::BLUE);
        let quiet = Quiet::default();
        let moment = quiet.moment();
        stage.crowded = Some(false);
        let start = Instant::now();
        stage.frozen = Some(start);
        stage.transitions.force(Kind::Wipe, 0);
        stage.switch(&mut old, "blue", live());
        // The switch itself draws nothing of the old one, so its simulation
        // takes no extra step.
        assert_eq!((old.updates, old.renders), (0, 0));
        assert_eq!(stage.leaving(), Some("red"));
        for frames in 1..=5 {
            stage.draw_with(&mut new, Some(&mut old), 0.016, &moment);
            assert_eq!((old.updates, old.renders), (frames, frames));
        }
        // At full size, since there is room.
        assert!(old.levels.iter().all(|level| level.pixels > 0.99));
        stage.frozen = Some(start + stage.transitions.duration().unwrap());
        stage.draw_with(&mut new, Some(&mut old), 0.016, &moment);
        assert_eq!(stage.leaving(), None);
        assert_eq!(old.updates, 5, "the old visualizer rests once it is over");
    }

    #[test]
    fn a_crowded_gpu_draws_the_old_visualizer_small_instead_of_freezing_it() {
        let Some((mut stage, _shared, _instance)) = stage_of(16) else {
            return;
        };
        let mut old = Probe::default();
        let mut new = Fill(wgpu::Color::BLUE);
        let quiet = Quiet::default();
        let moment = quiet.moment();
        stage.crowded = Some(true);
        stage.frozen = Some(Instant::now());
        stage.switch(&mut old, "blue", live());
        for _ in 0..3 {
            stage.draw_with(&mut new, Some(&mut old), 0.016, &moment);
        }
        assert_eq!(old.updates, 3, "it keeps moving");
        assert_eq!(old.levels.len(), 3);
        for level in &old.levels {
            // Only the picture shrinks, to the visualizer's own lowest step.
            let lowest = pace::NATIVE[pace::NATIVE.len() - 1].pixels;
            assert!(
                level.pixels <= lowest + 1e-3 && level.detail > 0.99,
                "drawn small: {level:?}"
            );
        }
    }

    #[test]
    fn the_governor_decides_whether_there_is_room_for_two() {
        let Some((mut stage, _shared, _instance)) = stage_of(8) else {
            return;
        };
        let quiet = Quiet::default();
        let moment = quiet.moment();
        stage.draw(&mut Fill(wgpu::Color::RED), 0.016, &moment);
        let now = Instant::now();
        stage.pace().note(Some(0.012));
        let (choice, soft) = stage.choose("blue", (8, 8), now, false, false);
        assert!(soft, "twice 12 ms does not fit in 16.7 ms");
        assert!(
            Transitions::cost(&choice, (8, 8)) < 0.5,
            "and the transition is a cheap one: {choice:?}"
        );
        stage.pace().note(Some(0.004));
        assert!(!stage.choose("blue", (8, 8), now, false, false).1);
        // A big arriving visualizer takes room too.
        stage
            .paces
            .insert("blue".into(), Pace::new(pace::NATIVE, Display::default()));
        stage.paces.get_mut("blue").unwrap().note(Some(0.014));
        assert!(stage.choose("blue", (8, 8), now, false, false).1);
    }

    #[test]
    fn switching_again_during_a_transition_does_not_draw_the_arriving_one_over_it() {
        let Some((mut stage, shared, _instance)) = stage_of(16) else {
            return;
        };
        let mut red = Probe::default();
        let mut blue = Probe::default();
        let mut green = Fill(wgpu::Color::GREEN);
        let quiet = Quiet::default();
        let moment = quiet.moment();
        stage.crowded = Some(false);
        let start = Instant::now();
        stage.frozen = Some(start);
        stage.transitions.force(Kind::Wipe, 0);
        stage.switch(&mut red, "blue", live());
        stage.draw_with(&mut blue, Some(&mut red), 0.016, &moment);
        stage.frozen = Some(start + stage.transitions.duration().unwrap() / 2);
        stage.draw_with(&mut blue, Some(&mut red), 0.016, &moment);
        let halfway = last_frame(&shared);
        let renders = blue.renders;
        // Blue is arriving; leave it for green.
        stage.switch(&mut blue, "green", live());
        assert_eq!(stage.leaving(), None, "the old picture is a frozen one now");
        // The renderer passes `blue` all the same, as it cannot know.
        stage.draw_with(&mut green, Some(&mut blue), 0.016, &moment);
        assert!(
            close(&last_frame(&shared), &halfway, 2),
            "no jump at the second switch"
        );
        assert_eq!(
            blue.renders, renders,
            "blue is not drawn again as the old picture"
        );
    }

    #[test]
    fn showing_the_visualizer_that_is_arriving_leaves_the_transition_alone() {
        let Some((mut stage, _shared, _instance)) = stage_of(8) else {
            return;
        };
        let mut red = Fill(wgpu::Color::RED);
        stage.crowded = Some(false);
        stage.frozen = Some(Instant::now());
        stage.switch(&mut red, "blue", click());
        assert!(stage.switching());
        stage.follow("blue");
        assert!(
            stage.switching(),
            "the same visualizer again changes nothing"
        );
        stage.follow("green");
        assert!(!stage.switching(), "another one ends it");
    }

    #[test]
    fn transitions_that_flash_are_rationed() {
        let Some((mut stage, _shared, _instance)) = stage_of(8) else {
            return;
        };
        let mut red = Fill(wgpu::Color::RED);
        let mut blue = Fill(wgpu::Color::BLUE);
        let quiet = Quiet::default();
        let moment = quiet.moment();
        stage.crowded = Some(false);
        let start = Instant::now();
        stage.frozen = Some(start);
        // Switching again and again flashes at most once, the first time.
        let mut flashes = 0;
        for i in 0..60_u32 {
            stage.frozen = Some(start + std::time::Duration::from_millis(100) * i);
            let (from, to) = if i % 2 == 0 {
                (&mut red, "blue")
            } else {
                (&mut blue, "red")
            };
            stage.switch(from, to, click());
            let (kind, variant) = stage.transitions.way().unwrap();
            if crate::transition::flashes(kind, variant) && i > 0 {
                flashes += 1;
            }
        }
        assert_eq!(flashes, 0, "fast switching never flashes after the first");

        // After a flash is over, the next one waits until two seconds from its
        // start.
        stage.follow("red");
        let begin = start + std::time::Duration::from_secs(60);
        stage.frozen = Some(begin);
        stage.transitions.force(Kind::Wipe, 2);
        stage.switch(&mut red, "blue", click());
        let after = begin + std::time::Duration::from_secs(1);
        stage.frozen = Some(after);
        stage.draw(&mut blue, 0.016, &moment);
        assert!(!stage.switching());
        assert!(stage.transitions.allowed(after).no_flashes);
        let later = begin + std::time::Duration::from_millis(2100);
        assert!(!stage.transitions.allowed(later).no_flashes);
    }

    #[test]
    fn reduced_motion_never_flashes() {
        let Some((mut stage, _shared, _instance)) = stage_of(8) else {
            return;
        };
        let mut red = Fill(wgpu::Color::RED);
        let mut blue = Fill(wgpu::Color::BLUE);
        stage.crowded = Some(false);
        stage.set_reduced_motion(true);
        let start = Instant::now();
        for i in 0..200_u32 {
            // Far enough apart that nothing interrupts or follows closely.
            stage.frozen = Some(start + std::time::Duration::from_secs(10) * i);
            let (from, to) = if i % 2 == 0 {
                (&mut red, "blue")
            } else {
                (&mut blue, "red")
            };
            stage.switch(from, to, click());
            let (kind, variant) = stage.transitions.way().unwrap();
            assert!(
                !crate::transition::flashes(kind, variant),
                "{kind:?} {variant}"
            );
        }
    }

    #[test]
    fn pictures_are_kept_for_the_next_transition() {
        let Some((mut stage, _shared, _instance)) = stage_of(8) else {
            return;
        };
        let mut red = Fill(wgpu::Color::RED);
        let mut blue = Fill(wgpu::Color::BLUE);
        let quiet = Quiet::default();
        let moment = quiet.moment();
        stage.crowded = Some(false);
        let start = Instant::now();
        stage.frozen = Some(start);
        stage.transitions.force(Kind::Wipe, 0);
        stage.switch(&mut red, "blue", click());
        let duration = stage.transitions.duration().unwrap();
        stage.frozen = Some(start + duration);
        stage.draw(&mut blue, 0.016, &moment);
        let kept = stage.transitions.spare();
        assert!(kept >= 2, "both pictures are kept: {kept}");
        stage.frozen = Some(start + duration * 2);
        stage.switch(&mut blue, "red", click());
        assert_eq!(stage.transitions.spare(), kept - 2, "and used again");
        stage.rest();
        assert_eq!(stage.transitions.spare(), 0, "resting lets them go");
    }

    /// Draws a picture made on the CPU.
    struct Picture {
        device: wgpu::Device,
        texture: wgpu::TextureView,
        blitter: wgpu::util::TextureBlitter,
    }

    impl Picture {
        #[allow(
            clippy::many_single_char_names,
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss
        )]
        fn new(stage: &Stage, size: u32, pixel: impl Fn(f32, f32) -> [f32; 3]) -> Self {
            let texture = stage.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: size,
                    height: size * 5 / 8,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Bgra8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let (w, h) = (size, size * 5 / 8);
            let mut bytes = Vec::new();
            for y in 0..h {
                for x in 0..w {
                    let [r, g, b] = pixel(x as f32 / w as f32, y as f32 / h as f32);
                    bytes.extend([b, g, r, 1.0].map(|c: f32| (c.clamp(0.0, 1.0) * 255.0) as u8));
                }
            }
            stage.queue.write_texture(
                texture.as_image_copy(),
                &bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            Self {
                device: stage.device.clone(),
                texture: texture.create_view(&wgpu::TextureViewDescriptor::default()),
                blitter: wgpu::util::TextureBlitter::new(&stage.device, SINK_FORMAT),
            }
        }
    }

    impl Visualizer for Picture {
        fn looks(&self) -> usize {
            1
        }
        fn set_look(&mut self, _index: usize, _jump: bool) {}
        fn resize(&mut self, _device: &wgpu::Device, _width: u32, _height: u32) {}
        fn update(&mut self, _dt: f32, _moment: &Moment) {}
        fn render(
            &mut self,
            _queue: &wgpu::Queue,
            encoder: &mut wgpu::CommandEncoder,
            target: &wgpu::TextureView,
        ) {
            self.blitter
                .copy(&self.device, encoder, &self.texture, target);
        }
    }

    /// Writes a contact sheet of each transition to the folder in
    /// `TRANSITION_SHEETS`, to look at: `TRANSITION_SHEETS=/tmp/x cargo test
    /// -p overtone-visualizer --lib sheets -- --ignored`.
    #[test]
    fn a_tint_brings_every_color_closer_to_the_artwork() {
        use crate::tint::{arc, dominant_hue};
        let Some((mut stage, shared, _instance)) = stage_of(8) else {
            return;
        };
        let last = |stage: &mut Stage, [r, g, b]: [f64; 3]| {
            let mut fill = Fill(wgpu::Color { r, g, b, a: 1.0 });
            let frame = Frame::default();
            let mut conductor = crate::music::Conductor::default();
            let beat = conductor.step(1.0, &frame);
            stage.draw(&mut fill, 1.0, &conductor.moment(&frame, &beat));
            let frames = shared.frames.lock().unwrap();
            let pixel = &frames.last().expect("a frame").0;
            [pixel[2], pixel[1], pixel[0]]
        };
        let hue = |pixel: [u8; 3]| dominant_hue(&[pixel]).expect("a color");
        let pictures = [
            [0.6, 0.05, 0.05],
            [0.6, 0.2, 0.05],
            [0.5, 0.5, 0.05],
            [0.05, 0.5, 0.1],
            [0.05, 0.4, 0.5],
            [0.1, 0.1, 0.6],
            [0.5, 0.1, 0.5],
        ];
        // Red and orange covers once turned an orange picture opposite ways,
        // both away from the cover.
        let covers = [
            [224, 32, 32],
            [224, 128, 32],
            [40, 180, 60],
            [40, 90, 220],
            [180, 60, 200],
        ];
        for picture in pictures {
            stage.set_hue(None);
            let plain = last(&mut stage, picture);
            for cover in covers.map(hue) {
                stage.set_hue(Some(cover));
                let tinted = last(&mut stage, picture);
                let (from, to) = (arc(hue(plain), cover), arc(hue(tinted), cover));
                // 8 bits blur a hue by about a degree.
                let slack = 0.03;
                assert!(
                    to.abs() <= from.abs() + slack,
                    "{plain:?} went from {from} to {to} away in {tinted:?}"
                );
                assert!(
                    arc(hue(plain), hue(tinted)).abs() < 0.436 + slack,
                    "{plain:?} turned too far, to {tinted:?}"
                );
                // A quarter of the wheel away, it is plain to see.
                if (0.8..2.3).contains(&from.abs()) {
                    assert!(from.abs() - to.abs() > 0.2, "{plain:?} stayed {tinted:?}");
                }
            }
            stage.set_hue(None);
            assert_eq!(last(&mut stage, picture), plain);
        }
        assert!(!stage.failed.load(Ordering::Acquire), "a GPU error");
    }

    #[test]
    fn highlights_stay_within_what_the_display_can_show() {
        let Some((mut stage, _shared, _instance)) = stage_of(8) else {
            return;
        };
        let after = |stage: &mut Stage, available: f32, seconds: u32| {
            stage.set_headroom(available);
            for _ in 0..seconds * 60 {
                stage.follow_headroom(1.0 / 60.0);
            }
            stage.headroom
        };
        // Standard output ignores the display's headroom.
        assert_eq!(after(&mut stage, 2.0, 5), 1.0);
        stage.config.format = gpu::HDR_OUTPUT;
        // It swells, rather than jumping.
        stage.follow_headroom(1.0 / 60.0);
        assert!(stage.headroom > 1.0 && stage.headroom < 1.1);
        let close = |a: f32, b: f32| assert!((a - b).abs() < 0.01, "{a} is not {b}");
        close(after(&mut stage, 1.3, 5), 1.3);
        close(after(&mut stage, 16.0, 5), gpu::MOST_HEADROOM);
        // A brighter screen leaves less room, at once.
        stage.set_headroom(1.2);
        stage.follow_headroom(1.0 / 60.0);
        assert_eq!(stage.headroom, 1.2);
        // Nothing reported counts as none.
        assert_eq!(after(&mut stage, 0.0, 1), 1.0);
    }

    #[test]
    fn every_visualizer_and_transition_draws_in_extended_range() {
        use crate::music::Conductor;
        let Some((stage, _shared, _instance)) = stage_of(8) else {
            return;
        };
        let (device, queue, format) = (stage.device(), stage.queue(), gpu::HDR_OUTPUT);
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        Transitions::new(device, format).build_now();
        let _ = Tinter::new(device, format);
        let visualizers: [Box<dyn Visualizer>; 6] = [
            Box::new(crate::particles::Particles::new(
                device,
                queue,
                format,
                crate::particles::Quality::default(),
            )),
            Box::new(crate::black_hole::BlackHole::new(
                device,
                queue,
                format,
                crate::black_hole::Quality::default(),
            )),
            Box::new(crate::ink::Ink::new(
                device,
                queue,
                format,
                crate::ink::Quality::default(),
            )),
            Box::new(crate::oscilloscope::Oscilloscope::new(
                device,
                queue,
                format,
                crate::oscilloscope::Quality::default(),
            )),
            Box::new(crate::fractal::Fractal::new(device, queue, format)),
            Box::new(crate::pulsar::Pulsar::new(
                device,
                queue,
                format,
                crate::pulsar::Quality::default(),
            )),
        ];
        let target = view_of(&device.create_texture(&wgpu::TextureDescriptor {
            label: Some("extended"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        }));
        let frame = Frame::default();
        let mut conductor = Conductor::default();
        for mut visualizer in visualizers {
            visualizer.resize(device, 64, 64);
            let beat = conductor.step(1.0 / 60.0, &frame);
            visualizer.update(1.0 / 60.0, &conductor.moment(&frame, &beat));
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            visualizer.render(queue, &mut encoder, &target);
            queue.submit([encoder.finish()]);
        }
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
    }

    #[test]
    #[ignore = "writes pictures for a person to look at"]
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::similar_names
    )]
    fn sheets() {
        let Ok(folder) = std::env::var("TRANSITION_SHEETS") else {
            return;
        };
        let Some((mut stage, shared, _keep)) = stage_of(640) else {
            return;
        };
        stage.crowded = Some(false);
        stage.resize(640, 400);
        let mut old = Picture::new(&stage, 640, |x, y| {
            // Rings of colour around two bright cores on black.
            let d = |cx: f32, cy: f32| ((x - cx) * 1.6).hypot(y - cy);
            let a = d(0.35, 0.5);
            let b = d(0.7, 0.4);
            let ring = |d: f32| (0.5 + 0.5 * (d * 40.0).sin()) * (-d * 4.0).exp();
            let core = |d: f32| (-d * d * 900.0).exp() * 3.0;
            [
                ring(a) * 1.2 + core(a),
                ring(b) * 0.6 + core(a) * 0.8 + core(b),
                ring(a) * 0.3 + ring(b) * 1.0 + core(b),
            ]
        });
        let mut new = Picture::new(&stage, 640, |x, y| {
            // A teal grid with a gradient and a magenta bar.
            let line = f32::from(((x * 16.0).fract() < 0.08) || ((y * 10.0).fract() < 0.08));
            let bar = f32::from((0.3..0.45).contains(&x));
            [
                0.05 + 0.6 * bar + 0.1 * line,
                0.1 + 0.5 * y + 0.5 * line,
                0.2 + 0.5 * (1.0 - y) + 0.4 * line + 0.5 * bar,
            ]
        });
        let quiet = Quiet::default();
        let moment = quiet.moment();
        for (kind, variant) in WAYS {
            let start = Instant::now();
            stage.frozen = Some(start);
            stage.follow("old");
            stage.draw(&mut old, 0.016, &moment);
            stage.transitions.force(kind, variant);
            stage.switch(&mut old, "new", click());
            let duration = stage.transitions.duration().unwrap();
            let steps = 8_u32;
            let (w, h) = (160_usize, 100_usize);
            let mut sheet = vec![0_u8; w * 4 * h * 2 * 4];
            for step in 0..8_u32 {
                stage.frozen = Some(start + duration.mul_f32((step as f32 + 0.5) / steps as f32));
                stage.draw(&mut new, 0.016, &moment);
                let frames = shared.frames.lock().unwrap();
                let (pixels, fw, _) = frames.last().unwrap();
                let (col, row) = (step as usize % 4, step as usize / 4);
                for y in 0..h {
                    for x in 0..w {
                        let from = ((y * 4) * *fw as usize + x * 4) * 4;
                        let to = ((row * h + y) * w * 4 + col * w + x) * 4;
                        sheet[to] = pixels[from + 2];
                        sheet[to + 1] = pixels[from + 1];
                        sheet[to + 2] = pixels[from];
                        sheet[to + 3] = 255;
                    }
                }
            }
            let file = std::fs::File::create(format!("{folder}/{kind:?}{variant}.png")).unwrap();
            let mut encoder = png::Encoder::new(file, (w * 4) as u32, (h * 2) as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&sheet)
                .unwrap();
        }
    }

    /// Prints the GPU time of each transition at 2560 × 1720:
    /// `cargo test -p overtone-visualizer --lib cost --release -- --ignored --nocapture`.
    #[test]
    #[ignore = "measures the GPU for a person to read"]
    #[allow(clippy::option_as_ref_deref)]
    fn cost() {
        let Some((mut stage, _shared, _keep)) = stage_of(8) else {
            return;
        };
        stage.crowded = Some(false);
        stage.resize(2560, 1720);
        let mut old = Fill(wgpu::Color::RED);
        let mut new = Fill(wgpu::Color::BLUE);
        let quiet = Quiet::default();
        let moment = quiet.moment();
        let measure = |stage: &mut Stage, new: &mut Fill, old: Option<&mut Fill>, label: &str| {
            let mut times = Vec::new();
            let mut old = old;
            for _ in 0..16 {
                stage.draw_with(
                    new,
                    old.as_mut()
                        .map(|old| -> &mut dyn Visualizer { &mut **old }),
                    0.016,
                    &moment,
                );
                if let Some(work) = stage.pace().work() {
                    times.push(work);
                }
            }
            times.sort_by(f32::total_cmp);
            let middle = times.get(times.len() / 2).copied().unwrap_or(0.0);
            println!("{label}: {:.2} ms", middle * 1000.0);
        };
        stage.follow("blue");
        measure(&mut stage, &mut new, None, "plain");
        for (kind, variant) in WAYS {
            let start = Instant::now();
            for progress in [0.25_f32, 0.5, 0.75] {
                stage.frozen = Some(start);
                stage.follow("red");
                stage.transitions.force(kind, variant);
                stage.switch(&mut old, "blue", click());
                let duration = stage.transitions.duration().unwrap();
                stage.frozen = Some(start + duration.mul_f32(progress));
                measure(
                    &mut stage,
                    &mut new,
                    None,
                    &format!("{kind:?} {variant} at {progress}"),
                );
                // Both pictures live, with the old one drawn small.
                stage.frozen = Some(start);
                stage.follow("red");
                stage.crowded = Some(true);
                stage.transitions.force(kind, variant);
                stage.switch(&mut old, "blue", live());
                stage.crowded = Some(false);
                stage.frozen = Some(start + duration.mul_f32(progress));
                measure(
                    &mut stage,
                    &mut new,
                    Some(&mut old),
                    &format!("{kind:?} {variant} at {progress}, both live, old one small"),
                );
            }
        }
    }
}
