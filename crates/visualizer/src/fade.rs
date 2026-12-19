//! The dissolve from one visualizer to the next when you switch.

use std::time::{Duration, Instant};

use crate::gpu::{self, shader};

/// How long a switch takes.
pub const FADE: Duration = Duration::from_millis(600);

const SOURCE: &str = shader!("shaders/screen.wgsl", "shaders/fade.wgsl");

/// Blends the last picture of the visualizer you left with the live pictures
/// of the one you chose. It holds two pictures only while a switch lasts.
#[derive(Debug)]
pub struct Fader {
    pipeline: wgpu::RenderPipeline,
    weight: wgpu::Buffer,
    format: wgpu::TextureFormat,
    running: Option<Running>,
}

#[derive(Debug)]
struct Running {
    started: Instant,
    size: (u32, u32),
    /// The new visualizer's picture. The bind group keeps both alive.
    to: wgpu::TextureView,
    bind: wgpu::BindGroup,
}

impl Fader {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self {
            pipeline: gpu::grade_pipeline(device, format, SOURCE),
            weight: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("fade weight"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            format,
            running: None,
        }
    }

    /// Starts a switch at `width` × `height` pixels. `leaving` draws the
    /// visualizer you left into the view it is given. If a switch is still
    /// running, the new one starts from the blend on screen, so nothing jumps.
    pub fn start(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        (width, height): (u32, u32),
        now: Instant,
        leaving: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView),
    ) {
        let from = self.picture(device, "fade from", width, height);
        let running = self
            .running
            .take()
            .filter(|running| running.size == (width, height) && now < running.started + FADE);
        let to = if let Some(running) = running {
            // The one you left was the one fading in: blend it with what
            // it was fading from, as the screen shows it now.
            leaving(encoder, &running.to);
            self.blend(queue, encoder, &running, now, &from);
            running.to
        } else {
            leaving(encoder, &from);
            self.picture(device, "fade to", width, height)
        };
        let bind = gpu::bind(
            device,
            &self.pipeline.get_bind_group_layout(0),
            0,
            &[
                wgpu::BindingResource::TextureView(&from),
                wgpu::BindingResource::TextureView(&to),
                self.weight.as_entire_binding(),
            ],
        );
        self.running = Some(Running {
            started: now,
            size: (width, height),
            to,
            bind,
        });
    }

    fn picture(
        &self,
        device: &wgpu::Device,
        label: &str,
        width: u32,
        height: u32,
    ) -> wgpu::TextureView {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&wgpu::TextureViewDescriptor::default())
    }

    /// Where to draw the new visualizer's picture while a switch lasts, or
    /// `None` once it is over, which also lets go of its pictures.
    pub fn target(&mut self, now: Instant) -> Option<wgpu::TextureView> {
        let running = self.running.as_ref()?;
        if now >= running.started + FADE {
            self.running = None;
            return None;
        }
        Some(running.to.clone())
    }

    /// Draws the blend into `target`. Call it after drawing into the view
    /// that `target` returned.
    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        now: Instant,
    ) {
        if let Some(running) = &self.running {
            self.blend(queue, encoder, running, now, target);
        }
    }

    /// The weight is written when the encoder is submitted, so draw one blend
    /// per submission.
    fn blend(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        running: &Running,
        now: Instant,
        target: &wgpu::TextureView,
    ) {
        let weight = eased(
            now.saturating_duration_since(running.started).as_secs_f32() / FADE.as_secs_f32(),
        );
        queue.write_buffer(
            &self.weight,
            0,
            bytemuck::bytes_of(&[weight, 0.0, 0.0, 0.0]),
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("fade"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &running.bind, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Whether a switch holds pictures.
    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    /// Ends a switch at once, as when the picture changes size or hides.
    pub fn stop(&mut self) {
        self.running = None;
    }
}

/// Starts and ends gently.
fn eased(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::eased;

    #[test]
    fn eases_from_the_old_picture_to_the_new() {
        assert!(eased(-1.0).abs() < f32::EPSILON);
        assert!((eased(0.5) - 0.5).abs() < 1e-6);
        assert!((eased(2.0) - 1.0).abs() < f32::EPSILON);
        assert!(eased(0.1) < 0.1 && eased(0.9) > 0.9);
    }
}
