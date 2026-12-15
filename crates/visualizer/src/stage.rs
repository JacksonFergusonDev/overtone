//! Draws a visualizer onto a surface the caller owns, such as a window or a
//! native view behind the app's web page.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::Visualizer;
use crate::clock::GpuClock;
use crate::frame::{BeatState, Frame};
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

/// A surface and the GPU that draws to it.
#[derive(Debug)]
pub struct Stage {
    surface: Option<wgpu::Surface<'static>>,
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
}

impl Stage {
    /// Opens the best GPU that can draw to `surface`.
    pub async fn open(
        instance: &wgpu::Instance,
        surface: wgpu::Surface<'static>,
    ) -> Result<Self, String> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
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
        let failed = Arc::new(AtomicBool::new(false));
        let on_error = Arc::clone(&failed);
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            // One failed frame tends to repeat, so log only the first.
            if !on_error.swap(true, Ordering::AcqRel) {
                log::error!("visualizer GPU error: {error}");
            }
        }));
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
        Ok(Self {
            surface: Some(surface),
            clock: GpuClock::new(&device, &queue),
            blitter: wgpu::util::TextureBlitter::new(&device, config.format),
            config,
            device,
            queue,
            failed,
            display: Display::default(),
            paces: HashMap::new(),
            current: String::new(),
            drawn_at: Instant::now(),
            held: None,
        })
    }

    /// Goes on with the pace that suits the visualizer `name`. Call this when
    /// another one takes the stage.
    pub fn follow(&mut self, name: &str) {
        name.clone_into(&mut self.current);
        self.held = None;
        self.pace().disturb();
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
        self.held = None;
    }

    /// Attaches a fresh swapchain surface and configures it at the current size.
    pub fn attach_surface(&mut self, surface: wgpu::Surface<'static>) {
        surface.configure(&self.device, &self.config);
        self.surface = Some(surface);
        self.held = None;
        self.pace().disturb();
    }

    /// Whether a live presentation surface is currently attached.
    pub fn has_surface(&self) -> bool {
        self.surface.is_some()
    }

    /// Matches the surface to its size in pixels. Resize the visualizers too.
    pub fn resize(&mut self, width: u32, height: u32) {
        let largest = self.device.limits().max_texture_dimension_2d;
        self.config.width = width.clamp(1, largest);
        self.config.height = height.clamp(1, largest);
        if let Some(surface) = &self.surface {
            surface.configure(&self.device, &self.config);
        }
        self.held = None;
        self.pace().disturb();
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
        let (texture, view, stale) = match self.acquire() {
            Ok(acquired) => acquired,
            Err(why) => return Some(why),
        };
        let mut encoder = self.encoder();
        if let Some(held) = &mut self.held {
            held.repeats -= 1;
            self.blitter
                .copy(&self.device, &mut encoder, &view_of(&held.texture), &view);
        }
        self.present(encoder, texture, stale);
        Some(Drawn::Presented)
    }

    /// Advances `visualizer` by `dt` seconds and shows it. Blocks until the
    /// display is ready for another frame.
    pub fn draw(
        &mut self,
        visualizer: &mut dyn Visualizer,
        dt: f32,
        frame: &Frame,
        beat: &BeatState,
    ) -> Drawn {
        if self.failed.load(Ordering::Acquire) {
            return Drawn::Lost;
        }
        visualizer.update(dt, frame, beat);
        self.keep_pace();
        let (texture, view, stale) = match self.acquire() {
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
        visualizer.render(&self.queue, &mut encoder, target);
        if let Some(clock) = &mut self.clock {
            clock.stop(&mut encoder, target);
        }
        if let Some(held) = &held {
            self.blitter.copy(&self.device, &mut encoder, held, &view);
        }
        self.present(encoder, texture, stale);
        if let Some(clock) = &mut self.clock {
            clock.submitted(&self.queue);
        }
        Drawn::Presented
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

    /// The surface's next texture, and whether the surface needs configuring
    /// again after it.
    fn acquire(&mut self) -> Result<(wgpu::SurfaceTexture, wgpu::TextureView, bool), Drawn> {
        use wgpu::CurrentSurfaceTexture as Texture;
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
                self.pace().disturb();
                return Err(outcome);
            }
        };
        let view = view_of(&texture.texture);
        Ok((texture, view, stale))
    }

    fn encoder(&self) -> wgpu::CommandEncoder {
        self.device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default())
    }

    fn present(&self, encoder: wgpu::CommandEncoder, texture: wgpu::SurfaceTexture, stale: bool) {
        self.queue.submit([encoder.finish()]);
        self.queue.present(texture);
        if stale && let Some(surface) = &self.surface {
            surface.configure(&self.device, &self.config);
        }
    }
}

fn view_of(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}
