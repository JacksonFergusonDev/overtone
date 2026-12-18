//! Draws a visualizer onto a surface the caller owns, such as a window or a
//! native view behind the app's web page, or into memory for the caller to
//! show itself.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::Visualizer;
use crate::clock::GpuClock;
use crate::fade::Fader;
use crate::music::Moment;
use crate::pace::{self, Display, Pace};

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
    /// The pace of each visualizer seen so far. They find their own, since
    /// some cost far more than others.
    paces: HashMap<String, Pace>,
    current: String,
    clock: Option<GpuClock>,
    drawn_at: Instant,
    blitter: wgpu::util::TextureBlitter,
    held: Option<Held>,
    fader: Fader,
    /// The time tests see, so a fade's progress is never left to chance.
    #[cfg(test)]
    frozen: Option<Instant>,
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
        // An 8-bit sRGB format, so blending happens in linear light.
        if let Some(format) = surface
            .get_capabilities(&adapter)
            .formats
            .iter()
            .copied()
            .find(|format| {
                matches!(
                    format,
                    wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb
                )
            })
        {
            config.format = format;
        }
        config.present_mode = wgpu::PresentMode::Fifo;
        Ok(Self::new(device, queue, config, Some(surface), None))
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
            blitter: wgpu::util::TextureBlitter::new(&device, config.format),
            // Made now, so the first switch has no shader to compile.
            fader: Fader::new(&device, config.format),
            config,
            device,
            queue,
            failed,
            display: Display::default(),
            paces: HashMap::new(),
            current: String::new(),
            drawn_at: Instant::now(),
            held: None,
            #[cfg(test)]
            frozen: None,
        }
    }

    /// Hands the stage from `from`, the visualizer on it, to the one called
    /// `name`, dissolving from `from`'s picture into the new one's.
    pub fn switch(&mut self, from: &mut dyn Visualizer, name: &str) {
        if self.has_surface() {
            let now = self.now();
            let mut encoder = self.encoder();
            let size = (self.config.width, self.config.height);
            let queue = &self.queue;
            self.fader.start(
                &self.device,
                queue,
                &mut encoder,
                size,
                now,
                |encoder, view| {
                    from.render(queue, encoder, view);
                },
            );
            self.queue.submit([encoder.finish()]);
        }
        self.take(name);
    }

    /// Goes on with the pace that suits the visualizer `name`, with no
    /// dissolve. Call this when another one takes the stage.
    pub fn follow(&mut self, name: &str) {
        self.fader.stop();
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
        self.fader.stop();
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
        let (level, rate, every) = {
            let pace = self.pace();
            (pace.level(dt), pace.rate(), pace.every())
        };
        visualizer.set_level(&self.device, level, rate);
        self.hold(every - 1);

        let mut encoder = self.encoder();
        if let Some(clock) = &mut self.clock {
            clock.start(&mut encoder);
        }
        let held = self.held.as_ref().map(|held| view_of(&held.texture));
        let target = held.as_ref().unwrap_or(&view);
        // While a switch lasts, the new picture goes to the fader first.
        let now = self.now();
        let fading = self.fader.target(now);
        visualizer.render(&self.queue, &mut encoder, fading.as_ref().unwrap_or(target));
        if fading.is_some() {
            self.fader.draw(&self.queue, &mut encoder, target, now);
        }
        if let Some(clock) = &mut self.clock {
            clock.stop(&mut encoder, target);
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
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::events::MusicEvents;
    use crate::fade::FADE;
    use crate::frame::{BeatState, Frame};
    use crate::levels::Levels;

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

    #[test]
    fn switching_dissolves_from_the_old_picture_into_the_new() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let shared = Arc::new(Shared::default());
        let Ok(mut stage) = pollster::block_on(Stage::open_offscreen(
            &instance,
            Box::new(TestSink(Arc::clone(&shared))),
        )) else {
            eprintln!("skipped: no GPU");
            return;
        };
        shared.ready.store(true, Ordering::Release);
        stage.resize(8, 8);
        stage.follow("red");
        let mut red = Fill(wgpu::Color::RED);
        let mut blue = Fill(wgpu::Color::BLUE);
        let (frame, beat) = (Frame::default(), BeatState::default());
        let (events, levels) = (MusicEvents::default(), Levels::default());
        let moment = Moment {
            frame: &frame,
            beat: &beat,
            events: &events,
            levels: &levels,
        };
        stage.draw(&mut red, 0.016, &moment);
        assert_eq!(first_pixel(&shared), [0, 0, 255, 255]);

        let start = Instant::now();
        stage.frozen = Some(start);
        stage.switch(&mut red, "blue");
        assert_eq!(stage.draw(&mut blue, 0.016, &moment), Drawn::Presented);
        assert_eq!(
            first_pixel(&shared),
            [0, 0, 255, 255],
            "starts from the old picture"
        );

        // Halfway through, both show.
        stage.frozen = Some(start + FADE / 2);
        stage.draw(&mut blue, 0.016, &moment);
        let [b, _, r, _] = first_pixel(&shared);
        assert!(r > 100 && b > 100, "mixes both halfway: {b} {r}");

        stage.frozen = Some(start + FADE);
        stage.draw(&mut blue, 0.016, &moment);
        assert!(!stage.fader.running(), "lets go of its pictures once over");
        assert_eq!(first_pixel(&shared), [255, 0, 0, 255]);
    }

    #[test]
    fn switching_again_starts_from_the_blend_on_screen() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let shared = Arc::new(Shared::default());
        let Ok(mut stage) = pollster::block_on(Stage::open_offscreen(
            &instance,
            Box::new(TestSink(Arc::clone(&shared))),
        )) else {
            eprintln!("skipped: no GPU");
            return;
        };
        shared.ready.store(true, Ordering::Release);
        stage.resize(8, 8);
        stage.follow("red");
        let mut red = Fill(wgpu::Color::RED);
        let mut blue = Fill(wgpu::Color::BLUE);
        let mut green = Fill(wgpu::Color::GREEN);
        let (frame, beat) = (Frame::default(), BeatState::default());
        let (events, levels) = (MusicEvents::default(), Levels::default());
        let moment = Moment {
            frame: &frame,
            beat: &beat,
            events: &events,
            levels: &levels,
        };
        let start = Instant::now();
        stage.frozen = Some(start);
        stage.draw(&mut red, 0.016, &moment);
        stage.switch(&mut red, "blue");
        stage.frozen = Some(start + FADE / 2);
        stage.draw(&mut blue, 0.016, &moment);
        let halfway = first_pixel(&shared);

        // Red is still half on screen, so the next switch starts from it.
        stage.switch(&mut blue, "green");
        stage.draw(&mut green, 0.016, &moment);
        assert_eq!(
            first_pixel(&shared),
            halfway,
            "no jump at the second switch"
        );

        // Following or resting drops the switch and its pictures.
        stage.follow("green");
        assert!(!stage.fader.running());
        stage.switch(&mut green, "red");
        stage.rest();
        assert!(!stage.fader.running());
        stage.switch(&mut red, "blue");
        stage.resize(6, 6);
        assert!(!stage.fader.running(), "a resize ends a switch");
    }
}
