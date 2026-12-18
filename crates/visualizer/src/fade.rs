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

    /// Starts a switch at `width` × `height` pixels, and returns where to
    /// draw the last picture of the visualizer you left.
    pub fn start(&mut self, device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
        let picture = |label| {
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
        };
        let (from, to) = (picture("fade from"), picture("fade to"));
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
            started: Instant::now(),
            to,
            bind,
        });
        from
    }

    /// Where to draw the new visualizer's picture while a switch lasts, or
    /// `None` once it is over, which also lets go of its pictures.
    pub fn target(&mut self) -> Option<wgpu::TextureView> {
        let running = self.running.as_ref()?;
        if running.started.elapsed() >= FADE {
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
    ) {
        let Some(running) = &self.running else {
            return;
        };
        let weight = eased(running.started.elapsed().as_secs_f32() / FADE.as_secs_f32());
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

    /// Makes a running switch `by` older, so tests need no waiting.
    #[cfg(test)]
    pub fn age(&mut self, by: Duration) {
        if let Some(running) = &mut self.running {
            running.started -= by;
        }
    }

    /// Ends a switch at once, as when the picture changes size.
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
