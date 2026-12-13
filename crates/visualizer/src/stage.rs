//! Draws a visualizer onto a surface the caller owns, such as a window or a
//! native view behind the app's web page.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::Visualizer;
use crate::frame::{BeatState, Frame};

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

/// A surface and the GPU that draws to it.
#[derive(Debug)]
pub struct Stage {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    failed: Arc<AtomicBool>,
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
            surface,
            config,
            device,
            queue,
            failed,
        })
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

    /// Matches the surface to its size in pixels. Resize the visualizers too.
    pub fn resize(&mut self, width: u32, height: u32) {
        let largest = self.device.limits().max_texture_dimension_2d;
        self.config.width = width.clamp(1, largest);
        self.config.height = height.clamp(1, largest);
        self.surface.configure(&self.device, &self.config);
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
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
        use wgpu::CurrentSurfaceTexture as Texture;
        if self.failed.load(Ordering::Acquire) {
            return Drawn::Lost;
        }
        visualizer.update(dt, frame, beat);
        let (texture, stale) = match self.surface.get_current_texture() {
            Texture::Success(texture) => (texture, false),
            Texture::Suboptimal(texture) => (texture, true),
            Texture::Timeout => return Drawn::Retry,
            Texture::Occluded => return Drawn::Occluded,
            Texture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                return Drawn::Retry;
            }
            Texture::Lost | Texture::Validation => return Drawn::Lost,
        };
        let view = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        visualizer.render(&self.queue, &mut encoder, &view);
        self.queue.submit([encoder.finish()]);
        self.queue.present(texture);
        if stale {
            self.surface.configure(&self.device, &self.config);
        }
        Drawn::Presented
    }
}
